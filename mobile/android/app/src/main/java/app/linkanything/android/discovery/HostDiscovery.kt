package app.linkanything.android.discovery

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.annotation.RequiresApi
import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress

/** A Link Anything host advertised on the LAN via mDNS / DNS-SD (`_link-anything._tcp`). */
data class DiscoveredHost(
    /** Stable identity: the host's `host_id` TXT record (falls back to the service name). */
    val id: String,
    val name: String,
    val os: String,
    val version: String,
    val tls: Boolean,
    val address: String,
    val port: Int,
) {
    val url: String
        get() {
            val host = if (address.contains(':')) "[$address]" else address
            return "${if (tls) "https" else "http"}://$host:$port/"
        }
}

/**
 * Browses `_link-anything._tcp` with [NsdManager], matching the host advertiser in
 * `crates/link-host/src/discovery.rs` (TXT: host_id, name, os, tls, version).
 *
 * All callbacks to [onChanged] are delivered on the main thread.
 */
class HostDiscovery(
    context: Context,
    private val onChanged: (List<DiscoveredHost>) -> Unit,
) {
    private val nsd: NsdManager? = context.applicationContext.getSystemService(NsdManager::class.java)
    private val main = Handler(Looper.getMainLooper())

    /** serviceName -> resolved host. */
    private val hosts = LinkedHashMap<String, DiscoveredHost>()

    private var discoveryListener: NsdManager.DiscoveryListener? = null
    private var generation = 0

    // API < 34: NsdManager resolves one service at a time.
    private val resolveQueue = ArrayDeque<NsdServiceInfo>()
    private var resolving = false

    // API 34+: live per-service callbacks (address/TXT updates, multiple addresses).
    private val infoCallbacks = HashMap<String, Any>()

    val isRunning: Boolean get() = discoveryListener != null

    fun start() {
        val manager = nsd ?: return
        if (discoveryListener != null) return
        val gen = ++generation
        val listener = object : NsdManager.DiscoveryListener {
            override fun onDiscoveryStarted(serviceType: String) = Unit
            override fun onDiscoveryStopped(serviceType: String) = Unit

            override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) {
                Log.w(TAG, "mDNS discovery failed to start: $errorCode")
                main.post { if (gen == generation) discoveryListener = null }
            }

            override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) = Unit

            override fun onServiceFound(info: NsdServiceInfo) {
                main.post { if (gen == generation) onFound(info) }
            }

            override fun onServiceLost(info: NsdServiceInfo) {
                main.post { if (gen == generation) onLost(info.serviceName) }
            }
        }
        discoveryListener = listener
        try {
            manager.discoverServices(SERVICE_TYPE, NsdManager.PROTOCOL_DNS_SD, listener)
        } catch (e: RuntimeException) {
            Log.w(TAG, "mDNS discovery unavailable", e)
            discoveryListener = null
        }
    }

    fun stop() {
        generation++
        val manager = nsd
        discoveryListener?.let { l -> runCatching { manager?.stopServiceDiscovery(l) } }
        discoveryListener = null
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            infoCallbacks.values.toList().forEach { Api34.unregister(manager, it) }
        }
        infoCallbacks.clear()
        resolveQueue.clear()
        resolving = false
        if (hosts.isNotEmpty()) {
            hosts.clear()
            publish()
        }
    }

    private fun onFound(info: NsdServiceInfo) {
        val manager = nsd ?: return
        val name = info.serviceName ?: return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            if (infoCallbacks.containsKey(name)) return
            val gen = generation
            val cb = Api34.register(
                manager,
                info,
                onUpdated = { updated -> main.post { if (gen == generation) upsert(name, updated) } },
                onLost = { main.post { if (gen == generation) removeHost(name) } },
            )
            if (cb != null) infoCallbacks[name] = cb
        } else {
            if (resolveQueue.none { it.serviceName == name }) resolveQueue.addLast(info)
            resolveNext()
        }
    }

    private fun onLost(serviceName: String?) {
        serviceName ?: return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            infoCallbacks.remove(serviceName)?.let { Api34.unregister(nsd, it) }
        }
        resolveQueue.removeAll { it.serviceName == serviceName }
        removeHost(serviceName)
    }

    @Suppress("DEPRECATION") // resolveService is the only option below API 34.
    private fun resolveNext() {
        val manager = nsd ?: return
        if (resolving) return
        val next = resolveQueue.removeFirstOrNull() ?: return
        resolving = true
        val gen = generation
        try {
            manager.resolveService(next, object : NsdManager.ResolveListener {
                override fun onResolveFailed(info: NsdServiceInfo, errorCode: Int) {
                    main.post {
                        if (gen != generation) return@post
                        resolving = false
                        resolveNext()
                    }
                }

                override fun onServiceResolved(info: NsdServiceInfo) {
                    main.post {
                        if (gen != generation) return@post
                        resolving = false
                        upsert(next.serviceName, info)
                        resolveNext()
                    }
                }
            })
        } catch (e: RuntimeException) {
            resolving = false
            Log.w(TAG, "resolveService failed", e)
        }
    }

    private fun upsert(serviceName: String, info: NsdServiceInfo) {
        val host = toHost(serviceName, info) ?: return
        // The same host may be seen on several interfaces/service names: dedupe by host_id.
        val duplicateKey = hosts.entries.firstOrNull { it.key != serviceName && it.value.id == host.id }?.key
        if (duplicateKey != null) hosts.remove(duplicateKey)
        hosts[serviceName] = host
        publish()
    }

    private fun removeHost(serviceName: String) {
        if (hosts.remove(serviceName) != null) publish()
    }

    private fun publish() {
        onChanged(hosts.values.sortedBy { it.name.lowercase() })
    }

    private fun toHost(serviceName: String, info: NsdServiceInfo): DiscoveredHost? {
        val attrs: Map<String, ByteArray?> = runCatching { info.attributes }.getOrNull().orEmpty()
        fun txt(key: String): String? = attrs[key]?.toString(Charsets.UTF_8)?.trim()?.takeIf { it.isNotEmpty() }

        val addresses: List<InetAddress> =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                Api34.addresses(info)
            } else {
                @Suppress("DEPRECATION")
                listOfNotNull(info.host)
            }
        val address = pickAddress(addresses) ?: return null
        val port = info.port.takeIf { it in 1..65535 } ?: return null

        return DiscoveredHost(
            id = txt("host_id") ?: serviceName,
            name = txt("name") ?: serviceName,
            os = txt("os") ?: "other",
            version = txt("version").orEmpty(),
            tls = txt("tls") == "1",
            address = address,
            port = port,
        )
    }

    /** Prefer routable IPv4; fall back to global IPv6. Link-local IPv6 needs a zone id, so skip it. */
    private fun pickAddress(addresses: List<InetAddress>): String? {
        val usable = addresses.filter { !it.isLoopbackAddress && !it.isAnyLocalAddress }
        usable.firstOrNull { it is Inet4Address }?.hostAddress?.let { return it }
        return usable.firstOrNull { it is Inet6Address && !it.isLinkLocalAddress }
            ?.hostAddress?.substringBefore('%')
    }

    @RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
    private object Api34 {
        fun register(
            manager: NsdManager,
            info: NsdServiceInfo,
            onUpdated: (NsdServiceInfo) -> Unit,
            onLost: () -> Unit,
        ): NsdManager.ServiceInfoCallback? {
            val cb = object : NsdManager.ServiceInfoCallback {
                override fun onServiceInfoCallbackRegistrationFailed(errorCode: Int) {
                    Log.w(TAG, "ServiceInfoCallback registration failed: $errorCode")
                }

                override fun onServiceUpdated(serviceInfo: NsdServiceInfo) = onUpdated(serviceInfo)
                override fun onServiceLost() = onLost()
                override fun onServiceInfoCallbackUnregistered() = Unit
            }
            return try {
                manager.registerServiceInfoCallback(info, Runnable::run, cb)
                cb
            } catch (e: RuntimeException) {
                Log.w(TAG, "registerServiceInfoCallback failed", e)
                null
            }
        }

        fun unregister(manager: NsdManager?, cb: Any) {
            if (cb is NsdManager.ServiceInfoCallback) {
                runCatching { manager?.unregisterServiceInfoCallback(cb) }
            }
        }

        fun addresses(info: NsdServiceInfo): List<InetAddress> = info.hostAddresses
    }

    private companion object {
        const val TAG = "HostDiscovery"
        const val SERVICE_TYPE = "_link-anything._tcp"
    }
}
