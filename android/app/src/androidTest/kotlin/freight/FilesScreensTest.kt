// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.ui.test.assertTextContains
import android.text.format.Formatter
import androidx.activity.BackEventCompat
import androidx.activity.compose.setContent
import androidx.compose.material3.SnackbarHostState
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.DeviceConfigurationOverride
import androidx.compose.ui.test.Locales
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.text.intl.LocaleList
import androidx.test.ext.junit.runners.AndroidJUnit4
import freight.commander.R
import freight.core.ChangeProblem
import freight.core.FileItem
import freight.core.JobReport
import java.util.concurrent.Semaphore
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class FilesScreensTest {
    @get:Rule val compose = createAndroidComposeRule<MainActivity>()
    private val snackbar = SnackbarHostState()

    private lateinit var files: FakeFiles
    private val top = Place(1uL)
    private val camera = top.child("DCIM").child("Camera")

    @Before
    fun showFiles() {
        files = FakeFiles(PhoneFiles(compose.activity.applicationContext))
        files.folders[top] = listOf(
            FileItem("DCIM", null, 1_700_000_000), FileItem("IMG_10.txt", 3uL, 1_700_000_000),
            FileItem("IMG_9.txt", 2_000uL, 1_700_000_000), FileItem("Ärger.txt", 1uL, null),
        )
        files.folders[top.child("DCIM")] = listOf(FileItem("Camera", null, null))
        files.folders[camera] = List(10_000) { FileItem("IMG_$it.jpg", 5uL, 1_700_000_000L + it) }
        show(FileAccess.AllFiles)
    }

    private fun show(access: FileAccess) = compose.runOnUiThread {
        compose.activity.setContent { FreightTheme { FilesScreen(files, access, snackbar, onChangeAccess = {}) } }
    }

    private fun string(id: Int, vararg values: Any) = compose.activity.getString(id, *values)
    private fun text(text: String) = compose.onNodeWithText(text)
    private fun button(description: String) = compose.onNodeWithContentDescription(description)
    private fun waitFor(text: String) = compose.waitUntil(5_000) {
        compose.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()
    }

    private fun openTop() {
        waitFor("Internal storage")
        text("Internal storage").performClick()
        waitFor("IMG_9.txt")
    }

    /** The names of the rows from top to bottom. */
    private fun rows(): List<String> = compose.onAllNodes(hasClickAction().and(hasText(".txt", substring = true)))
        .fetchSemanticsNodes().sortedBy { it.positionInRoot.y }
        .map { it.config[SemanticsProperties.Text].first().text }

    @Test
    fun numbersAndUmlautsAreInTheirPlace() {
        openTop()
        assertEquals(listOf("Ärger.txt", "IMG_9.txt", "IMG_10.txt"), rows())
    }

    @Test
    fun aRowSaysWhatItIsAndHasAMenu() {
        openTop()
        val row = compose.onNode(hasClickAction().and(hasText("IMG_9.txt"))).fetchSemanticsNode()
        val said = row.config[SemanticsProperties.Text].joinToString(" ") { it.text }
        assertTrue(said, "2023" in said && "2" in said.substringAfter("2023"))
        button(string(R.string.more, "IMG_9.txt")).performClick()
        waitFor(string(R.string.open))
        text(string(R.string.open)).performClick()
        compose.waitUntil(5_000) { files.opened.isNotEmpty() }
        assertEquals("/IMG_9.txt", files.opened.single().place.path)
        // There was no app for it.
        waitFor(string(R.string.open_no_app))
    }

    /** Without help, the name would be shown as ").jpg1) photo". */
    @Test
    fun namesKeepTheirOrderBetweenArabicTexts() {
        files.folders[top] = listOf(FileItem("Trip (2)", null, null), FileItem("photo (1).jpg", 5uL, null))
        files.folders[top.child("Trip (2)")] = listOf(FileItem("a (3).txt", 5uL, null))
        compose.runOnUiThread {
            compose.activity.setContent {
                DeviceConfigurationOverride(DeviceConfigurationOverride.Locales(LocaleList("ar"))) {
                    FreightTheme { FilesScreen(files, FileAccess.AllFiles, snackbar, onChangeAccess = {}) }
                }
            }
        }
        waitFor("\u2068Internal storage\u2069")
        text("\u2068Internal storage\u2069").performClick()
        waitFor("\u2068photo (1).jpg\u2069")
        button("المزيد لـ \u2068photo (1).jpg\u2069").assertExists()
        // In the title and in the path.
        compose.onNodeWithText("\u2068Trip (2)\u2069").performClick()
        waitFor("\u2068a (3).txt\u2069")
        assertEquals(2, compose.onAllNodesWithText("\u2068Trip (2)\u2069").fetchSemanticsNodes().size)
    }

    @Test
    fun countsFollowWithoutMovingAnything() {
        waitFor("Internal storage")
        text("Internal storage").performClick()
        waitFor("DCIM")
        fun heights() = compose.onAllNodes(hasClickAction().and(hasText("IMG_9.txt"))).fetchSemanticsNodes().map { it.boundsInRoot }
        val before = heights()
        val count = compose.activity.resources.getQuantityString(R.plurals.items, 1, 1)
        compose.waitUntil(5_000) { compose.onAllNodesWithText(count, substring = true).fetchSemanticsNodes().isNotEmpty() }
        assertEquals(before, heights())
    }

    /** The list follows its first row, which is the last one in the other order. */
    @Test
    fun anotherOrderShowsWhatIsFirstNow() {
        files.folders[camera] = List(60) { FileItem("IMG_${100 + it}.jpg", 5uL, 1_700_000_000L + it) }
        waitFor(string(R.string.shortcut_camera))
        text(string(R.string.shortcut_camera)).performClick()
        waitFor("IMG_159.jpg")
        fun top(name: String) = compose.onNode(hasClickAction().and(hasText(name))).fetchSemanticsNode().positionInRoot.y
        val first = top("IMG_159.jpg")
        compose.onNodeWithContentDescription(string(R.string.sort), substring = true).performClick()
        text(string(R.string.sort_name)).performClick()
        waitFor("IMG_100.jpg")
        assertEquals(first, top("IMG_100.jpg"))
        // Something new that comes first is seen too.
        files.folders[camera] = files.folders.getValue(camera) + FileItem("A new one.jpg", 5uL, 1_700_000_000L)
        compose.runOnUiThread { files.browser.refresh() }
        waitFor("A new one.jpg")
        assertEquals(first, top("A new one.jpg"))
    }

    @Test
    fun onlyVisibleRowsExistAndAskForPictures() {
        waitFor(string(R.string.shortcut_camera))
        text(string(R.string.shortcut_camera)).performClick()
        waitFor("IMG_9999.jpg")
        compose.waitUntil(5_000) { files.asked.get() > 0 }
        val list = compose.onNode(hasScrollToIndexAction())
        val shown = compose.onAllNodes(hasText("IMG_", substring = true).and(hasClickAction())).fetchSemanticsNodes().size
        assertTrue("$shown rows", shown in 3..40)
        list.performScrollToIndex(9_999)
        waitFor("IMG_0.jpg")
        assertTrue("${files.asked.get()} pictures", files.asked.get() < 100)
        // One step back leads to the first page, because the shortcut started there.
        button(string(R.string.back)).performClick()
        waitFor(string(R.string.shortcuts))
    }

    @Test
    fun theOrderCanBeChosen() {
        openTop()
        compose.onNodeWithContentDescription(string(R.string.sort), substring = true).performClick()
        text(string(R.string.sort_name)).assertIsSelected()
        text(string(R.string.sort_largest)).performClick()
        compose.waitUntil(5_000) { rows().firstOrNull() == "IMG_9.txt" }
    }

    @Test
    fun aSearchSaysWhereSomethingIs() {
        openTop()
        button(string(R.string.search)).performClick()
        compose.onNode(hasSetTextAction()).performTextInput("img_77.jpg")
        waitFor("IMG_77.jpg")
        text("Internal storage › DCIM › Camera").assertIsDisplayed()
        button(string(R.string.more, "IMG_77.jpg")).performClick()
        waitFor(string(R.string.show_in_folder))
        text(string(R.string.show_in_folder)).performClick()
        waitFor("IMG_9999.jpg")
        assertEquals(camera, files.browser.place)
    }

    @Test
    fun aSearchWithoutResultHelps() {
        openTop()
        button(string(R.string.search)).performClick()
        compose.onNode(hasSetTextAction()).performTextInput("nothing like it")
        waitFor(string(R.string.search_nothing))
    }

    @Test
    fun aCardThatIsTakenOutIsSaid() {
        val phone = files.storages
        files.storages = phone + Storage(2uL, "SanDisk", isInternal = false, 32_000_000_000uL, 1_000_000_000uL)
        files.folders[Place(2uL)] = listOf(FileItem("card.txt", 1uL, null))
        compose.runOnUiThread { files.browser.refresh() }
        waitFor("SanDisk")
        text("SanDisk").performClick()
        waitFor("card.txt")
        files.storages = phone
        compose.runOnUiThread { files.browser.refresh() }
        waitFor(string(R.string.storage_removed, "SanDisk"))
        text("Internal storage").assertIsDisplayed()
    }

    @Test
    fun withOnlyPhotosThereIsNothingElse() {
        files.folders[top.child("Download")] = emptyList()
        compose.runOnUiThread { files.browser.refresh() }
        waitFor(string(R.string.shortcut_downloads))
        show(FileAccess.Photos)
        waitFor(string(R.string.only_photos))
        compose.onAllNodesWithText(string(R.string.shortcut_downloads)).assertCountEquals(0)
        text(string(R.string.shortcut_camera)).assertIsDisplayed()
    }

    private fun row(name: String) = compose.onNode(hasClickAction().and(hasText(name)))
    private fun plural(id: Int, count: Int) = compose.activity.resources.getQuantityString(id, count, count)
    private fun names(place: Place) = files.folders.getValue(place).map { it.name }

    /** A button at the bottom or in a dialog. The dialog comes last. */
    private fun tap(id: Int) {
        // Longer than a double tap.
        compose.mainClock.advanceTimeBy(600)
        compose.onAllNodes(hasText(string(id)).and(hasClickAction())).onLast().performClick()
    }

    @Test
    fun aLongPressSelectsAndAShortOneGoesOn() {
        openTop()
        row("IMG_9.txt").performTouchInput { longClick() }
        waitFor(plural(R.plurals.selected, 1))
        row("IMG_9.txt").assertIsOn()
        row("IMG_10.txt").assertIsOff().performClick()
        waitFor(plural(R.plurals.selected, 2))
        // Only one can get another name.
        text(string(R.string.rename)).assertIsNotEnabled()
        button(string(R.string.select_all)).performClick()
        waitFor(plural(R.plurals.selected, 4))
        button(string(R.string.select_none)).assertIsDisplayed()
        // One step back ends only the selection.
        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
        compose.onAllNodesWithText(plural(R.plurals.selected, 4)).assertCountEquals(0)
        assertEquals(top, files.browser.place)
        assertTrue(files.opened.isEmpty())
    }

    /** One choice for all folders with nothing but pictures. */
    @Test
    fun photosAreInAGridUntilTheListIsChosen() {
        waitFor(string(R.string.shortcut_camera))
        text(string(R.string.shortcut_camera)).performClick()
        waitFor("IMG_9999.jpg")
        fun place(name: String) = row(name).fetchSemanticsNode().boundsInRoot
        assertEquals("next to each other", place("IMG_9999.jpg").top, place("IMG_9998.jpg").top)
        assertEquals("all of one size", place("IMG_9999.jpg").width, place("IMG_9998.jpg").width, 1.5f)
        // Without a long press, and with a mark that screen readers know too.
        button(string(R.string.select)).performClick()
        row("IMG_9998.jpg").assertIsOff().performClick()
        waitFor(plural(R.plurals.selected, 1))
        row("IMG_9998.jpg").assertIsOn()
        button(string(R.string.close)).performClick()
        // What is on the screen stays there.
        compose.onNode(hasScrollToIndexAction()).performScrollToIndex(3_001)
        waitFor("IMG_6999.jpg")
        compose.runOnUiThread { files.showGrid(false) }
        waitFor("IMG_6999.jpg")
        assertTrue(place("IMG_6998.jpg").top > place("IMG_6999.jpg").top)
        compose.onNode(hasScrollToIndexAction()).performScrollToIndex(0)
        button(string(R.string.view_grid)).assertIsOff().performClick()
        assertTrue(files.showsGrid)
        waitFor("IMG_9999.jpg")
        assertEquals(place("IMG_9999.jpg").top, place("IMG_9998.jpg").top)
    }

    @Test
    fun anOldPlaceOfTheOtherViewDoesNotComeBack() {
        fun openCamera() {
            waitFor(string(R.string.shortcut_camera))
            text(string(R.string.shortcut_camera)).performClick()
        }
        fun scrollTo(index: Int, name: String) {
            compose.waitUntil(5_000) { compose.onAllNodes(hasScrollToIndexAction()).fetchSemanticsNodes().isNotEmpty() }
            compose.onNode(hasScrollToIndexAction()).performScrollToIndex(index)
            waitFor(name)
        }
        openCamera()
        scrollTo(3_001, "IMG_6999.jpg")
        button(string(R.string.back)).performClick()
        waitFor(string(R.string.shortcut_camera))
        compose.runOnUiThread { files.showGrid(false) }
        compose.waitForIdle()
        openCamera()
        waitFor("IMG_6999.jpg")
        scrollTo(0, "IMG_9999.jpg")
        compose.runOnUiThread { files.showGrid(true) }
        compose.waitForIdle()
        row("IMG_9999.jpg").assertIsDisplayed()
    }

    @Test
    fun aFilePickedUpInTheGridLeavesTheOthersAlone() {
        waitFor(string(R.string.shortcut_camera))
        text(string(R.string.shortcut_camera)).performClick()
        waitFor("IMG_9999.jpg")
        row("IMG_9999.jpg").performTouchInput { longClick() }
        waitFor(plural(R.plurals.selected, 1))
        tap(R.string.move)
        waitFor(string(R.string.move_here))
        row("IMG_9998.jpg").assertIsNotEnabled()
        tap(R.string.cancel)
        compose.waitForIdle()
        row("IMG_9998.jpg").assertIsEnabled()
    }

    @Test
    fun otherFoldersHaveNoGrid() {
        openTop()
        compose.onAllNodesWithContentDescription(string(R.string.view_grid)).assertCountEquals(0)
        // Another file is enough.
        files.folders[camera] = listOf(FileItem("a.jpg", 1uL, 1), FileItem("notes.txt", 1uL, 1))
        row("DCIM").performClick()
        waitFor("Camera")
        row("Camera").performClick()
        waitFor("notes.txt")
        compose.onAllNodesWithContentDescription(string(R.string.view_grid)).assertCountEquals(0)
    }

    @Test
    fun aVideoInTheGridSaysThatItIsOne() {
        files.folders[camera] = listOf(FileItem("a.jpg", 1uL, 1), FileItem("b.mp4", 1uL, 1))
        waitFor(string(R.string.shortcut_camera))
        text(string(R.string.shortcut_camera)).performClick()
        waitFor("b.mp4")
        row("b.mp4").assertTextContains(string(R.string.video))
        val actions = row("a.jpg").fetchSemanticsNode().config[SemanticsActions.CustomActions]
        compose.runOnUiThread { actions.single { it.label == string(R.string.more, "a.jpg") }.action() }
        waitFor(string(R.string.rename))
    }

    @Test
    fun aFolderStaysWhereItWasScrolledTo() {
        files.folders[top] = listOf(FileItem("DCIM", null, null)) + List(60) { FileItem("A $it", null, null) } + FileItem("Zoo", null, null)
        files.folders[top.child("Zoo")] = listOf(FileItem("lion.txt", 1uL, null))
        openFirst("A 0")
        compose.onNode(hasScrollToIndexAction()).performScrollToIndex(61)
        waitFor("Zoo")
        val before = row("Zoo").fetchSemanticsNode().positionInRoot
        row("Zoo").performClick()
        waitFor("lion.txt")
        compose.waitForIdle()
        button(string(R.string.back)).performClick()
        waitFor("Zoo")
        compose.waitForIdle()
        assertEquals(before, row("Zoo").fetchSemanticsNode().positionInRoot)
    }

    /** "Cancel" and "Copy here" come where "Copy" was. */
    @Test
    fun aDoubleTapOnCopyDoesNothingElse() {
        openTop()
        row("IMG_9.txt").performTouchInput { longClick() }
        waitFor(plural(R.plurals.selected, 1))
        compose.mainClock.autoAdvance = false
        tap(R.string.copy)
        compose.mainClock.advanceTimeBy(100)
        text(string(R.string.cancel)).performClick()
        text(string(R.string.copy_here)).performClick()
        compose.mainClock.advanceTimeBy(100)
        text(string(R.string.copy_here)).assertExists()
        compose.mainClock.autoAdvance = true
        tap(R.string.cancel)
        compose.onAllNodesWithText(string(R.string.copy_here)).assertCountEquals(0)
        assertEquals(1, names(top).count { it.startsWith("IMG_9") })
    }

    private fun openFirst(wanted: String) {
        waitFor("Internal storage")
        text("Internal storage").performClick()
        waitFor(wanted)
    }

    @Test
    fun selectingCanBeginWithAButton() {
        openTop()
        button(string(R.string.select)).performClick()
        waitFor(plural(R.plurals.selected, 0))
        text(string(R.string.delete)).assertIsNotEnabled()
        row("IMG_9.txt").assertIsOff().performClick()
        waitFor(plural(R.plurals.selected, 1))
        text(string(R.string.delete)).assertIsEnabled()
        row("IMG_9.txt").assertIsOn().performClick()
        // Nothing is selected any more, so that a tap opens a file again.
        button(string(R.string.more, "IMG_9.txt")).assertIsDisplayed()
        assertTrue(files.opened.isEmpty())
    }

    /** The last row has to come out from under the buttons. */
    @Test
    fun theLastRowCanBeScrolledClearOfTheButtons() {
        files.folders[top] = List(60) { FileItem("file ${100 + it}.txt", 5uL, 1_700_000_000L) }
        waitFor("Internal storage")
        text("Internal storage").performClick()
        waitFor("file 100.txt")
        row("file 100.txt").performTouchInput { longClick() }
        waitFor(plural(R.plurals.selected, 1))
        compose.onNode(hasScrollToIndexAction()).performScrollToIndex(60)
        waitFor("file 159.txt")
        val bar = text(string(R.string.delete)).fetchSemanticsNode().boundsInRoot
        assertTrue(row("file 159.txt").fetchSemanticsNode().boundsInRoot.bottom <= bar.top)
    }

    @Test
    fun theFirstPageLeadsToTheSearch() {
        waitFor(string(R.string.search_in, "Internal storage"))
        text(string(R.string.search_in, "Internal storage")).performClick()
        compose.onNode(hasSetTextAction()).performTextInput("img_77.jpg")
        waitFor("IMG_77.jpg")
        // First the search ends, then the storage is left.
        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
        waitFor("IMG_9.txt")
        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
        waitFor(string(R.string.shortcuts))
    }

    /** The gesture shows the folder above, and comes back if the person changes their mind. */
    @Test
    fun theGestureForGoingBackShowsTheFolderAbove() {
        openTop()
        row("DCIM").performClick()
        waitFor("Camera")
        val back = compose.activity.onBackPressedDispatcher
        fun event(progress: Float) = BackEventCompat(0f, 0f, progress, BackEventCompat.EDGE_LEFT)
        compose.runOnUiThread {
            back.dispatchOnBackStarted(event(0f))
            back.dispatchOnBackProgressed(event(0.5f))
        }
        row("Camera").assertIsDisplayed()
        // It is there, but only to look at.
        compose.onAllNodesWithText("IMG_9.txt").assertCountEquals(0)
        assertEquals(top.child("DCIM"), files.browser.place)
        compose.runOnUiThread { back.dispatchOnBackCancelled() }
        row("Camera").assertIsDisplayed()
        compose.runOnUiThread { back.onBackPressed() }
        waitFor("IMG_9.txt")
        assertEquals(top, files.browser.place)
    }

    @Test
    fun filesAreMovedIntoAnotherFolder() {
        openTop()
        row("IMG_9.txt").performTouchInput { longClick() }
        tap(R.string.move)
        waitFor(plural(R.plurals.picked_here, 1))
        // Files are no place for others.
        row("IMG_10.txt").assertIsNotEnabled()
        row("DCIM").performClick()
        waitFor("Camera")
        tap(R.string.move_here)
        waitFor(string(R.string.moved))
        waitFor("IMG_9.txt")
        assertEquals(listOf("Camera", "IMG_9.txt"), names(top.child("DCIM")))
        assertTrue("IMG_9.txt" !in names(top))
        compose.onAllNodesWithText(string(R.string.move_here)).assertCountEquals(0)
    }

    @Test
    fun theFirstPageIsNoPlaceForFiles() {
        openTop()
        button(string(R.string.more, "IMG_9.txt")).performClick()
        waitFor(string(R.string.copy))
        tap(R.string.copy)
        waitFor(plural(R.plurals.picked_here, 1))
        button(string(R.string.back)).performClick()
        waitFor(plural(R.plurals.picked, 1))
        text(string(R.string.copy_here)).assertIsNotEnabled()
        tap(R.string.cancel)
        compose.onAllNodesWithText(string(R.string.copy_here)).assertCountEquals(0)
    }

    @Test
    fun deletingAsksFirst() {
        openTop()
        button(string(R.string.more, "IMG_9.txt")).performClick()
        waitFor(string(R.string.delete))
        tap(R.string.delete)
        waitFor(string(R.string.delete_body))
        text(string(R.string.delete_one, "IMG_9.txt")).assertIsDisplayed()
        tap(R.string.cancel)
        assertTrue("IMG_9.txt" in names(top))
        row("IMG_9.txt").performTouchInput { longClick() }
        row("IMG_10.txt").performClick()
        tap(R.string.delete)
        waitFor(plural(R.plurals.delete_several, 2))
        tap(R.string.delete)
        waitFor(string(R.string.deleted))
        compose.waitUntil(5_000) { rows() == listOf("Ärger.txt") }
        assertEquals(listOf("DCIM", "Ärger.txt"), names(top))
    }

    @Test
    fun aNewNameIsAskedForUntilItIsRight() {
        openTop()
        button(string(R.string.more, "IMG_9.txt")).performClick()
        waitFor(string(R.string.rename))
        tap(R.string.rename)
        val field = compose.onNode(hasSetTextAction())
        // Only the name is selected, not what kind of file it is.
        field.performTextInput("img_10")
        tap(R.string.rename)
        waitFor(string(R.string.name_taken))
        field.performTextReplacement("a:b.txt")
        compose.onAllNodesWithText(string(R.string.name_taken)).assertCountEquals(0)
        tap(R.string.rename)
        waitFor(string(R.string.name_character, ":"))
        field.performTextReplacement("New.txt")
        tap(R.string.rename)
        waitFor("New.txt")
        assertTrue("IMG_9.txt" !in names(top))
    }

    @Test
    fun aFolderIsCreated() {
        openTop()
        button(string(R.string.new_folder)).performClick()
        waitFor(string(R.string.create))
        tap(R.string.create)
        waitFor(string(R.string.name_empty))
        compose.onNode(hasSetTextAction()).performTextInput("Trips")
        tap(R.string.create)
        waitFor("Trips")
        compose.onAllNodesWithText(string(R.string.create)).assertCountEquals(0)
    }

    @Test
    fun aRunningJobCanBeStopped() {
        files.gate = Semaphore(0)
        openTop()
        button(string(R.string.more, "IMG_9.txt")).performClick()
        waitFor(string(R.string.copy))
        tap(R.string.copy)
        waitFor(string(R.string.copy_here))
        // The time in which the button does nothing goes by only when the test wants it.
        compose.mainClock.autoAdvance = false
        tap(R.string.copy_here)
        compose.mainClock.advanceTimeBy(100)
        // It is where the other button was, so somebody could tap it twice.
        val cancel = compose.onNode(hasClickAction().and(hasText(string(R.string.cancel))))
        cancel.performClick()
        compose.mainClock.advanceTimeBy(100)
        cancel.assertIsNotEnabled()
        compose.mainClock.autoAdvance = true
        compose.waitUntil(5_000) { runCatching { cancel.assertIsEnabled() }.isSuccess }
        // The files can still be looked at.
        row("DCIM").performClick()
        waitFor("Camera")
        text(string(R.string.copying)).assertIsDisplayed()
        tap(R.string.cancel)
        waitFor(string(R.string.stopped))
        compose.onAllNodesWithText(string(R.string.copying)).assertCountEquals(0)
        assertEquals(listOf("Camera"), names(top.child("DCIM")))
    }

    @Test
    fun tooLittleSpaceIsExplained() {
        files.problem = ChangeProblem.NoSpace(3_000_000_000uL, 1_000_000_000uL)
        openTop()
        button(string(R.string.more, "IMG_9.txt")).performClick()
        waitFor(string(R.string.copy))
        tap(R.string.copy)
        tap(R.string.copy_here)
        waitFor(string(R.string.space_title))
        val sizes = listOf(3_000_000_000, 1_000_000_000).map { Formatter.formatShortFileSize(compose.activity, it) }
        text(string(R.string.space_body, sizes[0], sizes[1])).assertIsDisplayed()
        tap(R.string.close)
        compose.onAllNodesWithText(string(R.string.space_title)).assertCountEquals(0)
    }

    /** Something else can fill the storage while the job runs. */
    @Test
    fun aJobThatWasDoneInPartNeverSaysThatNothingChanged() {
        files.report = JobReport(1u, 1u, 1u, ChangeProblem.NoSpace(2uL, 1uL), emptyList())
        openTop()
        row("IMG_9.txt").performTouchInput { longClick() }
        tap(R.string.copy)
        tap(R.string.copy_here)
        waitFor(string(R.string.not_copied))
        val parts = listOf(plural(R.plurals.left_copy, 1), string(R.string.why_full), plural(R.plurals.kept, 1))
        text(parts.joinToString("\n\n")).assertIsDisplayed()
    }

    @Test
    fun withOnlyPhotosNothingCanBeChanged() {
        openTop()
        show(FileAccess.Photos)
        waitFor(string(R.string.only_photos))
        compose.onAllNodesWithContentDescription(string(R.string.new_folder)).assertCountEquals(0)
        row("IMG_9.txt").performTouchInput { longClick() }
        compose.onAllNodesWithText(plural(R.plurals.selected, 1)).assertCountEquals(0)
        compose.runOnUiThread { files.opened.clear() }
        button(string(R.string.more, "IMG_10.txt")).performClick()
        waitFor(string(R.string.open))
        compose.onAllNodesWithText(string(R.string.delete)).assertCountEquals(0)
    }

    /** Whoever can't see the screen needs a name for everything that does something. */
    @Test
    fun everythingThatDoesSomethingHasAName() {
        openTop()
        val nameless = SemanticsMatcher("has no name") { node ->
            node.config.getOrNull(SemanticsActions.OnClick) != null &&
                node.config.getOrNull(SemanticsProperties.Text).isNullOrEmpty() &&
                node.config.getOrNull(SemanticsProperties.ContentDescription).isNullOrEmpty()
        }
        compose.onAllNodes(nameless).assertCountEquals(0)
        compose.onAllNodes(isRoot()).onFirst().assertIsDisplayed()
    }
}
