package app.linkanything.android

import android.annotation.SuppressLint
import android.app.AlertDialog
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Color
import android.net.Uri
import android.net.http.SslError
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.util.Log
import android.view.InputDevice
import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.webkit.ConsoleMessage
import android.webkit.CookieManager
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.SslErrorHandler
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.FrameLayout
import android.widget.ProgressBar
import android.widget.TextView
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.graphics.createBitmap
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.core.view.isVisible
import androidx.core.view.updatePadding
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import app.linkanything.android.data.HostTarget
import app.linkanything.android.data.RecentHostsStore
import app.linkanything.android.data.isReachable
import app.linkanything.android.tls.TrustedCertStore
import app.linkanything.android.web.DownloadHelper
import org.json.JSONObject
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import kotlin.math.max

/**
 * Full-screen viewer for a host's Link Anything Studio web UI (served by the host itself, so the
 * UI always matches the host version): remote desktop over WebRTC / WebSocket (`/ws/remote`,
 * `/ws/control`), file explorer with upload/download, and cinema video streaming.
 *
 * Native responsibilities:
 *  - immersive full screen, screen kept on, display-cutout / IME aware layout
 *  - hardware keyboard pass-through (Tab, Esc, arrows, shortcuts reach the page, not Android)
 *  - trust-on-first-use dialog for self-signed `--tls` hosts (SHA-256 pinned per host:port)
 *  - `<input type=file>` uploads and downloads into the public Downloads collection
 *  - element / video full screen, render-process crash recovery
 *  - connection error screen that goes on by itself as soon as the PC answers
 *  - Back closes what is open on the page before it leaves
 */
class ViewerActivity : ComponentActivity() {

    private lateinit var target: HostTarget
    private lateinit var certs: TrustedCertStore
    private lateinit var recents: RecentHostsStore
    private lateinit var downloads: DownloadHelper

    private lateinit var root: FrameLayout
    private lateinit var webView: WebView
    private lateinit var progress: ProgressBar
    private lateinit var loadingOverlay: View
    private lateinit var errorOverlay: View
    private lateinit var errorText: TextView
    private lateinit var fullscreenContainer: FrameLayout

    private var customView: View? = null
    private val chromeClient = ViewerChromeClient()
    private var customViewCallback: WebChromeClient.CustomViewCallback? = null
    private var filePathCallback: ValueCallback<Array<Uri>>? = null
    private var mainFrameFailed = false

    /** Looks whether a PC that did not answer is back. Exists while the screen is visible. */
    private var probes: ExecutorService? = null
    private var watch = 0

    /** Pending TLS decisions per host:port, so parallel sub-resource errors share one dialog. */
    private val pendingSsl = HashMap<String, MutableList<SslErrorHandler>>()

    private val fileChooser =
        registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
            val callback = filePathCallback
            filePathCallback = null
            callback?.onReceiveValue(parseChooserResult(result.resultCode, result.data))
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val parsed = HostTarget.parseAbsolute(intent.getStringExtra(EXTRA_URL))
        if (parsed == null) {
            finish()
            return
        }
        target = parsed
        certs = TrustedCertStore(this)
        recents = RecentHostsStore(this)
        downloads = DownloadHelper(this, certs)

