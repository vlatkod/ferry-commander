// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.activity.compose.setContent
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performTextInput
import androidx.test.ext.junit.runners.AndroidJUnit4
import freight.commander.R
import freight.core.FileItem
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class FilesScreensTest {
    @get:Rule val compose = createAndroidComposeRule<MainActivity>()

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
        compose.activity.setContent { FreightTheme { FilesScreen(files, access, onChangeAccess = {}) } }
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
        button(string(R.string.sort)).performClick()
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
        button(string(R.string.sort)).performClick()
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
