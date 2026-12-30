package ltd.pion.audiotranslator

import android.content.Context
import android.media.AudioAttributes
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale
import java.util.concurrent.atomic.AtomicInteger

/** Reads translations aloud with voices installed on the device; those that need the internet are never used. */
class Voice(context: Context) {
    /** Languages with an offline voice: "ru", "en"... */
    @Volatile var languages: List<String> = emptyList()
        private set
    private val waiting = AtomicInteger()
    private var ready = false
    private val tts: TextToSpeech = TextToSpeech(context) { status -> if (status == TextToSpeech.SUCCESS) Core.main.post(::prepare) else log("no speech synthesis on this device") }

    private fun offline() = runCatching { tts.voices.orEmpty().filter { !it.isNetworkConnectionRequired && "notInstalled" !in it.features } }.getOrDefault(emptyList())

    private fun prepare() {
        ready = true
        // the capture takes media and games only, so this usage keeps our own voice out of it
        tts.setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANCE_ACCESSIBILITY).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
        tts.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
            override fun onStart(id: String) { if (Core.source.kind == "mic") Native.setSpeaking(true) }
            override fun onDone(id: String) = over()
            @Deprecated("Deprecated in Java") override fun onError(id: String) = over()
            override fun onError(id: String, code: Int) { warn("voice: error $code"); over() }
            override fun onStop(id: String, interrupted: Boolean) = over()
        })
        languages = offline().map { it.locale.language }.distinct().sorted()
        Core.send(JSONObject().put("type", "voices").put("voices", JSONArray(languages)))
    }

    private fun over() {
        if (waiting.updateAndGet { maxOf(0, it - 1) } == 0) Native.setSpeaking(false)
    }

    fun say(text: String, lang: String, rate: Float) {
        if (!ready) return
        val want = Locale.forLanguageTag(lang)
        val v = offline().filter { it.locale.language == want.language }.sortedWith(compareByDescending<android.speech.tts.Voice> { want.country.isNotEmpty() && it.locale.country == want.country }.thenByDescending { it.quality }).firstOrNull() ?: return
        tts.voice = v
        tts.setSpeechRate(rate)
        // far behind the speaker: only the newest phrases are worth reading
        val mode = if (waiting.get() >= 2) TextToSpeech.QUEUE_FLUSH else TextToSpeech.QUEUE_ADD
        waiting.incrementAndGet()
        if (tts.speak(text, mode, null, "p${System.nanoTime()}") != TextToSpeech.SUCCESS) over()
    }
}
