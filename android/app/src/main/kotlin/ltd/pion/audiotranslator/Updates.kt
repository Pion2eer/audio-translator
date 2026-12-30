package ltd.pion.audiotranslator

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.net.Uri
import android.os.Build
import android.provider.Settings
import org.json.JSONObject
import java.net.URL
import java.security.MessageDigest
import javax.net.ssl.HttpsURLConnection

/** New versions from the project's GitHub releases. Android itself accepts only files signed with the same key. */
object Updates {
    private const val INFO = "https://github.com/Pion2eer/audio-translator/releases/latest/download/android.json"

    private fun open(url: String) = (URL(url).openConnection() as HttpsURLConnection).apply {
        connectTimeout = 15_000
        readTimeout = 30_000
        if (responseCode != 200) error("HTTP $responseCode")
    }

    private fun info() = JSONObject(open(INFO).inputStream.use { it.readBytes().decodeToString() })

    private fun number(v: String) = v.split('.').map { it.toIntOrNull() ?: 0 }.let { p -> (p.getOrElse(0) { 0 }) * 10000 + (p.getOrElse(1) { 0 }) * 100 + p.getOrElse(2) { 0 } }

    /** The new version's number, if there is one. */
    fun check(): String? = info().getString("version").takeIf { number(it) > BuildConfig.VERSION_CODE }

    fun install(c: Context, progress: (Int) -> Unit) {
        if (!c.packageManager.canRequestPackageInstalls()) {
            c.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${c.packageName}")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            error(Core.t("Разрешите установку и нажмите «Обновить» ещё раз", "Allow installing, then press Update again"))
        }
        val i = info()
        log("updating to ${i.getString("version")}")
        val installer = c.packageManager.packageInstaller
        val id = installer.createSession(PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply { setAppPackageName(c.packageName) })
        installer.openSession(id).use { s ->
            try {
                val http = open(i.getString("url"))
                val total = http.contentLengthLong
                val hash = MessageDigest.getInstance("SHA-256")
                var got = 0L
                var shown = -1
                http.inputStream.use { from ->
                    s.openWrite("app", 0, total).use { to ->
                        val b = ByteArray(1 shl 16)
                        while (true) {
                            val n = from.read(b)
                            if (n < 0) break
                            to.write(b, 0, n)
                            hash.update(b, 0, n)
                            got += n
                            val pct = if (total > 0) (got * 100 / total).toInt() else 0
                            if (pct != shown) { shown = pct; progress(pct) }
                        }
                        s.fsync(to)
                    }
                }
                if (hash.digest().joinToString("") { "%02x".format(it) } != i.getString("sha256").lowercase()) error("damaged file")
                val flags = PendingIntent.FLAG_UPDATE_CURRENT or if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0
                s.commit(PendingIntent.getBroadcast(c, id, Intent(c, InstallReceiver::class.java), flags).intentSender)
            } catch (e: Exception) {
                s.abandon()
                throw e
            }
        }
    }
}

/** Android asks the person to confirm the installation. */
class InstallReceiver : BroadcastReceiver() {
    override fun onReceive(c: Context, i: Intent) {
        when (val status = i.getIntExtra(PackageInstaller.EXTRA_STATUS, -1)) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                @Suppress("DEPRECATION")
                val ask: Intent? = if (Build.VERSION.SDK_INT >= 33) i.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java) else i.getParcelableExtra(Intent.EXTRA_INTENT)
                ask?.let { c.startActivity(it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            }
            PackageInstaller.STATUS_SUCCESS -> log("update installed")
            else -> warn("update: status $status ${i.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)}")
        }
    }
}
