package ltd.pion.audiotranslator

import android.app.Application
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ComponentCallbacks
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale
import java.util.TimeZone
import java.util.concurrent.CopyOnWriteArraySet
import java.util.concurrent.Executors

class App : Application() {
    override fun onCreate() {
        super.onCreate()
        Core.init(this)
    }
}

fun log(text: String) = Native.log(2, text)
fun warn(text: String, e: Throwable? = null) = Native.log(1, if (e == null) text else "$text: $e")

/** Where the sound comes from right now; the pages know the same fields from Windows. */
data class Source(val capturing: Boolean = false, val kind: String = "system", val device: String = "", val fallback: Boolean = false, val problem: String? = null) {
    fun json(): JSONObject = JSONObject().put("capturing", capturing).put("kind", kind).put("device", device).put("fallback", fallback).put("problem", problem ?: JSONObject.NULL)
}

/** The app without its windows. Its state is changed on the main thread only. */
object Core {
    lateinit var app: App
        private set
    val main = Handler(Looper.getMainLooper())
    val slow = Executors.newCachedThreadPool()
    private val quick = Executors.newSingleThreadExecutor()
    val pages = CopyOnWriteArraySet<Page>()

    @Volatile var settings = JSONObject(); private set
    @Volatile var state = "stopped"; private set
    @Volatile var source = Source(); private set
    @Volatile var devices = JSONArray(); private set
    @Volatile var update: String? = null; private set
    /** The person holds the sphere and speaks, or has just let go. */
    @Volatile var dictating = false; private set
    /** The page with the subtitle settings is open: the window stays in view. */
    @Volatile private var editing = false
    lateinit var voice: Voice
        private set
    private lateinit var overlay: Overlay

    val running get() = state != "stopped"
    val paused get() = state == "paused"
    val russian: Boolean get() = when (val l = settings.optString("ui_language")) {
        "ru", "en" -> l == "ru"
        else -> Locale.getDefault().language in listOf("ru", "uk", "be", "kk")
    }
    fun t(ru: String, en: String) = if (russian) ru else en

    fun init(a: App) {
        app = a
        val before = Thread.getDefaultUncaughtExceptionHandler()
        Native.init(a.filesDir.path, "${BuildConfig.VERSION_NAME}, Android ${android.os.Build.VERSION.RELEASE}, ${android.os.Build.MANUFACTURER} ${android.os.Build.MODEL}", TimeZone.getDefault().getOffset(System.currentTimeMillis()) / 60000, ::onEvent)
        Thread.setDefaultUncaughtExceptionHandler { t, e ->
            runCatching { Native.log(0, "crash in ${t.name}: ${e.stackTraceToString()}") }
            before?.uncaughtException(t, e)
        }
        settings = JSONObject(Native.call("patch", "{}")).getJSONObject("ok")
        voice = Voice(a)
        overlay = Overlay(a)
        watchNetwork()
        a.registerComponentCallbacks(object : ComponentCallbacks {
            override fun onConfigurationChanged(c: Configuration) = overlay.place()
            @Deprecated("Deprecated in Java") override fun onLowMemory() = Unit
        })
        main.postDelayed(::lookForUpdate, 20_000)
    }

    // ---- calls ----

    /** Runs a method in the core. */
    fun native(method: String, args: JSONObject = JSONObject()) = quick.execute { runCatching { raw(method, args.toString()) }.onFailure { warn(method, it) } }

    private fun raw(method: String, args: String): String {
        val r = Native.call(method, args)
        if (r.startsWith("{\"ok\":")) return r.substring(6, r.length - 1)
        error(JSONObject(r).optString("error", "unknown method $method"))
    }

    fun patch(path: String, value: Any) = native("patch", path.split('.').foldRight(value) { k, v -> JSONObject().put(k, v) } as JSONObject)

    /** What a page asked for; `reply` gets JSON. Slow things don't hold up the quick ones, whose order matters. */
    fun fromPage(method: String, args: String, reply: (Boolean, String) -> Unit) {
        val pool = if (method in listOf("export", "save_logs", "verify_models", "check_update", "install_update", "erase_data", "history")) slow else quick
        pool.execute {
            val r = runCatching { answer(method, args) }
            r.onFailure { warn("call $method", it) }
            main.post { reply(r.isSuccess, r.getOrElse { JSONObject.quote(it.message ?: "error") }) }
        }
    }

