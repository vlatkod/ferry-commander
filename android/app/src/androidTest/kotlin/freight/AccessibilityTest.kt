// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.content.res.Configuration
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isEnabled
import androidx.compose.ui.test.isHeading
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.toSize
import androidx.test.ext.junit.runners.AndroidJUnit4
import freight.commander.R
import freight.core.ConnectionEnd
import freight.core.ConnectionState
import freight.core.ConnectionTrouble
import freight.core.FileItem
import freight.core.JobReport
import freight.core.KnownMac
import freight.core.MacCopy
import freight.core.PairingProblem
import java.util.Locale
import java.util.concurrent.Semaphore
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Opens every screen with the largest text, in German, whose words are long. The CI does that on a
 * very small screen.
 */
@RunWith(AndroidJUnit4::class)
class AccessibilityTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val problems = sortedSetOf<String>()
    private val macs = FakeMacs(listOf(KnownMac("1", "Studio Mac"), KnownMac("2", "MacBook Pro von Alexandra")))
    private lateinit var files: FakeFiles
    private var shared = FileAccess.AllFiles
    private var before: Configuration? = null
    private var language = Locale.GERMAN
    private val camera = object : CameraAccess {
        override var state by mutableStateOf(CameraState.Refused)
        override fun ask() = Unit
        override fun failed() = Unit
    }
    private val notifications = object : NotificationAccess {
        override val isAllowed = false
        override fun askOnce() = Unit
        override fun ask() = Unit
    }
    private val requests = object : AccessRequests {
        override var refusal = Refusal.Refused
        override var isAccepted = false
        override fun openAllFiles() = Unit
        override fun askForPhotos() = Unit
        override fun openAppSettings() = Unit
    }
    private fun start(isWelcomed: Boolean = true, list: FakeMacs = macs) {
        val context = compose.activity.applicationContext
        context.deleteSharedPreferences("test")
        val memory = Memory(context, "test").also { it.isWelcomed = isWelcomed }
        val choices = testChoices(context)
        val language = testLanguage(context)
        val access = AccessState { shared }
        files = FakeFiles(PhoneFiles(context))
        val top = Place(1uL)
        files.folders[top] = listOf(FileItem("Urlaubsfotos", null, null), FileItem("Steuererklärung 2026.pdf", 5_000_000uL, 1_700_000_000L))
        files.folders[top.child("Urlaubsfotos")] = emptyList()
        files.folders[top.child("DCIM").child("Camera")] = listOf(FileItem("Sommerurlaub 2026.jpg", 1uL, 1), FileItem("Strand.mp4", 1uL, 2))
        compose.runOnUiThread {
            list.list.inFront(true)
            makeLarge()
            compose.activity.setContent { FreightTheme { App(access, memory, choices, language, requests, files, list.list, camera, notifications) } }
        }
    }

    /** For the whole activity. What Compose offers for tests has no effect in dialogs. */
    private fun makeLarge() {
        before = Configuration(compose.activity.resources.configuration)
        use(Configuration(before).apply { setLocale(language) }, scale = 2f)
    }

    /** The other tests run in the same process. */
    @After
    fun undo() = before?.let { use(it, it.fontScale) } ?: Unit

    @Suppress("DEPRECATION")
    private fun use(configuration: Configuration, scale: Float) {
        val resources = compose.activity.resources
        val metrics = resources.displayMetrics.apply { scaledDensity = density * scale }
        resources.updateConfiguration(configuration.apply { fontScale = scale }, metrics)
    }

    private fun string(id: Int, vararg values: Any) = compose.activity.getString(id, *values)

    private fun wait(what: SemanticsMatcher) =
        compose.waitUntil(what.description, 20_000) { compose.onAllNodes(what).fetchSemanticsNodes().isNotEmpty() }

    private fun tap(what: SemanticsMatcher) {
        wait(what and isEnabled())
        val node = compose.onAllNodes(what).onLast()
        // Whatever can't be scrolled has to be there anyway, which "look" checks.
        runCatching { node.performScrollTo() }
        node.performClick()
        compose.waitForIdle()
    }

    private fun tap(id: Int) = tap(hasText(string(id)) and hasClickAction())
    private fun tapIcon(id: Int, vararg values: Any) = tap(hasContentDescription(string(id, *values)))

    /** Not "hasVisualOverflow", which also counts a part of a pixel. */
    private fun isCut(layout: TextLayoutResult) = layout.multiParagraph.height > layout.size.height + 1 ||
        (0 until layout.lineCount).any { layout.isLineEllipsized(it) || layout.getLineRight(it) - layout.getLineLeft(it) > layout.size.width + 1 }

    /** Notes what is wrong on the screen that is open now. */
    private fun look(screen: String) {
        compose.waitForIdle()
        fun visit(node: SemanticsNode, isScrolled: Boolean) {
            val config = node.config
            val name = (config.getOrNull(SemanticsProperties.ContentDescription) ?: config.getOrNull(SemanticsProperties.Text)?.map { it.text })
                .orEmpty().joinToString()
            fun note(problem: String) = problems.add("$screen: \"$name\" $problem")
            if (config.contains(SemanticsActions.OnClick) && !config.contains(SemanticsProperties.EditableText)) {
                val size = with(compose.density) { node.touchBoundsInRoot.size.toDpSize() }
                if (!isScrolled && (size.width < 47.5.dp || size.height < 47.5.dp)) note("is too small to tap: $size")
                // In a list, a part may be outside of the screen. Material leaves room around its own buttons, which are 32 dp or more.
                val whole = with(compose.density) { node.size.toSize().toDpSize() }
                if (isScrolled && (whole.width < 31.5.dp || whole.height < 31.5.dp)) note("is too small to tap: $whole")
            }
            // TalkBack only notices a change on the text itself, not on what is around it.
            if (config.contains(SemanticsProperties.LiveRegion) && !config.contains(SemanticsProperties.Text)) note("isn't spoken when it changes")
            // Compose itself only says that something is wrong.
            val error = config.getOrNull(SemanticsProperties.Error)
            if (error != null && compose.onAllNodes(hasText(error), useUnmergedTree = true).fetchSemanticsNodes().isEmpty()) note("only says: $error")
            val layouts = mutableListOf<TextLayoutResult>()
            config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(layouts)
            for (layout in layouts.filter { it.layoutInput.text.isNotBlank() }) {
                // Names of files and Macs may be cut, but no text of the app.
                if (isCut(layout) && NAMES.none { it in layout.layoutInput.text }) note("is cut")
                // The large name of a page goes up into its bar, where it stands once more.
                val isPageName = config.contains(SemanticsProperties.Heading) && name in TITLES.map { string(it) }
                if (!isScrolled && !isPageName && node.boundsInRoot.height < node.size.height - 1) note("is partly hidden")
            }
            node.children.forEach { visit(it, isScrolled || config.contains(SemanticsActions.ScrollBy)) }
        }
        compose.onAllNodes(isRoot(), useUnmergedTree = true).fetchSemanticsNodes().forEach { visit(it, isScrolled = false) }
        // What can be tapped takes its name from what is in it, so these are looked at once more.
        fun named(node: SemanticsNode) {
            if (node.config.contains(SemanticsActions.OnClick)) {
                val isNamed = listOf(SemanticsProperties.ContentDescription, SemanticsProperties.Text)
                    .any { node.config.contains(it) }
                if (!isNamed) problems.add("$screen: something without a name can be tapped at ${node.boundsInRoot}")
            }
            node.children.forEach(::named)
        }
        compose.onAllNodes(isRoot()).fetchSemanticsNodes().forEach(::named)
        // Whoever can't see the page goes from heading to heading. Dialogs and menus are short.
        val isPage = compose.onAllNodes(isRoot()).fetchSemanticsNodes().size == 1
        val isFree = compose.onAllNodes(isHeading(), useUnmergedTree = true).fetchSemanticsNodes().isEmpty()
        if (isPage && isFree && screen !in WITHOUT_HEADING) problems.add("$screen: has no heading")
    }

    private fun nothingIsWrong() = assertEquals("", problems.joinToString("\n"))

    @Test
    fun theStartCanBeUsedWithLargeText() {
        shared = FileAccess.Nothing
        start(isWelcomed = false)
        look("welcome")
        tap(R.string.welcome_start)
        look("access")
        tapIcon(R.string.back)
        look("no access")
        nothingIsWrong()
    }

    @Test
    fun photosCanBeUsedWithLargeText() {
        shared = FileAccess.AllFiles
        start()
        tap(R.string.shortcut_camera)
        wait(hasText("Strand.mp4"))
        look("photos")
        tapIcon(R.string.select)
        look("selection of photos")
        tap(hasText("Strand.mp4") and hasClickAction())
        look("selection of photos with one")
        nothingIsWrong()
    }

    @Test
    fun filesCanBeUsedWithLargeText() {
        shared = FileAccess.AllFiles
        start()
        wait(hasText("Internal storage"))
        look("files")
        tap(hasText("Internal storage") and hasClickAction())
        wait(hasText("Steuererklärung 2026.pdf"))
        look("folder")
        // Nothing else says that it is one.
        compose.onNode(hasText("Urlaubsfotos") and hasContentDescription(string(R.string.folder))).assertExists()
        compose.onNodeWithContentDescription(string(R.string.sort), substring = true).performClick()
        look("sort")
        tap(R.string.close)
        tapIcon(R.string.new_folder)
        look("new folder")
        tap(R.string.create)
        look("wrong name")
        tap(R.string.cancel)
        tapIcon(R.string.more, "Steuererklärung 2026.pdf")
        look("menu")
        // The other way than a long press.
        tap(R.string.select)
        look("selection")
        tap(R.string.delete)
        look("delete")
        tap(R.string.cancel)
        tap(R.string.copy)
        look("copy")
        files.gate = Semaphore(0)
        files.report = JobReport(1u, 2u, 1u, null, emptyList())
        tap(R.string.copy_here)
        look("copying")
        files.gate?.release()
        wait(hasText(string(R.string.not_copied)))
        look("not copied")
        tap(R.string.close)
        tapIcon(R.string.search)
        look("search")
        compose.onNode(hasSetTextAction()).performTextInput("xyz")
        wait(hasText(string(R.string.search_nothing)))
        look("nothing found")
        nothingIsWrong()
    }

    @Test
    fun theSettingsCanBeUsedWithLargeText() {
        start()
        tap(R.string.settings)
        wait(hasText("Studio Mac"))
        look("settings")
        tap(hasText(string(R.string.phone_name)))
        look("name of the phone")
        compose.onNode(hasSetTextAction()).performTextReplacement(" ")
        tap(R.string.save)
        look("no name")
        tap(R.string.cancel)
        tap(R.string.language)
        look("language")
        tap(R.string.close)
        tap(R.string.theme)
        look("theme")
        tap(R.string.close)
        tap(R.string.licences)
        look("licences")
        nothingIsWrong()
    }

    @Test
    fun photosOnlyCanBeUsedWithLargeText() {
        shared = FileAccess.Photos
        start()
        wait(hasText(string(R.string.only_photos)))
        look("only photos")
        tap(R.string.change)
        look("change access")
        nothingIsWrong()
    }

    @Test
    fun addingAMacCanBeDoneWithLargeText() {
        val none = FakeMacs()
        start(list = none)
        tap(R.string.macs)
        wait(hasText(string(R.string.macs_none)))
        look("no Mac")
        tap(R.string.macs_scan)
        look("no camera")
        // Without a picture, because the test has no camera.
        camera.state = CameraState.NotAsked
        wait(hasText(string(R.string.scan_title)))
        look("scan")
        camera.state = CameraState.Refused
        tap(R.string.scan_type)
        look("address")
        compose.onNode(hasSetTextAction()).performTextInput("1")
        tap(R.string.next)
        look("wrong address")
        compose.onNode(hasSetTextAction()).performTextReplacement("192.168.1.20:50123")
        tap(R.string.next)
        look("agree")
        tap(R.string.agree_yes)
        wait(hasText(string(R.string.compare_title)))
        look("compare")
        tap(R.string.compare_yes)
        look("waiting")
        none.answers.put(Result.failure(PairingProblem.Blocked()))
        wait(hasText(string(R.string.blocked_title)))
        look("failed")
        nothingIsWrong()
    }

    @Test
    fun aConnectionCanBeUsedWithLargeText() {
        start()
        tap(R.string.macs)
        wait(hasText("Studio Mac"))
        look("Macs")
        tapIcon(R.string.mac_more, "Studio Mac")
        look("menu of a Mac")
        tap(R.string.mac_remove)
        look("remove")
        tap(R.string.cancel)
        compose.runOnUiThread { macs.list.connect("1") }
        macs.show("1", ConnectionState.Looking(again = false, trouble = ConnectionTrouble.NOT_FOUND))
        wait(hasText(string(R.string.missing_title, "Studio Mac")))
        look("not found")
        macs.show("1", ConnectionState.Connected)
        wait(hasText(string(R.string.connection_ready)))
        look("connected")
        macs.copying("1", MacCopy(true, "20261230.jpg", 2uL, 5uL, 2_000_000uL, 5_000_000uL, 2_000_000uL, false))
        wait(hasText(string(R.string.copy_to_mac, "Studio Mac")))
        look("copy")
        tap(R.string.mac_disconnect)
        look("leave")
        tap(R.string.leave_stay)
        tapIcon(R.string.back)
        look("bar")
        macs.show("1", ConnectionState.Ended(ConnectionEnd.UPDATE_PHONE))
        wait(hasText(string(R.string.mac_update_phone)))
        look("ended")
        nothingIsWrong()
    }

    /** From right to left, and with other digits. */
    @Test
    fun filesCanBeUsedInArabic() {
        language = Locale.forLanguageTag("ar")
        filesCanBeUsedWithLargeText()
    }

    @Test
    fun aConnectionCanBeUsedInArabic() {
        language = Locale.forLanguageTag("ar")
        aConnectionCanBeUsedWithLargeText()
    }

    private companion object {
        // The bar for selected files and the search field are there instead.
        val WITHOUT_HEADING = listOf("selection", "selection of photos", "selection of photos with one", "search", "nothing found")
        val TITLES = listOf(R.string.files, R.string.macs_title, R.string.settings)
        val NAMES = listOf("Studio Mac", "MacBook", "Steuer", "Urlaub", "20261230", "Internal storage")
    }
}
