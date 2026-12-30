// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import freight.core.ConnectionEnd
import freight.core.ConnectionState
import freight.core.KeyProblem
import freight.core.KnownMac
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

        override fun all() = known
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
            val list = MacList(scope, Dispatchers.IO) { events -> FakeCore(events).also { core = it; it.known = known.toList() } }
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
        list.add()
        assertFalse("a code of somebody else", list.scanned("https://example.org"))
        assertEquals(Adding.Scan, list.adding)
        list.scanned("code")
        until { list.adding is Adding.Agree }
        core.did("open")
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
        core.did("look true", "listen true")
        list.shown(false)
        core.did("look false", "listen false")
        list.shown(true)
        list.connect("1")
        core.did("look true", "listen true", "connect 1")
        list.shown(false)
        core.did("look false")
        // The person leaves the app. Nothing would show the connection then.
        list.inFront(false)
        core.did("disconnect all", "listen false")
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
        core.did("open")
        agreeTo(list, "code")
        list.agree()
        until { list.adding is Adding.Waiting }
        list.inFront(false)
        assertNull(list.adding)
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
}
