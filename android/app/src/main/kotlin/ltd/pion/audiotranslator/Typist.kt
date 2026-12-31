package ltd.pion.audiotranslator

import android.accessibilityservice.AccessibilityService
import android.content.ClipData
import android.content.ClipboardManager
import android.os.Build
import android.os.Bundle
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo

/** Puts dictated text into the field the person is typing in. It follows nothing and reads only that field, only then. */
class Typist : AccessibilityService() {
    companion object {
        /** Null until the person allows it in Android's settings. Main thread only. */
        var current: Typist? = null
            private set
    }

    override fun onServiceConnected() {
        current = this
        Core.typingPermission()
    }

    override fun onDestroy() {
        current = null
        Core.typingPermission()
        super.onDestroy()
    }

    override fun onAccessibilityEvent(e: AccessibilityEvent?) = Unit
    override fun onInterrupt() = Unit

    /** `false`: there is no field to type in. */
    fun type(text: String): Boolean {
        if (Build.VERSION.SDK_INT >= 33) {
            val c = inputMethod?.takeIf { it.currentInputStarted }?.currentInputConnection
            if (c != null) {
                val s = runCatching { c.getSurroundingText(1, 0, 0) }.getOrNull()
                c.commitText(spaced(s?.text?.take(s.selectionStart.coerceAtLeast(0))?.lastOrNull(), text), 1, null)
                return true
            }
        }
        val n = findFocus(AccessibilityNodeInfo.FOCUS_INPUT) ?: return false
        if (!n.isEditable) return false
        return (!n.isPassword && set(n, text)) || paste(n, text)
    }

    private fun spaced(before: Char?, text: String) = if (before == null || before.isWhitespace()) text else " $text"

    private fun set(n: AccessibilityNodeInfo, text: String): Boolean {
        val old = if (n.isShowingHintText) "" else n.text?.toString().orEmpty()
        val a = n.textSelectionStart
        val b = n.textSelectionEnd
        val (from, to) = if (a in 0..old.length && b in 0..old.length) minOf(a, b) to maxOf(a, b) else old.length to old.length
        val put = spaced(old.getOrNull(from - 1), text)
        val all = Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, old.substring(0, from) + put + old.substring(to)) }
        if (!n.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, all)) return false
        val end = from + put.length
        n.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, Bundle().apply {
            putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, end)
            putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, end)
        })
        return true
    }

    private fun paste(n: AccessibilityNodeInfo, text: String): Boolean {
        getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Audio Translator", text))
        return n.performAction(AccessibilityNodeInfo.ACTION_PASTE)
    }
}
