package app.linkanything.android

import android.app.AlertDialog
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.ColorStateList
import android.content.res.Configuration
import android.graphics.Color
import android.net.Uri
import android.os.Bundle
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import androidx.core.net.toUri
import androidx.core.view.ViewCompat
import androidx.core.view.isEmpty
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.updatePadding
import app.linkanything.android.data.HostTarget
import app.linkanything.android.data.RecentHost
import app.linkanything.android.data.RecentHostsStore
import app.linkanything.android.data.isReachable
import app.linkanything.android.discovery.DiscoveredHost
import app.linkanything.android.discovery.HostDiscovery
import app.linkanything.android.tls.TrustedCertStore
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import kotlin.math.max
import kotlin.math.roundToInt

/**
 * Launcher screen: find a Link Anything host (mDNS LAN discovery, manual address / Tailscale IP,
 * QR code, recent hosts) and open it in [ViewerActivity].
 */
class HostListActivity : ComponentActivity() {

    private lateinit var recents: RecentHostsStore
    private lateinit var certs: TrustedCertStore
    private lateinit var discovery: HostDiscovery

    private lateinit var scroll: ScrollView
    private lateinit var content: LinearLayout
    private lateinit var setupCard: View
    private lateinit var addressInput: EditText
    private lateinit var addressError: TextView
    private lateinit var lanList: LinearLayout
    private lateinit var lanEmpty: TextView
    private lateinit var lanProgress: ProgressBar
    private lateinit var recentList: LinearLayout
    private lateinit var recentEmpty: TextView

    /** Looks up which recent hosts answer. Exists while the screen is visible. */
    private var probes: ExecutorService? = null

    private var baseContentPadding = 0

    private val scanLauncher = registerForActivityResult(ScanContract()) { result ->
        val contents = result.contents ?: return@registerForActivityResult
        val target = HostTarget.parse(contents)
        if (target == null) {
            Toast.makeText(this, R.string.qr_invalid, Toast.LENGTH_LONG).show()
        } else {
            openHost(target, null)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        installSplashScreen()
        super.onCreate(savedInstanceState)
        if (!isTaskRoot && intent.action == Intent.ACTION_MAIN && intent.hasCategory(Intent.CATEGORY_LAUNCHER)) {
            // Opened by a link before, the app looks like another one to the launcher. Its icon would
            // then put a second list on top of the PC that is being viewed.
            finish()
            return
        }
        // The app is always dark, so the clock and the battery have to be light, whatever the phone uses.
        val dark = SystemBarStyle.dark(Color.TRANSPARENT)
        enableEdgeToEdge(dark, dark)
        setContentView(R.layout.activity_hosts)

        recents = RecentHostsStore(this)
        certs = TrustedCertStore(this)
        discovery = HostDiscovery(this, ::renderLanHosts)

        scroll = findViewById(R.id.scroll)
        content = findViewById(R.id.content)
        setupCard = findViewById(R.id.setup_card)
        addressInput = findViewById(R.id.address_input)
        addressError = findViewById(R.id.address_error)
        lanList = findViewById(R.id.lan_list)
        lanEmpty = findViewById(R.id.lan_empty)
        lanProgress = findViewById(R.id.lan_progress)
        recentList = findViewById(R.id.recent_list)
        recentEmpty = findViewById(R.id.recent_empty)
        baseContentPadding = content.paddingStart

        ViewCompat.setOnApplyWindowInsetsListener(scroll) { v, insets ->
            val bars = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout(),
            )
            val ime = insets.getInsets(WindowInsetsCompat.Type.ime())
            v.updatePadding(left = bars.left, top = bars.top, right = bars.right, bottom = max(bars.bottom, ime.bottom))
            WindowInsetsCompat.CONSUMED
        }
        applyContentWidth()

        findViewById<Button>(R.id.connect_button).setOnClickListener { connectFromInput() }
        findViewById<Button>(R.id.setup_share).setOnClickListener { shareDownload() }
        findViewById<TextView>(R.id.pc_link).setOnClickListener { shareDownload() }
        val scanButton = findViewById<Button>(R.id.scan_button)
        scanButton.setOnClickListener { launchScanner() }
        if (!packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)) scanButton.visibility = View.GONE
        addressInput.setOnEditorActionListener { _, actionId, event ->
            val enter = event?.keyCode == KeyEvent.KEYCODE_ENTER && event.action == KeyEvent.ACTION_DOWN
            if (actionId == EditorInfo.IME_ACTION_GO || actionId == EditorInfo.IME_ACTION_DONE || enter) {
                connectFromInput()
                true
            } else {
                false
            }
        }
        addressInput.setOnFocusChangeListener { _, _ -> addressError.visibility = View.GONE }

