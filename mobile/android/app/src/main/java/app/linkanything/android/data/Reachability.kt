package app.linkanything.android.data

import java.net.InetSocketAddress
import java.net.Socket

/**
 * Whether anything accepts connections at this address. Blocks for up to [timeoutMs], plus the time to
 * look up the name.
 */
fun HostTarget.isReachable(timeoutMs: Int = 2_000): Boolean = runCatching {
    Socket().use { it.connect(InetSocketAddress(host.trim('[', ']'), port), timeoutMs) }
}.isSuccess
