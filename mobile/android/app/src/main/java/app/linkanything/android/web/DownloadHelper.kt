package app.linkanything.android.web

import android.app.Activity
import android.app.DownloadManager
import android.content.ContentValues
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import android.util.Base64
import android.webkit.CookieManager
import android.webkit.URLUtil
import android.widget.Toast
import androidx.core.net.toUri
import app.linkanything.android.R
import app.linkanything.android.data.HostTarget
import app.linkanything.android.tls.PinnedTls
import app.linkanything.android.tls.TrustedCertStore
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLDecoder
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import javax.net.ssl.HttpsURLConnection

/**
 * Saves files downloaded from the host's web UI (`/api/files/download?...&download=1`, video downloads)
 * into the public Downloads collection.
 *
 * - http and CA-trusted https: system [DownloadManager] (survives app exit, shows progress notification).
 * - self-signed https that the user pinned: streamed in-app with the pinned certificate only,
 *   because DownloadManager cannot be told to trust it.
 * - `data:` URLs: decoded locally.
 */
class DownloadHelper(
    private val activity: Activity,
    private val certs: TrustedCertStore,
) {
    private val main = Handler(Looper.getMainLooper())
    private val executor: ExecutorService = Executors.newSingleThreadExecutor()

    fun start(url: String, userAgent: String?, contentDisposition: String?, mimeType: String?) {
        when {
            url.startsWith("data:", ignoreCase = true) -> saveDataUrl(url, contentDisposition, mimeType)
            url.startsWith("http://", ignoreCase = true) || url.startsWith("https://", ignoreCase = true) -> {
                val target = HostTarget.parseAbsolute(url)
                val pin = target?.takeIf { it.secure }?.let { certs.pinFor(it.hostPort) }
                val fileName = fileNameFor(url, contentDisposition, mimeType)
                if (pin != null) {
                    downloadPinned(url, userAgent, mimeType, fileName, pin)
                } else {
                    enqueueSystemDownload(url, userAgent, mimeType, fileName)
                }
            }
            else -> toast(activity.getString(R.string.download_unsupported))
        }
    }

    fun shutdown() {
        executor.shutdown()
    }

    private fun enqueueSystemDownload(url: String, userAgent: String?, mimeType: String?, fileName: String) {
        try {
            val request = DownloadManager.Request(url.toUri()).apply {
                mimeType?.takeIf { it.isNotBlank() }?.let { setMimeType(it) }
                userAgent?.let { addRequestHeader("User-Agent", it) }
                CookieManager.getInstance().getCookie(url)?.let { addRequestHeader("Cookie", it) }
                setTitle(fileName)
                setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
                setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, fileName)
            }
            val manager = activity.getSystemService(DownloadManager::class.java)
                ?: throw IOException("DownloadManager unavailable")
            manager.enqueue(request)
            toast(activity.getString(R.string.download_started, fileName))
        } catch (e: Exception) {
            toast(activity.getString(R.string.download_failed, e.message ?: e.javaClass.simpleName))
        }
    }

    private fun downloadPinned(url: String, userAgent: String?, mimeType: String?, fileName: String, pin: String) {
        toast(activity.getString(R.string.download_started, fileName))
        executor.execute {
            var conn: HttpURLConnection? = null
            try {
                conn = (URL(url).openConnection() as HttpsURLConnection).apply {
                    sslSocketFactory = PinnedTls.socketFactory(pin)
                    hostnameVerifier = PinnedTls.hostnameVerifier(pin)
                    connectTimeout = 15_000
                    readTimeout = 60_000
                    instanceFollowRedirects = false
                    userAgent?.let { setRequestProperty("User-Agent", it) }
                    CookieManager.getInstance().getCookie(url)?.let { setRequestProperty("Cookie", it) }
                }
                val code = conn.responseCode
                if (code !in 200..299) throw IOException("HTTP $code")
                val type = mimeType?.takeIf { it.isNotBlank() && it != "application/octet-stream" }
                    ?: conn.contentType?.substringBefore(';')?.trim()
                    ?: "application/octet-stream"
                conn.inputStream.use { input -> writeToDownloads(fileName, type, input) }
                main.post { toast(activity.getString(R.string.download_done, fileName)) }
            } catch (e: Exception) {
                main.post { toast(activity.getString(R.string.download_failed, e.message ?: e.javaClass.simpleName)) }
            } finally {
                conn?.disconnect()
            }
        }
    }

    private fun saveDataUrl(url: String, contentDisposition: String?, mimeType: String?) {
        executor.execute {
            try {
                val comma = url.indexOf(',')
                if (comma < 0) throw IOException("Malformed data URL")
                val meta = url.substring(5, comma)
                val payload = url.substring(comma + 1)
                val isBase64 = meta.endsWith(";base64", ignoreCase = true)
                val type = meta.substringBefore(';').ifBlank { mimeType ?: "application/octet-stream" }
                val bytes = if (isBase64) {
                    Base64.decode(payload, Base64.DEFAULT)
                } else {
                    URLDecoder.decode(payload, "UTF-8").toByteArray()
                }
                val name = URLUtil.guessFileName(null, contentDisposition, type)
                writeToDownloads(name, type, bytes.inputStream())
                main.post { toast(activity.getString(R.string.download_done, name)) }
            } catch (e: Exception) {
                main.post { toast(activity.getString(R.string.download_failed, e.message ?: e.javaClass.simpleName)) }
            }
        }
    }

    private fun writeToDownloads(fileName: String, mimeType: String, input: InputStream) {
        val resolver = activity.contentResolver
        val values = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, fileName)
            put(MediaStore.Downloads.MIME_TYPE, mimeType)
            put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS)
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
            ?: throw IOException("Cannot create download entry")
        try {
            resolver.openOutputStream(uri)?.use { out -> input.copyTo(out, BUFFER) }
                ?: throw IOException("Cannot open download entry")
            resolver.update(uri, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
        } catch (e: Exception) {
            runCatching { resolver.delete(uri, null, null) }
            throw e
        }
    }

    private fun fileNameFor(url: String, contentDisposition: String?, mimeType: String?): String {
        // Prefer the host's Content-Disposition; fall back to the `path` query parameter's basename.
        val fromHeader = contentDisposition?.let { URLUtil.guessFileName(url, it, mimeType) }
        if (!fromHeader.isNullOrBlank() && fromHeader != "downloadfile.bin") return sanitize(fromHeader)
        val pathParam = runCatching { url.toUri().getQueryParameter("path") }.getOrNull()
        val base = pathParam?.substringAfterLast('/')?.substringAfterLast('\\')
        if (!base.isNullOrBlank()) return sanitize(base)
        return sanitize(URLUtil.guessFileName(url, contentDisposition, mimeType))
    }

    private fun sanitize(name: String): String =
        name.replace(Regex("[\\\\/:*?\"<>|\\u0000-\\u001f]"), "_").trim().ifEmpty { "download" }.take(200)

    private fun toast(message: String) {
        Toast.makeText(activity, message, Toast.LENGTH_LONG).show()
    }

    private companion object {
        const val BUFFER = 256 * 1024
    }
}