        // The app is always dark, so the clock and the battery have to be light, whatever the phone uses.
        val dark = SystemBarStyle.dark(Color.TRANSPARENT)
        enableEdgeToEdge(dark, dark)
        setContentView(R.layout.activity_viewer)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)

        root = findViewById(R.id.viewer_root)
        webView = findViewById(R.id.web_view)
        progress = findViewById(R.id.page_progress)
        loadingOverlay = findViewById(R.id.loading_overlay)
        errorOverlay = findViewById(R.id.error_overlay)
        errorText = findViewById(R.id.error_text)
        fullscreenContainer = findViewById(R.id.fullscreen_container)

        findViewById<TextView>(R.id.loading_text).text =
            getString(R.string.viewer_connecting, intent.getStringExtra(EXTRA_NAME) ?: target.hostPort)
        findViewById<Button>(R.id.retry_button).setOnClickListener { retry() }
        findViewById<Button>(R.id.back_button).setOnClickListener { finish() }

        // When system bars are hidden their insets are 0, so this only pads for the cutout and IME.
        ViewCompat.setOnApplyWindowInsetsListener(root) { v, insets ->
            val bars = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout(),
            )
            val ime = insets.getInsets(WindowInsetsCompat.Type.ime())
            v.updatePadding(left = bars.left, top = bars.top, right = bars.right, bottom = max(bars.bottom, ime.bottom))
            WindowInsetsCompat.CONSUMED
        }

        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() = onBack()
        })

        configureWebView()
        if (savedInstanceState == null || webView.restoreState(savedInstanceState) == null) {
            webView.loadUrl(target.url)
        }
    }

    override fun onStart() {
        super.onStart()
        probes = Executors.newSingleThreadExecutor()
        if (errorOverlay.isVisible) watchForHost(++watch)
    }

    override fun onStop() {
        probes?.shutdownNow()
        probes = null
        super.onStop()
    }

    override fun onResume() {
        super.onResume()
        webView.onResume()
        enterImmersive()
    }

    override fun onPause() {
        webView.onPause()
        super.onPause()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) enterImmersive()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        if (::webView.isInitialized) webView.saveState(outState)
    }

    override fun onDestroy() {
        filePathCallback?.onReceiveValue(null)
        filePathCallback = null
        pendingSsl.values.flatten().forEach { it.cancel() }
        pendingSsl.clear()
        if (::downloads.isInitialized) downloads.shutdown()
        if (::webView.isInitialized) {
            (webView.parent as? ViewGroup)?.removeView(webView)
            webView.stopLoading()
            webView.destroy()
        }
        super.onDestroy()
    }

    // ---------------------------------------------------------------------------------------------
    // Hardware keyboard
    // ---------------------------------------------------------------------------------------------
    //
    // WebView consumes every non-system key synchronously and forwards it to the page. Keys the page
    // does not handle come back asynchronously through WebViewClient.onUnhandledKeyEvent, whose default
    // re-injects them into the view system — where Tab/arrows become focus navigation, Esc becomes
    // Back and Ctrl+letter becomes a menu shortcut. For a remote desktop those must stay with the
    // page/host, so unhandled physical-keyboard keys are swallowed (see ViewerWebViewClient).
    // IME composition (e.g. Hangul) happens before WebView sees the key; soft-keyboard events and
    // system keys (Back, Home, volume, power, media) keep their normal behavior.

    private fun shouldSwallowUnhandledKey(event: KeyEvent): Boolean {
        if (customView != null || errorOverlay.isVisible) return false
        if (event.isSystem || event.keyCode in EXTRA_SYSTEM_KEYS) return false
        val device = event.device ?: return false
        if (device.isVirtual) return false
        return device.supportsSource(InputDevice.SOURCE_KEYBOARD) &&
            device.keyboardType == InputDevice.KEYBOARD_TYPE_ALPHABETIC
    }

    // ---------------------------------------------------------------------------------------------
    // WebView
    // ---------------------------------------------------------------------------------------------

    @SuppressLint("SetJavaScriptEnabled") // The host's own Studio web UI is a JavaScript app.
    private fun configureWebView() {
        WebView.setWebContentsDebuggingEnabled(BuildConfig.DEBUG)
        CookieManager.getInstance().setAcceptCookie(true)

        webView.setBackgroundColor(getColor(R.color.la_bg))
        webView.isFocusable = true
        webView.isFocusableInTouchMode = true
        with(webView.settings) {
            javaScriptEnabled = true
            domStorageEnabled = true
            mediaPlaybackRequiresUserGesture = false
            allowFileAccess = false
            allowContentAccess = false
            mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
            setSupportMultipleWindows(false)
            javaScriptCanOpenWindowsAutomatically = false
            setSupportZoom(false)
            builtInZoomControls = false
            displayZoomControls = false
            useWideViewPort = true
            loadWithOverviewMode = true
            textZoom = 100
            setGeolocationEnabled(false)
            userAgentString = "$userAgentString LinkAnythingAndroid/${BuildConfig.VERSION_NAME}"
        }
        if (WebViewFeature.isFeatureSupported(WebViewFeature.ALGORITHMIC_DARKENING)) {
            // The Studio UI ships its own dark/light themes.
            WebSettingsCompat.setAlgorithmicDarkeningAllowed(webView.settings, false)
        }
        injectDeviceName()

        webView.webViewClient = ViewerWebViewClient()
        webView.webChromeClient = chromeClient
        webView.setDownloadListener { url, userAgent, contentDisposition, mimeType, _ ->
            downloads.start(url, userAgent, contentDisposition, mimeType)
        }
    }

    /** Pre-fills the pairing form's device name with the phone's name instead of "Linux armv8l". */
    private fun injectDeviceName() {
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) return
        val name = JSONObject.quote(deviceName())
        val script = "(function(){try{if(!localStorage.getItem('link_device_name'))" +
            "{localStorage.setItem('link_device_name',$name);}}catch(e){}})();"
        try {
            WebViewCompat.addDocumentStartJavaScript(webView, script, setOf(target.origin))
        } catch (e: IllegalArgumentException) {
            Log.w(TAG, "Cannot register device-name script for ${target.origin}", e)
        }
    }

    private fun deviceName(): String {
        val configured = runCatching {
            Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME)
        }.getOrNull()
        if (!configured.isNullOrBlank()) return configured
        val model = Build.MODEL.orEmpty()
        val maker = Build.MANUFACTURER.orEmpty().replaceFirstChar { it.uppercase() }
        return if (model.startsWith(maker, ignoreCase = true)) model else "$maker $model".trim()
    }

    private inner class ViewerWebViewClient : WebViewClient() {

        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
            val uri = request.url
            val url = uri.toString()
            if (target.isSameOrigin(url)) return false
            val encrypted = if (request.isForMainFrame && request.isRedirect) target.encryptedAt(url) else null
            if (encrypted != null) {
                // Start over, so that the certificate, downloads and the list of PCs use this address too.
                recents.replace(target, encrypted)
                startActivity(Companion.intent(this@ViewerActivity, encrypted.url, intent.getStringExtra(EXTRA_NAME)))
                finish()
                return true
            }
            when (uri.scheme?.lowercase()) {
                "http", "https", "mailto" -> openExternal(uri)
                "linkanything" -> HostTarget.parse(url)?.let {
                    startActivity(Companion.intent(this@ViewerActivity, it.url, it.hostPort))
                }
            }
            // Everything else (intent://, javascript:, file:, other origins) never loads in the viewer.
            return true
        }

        override fun onPageStarted(view: WebView, url: String?, favicon: Bitmap?) {
            mainFrameFailed = false
            progress.visibility = View.VISIBLE
        }

        override fun onPageFinished(view: WebView, url: String?) {
            progress.visibility = View.GONE
            if (mainFrameFailed) return
            // Until the page is drawn, WebView shows what was there before, such as its own error page.
            view.postVisualStateCallback(0, object : WebView.VisualStateCallback() {
                override fun onComplete(requestId: Long) = showPage()
            })
            root.postDelayed({ showPage() }, DRAWN_WITHIN_MS)
        }

        override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
            if (!request.isForMainFrame) return
            showError(error.description?.toString().orEmpty().ifEmpty { "ERR ${error.errorCode}" })
        }

        override fun onUnhandledKeyEvent(view: WebView, event: KeyEvent) {
            if (shouldSwallowUnhandledKey(event)) return
            super.onUnhandledKeyEvent(view, event)
        }

        // Self-signed hosts: explicit user approval + SHA-256 pinning (trust on first use). Unknown or
        // changed certificates are never accepted silently; other origins are always rejected.
        @SuppressLint("WebViewClientOnReceivedSslError")
        override fun onReceivedSslError(view: WebView, handler: SslErrorHandler, error: SslError) {
            val errorTarget = HostTarget.parseAbsolute(error.url)
            val fingerprint = TrustedCertStore.fingerprint(error.certificate)
            if (errorTarget == null || fingerprint == null || errorTarget.hostPort != target.hostPort) {
                handler.cancel()
                return
            }
            val pinned = certs.pinFor(target.hostPort)
            if (pinned == fingerprint) {
                handler.proceed()
                return
            }
            val waiting = pendingSsl[target.hostPort]
            if (waiting != null) {
                waiting += handler
                return
            }
            pendingSsl[target.hostPort] = mutableListOf(handler)
            showTrustDialog(fingerprint, changed = pinned != null)
        }

        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
            // The renderer is gone; the WebView must not be used again. onDestroy() releases it.
            Log.w(TAG, "WebView renderer gone (crash=${detail.didCrash()}); recreating viewer")
            recreate()
            return true
        }
    }

    private inner class ViewerChromeClient : WebChromeClient() {

        override fun onProgressChanged(view: WebView, newProgress: Int) {
            progress.progress = newProgress
        }

        override fun onReceivedTitle(view: WebView, title: String?) {
            // The page has the name of the PC in its title once this device is paired.
            if (title == null || !title.endsWith(TITLE_END)) return
            title.removeSuffix(TITLE_END).trim().takeIf { it.isNotEmpty() }?.let { recents.rename(target, it) }
        }

        override fun onShowFileChooser(
            webView: WebView,
            callback: ValueCallback<Array<Uri>>,
            params: FileChooserParams,
        ): Boolean {
            filePathCallback?.onReceiveValue(null)
            filePathCallback = callback
            val pick = params.createIntent().apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                if (params.mode == FileChooserParams.MODE_OPEN_MULTIPLE) {
                    putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
                }
            }
            return try {
                fileChooser.launch(Intent.createChooser(pick, getString(R.string.file_chooser_title)))
                true
            } catch (e: ActivityNotFoundException) {
                filePathCallback = null
                callback.onReceiveValue(null)
                true
            }
        }

        override fun onShowCustomView(view: View, callback: CustomViewCallback) {
            if (customView != null) {
                callback.onCustomViewHidden()
                return
            }
            customView = view
            customViewCallback = callback
            fullscreenContainer.addView(
                view,
                FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT),
            )
            fullscreenContainer.visibility = View.VISIBLE
            enterImmersive()
        }

        override fun onHideCustomView() {
            val view = customView ?: return
            fullscreenContainer.removeView(view)
            fullscreenContainer.visibility = View.GONE
            customView = null
            customViewCallback = null
            enterImmersive()
            webView.requestFocus()
        }

        override fun onPermissionRequest(request: PermissionRequest) {
            // The viewer never needs camera/microphone access from web content.
            request.deny()
        }

        override fun getDefaultVideoPoster(): Bitmap = createBitmap(1, 1)

        override fun onConsoleMessage(consoleMessage: ConsoleMessage): Boolean {
            if (BuildConfig.DEBUG) Log.d(TAG, "console: ${consoleMessage.message()}")
            return true
        }
    }

    // ---------------------------------------------------------------------------------------------
    // TLS trust dialog
    // ---------------------------------------------------------------------------------------------

    private fun showTrustDialog(fingerprint: String, changed: Boolean) {
        val hostPort = target.hostPort
        val title = if (changed) R.string.tls_changed_title else R.string.tls_title
        val message = if (changed) {
            getString(R.string.tls_changed_body, hostPort, fingerprint)
        } else {
            getString(R.string.tls_body, hostPort, fingerprint)
        }
        val trustLabel = if (changed) R.string.tls_trust_new else R.string.tls_trust

        AlertDialog.Builder(this)
            .setTitle(title)
            .setMessage(message)
            .setCancelable(false)
            .setPositiveButton(trustLabel) { _, _ ->
                certs.trust(hostPort, fingerprint)
                resolveSsl(hostPort, proceed = true)
            }
            .setNegativeButton(R.string.cancel) { _, _ ->
                resolveSsl(hostPort, proceed = false)
                if (loadingOverlay.isVisible) showError(getString(R.string.viewer_cert_rejected))
            }
            .show()
            .also { dialog ->
                dialog.findViewById<TextView>(android.R.id.message)?.setTextIsSelectable(true)
            }
    }

    private fun resolveSsl(hostPort: String, proceed: Boolean) {
        pendingSsl.remove(hostPort)?.forEach { if (proceed) it.proceed() else it.cancel() }
    }

    // ---------------------------------------------------------------------------------------------
    // UI helpers
    // ---------------------------------------------------------------------------------------------

    private fun enterImmersive() {
        WindowCompat.getInsetsController(window, window.decorView).apply {
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            hide(WindowInsetsCompat.Type.systemBars())
        }
    }

    private fun showPage() {
        if (mainFrameFailed || !(loadingOverlay.isVisible || errorOverlay.isVisible)) return
        loadingOverlay.visibility = View.GONE
        errorOverlay.visibility = View.GONE
        webView.requestFocus()
    }

    private fun showError(message: String) {
        mainFrameFailed = true
        progress.visibility = View.GONE
        loadingOverlay.visibility = View.GONE
        errorText.text = getString(R.string.viewer_error_body, message)
        errorOverlay.visibility = View.VISIBLE
        findViewById<Button>(R.id.retry_button).requestFocus()
        watchForHost(++watch)
    }

    /** Connects by itself when a PC that did not answer does, for example because it was switched on. */
    private fun watchForHost(id: Int, wasDown: Boolean = false) {
        val executor = probes ?: return
        executor.execute {
            val answers = target.isReachable()
            root.postDelayed({
                if (id != watch || probes !== executor || !errorOverlay.isVisible) return@postDelayed
                // If it answered all the time, something else is wrong, and trying again does not help.
                if (answers && wasDown) retry() else watchForHost(id, wasDown = !answers)
            }, WATCH_INTERVAL_MS)
        }
    }

    private fun retry() {
        errorOverlay.visibility = View.GONE
        loadingOverlay.visibility = View.VISIBLE
        val current = webView.url
        if (current != null && target.isSameOrigin(current)) webView.reload() else webView.loadUrl(target.url)
    }

    private fun onBack() {
        when {
            customView != null -> {
                customViewCallback?.onCustomViewHidden()
                chromeClient.onHideCustomView()
            }
            errorOverlay.isVisible || loadingOverlay.isVisible -> finish()
            else -> closeOnPageOrLeave()
        }
    }

    /** The page closes what is open on it. If nothing is, it says whether a PC is connected. */
    private fun closeOnPageOrLeave() {
        var waiting = true
        fun onAnswer(answer: String?) {
            if (!waiting || isFinishing) return
            waiting = false
            when (answer) {
                "\"closed\"" -> Unit
                "\"leave\"" -> finish()
                else -> confirmLeaving()
            }
        }
        // Hosts before 0.7 do not know this function.
        webView.evaluateJavascript("window.linkAnythingBack ? window.linkAnythingBack() : 'ask'") { onAnswer(it) }
        // A page that hangs must not keep anyone here.
        root.postDelayed({ onAnswer(null) }, PAGE_ANSWER_MS)
    }

    private fun confirmLeaving() {
        AlertDialog.Builder(this)
            .setTitle(R.string.leave_title)
            .setMessage(R.string.leave_body)
            .setPositiveButton(R.string.leave_confirm) { _, _ -> finish() }
            .setNegativeButton(R.string.cancel, null)
            .show()
    }

    private fun openExternal(uri: Uri) {
        try {
            startActivity(Intent(Intent.ACTION_VIEW, uri).addCategory(Intent.CATEGORY_BROWSABLE))
        } catch (e: ActivityNotFoundException) {
            Toast.makeText(this, R.string.no_app_to_open, Toast.LENGTH_SHORT).show()
        }
    }

    private fun parseChooserResult(resultCode: Int, data: Intent?): Array<Uri>? {
        if (resultCode != RESULT_OK || data == null) return null
        val clip = data.clipData
        if (clip != null && clip.itemCount > 0) {
            return Array(clip.itemCount) { clip.getItemAt(it).uri }
        }
        return data.data?.let { arrayOf(it) }
    }

    companion object {
        private const val TAG = "LinkAnythingViewer"
        private const val EXTRA_URL = "url"
        private const val EXTRA_NAME = "name"
        private const val WATCH_INTERVAL_MS = 2_000L
        private const val PAGE_ANSWER_MS = 700L

        /** The page is shown after this time even if WebView does not say that it is drawn. */
        private const val DRAWN_WITHIN_MS = 1_500L

        /** What follows the name of the PC in the title of the page (`web/src/main.ts`). */
        private const val TITLE_END = " – Link Anything"

        /** Not covered by KeyEvent.isSystem but must stay with the OS. */
        private val EXTRA_SYSTEM_KEYS = setOf(
            KeyEvent.KEYCODE_APP_SWITCH,
            KeyEvent.KEYCODE_ASSIST,
            KeyEvent.KEYCODE_VOICE_ASSIST,
            KeyEvent.KEYCODE_ALL_APPS,
            KeyEvent.KEYCODE_SLEEP,
            KeyEvent.KEYCODE_WAKEUP,
        )

        fun intent(context: Context, url: String, name: String?): Intent =
            Intent(context, ViewerActivity::class.java)
                .putExtra(EXTRA_URL, url)
                .putExtra(EXTRA_NAME, name)
    }
}
