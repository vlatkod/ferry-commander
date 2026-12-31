// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import freight.core.ConnectionEnd
import freight.core.ConnectionState
import freight.core.KeyProblem
import freight.core.KnownMac
import freight.core.MacCopy
import freight.core.PairingProblem
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Where a Mac waits for this phone: what a code says, or an address that was typed. */
interface MacTarget {
    /** A code proves which Mac it is. With an address, only the person can compare that. */
    val isCode: Boolean
}

/** Both screens show the same digits now. */
interface MacQuestion {
    val digits: String

    fun equal()

    fun decline()

    /** Returns once both persons have answered. The Mac is known then. Throws a [PairingProblem]. */
    fun wait(): KnownMac
}

/** What the core and Android do for the Macs. Every call can take seconds, except for reading. */
interface MacCore {
    fun all(): List<KnownMac>
    fun readCode(text: String): MacTarget?
    fun readAddress(text: String): MacTarget?
    fun openPairing()
    fun closePairing()

    /** Asks the Mac. **Only after the person has agreed to give it access.** Throws a [PairingProblem]. */
    fun pair(target: MacTarget): MacQuestion

    /** Whether the list of Macs is on the screen. Throws a [KeyProblem]. */
    fun look(isShown: Boolean)

    /** Whether to use the network where the Macs are, even if Android prefers another one. */
    fun useNetwork(isOn: Boolean)

    /** Whether to listen for announcements in that network. */
    fun listen(isOn: Boolean)

    /** Throws a [KeyProblem]. */
    fun connect(mac: String)
    fun disconnect(mac: String)
    fun disconnectAll()

    /** Returns `false` if it would be known again after the next start. */
    fun remove(mac: String): Boolean

    /** The person shares something else now. */
    fun accessChanged()

    /** Macs call this phone like this now. */
    fun rename(name: String)
}

/** What the core reports, on any thread. */
interface MacEvents {
    fun nearby(mac: String, isNearby: Boolean)
    fun show(mac: String, state: ConnectionState)
    fun copying(mac: String, copy: MacCopy?)
}

/** Shows a connection while the app isn't on the screen. Used only on the main thread. */
interface ConnectionSign {
    /** Whether the person would see it now. They can turn off notifications at any time. */
    val isVisible: Boolean

    /** Shows it, or shows it again. Returns `false` if Android doesn't allow that. */
    fun show(): Boolean
}

/** Which Mac the person was connected to, also after the app was ended. */
interface LastMac {
    var lastMac: String?
}

/** A Mac in the list. */
data class MacRow(
    val id: String,
    val name: String,
    val isNearby: Boolean,
    val state: ConnectionState?,
    /** What it copies, or has copied last. If the connection is lost, it is what has to go on. */
    val copy: MacCopy? = null,
) {
    /** The person wants to be connected with it. */
    val isWanted: Boolean get() = state is ConnectionState.Looking || state == ConnectionState.Connected
    val isCopying: Boolean get() = isWanted && copy?.isComplete == false
}

/** The page that adds a Mac. */
sealed interface Adding {
    data object Scan : Adding
    data object Type : Adding

    /** Whether this Mac may have access. Nothing was sent yet. */
    data class Agree(val target: MacTarget) : Adding
    data object Asking : Adding

    /** The person has to compare the digits. */
    data class Compare(val digits: String) : Adding

    /** Now the person on the Mac has to answer. */
    data class Waiting(val digits: String) : Adding
    data class Failed(val problem: PairingProblem, val isCode: Boolean) : Adding
}

/** Said once, on whatever page the person is. */
sealed interface MacNews {
    data class Added(val name: String) : MacNews
    data class Removed(val name: String) : MacNews
    data class NotRemoved(val name: String) : MacNews
    data object NoKey : MacNews

    /** The connection to this Mac has ended, and not because the person wanted that. */
    data class Ended(val mac: MacRow, val hasLeft: Boolean = false) : MacNews
}

/**
 * The Macs on the screen, and adding one. It belongs to the whole app, so that turning the phone
 * changes nothing. Used only on the main thread.
 *
 * @param sign without it, connections end when the person leaves the app
 * @param core made in the background, because it reads files
 */
