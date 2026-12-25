package app.linkanything.android.web

import java.net.URLDecoder

private val ENCODED = Regex("""filename\*\s*=\s*([\w-]*)'[\w-]*'([^;\s]+)""", RegexOption.IGNORE_CASE)
private val PLAIN = Regex("""filename\s*=\s*(?:"((?:\\.|[^"\\])*)"|([^;]+))""", RegexOption.IGNORE_CASE)

/**
 * The file name in a `Content-Disposition` header. `URLUtil.guessFileName` does not find it if there
 * are two of them, one for old browsers and one with all letters, and then calls every file "download".
 */
internal fun fileNameIn(contentDisposition: String): String? {
    ENCODED.find(contentDisposition)?.let {
        val (charset, name) = it.destructured
        // A plus is a plus here, unlike in forms.
        runCatching { URLDecoder.decode(name.replace("+", "%2B"), charset.ifEmpty { "UTF-8" }) }
            .getOrNull()
            ?.let { decoded -> return decoded }
    }
    val (quoted, bare) = PLAIN.find(contentDisposition)?.destructured ?: return null
    return quoted.replace(Regex("""\\(.)"""), "$1").ifEmpty { bare.trim() }.ifEmpty { null }
}
