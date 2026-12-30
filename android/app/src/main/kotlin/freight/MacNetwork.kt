// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import androidx.annotation.RequiresApi
import java.net.Inet4Address
import java.net.InetAddress

/**
 * Listens for Macs in the network, and tells when the phone is in another one. Everything happens on
 * one thread of its own, also the calls of [found], [lost] and [changed].
 */
class MacNetwork(
    context: Context,
    private val found: (name: String, address: String, port: Int) -> Unit,
    private val lost: (name: String) -> Unit,
    private val changed: () -> Unit,
) {
    private val services = context.getSystemService(NsdManager::class.java)
    private val networks = context.getSystemService(ConnectivityManager::class.java)
    private val handler by lazy { Handler(HandlerThread("macs").apply { start() }.looper) }

    private var search: Search? = null
    private val local = LinkedHashMap<Network, List<InetAddress>>()
    private var usual: NetworkCapabilities? = null

    fun listen(isOn: Boolean) {
        handler.post { if (isOn) start() else stop() }
    }

    private fun start() {
        if (search != null) return
        search = Search().also(Search::start)
        val nearby = NetworkRequest.Builder()
            // Without the internet too: a network at home may have none.
            .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
            .addTransportType(NetworkCapabilities.TRANSPORT_ETHERNET)
            .build()
        networks.registerNetworkCallback(nearby, localWatch, handler)
        networks.registerDefaultNetworkCallback(usualWatch, handler)
    }

    private fun stop() {
        val running = search ?: return
        search = null
        running.stop()
        networks.unregisterNetworkCallback(localWatch)
        networks.unregisterNetworkCallback(usualWatch)
        local.clear()
        usual = null
        networks.bindProcessToNetwork(null)
    }

    private val localWatch = object : ConnectivityManager.NetworkCallback() {
        override fun onLinkPropertiesChanged(network: Network, properties: LinkProperties) {
            val addresses = properties.linkAddresses.map { it.address }.filterIsInstance<Inet4Address>()
            // It is also called for changes that mean nothing here.
            if (local.put(network, addresses) != addresses) moved()
        }

        override fun onLost(network: Network) {
            if (local.remove(network) != null) moved()
        }
    }

    private val usualWatch = object : ConnectivityManager.NetworkCallback() {
        override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
            usual = capabilities
            choose()
        }

        override fun onLost(network: Network) {
            usual = null
            choose()
        }
    }

    private fun moved() {
        if (search == null) return
        choose()
        changed()
        // Whatever was announced belongs to the network before.
        search?.stop()
        search = Search().also(Search::start)
    }

    /**
     * If the Wi-Fi has no internet, Android sends everything over mobile data, where no Mac is. A VPN
     * was chosen by the person, so the app never goes around it.
     */
    private fun choose() {
        val now = usual
        val isRight = now == null && local.isEmpty() || now != null && FINE.any(now::hasTransport)
        networks.bindProcessToNetwork(if (isRight) null else local.keys.lastOrNull())
    }

    /** One search. Android needs a new one each time. */
    private inner class Search : NsdManager.DiscoveryListener {
        /** What Android tells about each service, until it is taken back. */
        private val watches = HashMap<String, NsdManager.ServiceInfoCallback>()
        private val waiting = ArrayDeque<NsdServiceInfo>()
        private var isResolving = false

        // Android calls the listener on another thread.
        private fun here(work: () -> Unit) {
            handler.post { if (search === this) work() }
        }

        fun start() {
            try {
                services.discoverServices(SERVICE, NsdManager.PROTOCOL_DNS_SD, this)
            } catch (_: RuntimeException) {
                // Too many searches, or the service has crashed. The last addresses are still tried.
            }
        }

        fun stop() {
            waiting.clear()
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                watches.values.forEach(::unwatch)
            }
            watches.clear()
            try {
                services.stopServiceDiscovery(this)
            } catch (_: IllegalArgumentException) {
                // It never began.
            }
        }

        override fun onServiceFound(service: NsdServiceInfo) = here {
            // Anybody can announce as many as they like.
            if (watches.size + waiting.size >= MOST) return@here
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                watch(service)
            } else if (waiting.none { it.serviceName == service.serviceName }) {
                waiting += service
                resolveNext()
            }
        }

        override fun onServiceLost(service: NsdServiceInfo) = here {
            val name = service.serviceName
            waiting.removeAll { it.serviceName == name }
            val watch = watches.remove(name)
            if (watch != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) unwatch(watch)
            lost(name)
        }

        @RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
        private fun watch(service: NsdServiceInfo) {
            val name = service.serviceName
            if (name in watches) return
            val watch = object : NsdManager.ServiceInfoCallback {
                override fun onServiceUpdated(info: NsdServiceInfo) {
                    if (search === this@Search && watches[name] === this) tell(name, info.hostAddresses, info.port)
                }

                override fun onServiceLost() = Unit
                override fun onServiceInfoCallbackRegistrationFailed(error: Int) {
                    watches.remove(name, this)
                }

                override fun onServiceInfoCallbackUnregistered() = Unit
            }
            watches[name] = watch
            services.registerServiceInfoCallback(service, handler::post, watch)
        }

        @RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
        private fun unwatch(watch: NsdManager.ServiceInfoCallback) = try {
            services.unregisterServiceInfoCallback(watch)
        } catch (_: IllegalArgumentException) {
            // Registering has failed.
        }

        /** Before Android 14, only one service can be asked for its address at a time. */
        @Suppress("DEPRECATION")
        private fun resolveNext() {
            if (isResolving) return
            val service = waiting.firstOrNull() ?: return
            isResolving = true
            services.resolveService(
                service,
                object : NsdManager.ResolveListener {
                    override fun onServiceResolved(info: NsdServiceInfo) = next {
                        tell(service.serviceName, listOfNotNull(info.host), info.port)
                    }

                    override fun onResolveFailed(info: NsdServiceInfo, error: Int) = next {}

                    private fun next(work: () -> Unit) = here {
                        // It can have been taken back meanwhile.
                        if (waiting.remove(service)) work()
                        isResolving = false
                        resolveNext()
                    }
                },
            )
        }

        private fun tell(name: String, addresses: List<InetAddress>, port: Int) {
            for (address in addresses.filterIsInstance<Inet4Address>().take(MOST_ADDRESSES)) {
                address.hostAddress?.let { found(name, it, port) }
            }
        }

        override fun onDiscoveryStarted(type: String) = Unit
        override fun onDiscoveryStopped(type: String) = Unit
        override fun onStartDiscoveryFailed(type: String, error: Int) = Unit
        override fun onStopDiscoveryFailed(type: String, error: Int) = Unit
    }

    private companion object {
        const val SERVICE = "_freightcmdr._tcp"
        const val MOST = 32
        const val MOST_ADDRESSES = 4
        val FINE = listOf(
            NetworkCapabilities.TRANSPORT_WIFI,
            NetworkCapabilities.TRANSPORT_ETHERNET,
            NetworkCapabilities.TRANSPORT_VPN,
        )
    }
}
