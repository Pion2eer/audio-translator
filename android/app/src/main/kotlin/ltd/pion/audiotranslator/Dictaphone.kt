package ltd.pion.audiotranslator

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder

/** The microphone while the person holds the sphere, beside whatever the translation listens to. */
@SuppressLint("MissingPermission") // nobody gets to the sphere without it
class Dictaphone(private val wanted: () -> Boolean) : Thread("dictation microphone") {
    override fun run() {
        val rate = 16_000
        var r: AudioRecord? = null
        try {
            r = AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION, rate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, rate * 2)
            r.startRecording()
            check(r.recordingState == AudioRecord.RECORDSTATE_RECORDING) { "busy" }
            val buf = ShortArray(rate / 50)
            while (wanted()) {
                val n = r.read(buf, 0, buf.size)
                check(n >= 0) { "read: $n" }
                Native.dictate(FloatArray(n) { buf[it] / 32768f }, n)
            }
        } catch (e: Exception) {
            warn("dictation: no microphone", e)
            Core.noMicrophone()
        } finally {
            runCatching { r?.stop() }
            r?.release()
        }
    }
}
