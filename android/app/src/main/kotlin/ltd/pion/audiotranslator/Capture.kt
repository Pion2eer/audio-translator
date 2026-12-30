package ltd.pion.audiotranslator

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.MediaRecorder
import android.media.projection.MediaProjection
import android.os.Build
import android.os.SystemClock
import org.json.JSONArray
import org.json.JSONObject

private const val RATE = 16_000

/** Sound of the device (AudioPlaybackCapture) or of the microphone, given to the core as 16 kHz mono. */
@SuppressLint("MissingPermission") // StartActivity has made sure of it
class Capture(context: Context, private val projection: () -> MediaProjection?, private var fallback: Boolean, private val dropProjection: () -> Unit) : Thread("capture") {
    private val audio = context.getSystemService(AudioManager::class.java)
    @Volatile private var alive = true
    private var record: AudioRecord? = null
    private var openMic = false
    private var openDevice = ""

    fun end() { alive = false }

    private fun mics() = audio.getDevices(AudioManager.GET_DEVICES_INPUTS).filter {
        it.type in listOf(AudioDeviceInfo.TYPE_BUILTIN_MIC, AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_USB_DEVICE, AudioDeviceInfo.TYPE_USB_HEADSET, AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_BLE_HEADSET)
    }.distinctBy(::key)

    /** Android's own ids change when a device is connected again. */
    private fun key(d: AudioDeviceInfo) = if (d.type == AudioDeviceInfo.TYPE_BUILTIN_MIC) "builtin" else "${d.type}:${d.productName}"

    private fun name(d: AudioDeviceInfo) = when (d.type) {
        AudioDeviceInfo.TYPE_BUILTIN_MIC -> Core.t("Микрофон телефона", "Phone microphone")
        AudioDeviceInfo.TYPE_WIRED_HEADSET -> Core.t("Проводная гарнитура", "Wired headset")
        AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_BLE_HEADSET -> "Bluetooth: ${d.productName}"
        else -> "USB: ${d.productName}"
    }

    private fun open(mic: Boolean, device: String): AudioRecord {
        val format = AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(RATE).setChannelMask(AudioFormat.CHANNEL_IN_MONO).build()
        val b = AudioRecord.Builder().setAudioFormat(format).setBufferSizeInBytes(RATE * 2) // one second
        if (mic) {
            b.setAudioSource(MediaRecorder.AudioSource.VOICE_RECOGNITION)
        } else {
            val p = projection() ?: error("no projection")
            b.setAudioPlaybackCaptureConfig(AudioPlaybackCaptureConfiguration.Builder(p)
                .addMatchingUsage(AudioAttributes.USAGE_MEDIA).addMatchingUsage(AudioAttributes.USAGE_GAME).addMatchingUsage(AudioAttributes.USAGE_UNKNOWN).build())
        }
        val r = b.build()
        if (mic) mics().find { key(it) == device }?.let { d ->
            r.preferredDevice = d
            bluetooth(d)
        }
        r.startRecording()
        if (r.recordingState != AudioRecord.RECORDSTATE_RECORDING) { r.release(); error("busy") }
        return r
    }

    /** A Bluetooth headset sends its microphone only over a call link, which has to be asked for. */
    private fun bluetooth(d: AudioDeviceInfo?) {
        val wanted = d != null && d.type in listOf(AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_BLE_HEADSET)
        runCatching {
            if (Build.VERSION.SDK_INT >= 31) {
                if (wanted) audio.availableCommunicationDevices.find { it.type == d!!.type }?.let(audio::setCommunicationDevice) else audio.clearCommunicationDevice()
            } else @Suppress("DEPRECATION") {
                if (wanted) audio.startBluetoothSco() else audio.stopBluetoothSco()
            }
        }.onFailure { warn("bluetooth microphone", it) }
    }

    private fun close() {
        val r = record ?: return
        record = null
        runCatching { r.stop() }
        r.release()
        if (openMic) bluetooth(null)
    }

