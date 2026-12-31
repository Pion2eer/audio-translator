package ltd.pion.audiotranslator

/** The Rust core (android/native). */
object Native {
    init { System.loadLibrary("translator") }

    fun interface Sink { fun onEvent(json: String) }

    @JvmStatic external fun init(dir: String, version: String, utcOffsetMinutes: Int, sink: Sink)
    /** `{"ok": value}`, `{"error": text}` or `{}`: not a method of the core. */
    @JvmStatic external fun call(method: String, args: String): String
    @JvmStatic external fun push(pcm: FloatArray, n: Int)
    /** Sound for dictation. */
    @JvmStatic external fun dictate(pcm: FloatArray, n: Int)
    @JvmStatic external fun sourceChanged()
    @JvmStatic external fun setSpeaking(on: Boolean)
    @JvmStatic external fun setMetered(on: Boolean)
    /** 0: error, 1: warning, 2: information. Never what was said. */
    @JvmStatic external fun log(level: Int, message: String)
}
