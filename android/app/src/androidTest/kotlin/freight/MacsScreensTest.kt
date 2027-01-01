// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.test.hasClickAction
import org.junit.Assert.assertFalse
import androidx.activity.compose.setContent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasProgressBarRangeInfo
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isEnabled
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.test.ext.junit.runners.AndroidJUnit4
import freight.commander.R
import freight.core.ConnectionEnd
import freight.core.ConnectionState
import freight.core.ConnectionTrouble
import freight.core.KnownMac
import freight.core.MacCopy
import freight.core.PairingProblem
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class MacsScreensTest {
    @get:Rule val compose = createAndroidComposeRule<MainActivity>()

    private var shared = FileAccess.AllFiles
    private val access = AccessState { shared }
    private lateinit var macs: FakeMacs
    private val studio = KnownMac("1", "Studio Mac")

    private val camera = object : CameraAccess {
        override var state by mutableStateOf(CameraState.NotAsked)
        var asked = 0

        override fun ask() {
            asked += 1
        }

        override fun failed() {
            state = CameraState.Broken
        }
    }

    private val notifications = object : NotificationAccess {
        override var isAllowed by mutableStateOf(false)
        var askedOnce = 0
        var asked = 0

        override fun askOnce() {
            askedOnce += 1
        }

        override fun ask() {
            asked += 1
            isAllowed = true
        }
    }

    private val requests = object : AccessRequests {
        override var refusal by mutableStateOf(Refusal.None)
        override var isAccepted by mutableStateOf(false)
        override fun openAllFiles() = Unit
        override fun askForPhotos() = Unit
        override fun openAppSettings() = Unit
    }

    private fun show(vararg known: KnownMac) {
        macs = FakeMacs(known.toList())
        compose.runOnUiThread { macs.list.inFront(true) }
        val context = compose.activity.applicationContext
        context.deleteSharedPreferences("test")
        val memory = Memory(context, "test").apply { isWelcomed = true }
        val choices = testChoices(context)
        val language = testLanguage(context)
        val files = FakeFiles(PhoneFiles(context))
        compose.runOnUiThread {
            compose.activity.setContent { FreightTheme { App(access, memory, choices, language, requests, files, macs.list, camera, notifications) } }
        }
        tap(R.string.macs)
    }

    @Before
    fun nothingIsAskedBefore() = assertEquals(0, camera.asked)

    private fun string(id: Int, vararg values: Any) = compose.activity.getString(id, *values)
    private fun text(id: Int, vararg values: Any) = compose.onNodeWithText(string(id, *values))
    private fun tap(id: Int) = text(id).performClick()
    private fun button(action: Int, mac: String) = compose.onNodeWithContentDescription(string(R.string.mac_action, string(action), mac))
    private fun wait(what: SemanticsMatcher) = compose.waitUntil(5_000) { compose.onAllNodes(what).fetchSemanticsNodes().isNotEmpty() }
    private fun wait(id: Int, vararg values: Any) = wait(hasText(string(id, *values)))

    @Test
    fun aMacIsAddedWithItsCode() {
        show()
        wait(R.string.macs_none)
        assertEquals("the camera is asked for only when it is needed", 0, camera.asked)
        tap(R.string.macs_scan)
        compose.waitUntil { camera.asked == 1 }
        macs.list.scanned("a menu in a restaurant")
        text(R.string.scan_title).assertIsDisplayed()
        macs.list.scanned("code")
        wait(R.string.agree_all)
        assertEquals("nothing is sent before the person agrees", emptyList<String>(), macs.calls.toList())
        tap(R.string.agree_yes)
        wait(R.string.allow_title)
        compose.onNodeWithContentDescription("1 2 3 4 5 6").assertIsDisplayed()
        macs.answers.put(Result.success(studio))
        wait(hasText("Studio Mac"))
        // Now the connection is on the screen.
        text(R.string.mac_connecting).assertIsDisplayed()
        assertEquals(0, notifications.askedOnce)
        macs.show("1", ConnectionState.Connected)
        wait(R.string.connection_ready)
        compose.waitUntil { notifications.askedOnce == 1 }
        compose.onNodeWithContentDescription(string(R.string.back)).performClick()
        wait(R.string.mac_connected)
        button(R.string.connection_show, "Studio Mac").performClick()
        tap(R.string.mac_disconnect)
        wait(R.string.mac_away)
    }

    private fun copy(done: Int, isComplete: Boolean = false) = MacCopy(
        true, "20261230.jpg", done.toULong(), 5uL, done.toULong() * 1_000_000uL, 5_000_000uL, 2_000_000uL, isComplete,
    )

    private fun count(done: String) = compose.activity.resources.getQuantityString(R.plurals.copy_count, 5, done, "5")

    @Test
    fun aCopyIsShownAndEndsOnlyAfterAQuestion() {
        show(studio)
        wait(hasText("Studio Mac"))
        compose.runOnUiThread { macs.list.connect("1") }
        macs.show("1", ConnectionState.Connected)
        wait(R.string.connection_ready)
        // Without notifications, the connection ends outside the app.
        text(R.string.connection_ready_here, "Studio Mac").assertIsDisplayed()
        tap(R.string.connection_notify_allow)
        text(R.string.connection_ready_body, "Studio Mac").assertIsDisplayed()
        text(R.string.sees_all).assertExists()

        macs.copying("1", copy(2))
        wait(R.string.copy_to_mac, "Studio Mac")
        compose.onNodeWithText(count("2")).assertExists()
        compose.onNodeWithText("20261230.jpg").assertExists()

        // The bar shows it on the other pages.
        compose.onNodeWithContentDescription(string(R.string.back)).performClick()
        tap(R.string.files)
        text(R.string.copy_to_mac, "Studio Mac").assertIsDisplayed().performClick()
        wait(hasText(count("2")))

        tap(R.string.mac_disconnect)
        text(R.string.leave_title).assertIsDisplayed()
        tap(R.string.leave_stay)
        text(R.string.leave_title).assertDoesNotExist()

        macs.show("1", ConnectionState.Looking(again = true, trouble = null))
        wait(R.string.copy_paused)
        macs.show("1", ConnectionState.Connected)
        macs.copying("1", copy(5))
        wait(R.string.copy_checking)
        text(R.string.copy_done).assertDoesNotExist()
        macs.copying("1", copy(5, isComplete = true))
        wait(R.string.copy_done)
        tap(R.string.mac_disconnect)
        // Back to where the person came from, without the bar.
        compose.waitUntil(5_000) { macs.list.opened == null }
        text(R.string.connection_to, "Studio Mac").assertDoesNotExist()
        tap(R.string.macs)
        wait(R.string.mac_away)
    }

    /** The state is spoken when it changes, on every page. Percentages would never end. */
    @Test
    fun theStateIsSpokenButNoPercentages() {
        show(studio)
        wait(hasText("Studio Mac"))
        tap(R.string.files)
        compose.runOnUiThread { macs.list.connect("1") }
        macs.show("1", ConnectionState.Connected)
        macs.list.open(null)
        val spoken = SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion)
        for (done in 1..4) {
            macs.copying("1", copy(done))
            // Who asks, hears how far it is.
            wait(hasProgressBarRangeInfo(ProgressBarRangeInfo(done / 5f, 0f..1f)))
            wait(spoken and hasText(string(R.string.copy_to_mac, "Studio Mac")))
            for (node in compose.onAllNodes(spoken).fetchSemanticsNodes()) {
                val texts = node.config.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text }
                assertTrue("$texts", texts.none { text -> text.any(Char::isDigit) })
                assertNull(node.config.getOrNull(SemanticsProperties.ProgressBarRangeInfo))
            }
        }
        macs.show("1", ConnectionState.Looking(again = true, trouble = null))
        wait(spoken and hasText(string(R.string.copy_paused)))
        // Then the bar disappears, so something else has to say it.
        macs.show("1", ConnectionState.Ended(ConnectionEnd.ON_THE_MAC))
        val said = hasText(string(R.string.mac_action, "Studio Mac", string(R.string.mac_ended)))
        wait(said)
        val message = SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion) and hasAnyDescendant(said)
        compose.onNode(message, useUnmergedTree = true).assertExists()
    }

    /** Also with several Macs, whichever of them comes first in the list, and whatever page is open. */
    @Test
    fun everyEndIsSaid() {
        show(studio, KnownMac("2", "Air"))
        wait(hasText("Studio Mac"))
        for (mac in listOf("1", "2")) {
            compose.runOnUiThread { macs.list.connect(mac) }
            macs.show(mac, ConnectionState.Connected)
        }
        macs.list.open(null)
        // The list says how each Mac is, so the bar must not say it again.
        wait(hasText(string(R.string.mac_connected)))
        val spoken = SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion)
        val bar = hasText(string(R.string.connection_to, "Studio Mac")) or hasText(string(R.string.connection_to, "Air"))
        wait(bar)
        compose.onNode(spoken and bar, useUnmergedTree = true).assertDoesNotExist()
        // The name of a Mac and how it is belong together.
        macs.show("2", ConnectionState.Ended(ConnectionEnd.ON_THE_MAC))
        wait(hasText("Air") and hasText(string(R.string.mac_ended)))
        compose.runOnUiThread { macs.list.connect("2") }
        macs.show("2", ConnectionState.Connected)
        macs.list.open(null)
        tap(R.string.files)
        // The list is really gone.
        compose.waitForIdle()
        fun said(name: String) = hasText(string(R.string.mac_action, name, string(R.string.mac_ended)))
        for (mac in listOf("1", "2")) macs.show(mac, ConnectionState.Ended(ConnectionEnd.ON_THE_MAC))
        wait(said("Studio Mac"))
        compose.mainClock.advanceTimeBy(11_000)
        wait(said("Air"))
        compose.mainClock.advanceTimeBy(11_000)
        assertNull(macs.list.news)
        // On another page, it waits.
        compose.runOnUiThread { macs.list.connect("1") }
        macs.show("1", ConnectionState.Connected)
        compose.runOnUiThread {
            macs.list.open(null)
            macs.list.add()
        }
        macs.show("1", ConnectionState.Ended(ConnectionEnd.ON_THE_MAC))
        compose.waitUntil(5_000) { macs.list.news != null }
        compose.mainClock.advanceTimeBy(11_000)
        compose.runOnUiThread { macs.list.close() }
        wait(said("Studio Mac"))
    }

    @Test
    fun whoeverEndsAConnectionIsNotTold() {
        show(studio)
        wait(hasText("Studio Mac"))
        tap(R.string.files)
        compose.runOnUiThread { macs.list.connect("1") }
        macs.show("1", ConnectionState.Connected)
        macs.list.open(null)
        wait(hasText(string(R.string.connection_to, "Studio Mac")))
        macs.show("1", ConnectionState.Ended(ConnectionEnd.HERE))
        compose.waitUntil(5_000) { compose.onAllNodes(hasText(string(R.string.connection_to, "Studio Mac"))).fetchSemanticsNodes().isEmpty() }
        compose.mainClock.advanceTimeBy(500)
        for (text in listOf(R.string.mac_nearby, R.string.mac_away)) compose.onNodeWithText(string(text)).assertDoesNotExist()
    }

    @Test
    fun withoutTheCameraTheAddressIsTyped() {
        show()
        wait(R.string.macs_none)
        tap(R.string.macs_scan)
        compose.waitUntil { camera.asked == 1 }
        camera.state = CameraState.Refused
        text(R.string.scan_off).assertIsDisplayed()
        tap(R.string.scan_allow)
        compose.waitUntil { camera.asked == 2 }
        camera.failed()
        text(R.string.scan_none).assertIsDisplayed()
        text(R.string.scan_allow).assertDoesNotExist()
        tap(R.string.scan_type)

        val field = compose.onNode(hasSetTextAction())
        field.performTextInput("192.168.1.20")
        tap(R.string.next)
        text(R.string.address_wrong).assertIsDisplayed()
        field.performTextReplacement("192.168.1.20:50123")
        tap(R.string.next)
        tap(R.string.agree_yes)
        wait(R.string.compare_title)
        assertEquals(listOf("pair"), macs.calls.toList())
        // A second tap on the button before must not say that the digits are the same.
        wait(hasText(string(R.string.compare_yes)) and isEnabled())
        tap(R.string.compare_no)
        wait(R.string.macs_none)
        compose.waitUntil { macs.calls.toList() == listOf("pair", "decline") }
    }

    @Test
    fun everyFailureHasAWayOn() {
        show()
        wait(R.string.macs_none)
        for ((problem, title) in listOf(
            PairingProblem.Expired() to R.string.expired_title,
            PairingProblem.Declined() to R.string.denied_title,
            PairingProblem.CodeSeen() to R.string.seen_title,
            PairingProblem.Elsewhere() to R.string.elsewhere_title,
            PairingProblem.Blocked() to R.string.blocked_title,
        )) {
            macs.problem = problem
            compose.runOnUiThread { macs.list.add() }
            wait(R.string.scan_title)
            macs.list.scanned("code")
            wait(R.string.agree_yes)
            tap(R.string.agree_yes)
            wait(title)
            text(R.string.scan_again).assertIsDisplayed()
        }
        text(R.string.blocked_cable).performScrollTo().assertIsDisplayed()
        tap(R.string.close)
        wait(R.string.macs_none)
    }

    @Test
    fun aMacThatIsNotFoundIsExplained() {
        show(studio)
        wait(R.string.mac_away)
        macs.nearby("1", true)
        wait(R.string.mac_nearby)
        button(R.string.mac_connect, "Studio Mac").performClick()
        wait(R.string.mac_connecting)
        compose.waitUntil { "connect 1" in macs.calls }
        macs.show("1", ConnectionState.Looking(again = false, trouble = ConnectionTrouble.NOT_FOUND))
        wait(R.string.missing_title, "Studio Mac")
        macs.show("1", ConnectionState.Looking(again = false, trouble = ConnectionTrouble.BLOCKED))
        wait(R.string.blocked_cable)
        tap(R.string.cancel)
        wait(R.string.mac_nearby)
        macs.show("1", ConnectionState.Ended(ConnectionEnd.REMOVED))
        wait(R.string.mac_forgotten)
    }

    /** The one that floats covers nothing at the end of the list. In a narrow window, it is the last thing there. */
    @Test
    fun anotherMacCanBeAddedBelowTheList() {
        show(studio, KnownMac("2", "Air"), KnownMac("3", "Mini"))
        wait(hasText("Studio Mac"))
        val sees = hasText(string(R.string.settings_sees))
        repeat(4) { compose.onNode(hasScrollAction()).performTouchInput { swipeUp() } }
        compose.waitForIdle()
        val row = compose.onNode(sees).fetchSemanticsNode().boundsInRoot
        val add = compose.onNode(hasText(string(R.string.macs_scan)) and hasClickAction()).fetchSemanticsNode().boundsInRoot
        assertFalse("$row $add", row.overlaps(add))
        tap(R.string.macs_scan)
        compose.waitUntil { camera.asked == 1 }
    }

    @Test
    fun aConnectionThatIsNotThereYetCanBeShown() {
        show(studio)
        wait(hasText("Studio Mac"))
        compose.runOnUiThread { macs.list.connect("1") }
        macs.list.open(null)
        wait(R.string.mac_connecting)
        button(R.string.connection_show, "Studio Mac").performClick()
        tap(R.string.cancel)
        wait(R.string.mac_away)
    }

    @Test
    fun aMacIsRemovedAfterAQuestion() {
        show(studio)
        wait(R.string.mac_away)
        val more = hasContentDescription(string(R.string.mac_more, "Studio Mac"))
        compose.onNode(more).performClick()
        tap(R.string.mac_remove)
        text(R.string.mac_remove_title, "Studio Mac").assertIsDisplayed()
        tap(R.string.cancel)
        compose.onNode(more).performClick()
        tap(R.string.mac_remove)
        tap(R.string.mac_remove)
        wait(R.string.macs_none)
    }

    @Test
    fun theListSaysIfTheMacsSeeNothing() {
        shared = FileAccess.Nothing
        access.refresh()
        show(studio)
        wait(R.string.macs_no_access)
        tap(R.string.no_access_fix)
        text(R.string.access_title).assertIsDisplayed()
        shared = FileAccess.Photos
        compose.runOnUiThread(access::refresh)
        // Back to where the person was.
        wait(R.string.macs_title)
        text(R.string.macs_no_access).assertDoesNotExist()
    }
}