    private fun answer(method: String, args: String): String {
        val a = if (args.startsWith("{")) JSONObject(args) else JSONObject()
        when (method) {
            "snapshot" -> return snapshot()
            "start" -> main.post { StartActivity.launch(app) }
            "stop" -> main.post { ListenService.stop() }
            "overlay_empty" -> main.post { overlay.setEmpty(a.optBoolean("on"), a.optInt("ball")) }
            "overlay_edit" -> main.post { edit(a.optBoolean("on")) }
            "overlay_center" -> main.post { overlay.reset() }
            "dictate" -> return dictate(a.optBoolean("on"))
            "allow_typing" -> main.post { app.startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            "app_info" -> main.post { app.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${app.packageName}")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            "allow_overlay" -> main.post { app.startActivity(overlaySettings()) }
            "show_main" -> main.post { MainActivity.open(app) }
            "copy" -> main.post { app.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Audio Translator", a.optString("text"))) }
            "export" -> {
                val srt = a.optString("format") == "srt"
                return save(if (srt) "subtitles.srt" else "subtitles.txt", if (srt) "application/x-subrip" else "text/plain", raw("export_text", args))
            }
            "save_logs" -> return save("audio-translator-log.txt", "text/plain", raw("logs_text", "{}"))
            "check_update" -> return checkUpdate()?.let(JSONObject::quote) ?: "null"
            "install_update" -> Updates.install(app) { p -> send(JSONObject().put("type", "update_progress").put("percent", p)) }
            "erase_data" -> { main.post { ListenService.stop() }; return raw(method, args) }
            else -> return raw(method, args)
        }
        return "null"
    }

    private fun dictate(on: Boolean): String {
        if (!on) return raw("dictate", """{"on":false}""")
        if (dictating) return "true"
        val shared = source.capturing && source.kind == "mic"
        dictating = true
        if (raw("dictate", """{"on":true,"shared":$shared}""") != "true") { dictating = false; return "false" }
        main.post(overlay::buzz)
        if (!shared) Dictaphone { dictating }.start()
        return "true"
    }

    fun noMicrophone() {
        send(JSONObject().put("type", "dictation").put("state", "no_mic"))
        native("dictate", JSONObject().put("on", false))
    }

    private fun save(name: String, mime: String, jsonText: String): String {
        val text = JSONArray("[$jsonText]").getString(0)
        return (MainActivity.current?.save(name, mime, text) ?: false).toString()
    }

    private fun snapshot(): String = JSONObject(raw("snapshot", "{}"))
        .put("version", BuildConfig.VERSION_NAME).put("state", state).put("source", source.json())
        .put("devices", JSONObject().put("mics", devices).put("outputs", JSONArray()))
        .put("voices", JSONArray(voice.languages)).put("bad_hotkeys", JSONArray())
        .put("system_locale", Locale.getDefault().toLanguageTag()).put("update", update ?: JSONObject.NULL)
        .put("overlay_denied", !Settings.canDrawOverlays(app)).put("can_type", Typist.current != null).toString()

    // ---- events ----

    /** From any thread, in order. */
    private fun onEvent(json: String) {
        for (p in pages) p.event(json)
        if (json.contains("\"type\":\"level\"")) return
        main.post { runCatching { react(JSONObject(json)) }.onFailure { warn("event", it) } }
    }

    fun send(e: JSONObject) = e.toString().let { json -> for (p in pages) p.event(json) }

    private fun react(e: JSONObject) {
        when (e.optString("type")) {
            "settings" -> {
                val old = settings
                settings = e.getJSONObject("settings")
                setMetered()
                val from = settings.getJSONObject("audio").getString("source")
                if (running && from == "system" && old.getJSONObject("audio").getString("source") != from) StartActivity.launch(app)
                refresh()
            }
            "state" -> {
                state = e.getString("state")
                refresh()
            }
            "dictation" -> {
                val state = e.getString("state")
                if (state != "listening" && state != "thinking") dictating = false
                if (state == "text") enter(e.getString("text"))
            }
            "caption" -> if (e.optBoolean("done") && running && settings.optBoolean("speak") && e.optString("translation").isNotEmpty())
                voice.say(e.getString("translation"), e.getString("tgt"), settings.optDouble("speak_rate", 1.0).toFloat())
        }
    }

    private fun enter(text: String) {
        val typed = runCatching { Typist.current?.type(text) ?: false }.onFailure { warn("typing", it) }.getOrDefault(false)
        if (typed) return
        app.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Audio Translator", text))
        send(JSONObject().put("type", "dictation").put("state", if (Typist.current == null) "copied" else "no_field"))
    }

    fun typingPermission() = send(JSONObject().put("type", "typing_permission").put("allowed", Typist.current != null))

    /** Brings the window, the notification and the tile in line with the state. */
    fun refresh() {
        overlay.show(settings.getJSONObject("overlay"), running || editing)
        ListenService.current?.notifyState()
        Tile.refresh(app)
        MainActivity.current?.colours()
    }

    fun setSource(s: Source) = main.post {
        if (s != source) {
            log("source: $s")
            source = s
            send(JSONObject().put("type", "source").put("source", s.json()))
            ListenService.current?.notifyState()
        }
    }

    fun setDevices(d: JSONArray) = main.post {
        if (d.toString() != devices.toString()) {
            log("microphones: ${d.length()}")
            devices = d
            send(JSONObject().put("type", "devices").put("devices", JSONObject().put("mics", d).put("outputs", JSONArray())))
        }
    }

    private fun edit(on: Boolean) {
        editing = on
        send(JSONObject().put("type", "edit").put("on", on))
        overlay.setEditing(on)
        refresh()
    }

    fun overlayPermission() {
        send(JSONObject().put("type", "overlay_permission").put("denied", !Settings.canDrawOverlays(app)))
        refresh()
    }

    fun overlaySettings(): Intent = Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.parse("package:${app.packageName}")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

    // ---- network and updates ----

    private fun setMetered() {
        val m = app.getSystemService(ConnectivityManager::class.java).isActiveNetworkMetered
        quick.execute { Native.setMetered(m) }
    }

    private fun watchNetwork() {
        setMetered()
        app.getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(n: Network, c: NetworkCapabilities) { main.post(::setMetered) }
        })
    }

    private fun checkUpdate(): String? {
        val v = Updates.check()
        log("update check: ${v ?: "nothing new"}")
        update = v
        send(JSONObject().put("type", "update").put("version", v ?: JSONObject.NULL))
        return v
    }

    private fun lookForUpdate() {
        if (settings.optBoolean("check_updates")) slow.execute { runCatching { checkUpdate() }.onFailure { log("no update information: $it") } }
        main.postDelayed(::lookForUpdate, 6 * 3600_000L)
    }
}

fun Context.prefs() = getSharedPreferences("shell", Context.MODE_PRIVATE)!!