        findViewById<TextView>(R.id.version_text).text =
            getString(R.string.version_label, BuildConfig.VERSION_NAME)
        findViewById<TextView>(R.id.privacy_link).setOnClickListener {
            openExternal(getString(R.string.privacy_policy_url).toUri())
        }

        if (savedInstanceState == null) handleDeepLink(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleDeepLink(intent)
    }

    override fun onStart() {
        super.onStart()
        probes = Executors.newFixedThreadPool(4)
        renderRecents()
        renderLanHosts(emptyList())
        discovery.start()
        lanProgress.visibility = if (discovery.isRunning) View.VISIBLE else View.GONE
    }

    override fun onStop() {
        probes?.shutdownNow()
        probes = null
        discovery.stop()
        super.onStop()
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        applyContentWidth()
    }

    /** Keeps the column readable on tablets / Chromebooks / landscape: max ~720dp wide, centered. */
    private fun applyContentWidth() {
        val density = resources.displayMetrics.density
        val screenWidthPx = (resources.configuration.screenWidthDp * density).roundToInt()
        val maxWidthPx = (720 * density).roundToInt()
        val side = max(baseContentPadding, (screenWidthPx - maxWidthPx) / 2)
        content.updatePadding(left = side, right = side)
    }

    private fun handleDeepLink(intent: Intent?) {
        val data = intent?.data ?: return
        if (data.scheme != "linkanything") return
        val target = HostTarget.parse(data.toString())
        if (target == null) {
            Toast.makeText(this, R.string.invalid_address, Toast.LENGTH_LONG).show()
            return
        }
        openHost(target, null)
    }

    private fun connectFromInput() {
        val raw = addressInput.text?.toString().orEmpty()
        val target = HostTarget.parse(raw)
        if (target == null) {
            addressError.setText(
                if (HostTarget.looksLikePairingCode(raw)) R.string.pairing_code_entered else R.string.invalid_address,
            )
            addressError.visibility = View.VISIBLE
            addressInput.requestFocus()
            return
        }
        addressError.visibility = View.GONE
        hideKeyboard()
        openHost(target, null)
    }

    private fun launchScanner() {
        val options = ScanOptions()
            .setDesiredBarcodeFormats(ScanOptions.QR_CODE)
            .setPrompt(getString(R.string.qr_prompt))
            .setBeepEnabled(false)
            .setOrientationLocked(false)
        try {
            scanLauncher.launch(options)
        } catch (e: ActivityNotFoundException) {
            Toast.makeText(this, R.string.qr_invalid, Toast.LENGTH_LONG).show()
        }
    }

    /** Passes the address of the download on to the PC, with whatever app the user takes for that. */
    private fun shareDownload() {
        val send = Intent(Intent.ACTION_SEND)
            .setType("text/plain")
            .putExtra(Intent.EXTRA_SUBJECT, getString(R.string.app_name))
            .putExtra(Intent.EXTRA_TEXT, getString(R.string.download_url))
        startActivity(Intent.createChooser(send, getString(R.string.setup_share)))
    }

    private fun openHost(target: HostTarget, name: String?) {
        recents.remember(target, name)
        startActivity(ViewerActivity.intent(this, target.url, name ?: target.hostPort))
    }

    private fun renderLanHosts(hosts: List<DiscoveredHost>) {
        lanList.removeAllViews()
        hosts.forEach { host ->
            val row = inflateHostRow(
                parent = lanList,
                title = host.name,
                detail = buildString {
                    append(host.address).append(':').append(host.port)
                    if (host.os.isNotEmpty() && host.os != "other") append(" · ").append(host.os)
                    if (host.version.isNotEmpty()) append(" · v").append(host.version)
                },
                tls = host.tls,
            )
            row.setOnClickListener {
                HostTarget.parseAbsolute(host.url)?.let { openHost(it, host.name) }
            }
            lanList.addView(row)
        }
        lanEmpty.visibility = if (hosts.isEmpty()) View.VISIBLE else View.GONE
        lanEmpty.setText(if (discovery.isRunning) R.string.lan_scanning else R.string.lan_empty)
        if (hosts.isEmpty() && discovery.isRunning) {
            lanEmpty.removeCallbacks(showLanEmptyHint)
            lanEmpty.postDelayed(showLanEmptyHint, LAN_HINT_DELAY_MS)
        }
    }

