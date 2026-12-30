package ltd.pion.audiotranslator

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Build
import android.service.quicksettings.TileService

/** The Quick Settings button: starts and stops. */
class Tile : TileService() {
    companion object {
        fun refresh(c: Context) = runCatching { requestListeningState(c, ComponentName(c, Tile::class.java)) }.let { }
    }

    override fun onStartListening() {
        val t = qsTile ?: return
        t.state = if (Core.running) android.service.quicksettings.Tile.STATE_ACTIVE else android.service.quicksettings.Tile.STATE_INACTIVE
        t.label = Core.t("Перевод речи", "Translation")
        t.subtitle = when {
            Core.paused -> Core.t("Пауза", "Paused")
            Core.running -> if (Core.source.kind == "mic") Core.t("Микрофон", "Microphone") else Core.t("Звук устройства", "Device sound")
            else -> Core.t("Выключен", "Off")
        }
        t.updateTile()
    }

    @SuppressLint("StartActivityAndCollapseDeprecated")
    override fun onClick() {
        if (Core.running) return ListenService.stop()
        val i = StartActivity.intent(this)
        if (Build.VERSION.SDK_INT >= 34) startActivityAndCollapse(PendingIntent.getActivity(this, 1, i, PendingIntent.FLAG_IMMUTABLE)) else @Suppress("DEPRECATION") startActivityAndCollapse(i)
    }
}

/** Android lets no app listen right after switching on, so a notification offers to begin. */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(c: Context, i: Intent) {
        if (i.action != Intent.ACTION_BOOT_COMPLETED || !Core.settings.optBoolean("autostart")) return
        val m = c.getSystemService(NotificationManager::class.java)
        m.createNotificationChannel(NotificationChannel("boot", Core.t("Напоминание после включения", "Reminder after switching on"), NotificationManager.IMPORTANCE_DEFAULT))
        m.notify(2, Notification.Builder(c, "boot").setSmallIcon(R.drawable.ic_wave).setAutoCancel(true)
            .setContentTitle(Core.t("Переводчик речи готов", "The speech translator is ready")).setContentText(Core.t("Нажмите, чтобы начать перевод", "Tap to start translating"))
            .setContentIntent(PendingIntent.getActivity(c, 2, StartActivity.intent(c), PendingIntent.FLAG_IMMUTABLE)).build())
    }
}
