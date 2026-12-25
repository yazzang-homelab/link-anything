package app.linkanything.android.data

import java.net.InetAddress
import java.net.ServerSocket
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ReachabilityTest {
    @Test
    fun `a listening port is reachable until it is closed`() {
        val target = ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
            HostTarget.parse("127.0.0.1:${server.localPort}")!!.also { assertTrue(it.isReachable()) }
        }
        assertFalse(target.isReachable())
    }

    @Test
    fun `an unknown name is not reachable`() {
        assertFalse(HostTarget.parse("no-such-host.invalid")!!.isReachable())
    }
}
