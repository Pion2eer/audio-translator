package ltd.pion.audiotranslator

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.widget.FrameLayout
import android.window.OnBackInvokedDispatcher
import java.util.concurrent.CompletableFuture

class MainActivity : Activity() {
    companion object {
        @Volatile var current: MainActivity? = null
        fun open(c: Context) = c.startActivity(Intent(c, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }

    private lateinit var root: FrameLayout
    private var page: Page? = null
    private var saving: Pair<String, CompletableFuture<Boolean>>? = null

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        current = this
        root = FrameLayout(this)
        setContentView(root)
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false)
            root.setOnApplyWindowInsetsListener { v, i ->
                val b = i.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout() or WindowInsets.Type.ime())
                v.setPadding(b.left, b.top, b.right, b.bottom)
                WindowInsets.CONSUMED
            }
        }
        if (Build.VERSION.SDK_INT >= 33) onBackInvokedDispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, ::back)
        load()
        colours()
        if (state == null && Core.settings.optBoolean("listen_on_start") && !Core.running) StartActivity.launch(this)
    }

    private fun load() {
        page = Page(this, "index.html", true) { if (!isDestroyed) load() }.also { root.addView(it) }
    }

    /** The bars around the page follow its theme. */
    fun colours() {
        val system = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
        val dark = when (Core.settings.optString("theme")) { "dark" -> true; "light" -> false; else -> system }
        val c = Color.parseColor(if (dark) "#0C1314" else "#E7EEEE")
        root.setBackgroundColor(c)
        if (Build.VERSION.SDK_INT >= 30) {
            val light = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
            window.insetsController?.setSystemBarsAppearance(if (dark) 0 else light, light)
        } else @Suppress("DEPRECATION") {
            window.decorView.systemUiVisibility = if (dark) 0 else View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR or View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR
        }
        @Suppress("DEPRECATION")
        if (Build.VERSION.SDK_INT < 35) {
            window.statusBarColor = c
            window.navigationBarColor = c
        }
    }

    override fun onConfigurationChanged(c: Configuration) {
        super.onConfigurationChanged(c)
        colours()
    }

    override fun onResume() {
        super.onResume()
        Core.overlayPermission()
    }

    private fun back() {
        page?.run("window.__back?.() ?? false") { if (it != "true") moveTaskToBack(true) }
    }

    @Deprecated("Deprecated in Java")
    override fun onBackPressed() = back()

    override fun onDestroy() {
        if (current === this) current = null
        saving?.second?.complete(false)
        page?.close()
        super.onDestroy()
    }

    /** Asks where to save, then writes; waits for the person, so never call it on the main thread. */
    fun save(name: String, mime: String, text: String): Boolean {
        val done = CompletableFuture<Boolean>()
        runOnUiThread {
            saving?.second?.complete(false)
            saving = text to done
            runCatching {
                @Suppress("DEPRECATION")
                startActivityForResult(Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType(mime).putExtra(Intent.EXTRA_TITLE, name), 1)
            }.onFailure { warn("save", it); done.complete(false) }
        }
        return done.get()
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(request: Int, result: Int, data: Intent?) {
        val (text, done) = saving ?: return
        saving = null
        val to: Uri? = data?.data?.takeIf { result == RESULT_OK }
        Core.slow.execute {
            done.complete(to != null && runCatching { contentResolver.openOutputStream(to, "wt")!!.use { it.write(text.toByteArray()) } }.onFailure { warn("save", it) }.isSuccess)
        }
    }
}
