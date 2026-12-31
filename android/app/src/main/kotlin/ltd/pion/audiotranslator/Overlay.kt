package ltd.pion.audiotranslator

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.PixelFormat
import android.graphics.Rect
import android.hardware.input.InputManager
import android.os.Build
import android.provider.Settings
import android.util.DisplayMetrics
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.WindowManager
import android.view.WindowManager.LayoutParams
import android.widget.FrameLayout
import org.json.JSONObject
import kotlin.math.abs

/** The subtitle window over other apps. Portrait and landscape keep their own place and size. Main thread only. */
class Overlay(private val app: Context) {
    private val wm = app.getSystemService(WindowManager::class.java)
    private val dp = app.resources.displayMetrics.density
    private var frame: Frame? = null
    private var page: Page? = null
    private var empty = true
    /** The sphere's square at the upper left, pixels. While the window lets touches through, [grip] lies on it and takes them. */
    private var ball = 0
    private var grip: Grip? = null
    private var editing = false
    private var look = JSONObject()
    private val lp = LayoutParams(0, 0, LayoutParams.TYPE_APPLICATION_OVERLAY, 0, PixelFormat.TRANSLUCENT).apply {
        gravity = Gravity.TOP or Gravity.START
        title = "Audio Translator"
    }
    private val gripPlace = LayoutParams(0, 0, LayoutParams.TYPE_APPLICATION_OVERLAY, LayoutParams.FLAG_NOT_FOCUSABLE or LayoutParams.FLAG_LAYOUT_IN_SCREEN or LayoutParams.FLAG_LAYOUT_NO_LIMITS, PixelFormat.TRANSLUCENT).apply {
        gravity = Gravity.TOP or Gravity.START
        title = "Audio Translator"
    }

    private fun screen(): Rect = if (Build.VERSION.SDK_INT >= 30) wm.maximumWindowMetrics.bounds else @Suppress("DEPRECATION") DisplayMetrics().also { wm.defaultDisplay.getRealMetrics(it) }.let { Rect(0, 0, it.widthPixels, it.heightPixels) }

    fun show(o: JSONObject, wanted: Boolean) {
        look = o
        if (!wanted || !(o.getBoolean("visible") || editing) || !Settings.canDrawOverlays(app)) return hide()
        if (frame == null) {
            val f = Frame()
            empty = true
            load(f)
            touch()
            frame = f
            place()
            runCatching { wm.addView(f, lp) }.onFailure { warn("subtitle window", it); hide() }
        } else apply()
    }

    private fun load(f: Frame) {
        page = Page(app, "overlay.html") { if (frame === f) load(f) }.also { f.addView(it) }
    }

    private fun hide() {
        dropGrip()
        val f = frame ?: return
        frame = null
        page?.close()
        page = null
        if (f.isAttachedToWindow) runCatching { wm.removeViewImmediate(f) }
    }

    fun setEmpty(on: Boolean, size: Int) { empty = on; ball = size; apply() }

