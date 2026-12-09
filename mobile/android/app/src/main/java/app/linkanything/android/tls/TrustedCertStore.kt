package app.linkanything.android.tls

import android.content.Context
import android.content.SharedPreferences
import android.net.http.SslCertificate
import androidx.core.content.edit
import java.security.MessageDigest
import java.security.cert.Certificate
import java.util.Locale

/**
 * Trust-on-first-use store for self-signed Link Anything hosts (`link-anything host --tls`).
 *
 * The user explicitly approves a host's certificate once (after seeing its SHA-256 fingerprint);
 * afterwards only that exact certificate is accepted for that `host:port`. A different certificate
 * is never accepted silently — the user is warned that it changed.
 */
class TrustedCertStore(context: Context) {
    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    fun pinFor(hostPort: String): String? = prefs.getString(normalize(hostPort), null)

    fun trust(hostPort: String, fingerprint: String) {
        prefs.edit { putString(normalize(hostPort), fingerprint) }
    }

    fun forget(hostPort: String) {
        prefs.edit { remove(normalize(hostPort)) }
    }

    fun isPinned(hostPort: String): Boolean = pinFor(hostPort) != null

    private fun normalize(hostPort: String) = hostPort.lowercase(Locale.ROOT)

    companion object {
        private const val PREFS = "trusted_certificates"

        /** Colon-separated upper-case SHA-256 of the DER-encoded certificate. */
        fun fingerprint(cert: Certificate): String = sha256(cert.encoded)

        fun fingerprint(cert: SslCertificate?): String? =
            cert?.x509Certificate?.let { fingerprint(it) }

        fun sha256(der: ByteArray): String =
            MessageDigest.getInstance("SHA-256").digest(der)
                .joinToString(":") { "%02X".format(Locale.ROOT, it.toInt() and 0xff) }
    }
}
