package ltd.pion.audiotranslator

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.widget.Toast

/** Collects the permissions Android wants from the person, then starts listening. Shows nothing of its own. */
class StartActivity : Activity() {
    companion object {
        fun intent(c: Context): Intent = Intent(c, StartActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        fun launch(c: Context) = runCatching { c.startActivity(intent(c)) }.onFailure { warn("start", it) }.let { }
        private const val OVERLAY = 1
        private const val CAPTURE = 2
    }

    private var asked = false

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        asked = state?.getBoolean("asked") ?: false
        if (state == null) next()
    }

    override fun onSaveInstanceState(out: Bundle) {
        super.onSaveInstanceState(out)
        out.putBoolean("asked", asked)
    }

    private fun has(p: String) = checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED

    private fun next() {
        val want = buildList {
            add(Manifest.permission.RECORD_AUDIO)
            if (Build.VERSION.SDK_INT >= 33) add(Manifest.permission.POST_NOTIFICATIONS)
        }.filterNot(::has)
        if (want.isNotEmpty() && !asked) {
            asked = true
            return requestPermissions(want.toTypedArray(), 0)
        }
        val mic = Core.settings.getJSONObject("audio").getString("source") == "mic"
        if (!has(Manifest.permission.RECORD_AUDIO)) return refuse(mic)
        // asked for once; later the page offers it
        if (Core.settings.getJSONObject("overlay").getBoolean("visible") && !Settings.canDrawOverlays(this) && !prefs().getBoolean("overlay_asked", false)) {
            prefs().edit().putBoolean("overlay_asked", true).apply()
            Toast.makeText(this, Core.t("Разрешите показывать субтитры поверх других приложений", "Allow subtitles over other apps"), Toast.LENGTH_LONG).show()
            @Suppress("DEPRECATION")
            if (runCatching { startActivityForResult(Core.overlaySettings().setFlags(0), OVERLAY) }.isSuccess) return
        }
        if (mic) return go(null, 0, false)
        val m = getSystemService(MediaProjectionManager::class.java)
        // the whole device: the sound of a single app is of no use when the person switches apps
        val ask = if (Build.VERSION.SDK_INT >= 34) m.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay()) else m.createScreenCaptureIntent()
        @Suppress("DEPRECATION")
        startActivityForResult(ask, CAPTURE)
    }

    override fun onRequestPermissionsResult(code: Int, names: Array<String>, results: IntArray) = next()

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(request: Int, result: Int, data: Intent?) {
        when {
            request == OVERLAY -> { Core.overlayPermission(); next() }
            result == RESULT_OK && data != null -> go(data, result, false)
            Core.settings.getJSONObject("audio").getBoolean("fallback_to_mic") -> go(null, 0, true)
            else -> refuse(false)
        }
    }

    private fun go(data: Intent?, code: Int, fallback: Boolean) {
        ListenService.start(this, data, code, fallback)
        finish()
    }

    private fun refuse(mic: Boolean) {
        log("permission refused")
        if (ListenService.current == null) Core.setSource(Source(kind = if (mic) "mic" else "system", problem = "denied"))
        Toast.makeText(this, Core.t("Без разрешения перевод не начнётся", "Translation can't start without the permission"), Toast.LENGTH_LONG).show()
        finish()
    }
}