class MacList(
    private val scope: CoroutineScope,
    private val background: CoroutineDispatcher,
    private val sign: ConnectionSign,
    private val memory: LastMac,
    core: (MacEvents) -> MacCore,
) : MacEvents {
    /** Nothing until the list was read. */
    var macs by mutableStateOf<List<MacRow>?>(null)
        private set
    var adding by mutableStateOf<Adding?>(null)
        private set

    // Several can come at once, such as when two connections end.
    private var allNews by mutableStateOf(emptyList<MacNews>())

    /** What has to be said next. */
    val news: MacNews? get() = allNews.firstOrNull()

    /** The Mac whose connection is on the screen. */
    var opened by mutableStateOf<String?>(null)
        private set

    /** The Mac that the person wants to disconnect in the middle of a copy. It asks first. */
    var leaving by mutableStateOf<String?>(null)

    // The question came from the notification, which is about all Macs.
    private var leavesAll = false

    private val core by lazy { core(this) }

    // One call after the other. Saying goodbye to a Mac takes long, and must not hold up a new code.
    private val connections = background.limitedParallelism(1)
    private val pairing = background.limitedParallelism(1)

    private var isShown = false
    private var isInFront = false
    private var isSigned = false
    private var attempt = 0
    private var isCode = true
    private var question: MacQuestion? = null

    // The attempt that ended because the person has left the app, and not because they wanted that.
    private var left: Int? = null

    // The connections that end because the person has left the app, without a sign for them.
    private var leftWith = emptySet<String>()

    // What the core was asked for the last time. Used only where the connections are.
    private var uses = false
    private var looks = false
    private var listens = false

    init {
        scope.launch { reload() }
    }

    private suspend fun reload() {
        val known = withContext(connections) { core.all() }
        val before = macs.orEmpty().associateBy { it.id }
        // The newest first.
        macs = known.reversed().map { mac ->
            before[mac.id]?.copy(name = mac.name) ?: MacRow(mac.id, mac.name, isNearby = false, state = null)
        }
        update()
    }

    private fun change(mac: String, how: (MacRow) -> MacRow) {
        macs = macs?.map { if (it.id == mac) how(it) else it }
        update()
    }

    // The app and its screens

    /** The list is on the screen, or isn't any more. */
    fun shown(isShown: Boolean) {
        this.isShown = isShown
        update()
    }

    /**
     * The app is on the screen, or isn't any more. Then connections end if nothing would show them:
     * nobody may be connected without knowing it.
     */
    fun inFront(isInFront: Boolean) {
        this.isInFront = isInFront
        if (!isInFront) {
            when (adding) {
                // Nobody can compare the digits now, or say no.
                Adding.Asking, is Adding.Compare, is Adding.Waiting -> {
                    left = attempt
                    stop()
                    adding = Adding.Failed(PairingProblem.Cancelled(), isCode)
                    scope.launch(pairing) { core.closePairing() }
                }
                // Nothing was sent yet.
                Adding.Scan, Adding.Type, is Adding.Agree, is Adding.Failed, null -> {}
            }
            if (!isSigned || !sign.isVisible) leaveApp()
        }
        update()
    }

    /** Whether the sign is there. Android can also take it away. */
    fun signed(isSigned: Boolean) {
        this.isSigned = isSigned
        if (!isSigned && !isInFront) leaveApp()
        update()
    }

    /** The person has turned off notifications while the app isn't on the screen, for example. */
    fun signChanged() {
        if (!isInFront && !sign.isVisible) leaveApp()
    }

    private fun leaveApp() {
        leftWith = macs.orEmpty().filter { it.isWanted }.mapTo(HashSet()) { it.id }
        disconnectAll()
    }

    /** The person has allowed notifications, for example. */
    fun signAgain() {
        if (macs.orEmpty().any { it.isWanted }) isSigned = sign.show()
    }

    private fun update() {
        val wanted = macs.orEmpty().filter { it.isWanted }
        val hasMacs = !macs.isNullOrEmpty()
        val isLooking = isInFront && isShown && hasMacs
        // While nobody looks and all are connected, there is nothing to find.
        val isSearching = wanted.any { isInFront || it.state != ConnectionState.Connected }
        val isListening = hasMacs && (isLooking || (isInFront || isSigned) && isSearching)
        val isUsing = isListening || isSigned && wanted.isNotEmpty() || isInFront && adding != null
        scope.launch(connections) {
            if (isUsing && !uses) {
                uses = true
                core.useNetwork(true)
            }
            if (looks != isLooking) {
                try {
                    core.look(isLooking)
                    looks = isLooking
                } catch (_: KeyProblem) {
                    say(MacNews.NoKey)
                }
            }
            if (listens != isListening) {
                listens = isListening
                core.listen(isListening)
            }
            if (!isUsing && uses) {
                uses = false
                core.useNetwork(false)
            }
        }
    }

    /** The connected Macs look again at what they can see. */
    fun accessChanged() {
        scope.launch(connections) { core.accessChanged() }
    }

    /** Macs call this phone like this now. Those that are connected learn it at once. */
    fun rename(name: String) {
        scope.launch(connections) { core.rename(name) }
    }

    private fun say(news: MacNews) {
        scope.launch { tell(news) }
    }

    private fun tell(news: MacNews) {
        if (news !in allNews) allNews += news
    }

    fun wasSaid(news: MacNews) {
        allNews -= news
    }

    /** Says why a connection has ended, unless the person sees it anyway. */
    private fun tellEnd(row: MacRow, why: ConnectionEnd) {
        val hasLeft = row.id in leftWith
        leftWith -= row.id
        if (!row.isWanted || (why == ConnectionEnd.HERE && !hasLeft)) return
        // The list and the page of the connection say it themselves, but not that the person has left.
        if (!hasLeft && isInFront && (isShown || opened == row.id)) return
        tell(MacNews.Ended(row.copy(state = ConnectionState.Ended(why)), hasLeft && why == ConnectionEnd.HERE))
    }

    // Connections

    /** Whether the person would see that they are connected. */
    val isSeen: Boolean get() = isInFront || sign.isVisible

    /** Returns `false` if nothing would show the connection. Then the person has to open the app first. */
    fun connect(mac: String): Boolean {
        // The core says nothing if nothing changes.
        if (macs.orEmpty().any { it.id == mac && it.isWanted }) return true
        // Only while the app is on the screen, or after a tap on its button, does Android allow this.
        isSigned = isSeen && sign.show()
        if (!isSigned && !isInFront) return false
        memory.lastMac = mac
        change(mac) { it.copy(state = ConnectionState.Looking(again = false, trouble = null), copy = null) }
        // It is out of date now.
        allNews = allNews.filterNot { it is MacNews.Ended && it.mac.id == mac }
        leftWith -= mac
        opened = mac
        scope.launch(connections) {
            try {
                core.connect(mac)
            } catch (_: KeyProblem) {
                show(mac, ConnectionState.Ended(ConnectionEnd.KEY))
            }
        }
        return true
    }

    /** The one that the person has used last. Without one, the one that was added last. */
    fun last(): MacRow? = macs.orEmpty().let { macs -> macs.find { it.id == memory.lastMac } ?: macs.firstOrNull() }

    fun disconnect(mac: String) {
        if (leaving == mac) leaving = null
        scope.launch(connections) { core.disconnect(mac) }
    }

    /** Disconnects, but asks first if something is being copied. */
    fun leave(mac: String) {
        if (macs.orEmpty().any { it.id == mac && it.isCopying }) {
            leavesAll = false
            leaving = mac
        } else {
            disconnect(mac)
        }
    }

    /** The person doesn't mind that the copy waits. */
    fun leaveAnyway() {
        val mac = leaving ?: return
        leaving = null
        if (leavesAll) disconnectAll() else disconnect(mac)
    }

    /** The same for all, from the notification. */
    fun leaveAll() {
        val copying = macs.orEmpty().find { it.isCopying }
        if (copying == null) disconnectAll() else {
            opened = copying.id
            leavesAll = true
            leaving = copying.id
        }
    }

    fun disconnectAll() {
        if (macs.orEmpty().any { it.isWanted }) scope.launch(connections) { core.disconnectAll() }
    }

    /** Shows the connection to this Mac, or none. */
    fun open(mac: String?) {
        opened = mac
    }

    fun remove(mac: MacRow) {
        scope.launch {
            val isGone = withContext(connections) { core.remove(mac.id) }
            if (isGone && memory.lastMac == mac.id) memory.lastMac = null
            tell(if (isGone) MacNews.Removed(mac.name) else MacNews.NotRemoved(mac.name))
            reload()
        }
    }

    override fun nearby(mac: String, isNearby: Boolean) {
        scope.launch { change(mac) { it.copy(isNearby = isNearby) } }
    }

    override fun show(mac: String, state: ConnectionState) {
        // What the Mac has said before belongs to the connection before.
        synchronized(copies) { copies.remove(mac) }
        scope.launch {
            val before = macs.orEmpty().find { it.id == mac }
            // What was interrupted goes on once the Mac is there again, and the Mac says so.
            change(mac) { row -> row.copy(state = state, copy = row.copy.takeIf { row.isCopying && state is ConnectionState.Looking }) }
            if (state is ConnectionState.Ended) {
                if (before != null) tellEnd(before, state.why)
                if (leaving == mac) leaving = null
                if (opened == mac && state.why == ConnectionEnd.HERE) opened = null
            }
        }
    }

    // A Mac can say it as often as it likes. That must not keep the main thread busy.
    private val copies = HashMap<String, MacCopy?>()
    private var isTaking = false

    override fun copying(mac: String, copy: MacCopy?) {
        synchronized(copies) {
            copies[mac] = copy
            if (isTaking) return
            isTaking = true
        }
        scope.launch {
            while (true) {
                val now = synchronized(copies) {
                    if (copies.isEmpty()) isTaking = false
                    HashMap(copies).also { copies.clear() }
                }
                if (now.isEmpty()) break
                macs = macs?.map {
                    if (it.id in now && it.state == ConnectionState.Connected) it.copy(copy = now[it.id]) else it
                }
                if (macs.orEmpty().none { it.id == leaving && it.isCopying }) leaving = null
                delay(PACE)
            }
        }
    }

    // Adding a Mac

    /** The person wants to add a Mac, or to try again. */
    fun add(withCode: Boolean = true) {
        stop()
        adding = if (withCode) Adding.Scan else Adding.Type
        update()
        scope.launch(pairing) { core.openPairing() }
    }

    /** Leaves adding a Mac, whatever is going on. */
    fun close() {
        stop()
        adding = null
        update()
        scope.launch(pairing) { core.closePairing() }
    }

    fun back() = when (val now = adding) {
        Adding.Type -> adding = Adding.Scan
        is Adding.Agree -> adding = if (now.target.isCode) Adding.Scan else Adding.Type
        else -> close()
    }

    /** The answer to an earlier attempt must not show up any more. */
    private fun stop() {
        attempt += 1
        question = null
    }

    fun type() {
        adding = Adding.Type
    }

    /** Everything that the camera finds, on any thread. Returns whether it is one of our codes. */
    fun scanned(text: String): Boolean {
        val target = core.readCode(text) ?: return false
        scope.launch { if (adding == Adding.Scan) adding = Adding.Agree(target) }
        return true
    }

    /** Returns `false` if this isn't an address. */
    fun typed(text: String): Boolean {
        val target = core.readAddress(plainDigits(text)) ?: return false
        if (adding == Adding.Type) adding = Adding.Agree(target)
        return true
    }

    /** The person gives the Mac access. Only from here on does it get to know the phone. */
    fun agree() {
        val target = (adding as? Adding.Agree)?.target ?: return
        val mine = attempt
        isCode = target.isCode
        adding = Adding.Asking
        // Never cancelled: once both have agreed, the core saves the Mac, whatever happens here.
        scope.launch {
            try {
                // After the screen was opened for the core too.
                withContext(pairing) {}
                val asked = withContext(background) { core.pair(target) }
                if (mine != attempt) return@launch
                question = asked
                if (target.isCode) {
                    adding = Adding.Waiting(asked.digits)
                    // The code has proved which Mac it is, and the person has agreed to it.
                    launch(pairing) { asked.equal() }
                } else {
                    adding = Adding.Compare(asked.digits)
                }
                val mac = withContext(background) { asked.wait() }
                if (mine == attempt || mine == left) added(mac, mine) else unwanted(mac)
            } catch (problem: PairingProblem) {
                if (mine == attempt) {
                    question = null
                    adding = Adding.Failed(problem, target.isCode)
                }
            }
        }
    }

    /** Whether the person says that the digits are the same. */
    fun compared(areEqual: Boolean) {
        val compare = adding as? Adding.Compare ?: return
        val asked = question ?: return
        if (!areEqual) {
            scope.launch(pairing) { asked.decline() }
            close()
            return
        }
        adding = Adding.Waiting(compare.digits)
        scope.launch(pairing) { asked.equal() }
    }

    private suspend fun added(mac: KnownMac, mine: Int) {
        // If the person has left the app at the last moment, the page says that nothing was added.
        // If they do something else by now, it stays as it is.
        val isLast = mine == attempt || mine + 1 == attempt && adding is Adding.Failed
        if (isLast) close()
        tell(MacNews.Added(mac.name))
        reload()
        // Nothing would show the connection otherwise.
        if (isLast && isInFront) connect(mac.id)
    }

    /** The person has ended it at the last moment, but the Mac was saved already. */
    private suspend fun unwanted(mac: KnownMac) {
        val wasKnown = macs.orEmpty().any { it.id == mac.id }
        if (!wasKnown) withContext(connections) { core.remove(mac.id) }
        reload()
    }

    private companion object {
        const val PACE = 200L
    }
}

/** Arabic and Japanese keyboards also type other digits, and wide points and colons. */
internal fun plainDigits(text: String): String = text.map { letter ->
    when {
        letter.isDigit() -> '0' + letter.digitToInt()
        letter == '\uFF1A' -> ':'
        letter == '\uFF0E' || letter == '\u3002' || letter == '\u066B' -> '.'
        else -> letter
    }
}.joinToString("")
