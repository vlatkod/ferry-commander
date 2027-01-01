// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.ui.test.hasContentDescription
import android.view.KeyEvent
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.material3.SnackbarHostState
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.isOn
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performMultiModalInput
import androidx.compose.ui.test.rightClick
import androidx.test.platform.app.InstrumentationRegistry
import freight.commander.R
import freight.core.FileItem
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test

/** The keys come from the system, as from a real keyboard, so that fields and dialogs get them first. */
@OptIn(ExperimentalTestApi::class)
class KeysAndMouseTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val system = InstrumentationRegistry.getInstrumentation()
    private val top = Place(1uL)
    private val folder = top.child("Folder")
    private lateinit var files: FakeFiles
    private val changes get() = files.changes

    @Before
    fun showFiles() {
        system.setInTouchMode(false)
        files = FakeFiles(PhoneFiles(compose.activity.applicationContext))
        files.folders[top] = listOf(FileItem("Folder", null, null)) + listOf("a", "b", "c", "d").map { FileItem("$it.txt", 3uL, null) }
        files.folders[folder] = listOf(FileItem("inside 1.txt", 5uL, null), FileItem("inside 2.txt", 5uL, null))
        show(FileAccess.AllFiles)
        compose.onNode(hasText("Internal storage") and hasClickAction()).performClick()
        wait(hasText("a.txt"))
    }

    @After
    fun backToFingers() = system.setInTouchMode(true)

    private fun show(access: FileAccess) = compose.runOnUiThread {
        compose.activity.setContent { 
            FreightTheme {
                EscGoesBack()
                FilesScreen(files, access, SnackbarHostState(), onChangeAccess = {})
            }
         }
    }

    private fun string(id: Int, vararg values: Any) = compose.activity.getString(id, *values)
    private fun isThere(what: SemanticsMatcher) = compose.onAllNodes(what).fetchSemanticsNodes().isNotEmpty()
    private fun wait(what: SemanticsMatcher) = compose.waitUntil(5_000) { isThere(what) }
    private fun row(name: String) = compose.onNode(hasText(name) and hasClickAction())

    private fun press(key: Int, meta: Int = 0) {
        for (action in listOf(KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP)) system.sendKeySync(KeyEvent(0, 0, action, key, 0, meta))
        compose.waitForIdle()
    }

    private fun ctrl(key: Int) = press(key, KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON)

    /** With the arrows, until this row has the focus. */
    private fun goTo(name: String) {
        repeat(12) {
            if (isThere(hasText(name) and isFocused())) return
            press(KeyEvent.KEYCODE_DPAD_DOWN)
        }
        error("no way to $name")
    }

    @Test
    fun arrowsMoveAndEnterOpens() {
        goTo("Folder")
        press(KeyEvent.KEYCODE_ENTER)
        // It goes on with the first file there.
        wait(hasText("inside 1.txt") and isFocused())
        press(KeyEvent.KEYCODE_DPAD_DOWN)
        wait(hasText("inside 2.txt") and isFocused())
        press(KeyEvent.KEYCODE_ENTER)
        compose.waitUntil(5_000) { files.opened.size == 1 }
        // Back is where it came from.
        press(KeyEvent.KEYCODE_ESCAPE)
        wait(hasText("Folder") and isFocused())
    }

    /** What scrolls must not lie under the bar above it, or the arrows jump over it. */
    @Test
    fun arrowsFindTheWayBetweenTheBarAndWhatIsBelowIt() {
        goTo("a.txt")
        repeat(8) { press(KeyEvent.KEYCODE_DPAD_UP) }
        wait(hasContentDescription(string(R.string.back)) and isFocused() or (hasContentDescription(string(R.string.new_folder)) and isFocused()) or
            (hasContentDescription(string(R.string.search)) and isFocused()))
        press(KeyEvent.KEYCODE_ESCAPE)
        wait(hasText("Internal storage"))
        repeat(8) { press(KeyEvent.KEYCODE_DPAD_UP) }
        wait(hasText(string(R.string.search_in, "Internal storage")) and isFocused())
        press(KeyEvent.KEYCODE_DPAD_DOWN)
        wait(hasText("Internal storage") and isFocused())
    }

    @Test
    fun spaceSelectsAndKeepsTheFocus() {
        goTo("a.txt")
        press(KeyEvent.KEYCODE_SPACE)
        wait(hasText("a.txt") and isOn() and isFocused())
        press(KeyEvent.KEYCODE_DPAD_DOWN)
        press(KeyEvent.KEYCODE_SPACE)
        assertEquals(listOf("a.txt", "b.txt"), changes.selected.map { it.item.name })
        press(KeyEvent.KEYCODE_SPACE)
        assertEquals(listOf("a.txt"), changes.selected.map { it.item.name })
        ctrl(KeyEvent.KEYCODE_A)
        assertEquals(5, changes.selected.size)
        // And not none the second time.
        ctrl(KeyEvent.KEYCODE_A)
        assertEquals(5, changes.selected.size)
    }

    @Test
    fun filesAreCopiedAndMoved() {
        goTo("a.txt")
        ctrl(KeyEvent.KEYCODE_C)
        assertEquals(Clip(Task.Copy, listOf(top.child("a.txt"))), changes.clip)
        compose.runOnUiThread { files.browser.open(folder) }
        wait(hasText("inside 1.txt"))
        ctrl(KeyEvent.KEYCODE_V)
        wait(hasText("a.txt"))
        assertNull(changes.clip)
        compose.waitUntil(5_000) { changes.worker.task == null }
        goTo("inside 1.txt")
        ctrl(KeyEvent.KEYCODE_X)
        assertEquals(Task.Move, changes.clip?.task)
        // A key that is pressed again changes nothing about that.
        ctrl(KeyEvent.KEYCODE_C)
        press(KeyEvent.KEYCODE_FORWARD_DEL)
        assertEquals(Task.Move, changes.clip?.task)
        assertNull(changes.toDelete)
    }

    @Test
    fun deleteAsksAndKeysWaitForTheAnswer() {
        goTo("b.txt")
        press(KeyEvent.KEYCODE_FORWARD_DEL)
        wait(hasText(string(R.string.cancel)))
        assertEquals(listOf("b.txt"), changes.toDelete?.map { it.item.name })
        // Nothing happens to the files below the question.
        ctrl(KeyEvent.KEYCODE_A)
        ctrl(KeyEvent.KEYCODE_X)
        press(KeyEvent.KEYCODE_F2)
        assertNull(changes.clip)
        assertNull(changes.naming)
        assertTrue(changes.selected.isEmpty())
        press(KeyEvent.KEYCODE_ESCAPE)
        compose.waitUntil(5_000) { changes.toDelete == null }
        // That was about the question, and not about the folder.
        assertEquals(top, files.browser.place)
        assertEquals(5, files.folders.getValue(top).size)
    }

    /** The next key goes on from the same place. */
    @Test
    fun theNextRowGetsTheFocusOfADeletedOne() {
        goTo("b.txt")
        press(KeyEvent.KEYCODE_FORWARD_DEL)
        wait(hasText(string(R.string.cancel)))
        compose.runOnUiThread { changes.delete(isAgreed = true) }
        wait(hasText("c.txt") and isFocused())
    }

    @Test
    fun renamingHasAKeyAndTypingIsSafe() {
        goTo("c.txt")
        press(KeyEvent.KEYCODE_F2)
        wait(hasSetTextAction())
        assertEquals("c.txt", changes.naming?.item?.item?.name)
        // These are about the text.
        ctrl(KeyEvent.KEYCODE_A)
        press(KeyEvent.KEYCODE_FORWARD_DEL)
        press(KeyEvent.KEYCODE_FORWARD_DEL)
        assertNull(changes.toDelete)
        assertTrue(changes.selected.isEmpty())
        compose.runOnUiThread { changes.endNaming() }
    }

    @Test
    fun whileSearchingKeysAreAboutTheText() {
        goTo("a.txt")
        ctrl(KeyEvent.KEYCODE_F)
        wait(hasSetTextAction() and isFocused())
        press(KeyEvent.KEYCODE_D)
        wait(hasSetTextAction() and hasText("d"))
        // The cursor is at the end, so there is nothing to delete. That must not become a file.
        press(KeyEvent.KEYCODE_FORWARD_DEL)
        press(KeyEvent.KEYCODE_F2)
        ctrl(KeyEvent.KEYCODE_V)
        ctrl(KeyEvent.KEYCODE_A)
        assertNull(changes.toDelete)
        assertNull(changes.naming)
        assertTrue(changes.selected.isEmpty())
        press(KeyEvent.KEYCODE_ESCAPE)
        wait(hasText("a.txt"))
        assertNull(files.browser.query)
        // At the top, nothing is left to go back to, and the app stays open.
        repeat(3) { press(KeyEvent.KEYCODE_ESCAPE) }
        wait(hasText("Internal storage"))
    }

    @Test
    fun withoutAccessNothingChanges() {
        show(FileAccess.Photos)
        goTo("a.txt")
        press(KeyEvent.KEYCODE_SPACE)
        press(KeyEvent.KEYCODE_FORWARD_DEL)
        press(KeyEvent.KEYCODE_F2)
        for (key in listOf(KeyEvent.KEYCODE_A, KeyEvent.KEYCODE_C, KeyEvent.KEYCODE_X)) ctrl(key)
        assertNull(changes.toDelete)
        assertNull(changes.naming)
        assertNull(changes.clip)
        assertTrue(changes.selected.isEmpty())
        assertTrue("it was opened", files.opened.isEmpty())
    }

    @Test
    fun aRightClickOpensTheMenu() {
        row("a.txt").performMouseInput { rightClick() }
        wait(hasText(string(R.string.rename)))
        assertTrue(files.opened.isEmpty() && changes.selected.isEmpty())
        press(KeyEvent.KEYCODE_BACK)
        goTo("b.txt")
        press(KeyEvent.KEYCODE_F10, KeyEvent.META_SHIFT_ON or KeyEvent.META_SHIFT_LEFT_ON)
        wait(hasText(string(R.string.rename)))
    }

    @Test
    fun ctrlAndShiftExtendASelection() {
        fun click(name: String, key: Key) = row(name).performMultiModalInput {
            key { keyDown(key) }
            mouse { click() }
            key { keyUp(key) }
        }
        click("a.txt", Key.CtrlLeft)
        compose.waitForIdle()
        assertEquals(listOf("a.txt"), changes.selected.map { it.item.name })
        click("c.txt", Key.ShiftLeft)
        compose.waitForIdle()
        assertEquals(listOf("a.txt", "b.txt", "c.txt"), changes.selected.map { it.item.name })
        click("b.txt", Key.CtrlLeft)
        compose.waitForIdle()
        assertEquals(listOf("a.txt", "c.txt"), changes.selected.map { it.item.name })
        assertTrue(files.opened.isEmpty())
    }
}
