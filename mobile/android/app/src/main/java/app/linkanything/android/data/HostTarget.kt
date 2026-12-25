package app.linkanything.android.data

import java.net.URI
import java.net.URLDecoder
import java.util.Locale

/**
 * A normalized Link Anything host address.
 *
 * Accepts everything a user may type, paste or scan:
 *  - `192.168.0.10`, `192.168.0.10:8484`, `my-pc.local`, `100.64.0.7:9000`
 *  - `http://host:8484/`, `https://host:8484/#token=...` (CLI `--open` / QR payloads)
 *  - `[fd7a:115c::1]:8484`
 *  - `linkanything://connect?url=<url-encoded address>`
 *
 * When no scheme is typed, `http` and the default host port [DEFAULT_PORT] are assumed,
 * matching `link-anything host --bind 0.0.0.0:8484`.
 */
data class HostTarget(
    val scheme: String,
    /** Host as used in URLs (IPv6 literals keep their brackets). */
    val host: String,
    /** Effective port (scheme default when not explicit). */
    val port: Int,
    /** Path + query + fragment, always starting with `/`. */
    val pathAndMore: String,
) {
    val secure: Boolean get() = scheme == "https"

    private val defaultPortForScheme: Int get() = if (secure) 443 else 80

    /** Origin string as browsers serialize it (default ports omitted). */
    val origin: String
        get() = if (port == defaultPortForScheme) "$scheme://$host" else "$scheme://$host:$port"

    /** URL loaded into the WebView, including any `#token=` fragment. */
    val url: String get() = origin + pathAndMore

    /** Stable identity for recents / certificate pins: `scheme://host:port`. */
    val key: String get() = "$scheme://$host:$port"

    /** `host:port` for display and TLS pin lookup. */
    val hostPort: String get() = "$host:$port"

    /** URL safe to persist: drops query and fragment (which may carry session tokens). */
    val persistableUrl: String
        get() {
            val path = pathAndMore.substringBefore('#').substringBefore('?').ifEmpty { "/" }
            return origin + path
        }

    /** True when [other] (any absolute URL) has the same scheme, host and effective port. */
    fun isSameOrigin(other: String?): Boolean {
        val o = parseAbsolute(other) ?: return false
        return o.scheme == scheme && o.host.equals(host, ignoreCase = true) && o.port == port
    }

    /**
     * Where to go on when [url], to which the PC sent an unencrypted request on, is its encrypted address.
     * Null for any other address. What only the app knows, such as the code after `#`, is kept.
     */
    fun encryptedAt(url: String?): HostTarget? {
        val next = parseAbsolute(url) ?: return null
        if (secure || !next.secure || next.host != host) return null
        return next.copy(pathAndMore = pathAndMore)
    }

    companion object {
        const val DEFAULT_PORT = 8484
        private const val DEEP_LINK_PREFIX = "linkanything://"
        private val SCHEME_RE = Regex("^[a-zA-Z][a-zA-Z0-9+.-]*://")
        private val PAIRING_CODE_RE = Regex("^\\d{5}[- ]?\\d{5}$")

        /** True if the user typed the 10-digit pairing code instead of an address. */
        fun looksLikePairingCode(raw: String?): Boolean =
            raw != null && PAIRING_CODE_RE.matches(raw.trim())

        /** Parses user input, QR payloads and deep links. Returns null when not a usable host address. */
        fun parse(raw: String?): HostTarget? {
            var input = raw?.trim().orEmpty()
            if (input.isEmpty() || looksLikePairingCode(input)) return null

            if (input.regionMatches(0, DEEP_LINK_PREFIX, 0, DEEP_LINK_PREFIX.length, ignoreCase = true)) {
                input = deepLinkTarget(input)?.trim() ?: return null
                if (input.regionMatches(0, DEEP_LINK_PREFIX, 0, DEEP_LINK_PREFIX.length, ignoreCase = true)) {
                    return null
                }
            }
            if (input.any { it.isWhitespace() }) return null

            val explicitScheme = SCHEME_RE.containsMatchIn(input)
            val uri = runCatching { URI(if (explicitScheme) input else "http://$input") }.getOrNull()
                ?: return null
            return fromUri(uri, explicitScheme)
        }

        /** Parses an absolute http(s) URL without applying the implicit default port. */
        fun parseAbsolute(url: String?): HostTarget? {
            if (url.isNullOrBlank()) return null
            val uri = runCatching { URI(url.trim()) }.getOrNull() ?: return null
            return fromUri(uri, explicitScheme = true)
        }

        private fun fromUri(uri: URI, explicitScheme: Boolean): HostTarget? {
            val scheme = uri.scheme?.lowercase(Locale.ROOT) ?: return null
            if (scheme != "http" && scheme != "https") return null
            if (uri.rawUserInfo != null) return null
            val host = uri.host?.takeIf { it.isNotEmpty() }?.lowercase(Locale.ROOT) ?: return null
            val port = when {
                uri.port in 1..65535 -> uri.port
                uri.port != -1 -> return null
                !explicitScheme -> DEFAULT_PORT
                scheme == "https" -> 443
                else -> 80
            }
            val path = uri.rawPath?.takeIf { it.isNotEmpty() } ?: "/"
            val query = uri.rawQuery?.let { "?$it" }.orEmpty()
            val fragment = uri.rawFragment?.let { "#$it" }.orEmpty()
            return HostTarget(scheme, host, port, path + query + fragment)
        }

        private fun deepLinkTarget(link: String): String? {
            val uri = runCatching { URI(link) }.getOrNull() ?: return null
            val query = uri.rawQuery ?: return null
            return query.split('&').firstNotNullOfOrNull { pair ->
                val eq = pair.indexOf('=')
                if (eq > 0 && pair.substring(0, eq) == "url") {
                    runCatching { URLDecoder.decode(pair.substring(eq + 1), "UTF-8") }.getOrNull()
                } else {
                    null
                }
            }
        }
    }
}