    override fun run() {
        var chosen = ""
        var failures = 0
        var retryAt = 0L
        var nextLook = 0L
        var known = emptyList<String>()
        val buf = ShortArray(RATE / 5)
        var clock = 0L
        var given = 0L
        var silentSince = 0L
        var blocked = false
        while (alive) {
            val now = SystemClock.elapsedRealtime()
            val set = Core.settings.getJSONObject("audio")
            if (now >= nextLook) {
                nextLook = now + 2000
                val found = mics()
                known = found.map(::key)
                Core.setDevices(JSONArray(found.map { JSONObject().put("id", key(it)).put("name", name(it)) }))
            }
            val source = set.getString("source")
            if (source != chosen) {
                if (chosen.isNotEmpty()) fallback = false
                chosen = source
                failures = 0
                retryAt = 0
            }
            if (Core.paused) {
                close()
                Core.setSource(Source(kind = source))
                sleep(60)
                continue
            }
            val mic = source == "mic" || fallback
            val device = if (mic) set.getString("mic_device").takeIf { it in known }.orEmpty() else ""
            if (record != null && (openMic != mic || openDevice != device)) {
                close()
                Native.sourceChanged()
            }
            if (mic && source == "mic" && projection() != null) Core.main.post(dropProjection)
            if (!mic && projection() == null) {
                close()
                if (set.getBoolean("fallback_to_mic")) { log("using the microphone instead"); fallback = true }
                else Core.setSource(Source(kind = "system", problem = "ended"))
                sleep(200)
                continue
            }
            var r = record
            if (r == null) {
                if (now < retryAt) { sleep(60); continue }
                try {
                    r = open(mic, device)
                    record = r
                    openMic = mic
                    openDevice = device
                    failures = 0
                    clock = now
                    given = 0
                    silentSince = now
                    blocked = false
                    val name = if (mic) mics().find { key(it) == device }?.let(::name) ?: "" else ""
                    Core.setSource(Source(true, if (mic) "mic" else "system", name, fallback))
                } catch (e: Exception) {
                    failures++
                    if (failures == 1 || failures % 20 == 0) warn("can't record (attempt $failures)", e)
                    if (!mic && failures >= 3 && set.getBoolean("fallback_to_mic")) { fallback = true; failures = 0 }
                    else if (failures >= 2) Core.setSource(Source(kind = if (mic) "mic" else "system", problem = if (e is SecurityException) "denied" else if (e.message == "busy") "busy" else "failed"))
                    retryAt = now + 700L * minOf(failures, 8)
                }
                continue
            }
            val n = r.read(buf, 0, buf.size, AudioRecord.READ_NON_BLOCKING)
            if (n < 0) {
                warn("recording stopped: $n")
                close()
                retryAt = now + 500
                continue
            }
            if (n > 0) {
                val pcm = FloatArray(n) { buf[it] / 32768f }
                Native.push(pcm, n)
                given += n
                if (!mic) {
                    // apps may forbid capture: Android then gives pure silence while something is playing
                    if (pcm.any { it != 0f } || !audio.isMusicActive) silentSince = now
                    val b = now - silentSince > 8000
                    if (b != blocked) {
                        blocked = b
                        if (b && set.getBoolean("fallback_to_mic")) { log("the playing app forbids capture: using the microphone"); fallback = true }
                        else Core.setSource(Source(true, "system", problem = if (b) "blocked" else null))
                    }
                }
            }
            val due = (now - clock) * RATE / 1000
            if (due > given + RATE / 2) {
                // no sound comes at all; the recognizer needs the silence to finish a phrase
                val gap = (due - given - RATE / 20).toInt().coerceAtMost(RATE)
                Native.push(FloatArray(gap), gap)
                given += gap
            } else if (given > due + RATE) {
                clock = now
                given = 0
            }
            if (n < buf.size) sleep(30)
        }
        close()
    }
}
