package app.linkanything.android.tls

import android.annotation.SuppressLint
import java.security.SecureRandom
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.net.ssl.HostnameVerifier
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLSocketFactory
import javax.net.ssl.X509TrustManager

/**
 * TLS for native downloads from a self-signed host the user already trusted in the WebView.
 * Accepts exactly one certificate: the one whose SHA-256 fingerprint was pinned. Everything
 * else (including any CA-signed certificate) is rejected.
 */
object PinnedTls {

    // A pin check, not a trust-all manager: the leaf must match the user-approved fingerprint.
    @SuppressLint("CustomX509TrustManager")
    private class PinnedTrustManager(private val pin: String) : X509TrustManager {
        override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
            throw CertificateException("Client certificates are not supported")
        }

        override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
            val leaf = chain?.firstOrNull() ?: throw CertificateException("Empty certificate chain")
            if (TrustedCertStore.fingerprint(leaf) != pin) {
                throw CertificateException("Certificate does not match the trusted fingerprint")
            }
        }

        override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
    }

    fun socketFactory(pin: String): SSLSocketFactory {
        val ctx = SSLContext.getInstance("TLS")
        ctx.init(null, arrayOf(PinnedTrustManager(pin)), SecureRandom())
        return ctx.socketFactory
    }

    /**
     * Self-signed host certificates are usually issued for a host name, not the LAN/Tailscale IP
     * the user connects to, so the hostname check is replaced by the (stronger) fingerprint check.
     */
    fun hostnameVerifier(pin: String): HostnameVerifier = HostnameVerifier { _, session ->
        val leaf = runCatching { session.peerCertificates.firstOrNull() }.getOrNull()
        leaf != null && TrustedCertStore.fingerprint(leaf) == pin
    }
}
