// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import freight.core.ConnectionEnd
import freight.core.ConnectionState
import freight.core.KnownMac
import freight.core.MacCopy
import freight.core.PairingProblem
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob

/** Macs that are only in the memory. */
class FakeMacs(@Volatile private var known: List<KnownMac> = emptyList(), sign: ConnectionSign = NoSign) {
    private class NoMemory : LastMac {
        override var lastMac: String? = null
    }

    private object NoSign : ConnectionSign {
        override val isVisible = true
        override fun show() = true
    }

    private class Target(override val isCode: Boolean) : MacTarget

    val calls = ConcurrentLinkedQueue<String>()

    /** Whether the list was on the screen, each time that this changed. */
    val looks = ConcurrentLinkedQueue<Boolean>()
    val answers = LinkedBlockingQueue<Result<KnownMac>>()
    @Volatile var problem: PairingProblem? = null
    private lateinit var events: MacEvents

    val list = MacList(CoroutineScope(Dispatchers.Main + SupervisorJob()), Dispatchers.IO, sign, NoMemory()) {
        events = it
        Core()
    }

    fun nearby(mac: String, isNearby: Boolean) = events.nearby(mac, isNearby)
    fun show(mac: String, state: ConnectionState) = events.show(mac, state)
    fun copying(mac: String, copy: MacCopy?) = events.copying(mac, copy)

    private inner class Core : MacCore {
        override fun all() = known
        override fun readCode(text: String): MacTarget? = if (text == "code") Target(isCode = true) else null
        override fun readAddress(text: String): MacTarget? = if (text == "192.168.1.20:50123") Target(isCode = false) else null
        override fun openPairing() = Unit
        override fun closePairing() = Unit

        override fun pair(target: MacTarget): MacQuestion {
            calls += "pair"
            problem?.let { throw it }
            return object : MacQuestion {
                override val digits = "123456"

                override fun equal() {
                    calls += "equal"
                }

                override fun decline() {
                    calls += "decline"
                }

                override fun wait(): KnownMac {
                    val answer = answers.poll(120, TimeUnit.SECONDS) ?: Result.failure(PairingProblem.Lost())
                    return answer.getOrThrow().also { known = known + it }
                }
            }
        }

        override fun look(isShown: Boolean) {
            looks += isShown
        }
        override fun useNetwork(isOn: Boolean) = Unit
        override fun listen(isOn: Boolean) = Unit

        override fun connect(mac: String) {
            calls += "connect $mac"
        }

        override fun disconnect(mac: String) = show(mac, ConnectionState.Ended(ConnectionEnd.HERE))
        override fun disconnectAll() = known.forEach { disconnect(it.id) }

        override fun remove(mac: String): Boolean {
            known = known.filter { it.id != mac }
            return true
        }

        override fun accessChanged() = Unit
        override fun rename(name: String) {
            calls += "rename $name"
        }
    }
}

/** Notifications are allowed. */
object Notified : NotificationAccess {
    override val isAllowed = true
    override fun askOnce() = Unit
    override fun ask() = Unit
}
