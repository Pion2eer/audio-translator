package ltd.pion.audiotranslator

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Color
import android.webkit.JavascriptInterface
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import java.io.ByteArrayInputStream

private const val HOST = "app.local"

/** One of the app's own pages. It can load nothing but the files packed into the app. */
@SuppressLint("SetJavaScriptEnabled", "ViewConstructor")
class Page(context: Context, private val file: String, private val levels: Boolean, private val gone: () -> Unit) : WebView(context) {
    init {
        setBackgroundColor(Color.TRANSPARENT)
        settings.javaScriptEnabled = true
        settings.allowFileAccess = false
        settings.allowContentAccess = false
        settings.textZoom = 100
        addJavascriptInterface(Bridge(), "Native")
        webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(v: WebView, r: WebResourceRequest) = true
            override fun shouldInterceptRequest(v: WebView, r: WebResourceRequest): WebResourceResponse {
                val name = r.url.path.orEmpty().trimStart('/')
                val type = when (name.substringAfterLast('.')) { "html" -> "text/html"; "js" -> "text/javascript"; "css" -> "text/css"; else -> "application/octet-stream" }
                val body = if (r.url.host == HOST) runCatching { context.assets.open(name) }.getOrNull() else null
                return body?.let { WebResourceResponse(type, "utf-8", it) } ?: WebResourceResponse("text/plain", "utf-8", 404, "Not found", emptyMap(), ByteArrayInputStream(ByteArray(0)))
            }
            override fun onRenderProcessGone(v: WebView, d: RenderProcessGoneDetail): Boolean {
                warn("page $file: its process ended (crash: ${d.didCrash()})")
                close()
                gone()
                return true
            }
        }
        loadUrl("https://$HOST/$file")
        Core.pages += this
    }

    fun event(json: String) {
        if (levels || !json.contains("\"type\":\"level\"")) run("window.__event?.($json)")
    }

    fun run(js: String, result: ((String) -> Unit)? = null) = Core.main.post { if (this in Core.pages) evaluateJavascript(js, result) }

    fun close() {
        if (!Core.pages.remove(this)) return
        (parent as? android.view.ViewGroup)?.removeView(this)
        destroy()
    }

    private inner class Bridge {
        @JavascriptInterface
        fun call(id: Int, method: String, args: String) = Core.fromPage(method, args) { ok, json -> run("window.__reply($id,$ok,$json)") }
    }
}
