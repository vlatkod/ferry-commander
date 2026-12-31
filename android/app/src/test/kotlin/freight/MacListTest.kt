// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import freight.core.ConnectionEnd
import freight.core.ConnectionState
import freight.core.KeyProblem
import freight.core.KnownMac
import freight.core.MacCopy
import freight.core.PairingProblem
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.Executors
import java.util.concurrent.SynchronousQueue
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MacListTest {
    private data class Target(override val isCode: Boolean) : MacTarget

    private class FakeCore(val events: MacEvents) : MacCore {
        val calls = ConcurrentLinkedQueue<String>()
        @Volatile var known = listOf<KnownMac>()
        @Volatile var problem: PairingProblem? = null
        @Volatile var keyProblem: KeyProblem? = null

        /** What the person on the Mac says. Nothing means that this never happens. */
        val answers = SynchronousQueue<Result<KnownMac>>()

        /** With this, asking the Mac takes until the test goes on. */
        @Volatile var gate: SynchronousQueue<Unit>? = null

        private fun note(call: String) {
            calls += call
        }

        /** How often the list was read. */
        @Volatile var reads = 0

        override fun all() = known.also { reads += 1 }
        override fun readCode(text: String) = if (text == "code") Target(isCode = true) else null
        override fun readAddress(text: String) = if (text == "address") Target(isCode = false) else null
        override fun openPairing() = note("open")
        override fun closePairing() = note("close")

        override fun pair(target: MacTarget): MacQuestion {
            note("pair")
            gate?.take()
            problem?.let { throw it }
            return object : MacQuestion {
                override val digits = "123456"
                override fun equal() = note("equal")
                override fun decline() = note("decline")
                override fun wait(): KnownMac {
                    val mac = (answers.poll(5, TimeUnit.SECONDS) ?: Result.failure(PairingProblem.Lost())).getOrThrow()
                    known = known + mac
                    return mac
                }
            }
        }

        override fun look(isShown: Boolean) {
            keyProblem?.let { throw it }
            note("look $isShown")
        }

        override fun useNetwork(isOn: Boolean) = note("use $isOn")
        override fun listen(isOn: Boolean) = note("listen $isOn")

        override fun connect(mac: String) {
            keyProblem?.let { throw it }
            note("connect $mac")
        }

        override fun disconnect(mac: String) {
            note("disconnect $mac")
            events.show(mac, ConnectionState.Ended(ConnectionEnd.HERE))
        }

        override fun disconnectAll() = note("disconnect all")

        override fun remove(mac: String): Boolean {
            note("remove $mac")
            known = known.filter { it.id != mac }
            return true
        }

        override fun accessChanged() = note("access")
        override fun rename(name: String) = note("rename $name")
    }

    private class FakeSign : ConnectionSign {
        @Volatile override var isVisible = true
        @Volatile var isAllowed = true
        @Volatile var shown = 0

        override fun show(): Boolean {
            shown += 1
            return isAllowed
        }
    }

    private val sign = FakeSign()
    private val memory = object : LastMac {
        override var lastMac: String? = null
    }
    private val main = Executors.newSingleThreadExecutor().asCoroutineDispatcher()
    private val scope = CoroutineScope(main + SupervisorJob())
    private val studio = KnownMac("1", "Studio")
    private val air = KnownMac("2", "Air")

    @After
    fun end() {
        scope.cancel()
        main.close()
    }

    private fun test(vararg known: KnownMac, run: suspend (MacList, FakeCore) -> Unit) = runBlocking {
        withContext(main) {
            lateinit var core: FakeCore
            val list = MacList(scope, Dispatchers.IO, sign, memory) { events -> FakeCore(events).also { core = it; it.known = known.toList() } }
            until { list.macs != null }
            run(list, core)
        }
    }

    private suspend fun until(what: () -> Boolean) = withTimeout(5_000) { while (!what()) delay(5) }
    private suspend fun FakeCore.did(vararg wanted: String) {
        withTimeout(5_000) { while (calls.toList() != wanted.toList()) delay(5) }
        calls.clear()
    }

    /** Nothing happens in a moment. */
    private suspend fun FakeCore.didNothing() {
        delay(50)
        assertEquals(emptyList<String>(), calls.toList())
    }

    private suspend fun agreeTo(list: MacList, text: String) {
        if (text == "code") {
            list.add()
            assertTrue(list.scanned(text))
        } else {
            list.add(withCode = false)
            assertTrue(list.typed(text))
        }
        until { list.adding is Adding.Agree }
    }

    @Test
    fun theNewestComesFirst() = test(studio, air) { list, core ->
        assertEquals(listOf("Air", "Studio"), list.macs?.map { it.name })
        core.events.nearby("1", true)
        until { list.macs?.last()?.isNearby == true }
        assertEquals(false, list.macs?.first()?.isNearby)
    }

    @Test
    fun aCodeIsAcceptedOnlyAfterThePersonHasAgreed() = test { list, core ->
        list.inFront(true)
        list.add()
        // Side by side, so either can be first.
        until { core.calls.toList().sorted() == listOf("open", "use true") }
        core.calls.clear()
        assertFalse("a code of somebody else", list.scanned("https://example.org"))
        assertEquals(Adding.Scan, list.adding)
        list.scanned("code")
        until { list.adding is Adding.Agree }
        core.didNothing()

        list.agree()
        until { list.adding == Adding.Waiting("123456") }
        // No question here: the code has proved which Mac it is.
        core.did("pair", "equal")
        core.answers.put(Result.success(studio))
        until { list.adding == null }
        assertEquals(MacNews.Added("Studio"), list.news)
        // It is connected at once.
        until { "connect 1" in core.calls }
        until { list.macs?.single()?.isWanted == true }
    }

    @Test
    fun withAnAddressThePersonHasToCompare() = test { list, core ->
        agreeTo(list, "address")
        list.agree()
        until { list.adding == Adding.Compare("123456") }
        core.did("open", "pair")
        core.didNothing()
        list.compared(true)
        core.did("equal")
        assertEquals(Adding.Waiting("123456"), list.adding)
        core.answers.put(Result.success(studio))
        until { list.macs?.size == 1 }

        agreeTo(list, "address")
        list.agree()
        until { list.adding is Adding.Compare }
        core.calls.clear()
        list.compared(false)
        core.did("decline", "close")
        assertNull(list.adding)
    }

    @Test
    fun leavingEndsItAndALateAnswerIsIgnored() = test { list, core ->
        val gate = SynchronousQueue<Unit>().also { core.gate = it }
        agreeTo(list, "code")
        list.agree()
        core.did("open", "pair")
        list.close()
        core.did("close")
        gate.put(Unit)
        // It never says that the digits are equal.
        core.didNothing()
        assertNull(list.adding)

        // The same with a new attempt right after it.
        agreeTo(list, "code")
        list.agree()
        core.did("open", "pair")
        list.add()
        core.did("open")
        gate.put(Unit)
        core.didNothing()
        assertEquals(Adding.Scan, list.adding)
    }

    @Test
    fun aFailureSaysWhyAndHowItWasTried() = test { list, core ->
        for (way in listOf("code", "address")) {
            core.problem = PairingProblem.Blocked()
            agreeTo(list, way)
            list.agree()
            until { list.adding is Adding.Failed }
            val failed = list.adding as Adding.Failed
            assertTrue(failed.problem is PairingProblem.Blocked)
            assertEquals(way == "code", failed.isCode)
        }
        core.problem = null
        agreeTo(list, "code")
        list.agree()
        until { list.adding is Adding.Waiting }
        core.answers.put(Result.failure(PairingProblem.Declined()))
        until { (list.adding as? Adding.Failed)?.problem is PairingProblem.Declined }
    }

    @Test
    fun backGoesOneStep() = test { list, _ ->
        list.add()
        list.type()
        list.typed("address")
        list.back()
        assertEquals(Adding.Type, list.adding)
        assertFalse(list.typed("nonsense"))
        list.back()
        assertEquals(Adding.Scan, list.adding)
        list.back()
        assertNull(list.adding)
        // The camera can still find something for a moment.
        list.scanned("code")
        delay(50)
        assertNull(list.adding)
    }

    @Test
    fun itSearchesOnlyWhileTheListOrAConnectionNeedsIt() = test(studio) { list, core ->
        list.shown(true)
        core.didNothing()
        list.inFront(true)
        core.did("use true", "look true", "listen true")
        list.shown(false)
        core.did("look false", "listen false", "use false")
        list.shown(true)
        list.connect("1")
        core.did("use true", "look true", "listen true", "connect 1")
        list.shown(false)
        core.did("look false")
        // The person has turned off notifications and leaves the app. Nothing would show it then.
        sign.isVisible = false
        list.inFront(false)
        core.did("disconnect all")
        core.events.show("1", ConnectionState.Ended(ConnectionEnd.HERE))
        core.did("listen false", "use false")
    }

    private suspend fun connect(list: MacList, core: FakeCore) {
        list.inFront(true)
        list.connect("1")
        core.events.show("1", ConnectionState.Connected)
        until { list.macs?.first { it.id == "1" }?.state == ConnectionState.Connected }
        until { core.calls.size == 3 }
        core.calls.clear()
    }

    /** The button in the quick settings can be tapped while the app isn't on the screen. */
    @Test
    fun outsideTheAppItConnectsOnlyIfThatIsSeen() = test(studio, air) { list, core ->
        assertEquals("the one that was added last", "2", list.last()?.id)
        sign.isVisible = false
        assertFalse(list.connect("1"))
        assertEquals(TileStep.Open(Wish.Connect), tileStep(list, FileAccess.AllFiles))
        sign.isVisible = true
        sign.isAllowed = false
        assertFalse(list.connect("1"))
        core.didNothing()
        assertTrue(list.macs!!.none { it.isWanted })
        assertNull(memory.lastMac)
        sign.isAllowed = true
        assertTrue(list.connect("1"))
        until { "connect 1" in core.calls }
        assertEquals("1", list.last()?.id)
        until { list.macs?.any { it.isWanted } == true }
        assertEquals(TileStep.Disconnect, tileStep(list, FileAccess.AllFiles))
        core.events.show("1", ConnectionState.Connected)
        core.events.copying("1", copy(2))
        until { list.macs!!.any { it.isCopying } }
        assertEquals(TileStep.Open(Wish.Stop), tileStep(list, FileAccess.AllFiles))
        core.events.show("1", ConnectionState.Ended(ConnectionEnd.HERE))
        until { list.macs!!.none { it.isWanted } }
        assertEquals(TileStep.Connect("1"), tileStep(list, FileAccess.Photos))
        assertEquals(TileStep.Open(Wish.Access), tileStep(list, FileAccess.Nothing))
        assertEquals("1", memory.lastMac)
        list.remove(list.last()!!)
        until { list.macs?.size == 1 }
        assertEquals(TileStep.Connect("2"), tileStep(list, FileAccess.AllFiles))
        until { memory.lastMac == null }
        list.remove(list.last()!!)
        until { list.macs?.isEmpty() == true }
        assertEquals(TileStep.Open(Wish.Add), tileStep(list, FileAccess.AllFiles))
    }

    private fun copy(done: Int, isComplete: Boolean = false) =
        MacCopy(true, "a.jpg", done.toULong(), 5uL, done.toULong() * 10uL, 50uL, 7uL, isComplete)

    @Test
    fun aConnectionStaysAsLongAsSomethingShowsIt() = test(studio) { list, core ->
        connect(list, core)
        assertEquals("the connection is on the screen", "1", list.opened)
        assertEquals(1, sign.shown)
        list.signed(true)
        list.inFront(false)
        // There is nothing to find now, but the network is still needed.
        core.did("listen false")
        core.events.show("1", ConnectionState.Looking(again = true, trouble = null))
        core.did("listen true")
        core.events.show("1", ConnectionState.Connected)
        core.did("listen false")
        // Android has ended the service.
        list.signed(false)
        until { "disconnect all" in core.calls }
    }

    @Test
    fun turningOffNotificationsEndsWhatNobodySees() = test(studio) { list, core ->
        connect(list, core)
        list.signed(true)
        sign.isVisible = false
        list.signChanged()
        core.didNothing()
        sign.isVisible = true
        list.inFront(false)
        core.did("listen false")
        sign.isVisible = false
        list.signChanged()
        core.did("disconnect all")
    }

    @Test
    fun aSignThatAndroidRefusesEndsTheConnectionOutsideTheApp() = test(studio) { list, core ->
        sign.isAllowed = false
        connect(list, core)
        list.inFront(false)
        until { "disconnect all" in core.calls }
    }

    @Test
    fun whatIsCopiedIsShownUntilItIsOver() = test(studio) { list, core ->
        connect(list, core)
        val row = { list.macs!!.single() }
        // A Mac can say it as often as it likes, and only the last one counts.
        for (number in 0..10_000) core.events.copying("1", copy(number % 5))
        core.events.copying("1", copy(2))
        until { row().copy == copy(2) }
        assertTrue(row().isCopying)
        core.events.copying("nobody", copy(3))

        // The connection is lost, and the copy waits.
        core.events.show("1", ConnectionState.Looking(again = true, trouble = null))
        until { row().state is ConnectionState.Looking }
        assertEquals(copy(2), row().copy)
        assertTrue(row().isCopying)
        // What comes late says nothing any more.
        core.events.copying("1", copy(3))
        delay(300)
        assertEquals(copy(2), row().copy)
        core.events.show("1", ConnectionState.Connected)
        until { row().copy == null }
        core.events.copying("1", copy(5, isComplete = true))
        until { row().copy != null }
        assertFalse(row().isCopying)
        core.events.show("1", ConnectionState.Ended(ConnectionEnd.ON_THE_MAC))
        until { row().copy == null }
    }

    /** The connection is back so soon that what the Mac said before wasn't shown yet. */
    @Test
    fun aNewConnectionDoesNotShowWhatWasCopiedBefore() = test(studio) { list, core ->
        connect(list, core)
        core.events.copying("1", copy(1))
        until { list.macs!!.single().copy == copy(1) }
        core.events.copying("1", copy(2))
        core.events.show("1", ConnectionState.Looking(again = true, trouble = null))
        core.events.show("1", ConnectionState.Connected)
        delay(500)
        assertNull(list.macs!!.single().copy)
    }

    @Test
    fun stopInTheNotificationIsForAllMacs() = test(studio, air) { list, core ->
        connect(list, core)
        list.connect("2")
        core.events.copying("1", copy(2))
        until { list.macs!!.first { it.id == "1" }.isCopying }
        core.calls.clear()
        list.leaveAll()
        list.leaveAnyway()
        until { "disconnect all" in core.calls }
        core.calls.clear()
        // In the app, it is only this one.
        list.leave("1")
        assertEquals("1", list.leaving)
        list.leaveAnyway()
        until { "disconnect 1" in core.calls }
        assertFalse("disconnect all" in core.calls)
    }

    @Test
    fun disconnectingDuringACopyIsAskedAbout() = test(studio) { list, core ->
        connect(list, core)
        core.events.copying("1", copy(2))
        until { list.macs!!.single().isCopying }
        list.open(null)
        list.leaveAll()
        assertEquals("1", list.leaving)
        assertEquals("1", list.opened)
        core.didNothing()
        // It is done before the person answers.
        core.events.copying("1", copy(5, isComplete = true))
        until { list.leaving == null }
        list.leave("1")
        until { "disconnect 1" in core.calls && list.opened == null }
    }

    /** Android could prefer mobile data, and no Mac is there. */
    @Test
    fun addingAMacUsesTheRightNetwork() = test(studio) { list, core ->
        list.inFront(true)
        list.shown(true)
        core.did("use true", "look true", "listen true")
        list.add()
        list.shown(false)
        until { core.calls.size == 3 }
        core.calls.toList().sorted().let { assertEquals(listOf("listen false", "look false", "open"), it) }
        core.calls.clear()
        list.close()
        until { "use false" in core.calls }
    }

    @Test
    fun aMacThatIsConnectedAlreadyIsNotConnectedAgain() = test(studio) { list, core ->
        list.inFront(true)
        list.connect("1")
        until { "connect 1" in core.calls }
        core.events.show("1", ConnectionState.Connected)
        until { list.macs?.single()?.state == ConnectionState.Connected }
        core.calls.clear()
        agreeTo(list, "code")
        list.agree()
        until { list.adding is Adding.Waiting }
        core.known = emptyList()
        core.answers.put(Result.success(studio))
        until { list.adding == null && list.news != null }
        delay(50)
        assertFalse("connect 1" in core.calls)
        assertEquals(ConnectionState.Connected, list.macs?.single()?.state)
    }

    /** Both have agreed, and the core saves the Mac, whatever the person does at that moment. */
    @Test
    fun aMacThatIsAddedAtTheLastMomentIsNeverHidden() = test(air) { list, core ->
        list.inFront(true)
        // The person doesn't want it any more.
        agreeTo(list, "code")
        list.agree()
        until { list.adding is Adding.Waiting }
        list.close()
        val reads = core.reads
        core.answers.put(Result.success(studio))
        until { "remove 1" in core.calls }
        // Otherwise it could read the list below, where nothing is known.
        until { core.reads > reads }
        until { list.macs?.map { it.id } == listOf("2") }
        assertNull(list.news)

        // One that was known before stays.
        core.known = emptyList()
        agreeTo(list, "code")
        list.agree()
        until { list.adding is Adding.Waiting }
        list.close()
        core.answers.put(Result.success(air))
        delay(50)
        assertFalse("remove 2" in core.calls)

        // The person has only locked the phone. Then nothing connects either.
        agreeTo(list, "code")
        list.agree()
        until { list.adding is Adding.Waiting }
        list.inFront(false)
        assertTrue(list.adding is Adding.Failed)
        core.answers.put(Result.success(studio))
        until { list.macs?.any { it.id == "1" } == true }
        assertNull(list.adding)
        assertEquals(MacNews.Added("Studio"), list.news)
        delay(50)
        assertFalse("connect 1" in core.calls)
    }

    @Test
    fun withoutMacsNothingIsSearched() = test { list, core ->
        list.inFront(true)
        list.shown(true)
        core.didNothing()
    }

    @Test
    fun leavingTheAppEndsAQuestionButNotTheScanner() = test { list, core ->
        list.inFront(true)
        list.add()
        list.inFront(false)
        // The person may be in Android's settings, to allow the camera.
        assertEquals(Adding.Scan, list.adding)
        until { "open" in core.calls }
        list.inFront(true)
        agreeTo(list, "code")
        list.agree()
        until { list.adding is Adding.Waiting }
        list.inFront(false)
        // The person gets to know it when they come back.
        assertTrue((list.adding as? Adding.Failed)?.problem is PairingProblem.Cancelled)
        until { "close" in core.calls }
    }

    @Test
    fun aKeyThatCannotBeUsedIsSaid() = test(studio) { list, core ->
        core.keyProblem = KeyProblem.Unavailable()
        list.inFront(true)
        list.shown(true)
        until { list.news == MacNews.NoKey }
        list.connect("1")
        until { list.macs?.single()?.state == ConnectionState.Ended(ConnectionEnd.KEY) }
        // It works again later.
        core.keyProblem = null
        list.shown(false)
        core.calls.clear()
        list.shown(true)
        until { "look true" in core.calls }
    }

    @Test
    fun whyAConnectionHasEndedIsSaid() = test(studio, air) { list, core ->
        fun ended() = (list.news as? MacNews.Ended)?.let { it.mac.name to it.hasLeft }
        suspend fun connect(vararg macs: String) = macs.forEach { mac ->
            list.connect(mac)
            core.events.show(mac, ConnectionState.Connected)
            until { list.macs?.find { it.id == mac }?.state == ConnectionState.Connected }
        }
        list.inFront(true)
        connect("1", "2")
        list.open(null)
        core.events.show("1", ConnectionState.Ended(ConnectionEnd.ON_THE_MAC))
        core.events.show("2", ConnectionState.Ended(ConnectionEnd.REMOVED))
        until { ended() == "Studio" to false }
        // It is out of date once the person connects again.
        connect("1")
        until { ended() == "Air" to false }
        list.wasSaid(list.news!!)
        assertNull(list.news)
        // The page of the connection says it itself, and the person knows what they have done.
        core.events.show("1", ConnectionState.Ended(ConnectionEnd.ON_THE_MAC))
        until { list.macs?.none { it.isWanted } == true }
        connect("1")
        core.events.show("1", ConnectionState.Ended(ConnectionEnd.HERE))
        until { list.macs?.none { it.isWanted } == true }
        assertNull(list.news)
    }

    @Test
    fun whoeverLeavesTheAppIsToldThatTheConnectionHasEnded() = test(studio) { list, core ->
        list.inFront(true)
        list.connect("1")
        core.events.show("1", ConnectionState.Connected)
        until { list.macs?.single()?.state == ConnectionState.Connected }
        list.signed(false)
        list.inFront(false)
        until { "disconnect all" in core.calls }
        core.events.show("1", ConnectionState.Ended(ConnectionEnd.HERE))
        until { (list.news as? MacNews.Ended)?.hasLeft == true }
    }

    @Test
    fun aMacIsRemoved() = test(studio, air) { list, core ->
        list.remove(list.macs!!.first { it.id == "1" })
        until { list.macs?.size == 1 }
        core.did("remove 1")
        assertEquals(MacNews.Removed("Studio"), list.news)
        // News about it that come late change nothing.
        core.events.show("1", ConnectionState.Connected)
        core.events.nearby("1", true)
        delay(50)
        assertEquals(listOf("2"), list.macs?.map { it.id })
    }

    @Test
    fun addressesCanBeTypedWithTheDigitsOfEveryKeyboard() {
        val address = "192.168.1.20:50123"
        for (typed in listOf(address, "١٩٢.١٦٨.١.٢٠:٥٠١٢٣", "１９２．１６８．１．２０：５０１２３", "۱۹۲.۱۶۸.۱.۲۰:۵۰۱۲۳")) {
            assertEquals(address, plainDigits(typed))
        }
        assertEquals("nonsense", plainDigits("nonsense"))
    }
}
