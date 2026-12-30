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
import android.os.ConditionVariable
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
    private val context: Context,
    private val found: (name: String, address: String, port: Int) -> Unit,
    private val lost: (name: String) -> Unit,
    private val changed: () -> Unit,
) {
    private val services = context.getSystemService(NsdManager::class.java)
    private val networks = context.getSystemService(ConnectivityManager::class.java)
    private val handler by lazy { Handler(HandlerThread("macs").apply { start() }.looper) }

    private var search: Search? = null

    // Which network the app uses.
    private var isUsed = false
    private val registered = ArrayList<ConnectivityManager.NetworkCallback>()
    private var bound: Network? = null
    private val chosen = ConditionVariable()
    private val local = LinkedHashMap<Network, List<InetAddress>>()
    private var usual: NetworkCapabilities? = null

    /** Whether to use the network where the Macs are. [listen] only while this is on. */
    fun use(isOn: Boolean) {
        handler.post { if (isOn) start() else stop() }
    }

    /** Waits until the right network is used, but not for ever: there can be none. */
    fun awaitChoice() {
        chosen.block(CHOICE)
    }

    fun listen(isOn: Boolean) {
        handler.post {
            if (isOn && search == null) search = Search().also(Search::start)
            if (!isOn) {
                search?.stop()
                search = null
            }
        }
    }

    private fun start() {
        if (isUsed) return
        isUsed = true
        // Known before the first choice, so that it never goes around a VPN.
        usual = networks.activeNetwork?.let(networks::getNetworkCapabilities)
        choose()
        val nearby = NetworkRequest.Builder()
            // Without the internet too: a network at home may have none.
            .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
            .addTransportType(NetworkCapabilities.TRANSPORT_ETHERNET)
            .build()
        register(usualWatch) { networks.registerDefaultNetworkCallback(it, handler) }
        register(localWatch) { networks.registerNetworkCallback(nearby, it, handler) }
    }

    private fun register(watch: ConnectivityManager.NetworkCallback, how: (ConnectivityManager.NetworkCallback) -> Unit) {
        try {
            how(watch)
            registered += watch
        } catch (_: RuntimeException) {
            // Some phones refuse it, or the app has too many. Then Android chooses the network.
        }
    }

    private fun stop() {
        if (!isUsed) return
        isUsed = false
        registered.forEach(networks::unregisterNetworkCallback)
        registered.clear()
        local.clear()
        usual = null
        wasElsewhere = false
        bind(null)
        chosen.close()
    }

    /** A network was lost since the app began to use them. */
    private var wasElsewhere = false

    private val localWatch = object : ConnectivityManager.NetworkCallback() {
        override fun onLinkPropertiesChanged(network: Network, properties: LinkProperties) {
            val addresses = properties.linkAddresses.map { it.address }.filterIsInstance<Inet4Address>()
            if (!isUsed) return
            // The first ones are no change, unless another network is used from now on.
            val isFirst = local.isEmpty()
            // It is also called for changes that mean nothing here.
            if (local.put(network, addresses) == addresses) return
            if (isFirst && !wasElsewhere) {
                if (choose()) changed()
            } else {
                moved()
            }
            wasElsewhere = false
        }

        override fun onLost(network: Network) {
            if (local.remove(network) == null) return
            wasElsewhere = true
            moved()
        }
    }

    private val usualWatch = object : ConnectivityManager.NetworkCallback() {
        override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) = now(capabilities)
        override fun onLost(network: Network) = now(null)

        private fun now(capabilities: NetworkCapabilities?) {
            if (!isUsed) return
            usual = capabilities
            if (choose()) changed()
        }
    }

    private fun moved() {
        choose()
        // Whatever was announced belongs to the network before.
        val before = search
        before?.stop()
        changed()
        if (before != null) search = Search().also(Search::start)
    }

    /**
     * If the Wi-Fi has no internet, Android sends everything over mobile data, where no Mac is. A VPN
     * was chosen by the person, so the app never goes around it. Returns whether something has changed.
     */
    private fun choose(): Boolean {
        val now = usual
        val isRight = now == null && local.isEmpty() || now != null && FINE.any(now::hasTransport)
        val best = if (isRight) null else local.keys.lastOrNull()
        val hasChanged = best != bound
        if (hasChanged) bind(best)
        if (isRight && now != null || best != null) chosen.open()
        return hasChanged
    }

    private fun bind(network: Network?) {
        bound = network
        networks.bindProcessToNetwork(network)
    }

    // Before Android 14, only one service can be asked for its address at a time, and Android waits
    // for that answer for ever. Whoever wants to ask again needs another manager.
    private var resolver = services
    private var resolvers = 0

    /** Returns `false` if there were too many. Each one keeps a thread until the app ends. */
    private fun giveUpResolver(): Boolean {
        if (resolvers >= MOST_RESOLVERS) return false
        resolvers += 1
        val another = context.createConfigurationContext(context.resources.configuration)
        resolver = another.getSystemService(NsdManager::class.java)
        return true
    }

    /** One search. Android needs a new one each time. */
    private inner class Search : NsdManager.DiscoveryListener {
        /** What Android tells about each service, until it is taken back. */
        private val watches = HashMap<String, NsdManager.ServiceInfoCallback>()
        private val waiting = ArrayDeque<NsdServiceInfo>()
        private val tries = HashMap<String, Int>()
        private var resolving: NsdManager.ResolveListener? = null

        /** Whom the others know about. */
        private val told = HashSet<String>()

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
            if (resolving != null) giveUpResolver()
            resolving = null
            told.forEach(lost)
            told.clear()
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
            tries.remove(name)
            val watch = watches.remove(name)
            if (watch != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) unwatch(watch)
            if (told.remove(name)) lost(name)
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

        @Suppress("DEPRECATION")
        private fun resolveNext() {
            if (resolving != null) return
            val service = waiting.firstOrNull() ?: return
            val listener = object : NsdManager.ResolveListener {
                override fun onServiceResolved(info: NsdServiceInfo) = here {
                    if (resolving !== this) return@here
                    // It can have been taken back meanwhile.
                    if (waiting.remove(service)) tell(service.serviceName, listOfNotNull(info.host), info.port)
                    next()
                }

                override fun onResolveFailed(info: NsdServiceInfo, error: Int) = here {
                    if (resolving === this) again(service)
                }
            }
            resolving = listener
            handler.postDelayed({
                if (search === this && resolving === listener) {
                    if (giveUpResolver()) again(service) else waiting.clear()
                }
            }, RESOLVE)
            try {
                resolver.resolveService(service, listener)
            } catch (_: RuntimeException) {
                again(service)
            }
        }

        /** The others get their turn before this one is tried again. */
        private fun again(service: NsdServiceInfo) {
            val name = service.serviceName
            val count = tries.merge(name, 1, Int::plus) ?: 1
            if (waiting.remove(service) && count < MOST_TRIES) waiting += service
            handler.postDelayed({ if (search === this) next() }, PAUSE)
        }

        private fun next() {
            resolving = null
            resolveNext()
        }

        private fun tell(name: String, addresses: List<InetAddress>, port: Int) {
            told += name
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
        const val MOST_TRIES = 3
        const val MOST_RESOLVERS = 20

        // In milliseconds.
        const val CHOICE = 1_000L
        const val RESOLVE = 5_000L
        const val PAUSE = 500L
        val FINE = listOf(
            NetworkCapabilities.TRANSPORT_WIFI,
            NetworkCapabilities.TRANSPORT_ETHERNET,
            NetworkCapabilities.TRANSPORT_VPN,
        )
    }
}
