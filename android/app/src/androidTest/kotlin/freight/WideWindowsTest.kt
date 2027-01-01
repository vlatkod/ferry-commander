// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.view.KeyEvent
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.isToggleable
import androidx.test.platform.app.InstrumentationRegistry
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.runtime.Composable
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.runtime.key
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.DeviceConfigurationOverride
import androidx.compose.ui.test.FontScale
import androidx.compose.ui.test.ForcedSize
import androidx.compose.ui.test.LayoutDirection
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.isPopup
import androidx.compose.ui.test.isSelected
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.then
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import freight.commander.R
import freight.core.ConnectionEnd
import freight.core.ConnectionState
import freight.core.FileItem
import freight.core.KnownMac
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

/** The whole app in windows of other sizes, and on phones that fold. The screen of the test only has to be large enough to draw it smaller. */
class WideWindowsTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val top = Place(1uL)
    private val dcim = top.child("DCIM")
    private lateinit var files: FakeFiles
    private lateinit var macs: FakeMacs

    private val requests = object : AccessRequests {
        override var refusal = Refusal.None
        override var isAccepted = false
        override fun openAllFiles() = Unit
        override fun askForPhotos() = Unit
        override fun openAppSettings() = Unit
    }

    /** The window, which can change while the app is open. */
    private var size by mutableStateOf(DpSize(1024.dp, 768.dp))
    private var fold by mutableStateOf<Fold?>(null)

    private lateinit var window: @Composable () -> Unit
    private val book = Fold(isStanding = false, 401.dp, 401.dp)
    private lateinit var frame: LayoutCoordinates
    private var density = Density(1f)

    private val standing = Fold(isStanding = true, 401.dp, 401.dp)

    private fun show(
        width: Int,
        height: Int,
        fold: Fold? = null,
        isTablet: Boolean = false,
        direction: LayoutDirection = LayoutDirection.Ltr,
        fontScale: Float = 1f,
        isWelcomed: Boolean = true,
        access: FileAccess = FileAccess.AllFiles,
        isRestored: Boolean = false,
        vararg known: KnownMac,
    ) {
        resize(width, height, fold)
        val context = compose.activity.applicationContext
        context.deleteSharedPreferences("test")
        val memory = Memory(context, "test").also { it.isWelcomed = isWelcomed }
        val choices = testChoices(context)
        val language = testLanguage(context)
        files = FakeFiles(PhoneFiles(context))
        files.storages += Storage(2uL, "SD card", isInternal = false, 64_000_000_000uL, 32_000_000_000uL)
        files.folders[top] = listOf(FileItem("DCIM", null, 1_700_000_000), FileItem("a.txt", 3uL, 1_700_000_000), FileItem("b.txt", 2_000uL, 1_700_000_000))
        files.folders[dcim] = listOf(FileItem("c.txt", 5uL, null))
        files.folders[Place(2uL)] = listOf(FileItem("on the card.txt", 5uL, null))
        macs = FakeMacs(known.toList())
        compose.runOnUiThread { macs.list.inFront(true) }
        window = {
            DeviceConfigurationOverride(
                DeviceConfigurationOverride.ForcedSize(size) then DeviceConfigurationOverride.LayoutDirection(direction) then
                    DeviceConfigurationOverride.FontScale(fontScale),
            ) {
                density = LocalDensity.current
                Box(Modifier.onGloballyPositioned { frame = it }) {
                    FreightTheme {
                        App(
                            AccessState { access }, memory, choices, language, requests, files, macs.list, NoCamera, Notified,
                            fold = this@WideWindowsTest.fold, isTablet = isTablet,
                        )
                    }
                }
            }
        }
        // Nothing stays from the app before it.
        if (!isRestored) compose.runOnUiThread { compose.activity.setContent { key(files) { window() } } }
        compose.waitForIdle()
    }

    private fun resize(width: Int, height: Int, fold: Fold? = null) = compose.runOnUiThread {
        size = DpSize(width.dp, height.dp)
        this.fold = fold
    }

    private fun string(id: Int, vararg values: Any) = compose.activity.getString(id, *values)
    private fun nodes(what: SemanticsMatcher) = compose.onAllNodes(what).fetchSemanticsNodes()
    private fun wait(what: SemanticsMatcher) = compose.waitUntil(5_000) { nodes(what).isNotEmpty() }
    private fun wait(text: String) = wait(hasText(text))
    private fun waitUntilGone(what: SemanticsMatcher) = compose.waitUntil(5_000) { nodes(what).isEmpty() }
    private fun isThere(what: SemanticsMatcher) = nodes(what).isNotEmpty()
    private fun tap(what: SemanticsMatcher) {
        wait(what)
        compose.onNode(what).performClick()
    }
    private fun tap(text: String) = tap(hasText(text) and hasClickAction())
    private fun back() = compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
    private val backButton get() = hasContentDescription(string(R.string.back))

    /** Where it is in the window of the app. */
    private fun place(what: SemanticsMatcher): DpRect {
        wait(what)
        val bounds = nodes(what).first().boundsInRoot.translate(-frame.positionInRoot())
        return with(density) { DpRect(bounds.left.toDp(), bounds.top.toDp(), bounds.right.toDp(), bounds.bottom.toDp()) }
    }

    private val rail get() = hasText(string(R.string.macs)) and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab)
    private val storage get() = hasText("Internal storage") and hasClickAction()

    /** The size of the window decides, and not the kind of device. */
    @Test
    fun theTabsMoveToTheSideWhereThereIsRoom() {
        show(412, 915)
        assertTrue(place(rail).top > 800.dp)
        assertTrue(isThere(storage))
        for ((width, height) in listOf(802 to 802, 1024 to 768, 800 to 1280, 1280 to 800, 1600 to 900)) {
            resize(width, height)
            compose.waitForIdle()
            assertTrue("$width", place(rail).right <= 90.dp)
        }
        // A window next to another app on a tablet.
        resize(400, 800)
        compose.waitForIdle()
        assertTrue(place(rail).top > 700.dp)
        // A phone on its side.
        resize(915, 412)
        compose.waitForIdle()
        assertTrue(place(rail).top > 320.dp)
    }

    @Test
    fun theFolderIsNextToThePlaces() {
        show(1024, 768)
        // Something is always open there.
        wait("a.txt")
        assertTrue(place(storage).right <= 480.dp && place(hasText("a.txt")).left >= 480.dp)
        assertTrue("there is no way back from the top", !isThere(backButton))
        assertTrue(isThere(storage and isSelected()))
        tap("DCIM")
        wait("c.txt")
        tap(backButton)
        wait("a.txt")
        waitUntilGone(backButton)
        tap("SD card")
        wait("on the card.txt")
        assertTrue(!isThere(storage and isSelected()))
        tap("Internal storage")
        wait("a.txt")
    }

    /** What is open stays open when the window or the fold changes. */
    @Test
    fun theFolderStaysWhenTheWindowChanges() {
        show(1280, 800)
        tap("DCIM")
        wait("c.txt")
        for ((width, height) in listOf(412 to 915, 802 to 802, 1024 to 768, 1600 to 900)) {
            resize(width, height)
            compose.waitForIdle()
            assertTrue("$width", isThere(hasText("c.txt")))
        }
        resize(802, 802, standing)
        compose.waitForIdle()
        assertTrue(isThere(hasText("c.txt")))
    }

    /** Also while something is being typed. */
    @Test
    fun whatIsTypedStaysWhenTheWindowChanges() {
        show(412, 915)
        tap(storage)
        wait("a.txt")
        tap(hasContentDescription(string(R.string.search)))
        compose.onNode(hasSetTextAction()).performTextInput("b.")
        waitUntilGone(hasText("a.txt"))
        resize(802, 802, book)
        compose.waitForIdle()
        assertTrue(isThere(hasSetTextAction() and hasText("b.")))
        assertTrue(!isThere(hasText("a.txt")))
        back()
        wait("a.txt")
        tap(hasText(string(R.string.macs)) and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab))
        tap(string(R.string.macs_scan))
        tap(hasText(string(R.string.scan_type)) and hasClickAction())
        wait(hasSetTextAction())
        compose.onNode(hasSetTextAction()).performTextInput("192.168")
        for (fold in listOf(standing, null, book)) {
            resize(802, 802, fold)
            compose.waitForIdle()
            assertTrue("$fold", isThere(hasSetTextAction() and hasText("192.168")))
        }
    }

    /** Android makes the whole screen again when a phone is folded or a window gets another size. */
    @Test
    fun aNewScreenBeginsWhereTheLastOneWas() {
        show(802, 802, isRestored = true)
        val restoring = StateRestorationTester(compose)
        restoring.setContent { window() }
        tap(hasText(string(R.string.macs)) and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab))
        tap(string(R.string.macs_scan))
        tap(hasText(string(R.string.scan_type)) and hasClickAction())
        wait(hasSetTextAction())
        compose.onNode(hasSetTextAction()).performTextInput("192.168")
        for (fold in listOf(book, standing, null)) {
            resize(802, 802, fold)
            restoring.emulateSavedInstanceStateRestore()
            assertTrue("$fold", isThere(hasSetTextAction() and hasText("192.168")))
        }
    }

    @Test
    fun theDetailsFollowANewName() {
        show(1280, 800)
        tap("b.txt")
        wait(string(R.string.details_size))
        tap(hasText(string(R.string.rename)) and hasClickAction())
        wait(hasSetTextAction())
        compose.onNode(hasSetTextAction()).performTextReplacement("new.txt")
        tap(hasText(string(R.string.rename)) and hasAnyAncestor(isDialog()) and hasClickAction())
        wait(hasText("new.txt") and isSelected())
        assertTrue(isThere(hasText(string(R.string.details_size))))
    }

    /** With three areas, a tap shows what a file is. Its button opens it. */
    @Test
    fun detailsAreNextToTheFolder() {
        show(1280, 800)
        wait(string(R.string.details_none))
        tap("b.txt")
        wait(string(R.string.details_size))
        assertTrue(files.opened.isEmpty())
        assertTrue(place(hasText(string(R.string.details_size))).left >= 940.dp)
        assertTrue(isThere(hasText("b.txt") and isSelected()))
        tap(string(R.string.open))
        compose.waitUntil(5_000) { files.opened.isNotEmpty() }
        assertEquals("/b.txt", files.opened.single().place.path)
        // Files together have a size. That of a folder is unknown.
        tap(hasContentDescription(string(R.string.select)))
        waitUntilGone(hasText("b.txt") and isSelected())
        tap("a.txt")
        tap("b.txt")
        wait(hasText("2", substring = true) and hasText(string(R.string.details_size)))
        tap("DCIM")
        waitUntilGone(hasText(string(R.string.details_size)))
        back()
        // With a keyboard, Enter opens it at once.
        waitUntilGone(hasText("a.txt") and isToggleable())
        // Only with a key, something can have the focus.
        InstrumentationRegistry.getInstrumentation().sendKeyDownUpSync(KeyEvent.KEYCODE_TAB)
        compose.onNode(hasText("a.txt") and hasClickAction()).requestFocus()
        wait(hasText("a.txt") and isFocused())
        compose.onNode(hasText("a.txt") and isFocused()).performKeyInput { pressKey(Key.Enter) }
        compose.waitUntil(5_000) { files.opened.size == 2 }
        InstrumentationRegistry.getInstrumentation().setInTouchMode(true)
        // In a smaller window, a tap opens the file again.
        resize(1024, 768)
        compose.waitForIdle()
        tap("a.txt")
        compose.waitUntil(5_000) { files.opened.size == 3 }
    }

    @Test
    fun theMenuIsNextToItsFile() {
        show(1024, 768)
        tap(hasContentDescription(string(R.string.more, "b.txt")))
        tap(hasText(string(R.string.rename)) and hasAnyAncestor(isPopup()))
        wait(hasText(string(R.string.cancel)) and hasAnyAncestor(isDialog()))
    }

    @Test
    fun noContentLiesAcrossAFold() {
        show(802, 802, book, known = arrayOf(KnownMac("1", "Studio Mac")))
        wait("a.txt")
        fun isHalved(tab: Int) {
            val crossing = nodes(hasClickAction() or SemanticsMatcher.keyIsDefined(SemanticsProperties.Text)).filter { node ->
                val left = with(density) { (node.boundsInRoot.left - frame.positionInRoot().x).toDp() }
                val right = with(density) { (node.boundsInRoot.right - frame.positionInRoot().x).toDp() }
                left < 400.dp && right > 402.dp
            }
            assertTrue("${string(tab)}: ${crossing.map { it.config.getOrNull(SemanticsProperties.Text) }}", crossing.isEmpty())
        }
        isHalved(R.string.files)
        for (tab in listOf(R.string.macs, R.string.settings)) {
            tap(hasText(string(tab)) and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab))
            compose.waitForIdle()
            isHalved(tab)
        }
    }

    /** What there is to see is above the fold, and what there is to tap is below. */
    @Test
    fun aPhoneThatStandsHasTheFolderAbove() {
        show(802, 802, standing)
        assertTrue(place(hasText("a.txt")).top < 400.dp)
        assertTrue(place(storage).top >= 401.dp)
        assertTrue(place(rail).top >= 700.dp)
        // So is the menu of a file.
        tap(hasContentDescription(string(R.string.more, "b.txt")))
        wait(string(R.string.rename))
        assertTrue(nodes(isPopup()).isEmpty())
        val rename = compose.onNode(hasText(string(R.string.open)) and hasClickAction()).fetchSemanticsNode()
        assertTrue("${rename.positionOnScreen}", rename.positionOnScreen.y > with(density) { 401.dp.toPx() })
    }

    @Test
    fun theFirstPageHasItsButtonBelowTheFold() {
        show(802, 802, standing, isWelcomed = false)
        val button = hasText(string(R.string.welcome_start)) and hasClickAction()
        assertTrue(place(button).top >= 401.dp)
        assertTrue(place(hasText(string(R.string.welcome_title))).bottom <= 401.dp)
        resize(802, 802, book)
        compose.waitForIdle()
        assertTrue(place(button).right <= 401.dp)
    }

    @Test
    fun aMacIsNextToTheList() {
        show(1024, 768, known = arrayOf(KnownMac("1", "Studio Mac"), KnownMac("2", "Air")))
        tap(rail)
        tap("Studio Mac")
        wait(hasText("Studio Mac") and isSelected())
        tap("Air")
        wait(hasText("Air") and isSelected())
        assertTrue("the list is there", isThere(hasText("Studio Mac")))
        tap(string(R.string.mac_connect))
        macs.show("2", ConnectionState.Connected)
        wait(string(R.string.connection_ready))
        // On another tab, the bar below the places says it.
        tap(hasText(string(R.string.files)) and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab))
        val bar = hasText(string(R.string.connection_to, "Air"))
        assertTrue(place(bar).right <= 480.dp)
        tap(bar)
        wait(string(R.string.mac_disconnect))
        // It stays when the connection ends, and becomes a page of its own in a small window.
        macs.show("2", ConnectionState.Ended(ConnectionEnd.ON_THE_MAC))
        wait(hasText("Air") and isSelected())
        resize(412, 915)
        wait(backButton)
        tap(backButton)
        wait(string(R.string.macs_title))
    }

    @Test
    fun theSettingsAreNextToTheirParts() {
        show(1024, 768)
        tap(hasText(string(R.string.settings)) and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab))
        wait(string(R.string.phone_name))
        tap(string(R.string.settings_look))
        wait(string(R.string.theme))
        assertTrue(!isThere(hasText(string(R.string.phone_name))))
        assertTrue(place(hasText(string(R.string.theme))).left >= 480.dp)
    }

    /** Only a tablet is called one. A phone that unfolds isn't. */
    @Test
    fun theTextsNameTheDevice() {
        show(1024, 768, isTablet = true, isWelcomed = false)
        wait(string(R.string.tablet_welcome_title))
        show(1024, 768, isTablet = false, isWelcomed = false)
        wait(string(R.string.welcome_title))
    }

    @Test
    fun theAreasAreTheOtherWayRoundFromRightToLeft() {
        show(802, 802, book, direction = LayoutDirection.Rtl)
        assertTrue(place(hasText("SD card", substring = true)).left >= 401.dp)
        assertTrue(place(hasText("a.txt", substring = true)).right <= 401.dp)
        assertTrue(place(rail).left >= 710.dp)
    }

    /** With very large text, one area has room for it, and two have not. */
    @Test
    fun largeTextNeedsMoreRoom() {
        show(1024, 768, fontScale = 2f)
        assertTrue(isThere(storage))
        assertTrue(!isThere(hasText("a.txt")))
    }
}
