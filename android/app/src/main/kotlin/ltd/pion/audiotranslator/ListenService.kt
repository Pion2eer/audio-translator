package ltd.pion.audiotranslator

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import org.json.JSONObject

/** Keeps listening in the background and says so in a notification. */
class ListenService : Service() {
    companion object {
        /** Main thread only. */
        var current: ListenService? = null
            private set
        private const val ID = 1
        private const val START = "start"

        fun start(c: Context, data: Intent?, code: Int, fallback: Boolean) {
            c.startForegroundService(Intent(c, ListenService::class.java).setAction(START).putExtra("data", data).putExtra("code", code).putExtra("fallback", fallback))
        }

        fun stop() { current?.end() }
    }

    private var projection: MediaProjection? = null
    private var capture: Capture? = null
    private var lock: PowerManager.WakeLock? = null

    override fun onBind(i: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        current = this
        getSystemService(NotificationManager::class.java).createNotificationChannel(NotificationChannel("listening", Core.t("Перевод речи", "Speech translation"), NotificationManager.IMPORTANCE_LOW).apply { setShowBadge(false) })
    }

    override fun onStartCommand(i: Intent?, flags: Int, id: Int): Int {
        when (i?.action) {
            START -> begin(i)
            "stop" -> end()
            "pause" -> Core.native("pause", JSONObject().put("on", !Core.paused))
            "overlay" -> {
                val o = Core.settings.getJSONObject("overlay")
                // a window that lets touches through is first given back to the person
                if (o.getBoolean("visible") && o.getBoolean("click_through")) Core.native("patch", JSONObject().put("overlay", JSONObject().put("click_through", false).put("locked", false)))
                else Core.patch("overlay.visible", !o.getBoolean("visible"))
            }
            else -> if (capture == null) stopSelf()
        }
        return START_NOT_STICKY
    }

    private fun begin(i: Intent) {
        @Suppress("DEPRECATION")
        val data: Intent? = if (Build.VERSION.SDK_INT >= 33) i.getParcelableExtra("data", Intent::class.java) else i.getParcelableExtra("data")
        try {
            var type = if (data != null) ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION else 0
            // the microphone too, so it can take over without asking again
            if (Build.VERSION.SDK_INT >= 30) type = type or ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
            if (type == 0) startForeground(ID, notification()) else startForeground(ID, notification(), type)
            dropProjection()
            if (data != null) {
                projection = getSystemService(MediaProjectionManager::class.java).getMediaProjection(i.getIntExtra("code", 0), data).also { p ->
                    p.registerCallback(object : MediaProjection.Callback() {
                        override fun onStop() {
                            if (projection === p) { log("sound capture ended by the system"); projection = null }
                        }
                    }, Core.main)
                }
            }
        } catch (e: Exception) {
            warn("can't start listening", e)
            Core.setSource(Source(kind = if (data != null) "system" else "mic", problem = "failed"))
            return end()
        }
        if (lock == null) lock = getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "AudioTranslator:listening").apply { acquire() }
        Core.native("start")
        val fallback = i.getBooleanExtra("fallback", false)
        capture?.end()
        capture = Capture(this, { projection }, fallback, ::dropProjection).apply { start() }
    }

    private fun dropProjection() {
        val p = projection
        projection = null
        runCatching { p?.stop() }
    }

    fun end() {
        capture?.end()
        capture = null
        Core.native("stop")
        dropProjection()
        if (Core.source.problem == null || Core.source.capturing) Core.setSource(Source(kind = Core.settings.getJSONObject("audio").getString("source")))
        lock?.release()
        lock = null
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onDestroy() {
        if (capture != null) end()
        current = null
        super.onDestroy()
    }

    // ---- notification ----

    private fun action(name: String, text: String): Notification.Action {
        val p = PendingIntent.getService(this, name.hashCode(), Intent(this, ListenService::class.java).setAction(name), PendingIntent.FLAG_IMMUTABLE)
        return Notification.Action.Builder(Icon.createWithResource(this, R.drawable.ic_wave), text, p).build()
    }

    private fun notification(): Notification {
        val s = Core.settings
        val src = Core.source
        val o = s.getJSONObject("overlay")
        val from = if ((if (src.capturing) src.kind else s.getJSONObject("audio").getString("source")) == "mic") Core.t("микрофон", "microphone") else Core.t("звук устройства", "device sound")
        val title = when {
            Core.paused -> Core.t("Пауза, звук не записывается", "Paused, not listening")
            src.problem != null -> Core.t("Нет звука, откройте приложение", "No sound, open the app")
            else -> Core.t("Слушаю: $from", "Listening: $from")
        }
        val auto = Core.t("авто", "auto")
        return Notification.Builder(this, "listening")
            .setSmallIcon(R.drawable.ic_wave).setContentTitle(title)
            .setContentText("${s.getString("source_lang").replace("auto", auto)} → ${s.getString("target_lang")}")
            .setOngoing(true).setShowWhen(false).setOnlyAlertOnce(true)
            .setContentIntent(PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE))
            .addAction(action("stop", Core.t("Остановить", "Stop")))
            .addAction(action("pause", if (Core.paused) Core.t("Продолжить", "Resume") else Core.t("Пауза", "Pause")))
            .addAction(action("overlay", when {
                !o.getBoolean("visible") -> Core.t("Показать субтитры", "Show subtitles")
                o.getBoolean("click_through") -> Core.t("Открепить", "Unlock")
                else -> Core.t("Скрыть субтитры", "Hide subtitles")
            }))
            .apply { if (Build.VERSION.SDK_INT >= 31) setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE) }
            .build()
    }

    fun notifyState() {
        if (capture != null) getSystemService(NotificationManager::class.java).notify(ID, notification())
    }
}