    /** Dictation has begun. */
    fun buzz() { (grip ?: frame)?.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS) }

    fun setEditing(on: Boolean) {
        editing = on
        // a page that is just being made asks for nothing: tell it once it has loaded
        if (on) for (ms in longArrayOf(400, 1200)) Core.main.postDelayed({ if (editing) page?.event("""{"type":"edit","on":true}""") }, ms)
    }

    private fun touch() {
        val through = (look.getBoolean("click_through") || (look.getBoolean("auto_hide") && empty)) && !editing
        lp.flags = LayoutParams.FLAG_NOT_FOCUSABLE or LayoutParams.FLAG_LAYOUT_IN_SCREEN or LayoutParams.FLAG_LAYOUT_NO_LIMITS or LayoutParams.FLAG_HARDWARE_ACCELERATED or (if (through) LayoutParams.FLAG_NOT_TOUCHABLE else 0)
        // since Android 12 touches pass only through windows that are not quite opaque
        lp.alpha = if (through && Build.VERSION.SDK_INT >= 31) app.getSystemService(InputManager::class.java).maximumObscuringOpacityForTouch else 1f
    }

    private fun apply() {
        val f = frame ?: return
        touch()
        if (f.isAttachedToWindow) runCatching { wm.updateViewLayout(f, lp) }.onFailure { warn("subtitle window", it) }
        placeGrip()
    }

    private fun placeGrip() {
        // stays under the finger, even when the first words come and the window itself takes touches again
        if (grip?.holding == true) return
        if (ball <= 0 || !empty || editing || !look.getBoolean("auto_hide") || look.getBoolean("click_through")) return dropGrip()
        gripPlace.x = lp.x; gripPlace.y = lp.y; gripPlace.width = ball; gripPlace.height = ball
        val g = grip
        if (g != null) runCatching { wm.updateViewLayout(g, gripPlace) }.onFailure { warn("sphere", it) }
        else grip = Grip().also { n -> runCatching { wm.addView(n, gripPlace) }.onFailure { warn("sphere", it); grip = null } }
    }

    private fun dropGrip() {
        val g = grip ?: return
        grip = null
        runCatching { wm.removeViewImmediate(g) }
    }

    private fun keepPlace() = app.prefs().edit().putString(side(), "${lp.x},${lp.y},${lp.width},${lp.height}").apply()

    /** Dragging it moves the subtitle window under it; a tap is a tap on the sphere. */
    private inner class Grip : View(app) {
        private val slop = ViewConfiguration.get(app).scaledTouchSlop
        private var downX = 0f
        private var downY = 0f
        private var startX = 0
        private var startY = 0
        private var dragging = false
        var holding = false
            private set
        private val hold = Runnable { holding = true; page?.event("""{"type":"orb_hold"}""") }

        init { contentDescription = Core.t("Пауза или продолжение перевода", "Pause or resume the translation") }

        private fun letGo() {
            removeCallbacks(hold)
            if (!holding) return
            holding = false
            page?.event("""{"type":"orb_release"}""")
            Core.main.post(::apply)
        }

        override fun onDetachedFromWindow() {
            letGo()
            super.onDetachedFromWindow()
        }

        override fun performClick(): Boolean {
            super.performClick()
            page?.event("""{"type":"orb_tap"}""")
            return true
        }

        override fun onTouchEvent(e: MotionEvent): Boolean {
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> { downX = e.rawX; downY = e.rawY; startX = lp.x; startY = lp.y; dragging = false; holding = false; postDelayed(hold, 400) }
                MotionEvent.ACTION_MOVE -> {
                    if (!look.getBoolean("locked") && !holding && !dragging && (abs(e.rawX - downX) > slop || abs(e.rawY - downY) > slop)) { dragging = true; removeCallbacks(hold) }
                    if (dragging) {
                        lp.x = startX + (e.rawX - downX).toInt()
                        lp.y = startY + (e.rawY - downY).toInt()
                        keepOnScreen(screen())
                        apply()
                    }
                }
                MotionEvent.ACTION_UP -> { val tap = !dragging && !holding; letGo(); if (dragging) keepPlace() else if (tap) performClick() }
                MotionEvent.ACTION_CANCEL -> { letGo(); if (dragging) keepPlace() }
            }
            return true
        }
    }

    // ---- place and size ----

    private fun side() = screen().let { if (it.width() > it.height()) "landscape" else "portrait" }

    /** Puts the window where the person left it in this orientation. */
    fun place() {
        val s = screen()
        val v = app.prefs().getString(side(), null)?.split(',')?.mapNotNull(String::toIntOrNull)?.takeIf { it.size == 4 }
        if (v != null) { lp.x = v[0]; lp.y = v[1]; lp.width = v[2]; lp.height = v[3] } else {
            lp.width = minOf(s.width() * 94 / 100, (720 * dp).toInt())
            lp.height = (150 * dp).toInt()
            lp.x = (s.width() - lp.width) / 2
            lp.y = s.height() - lp.height - ((if (side() == "portrait") 110 else 28) * dp).toInt()
        }
        keepOnScreen(s)
        apply()
    }

    private fun keepOnScreen(s: Rect) {
        lp.width = lp.width.coerceIn((160 * dp).toInt(), maxOf(s.width(), (160 * dp).toInt()))
        lp.height = lp.height.coerceIn((56 * dp).toInt(), maxOf(s.height(), (56 * dp).toInt()))
        lp.x = lp.x.coerceIn(0, maxOf(0, s.width() - lp.width))
        lp.y = lp.y.coerceIn(0, maxOf(0, s.height() - lp.height))
    }

    fun reset() {
        app.prefs().edit().remove(side()).apply()
        place()
    }

    /** Dragging moves the window, dragging its lower right corner resizes it; taps go to the page. */
    @SuppressLint("ViewConstructor")
    private inner class Frame : FrameLayout(app) {
        private val slop = ViewConfiguration.get(app).scaledTouchSlop
        private var downX = 0f
        private var downY = 0f
        private var start = Rect()
        private var resize = false
        private var dragging = false

        private fun down(e: MotionEvent) {
            downX = e.rawX
            downY = e.rawY
            start = Rect(lp.x, lp.y, lp.width, lp.height)
            resize = e.x > width - 32 * dp && e.y > height - 32 * dp
            dragging = false
        }

        override fun onInterceptTouchEvent(e: MotionEvent): Boolean {
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> down(e)
                MotionEvent.ACTION_MOVE -> if (!look.getBoolean("locked") && !Core.dictating && (abs(e.rawX - downX) > slop || abs(e.rawY - downY) > slop)) dragging = true
            }
            return dragging
        }

        @SuppressLint("ClickableViewAccessibility")
        override fun onTouchEvent(e: MotionEvent): Boolean {
            when (e.actionMasked) {
                MotionEvent.ACTION_MOVE -> if (dragging) {
                    val dx = (e.rawX - downX).toInt()
                    val dy = (e.rawY - downY).toInt()
                    if (resize) { lp.width = start.right + dx; lp.height = start.bottom + dy } else { lp.x = start.left + dx; lp.y = start.top + dy }
                    keepOnScreen(screen())
                    apply()
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> if (dragging) {
                    dragging = false
                    keepPlace()
                }
            }
            return true
        }
    }
}
