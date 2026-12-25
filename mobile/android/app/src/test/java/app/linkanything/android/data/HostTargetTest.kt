package app.linkanything.android.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HostTargetTest {

    private fun parse(s: String) = HostTarget.parse(s) ?: error("expected '$s' to parse")

    @Test
    fun bareIpGetsHttpAndDefaultHostPort() {
        val t = parse("192.168.0.10")
        assertEquals("http", t.scheme)
        assertEquals("192.168.0.10", t.host)
        assertEquals(8484, t.port)
        assertEquals("http://192.168.0.10:8484/", t.url)
        assertEquals("192.168.0.10:8484", t.hostPort)
    }

    @Test
    fun explicitPortAndWhitespaceAreHandled() {
        val t = parse("  100.64.0.7:9000  ")
        assertEquals(9000, t.port)
        assertEquals("http://100.64.0.7:9000/", t.url)
    }

    @Test
    fun hostNamesAreLowercased() {
        assertEquals("http://my-pc.local:8484/", parse("My-PC.local").url)
    }

    @Test
    fun explicitSchemeKeepsSchemeDefaultPort() {
        val t = parse("https://remote.example.com")
        assertTrue(t.secure)
        assertEquals(443, t.port)
        assertEquals("https://remote.example.com", t.origin)
        assertEquals("https://remote.example.com/", t.url)
        assertEquals("https://remote.example.com:443", t.key)
    }

    @Test
    fun tlsHostWithPort() {
        val t = parse("https://192.168.1.5:8484/")
        assertEquals("https://192.168.1.5:8484", t.origin)
        assertEquals("192.168.1.5:8484", t.hostPort)
    }

    @Test
    fun tokenFragmentIsKeptForLoadingButNotPersisted() {
        val t = parse("http://10.0.0.2:8484/#token=abc123")
        assertEquals("http://10.0.0.2:8484/#token=abc123", t.url)
        assertEquals("http://10.0.0.2:8484/", t.persistableUrl)
    }

    @Test
    fun queryIsNotPersisted() {
        assertEquals("http://h:8484/app", parse("h:8484/app?token=x").persistableUrl)
    }

    @Test
    fun ipv6Literal() {
        val t = parse("[fd7a:115c:a1e0::1]:8484")
        assertEquals("[fd7a:115c:a1e0::1]", t.host)
        assertEquals("http://[fd7a:115c:a1e0::1]:8484/", t.url)
    }

    @Test
    fun deepLinkCarriesEncodedUrl() {
        val t = parse("linkanything://connect?url=https%3A%2F%2F192.168.0.3%3A8484%2F")
        assertEquals("https://192.168.0.3:8484/", t.url)
    }

    @Test
    fun nestedDeepLinkIsRejected() {
        assertNull(HostTarget.parse("linkanything://connect?url=linkanything%3A%2F%2Fconnect"))
    }

    @Test
    fun rejectsGarbageAndUnsupportedSchemes() {
        assertNull(HostTarget.parse(""))
        assertNull(HostTarget.parse("   "))
        assertNull(HostTarget.parse(null))
        assertNull(HostTarget.parse("ftp://host"))
        assertNull(HostTarget.parse("javascript:alert(1)"))
        assertNull(HostTarget.parse("file:///etc/passwd"))
        assertNull(HostTarget.parse("http://user:pw@host:8484"))
        assertNull(HostTarget.parse("two words"))
        assertNull(HostTarget.parse("http://host:99999"))
    }

    @Test
    fun pairingCodeIsDetectedAndRejectedAsAddress() {
        assertTrue(HostTarget.looksLikePairingCode("12345-67890"))
        assertTrue(HostTarget.looksLikePairingCode("1234567890"))
        assertFalse(HostTarget.looksLikePairingCode("192.168.0.1"))
        assertNull(HostTarget.parse("12345-67890"))
    }

    @Test
    fun sameOriginComparesSchemeHostAndEffectivePort() {
        val t = parse("192.168.0.10:8484")
        assertTrue(t.isSameOrigin("http://192.168.0.10:8484/api/files/download?path=a"))
        assertTrue(t.isSameOrigin("HTTP://192.168.0.10:8484"))
        assertFalse(t.isSameOrigin("https://192.168.0.10:8484/"))
        assertFalse(t.isSameOrigin("http://192.168.0.10:8485/"))
        assertFalse(t.isSameOrigin("http://192.168.0.11:8484/"))
        assertFalse(t.isSameOrigin("intent://x"))
        assertFalse(t.isSameOrigin(null))

        val https = parse("https://example.com")
        assertTrue(https.isSameOrigin("https://example.com:443/x"))
        assertTrue(https.isSameOrigin("https://example.com/x"))
    }

    @Test
    fun encryptedAddressOfTheSamePcIsFollowed() {
        val t = parse("192.168.0.10:8484/#pair=1234567890")
        assertEquals("https://192.168.0.10:8484/#pair=1234567890", t.encryptedAt("https://192.168.0.10:8484/")?.url)
        // For example a proxy in front of the PC.
        assertEquals("https://192.168.0.10/#pair=1234567890", t.encryptedAt("https://192.168.0.10/")?.url)
    }

    @Test
    fun otherAddressesAreNotFollowed() {
        val t = parse("192.168.0.10")
        assertNull(t.encryptedAt("https://192.168.0.11:8484/"))
        assertNull(t.encryptedAt("http://192.168.0.10:9000/"))
        assertNull(t.encryptedAt("about:blank"))
        assertNull(t.encryptedAt(null))
        assertNull(parse("https://192.168.0.10:8484").encryptedAt("https://192.168.0.10:9000/"))
    }

    @Test
    fun parseAbsoluteDoesNotInventHostPort() {
        assertEquals(80, HostTarget.parseAbsolute("http://h/")!!.port)
        assertNull(HostTarget.parseAbsolute("h:8484"))
    }
}