    private val showLanEmptyHint = Runnable {
        if (lanList.isEmpty()) lanEmpty.setText(R.string.lan_empty)
    }

    private fun renderRecents() {
        recentList.removeAllViews()
        val items = recents.list()
        items.forEach { recent -> recentList.addView(recentRow(recent)) }
        recentEmpty.visibility = if (items.isEmpty()) View.VISIBLE else View.GONE
        setupCard.visibility = recentEmpty.visibility
    }

    private fun recentRow(recent: RecentHost): View {
        val target = recent.target
        val row = inflateHostRow(
            parent = recentList,
            title = recent.name,
            detail = target?.origin ?: recent.url,
            tls = target?.secure == true,
        )
        target?.let { showWhetherReachable(row, recent.name, it) }
        row.setOnClickListener { target?.let { openHost(it, recent.name) } }
        row.setOnLongClickListener {
            if (target != null) showRecentOptions(recent, target)
            true
        }
        return row
    }

    private fun showWhetherReachable(row: View, name: String, target: HostTarget) {
        probes?.execute {
            val reachable = target.isReachable()
            row.post {
                if (!row.isAttachedToWindow) return@post
                val state = getString(if (reachable) R.string.host_online else R.string.host_offline)
                val detail = "${target.origin} · $state"
                row.findViewById<TextView>(R.id.host_detail).text = detail
                row.findViewById<View>(R.id.host_status).apply {
                    backgroundTintList =
                        ColorStateList.valueOf(getColor(if (reachable) R.color.la_ok else R.color.la_muted))
                    visibility = View.VISIBLE
                }
                row.contentDescription = "$name, $detail"
            }
        }
    }

    private fun showRecentOptions(recent: RecentHost, target: HostTarget) {
        val hasPin = certs.isPinned(target.hostPort)
        val labels = buildList {
            add(getString(R.string.recent_remove))
            if (hasPin) add(getString(R.string.recent_forget_cert))
        }
        AlertDialog.Builder(this)
            .setTitle(recent.name)
            .setItems(labels.toTypedArray()) { _, which ->
                when (which) {
                    0 -> {
                        recents.remove(target)
                        renderRecents()
                        Toast.makeText(this, getString(R.string.recent_removed, recent.name), Toast.LENGTH_SHORT).show()
                    }
                    1 -> {
                        certs.forget(target.hostPort)
                        Toast.makeText(this, getString(R.string.cert_forgotten, target.hostPort), Toast.LENGTH_SHORT).show()
                    }
                }
            }
            .setNegativeButton(R.string.cancel, null)
            .show()
    }

    private fun inflateHostRow(parent: LinearLayout, title: String, detail: String, tls: Boolean): View {
        val row = layoutInflater.inflate(R.layout.item_host, parent, false)
        row.findViewById<TextView>(R.id.host_name).text = title
        row.findViewById<TextView>(R.id.host_detail).text = detail
        row.findViewById<TextView>(R.id.host_tls).visibility = if (tls) View.VISIBLE else View.GONE
        row.contentDescription = "$title, $detail"
        return row
    }

    private fun hideKeyboard() {
        getSystemService(InputMethodManager::class.java)?.hideSoftInputFromWindow(addressInput.windowToken, 0)
        addressInput.clearFocus()
    }

    private fun openExternal(uri: Uri) {
        try {
            startActivity(Intent(Intent.ACTION_VIEW, uri).addCategory(Intent.CATEGORY_BROWSABLE))
        } catch (e: ActivityNotFoundException) {
            Toast.makeText(this, R.string.no_app_to_open, Toast.LENGTH_SHORT).show()
        }
    }

    private companion object {
        const val LAN_HINT_DELAY_MS = 4_000L
    }
}
