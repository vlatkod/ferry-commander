// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.activity.compose.setContent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.test.ext.junit.runners.AndroidJUnit4
import freight.commander.R
import freight.core.FileItem
import freight.core.KnownMac
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class SettingsScreenTest {
    @get:Rule val compose = createAndroidComposeRule<MainActivity>()

    private var shared = FileAccess.AllFiles
    private val access = AccessState { shared }
    private val macs = FakeMacs(listOf(KnownMac("1", "Studio Mac")))
    private lateinit var choices: Choices
    private lateinit var files: FakeFiles
    private val asked = mutableListOf<String>()
    private val camera = object : CameraAccess {
        override var state by mutableStateOf(CameraState.NotAsked)
        override fun ask() {
            asked += "camera"
        }

        override fun failed() = Unit
    }
    private val notifications = object : NotificationAccess {
        override var isAllowed by mutableStateOf(false)
        override var isOpen by mutableStateOf(true)
        override fun askOnce() = Unit
        override fun ask() {
            asked += "notifications"
        }
    }
    private val requests = object : AccessRequests {
        override var refusal = Refusal.None
        override var isAccepted = false
        override fun openAllFiles() {
            asked += "all files"
        }

        override fun askForPhotos() = Unit
        override fun openAppSettings() {
            asked += "app settings"
        }
    }

    @Before
    fun openSettings() {
        val context = compose.activity.applicationContext
        context.deleteSharedPreferences("test")
        val memory = Memory(context, "test").apply { isWelcomed = true }
        choices = testChoices(context)
        val language = testLanguage(context)
        files = FakeFiles(PhoneFiles(context))
        files.hidden = { choices.showsHidden && access.current == FileAccess.AllFiles }
        files.folders[Place(1uL)] = listOf(FileItem("Documents", null, null), FileItem(".nomedia", 0uL, null))
        files.folders[Place(1uL).child("Documents")] = emptyList()
        compose.runOnUiThread {
            macs.list.inFront(true)
            compose.activity.setContent {
                FreightTheme(choices.theme.isDark()) {
                    App(access, memory, choices, language, requests, files, macs.list, camera, notifications)
                }
            }
        }
        tab(R.string.settings)
        wait(hasText("Studio Mac"))
    }

    private fun string(id: Int, vararg values: Any) = compose.activity.getString(id, *values)
    private fun icon(id: Int) = compose.onNodeWithContentDescription(string(id))
    private fun tab(id: Int) {
        compose.onNode(hasText(string(id)) and isSelectable()).performClick()
    }
    private fun row(id: Int) = compose.onNode(hasText(string(id)) and hasClickAction()).performScrollTo()
    private fun button(id: Int) = compose.onNodeWithText(string(id))
    private fun back() = compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
    private fun wait(what: SemanticsMatcher) = compose.waitUntil(5_000) { compose.onAllNodes(what).fetchSemanticsNodes().isNotEmpty() }

    @Test
    fun thePhoneGetsAnotherName() {
        row(R.string.phone_name).assertTextContains(compose.activity.ownName()).performClick()
        val field = compose.onNode(hasSetTextAction())
        field.performTextReplacement("  ")
        button(R.string.save).performClick()
        assertNull("a phone always has a name", choices.phoneName)
        field.performTextReplacement("x".repeat(30))
        field.performTextInput("y")
        field.assertTextContains("x".repeat(30))
        field.performTextReplacement("")
        // Of what is pasted, the beginning stays.
        field.performTextReplacement("ü".repeat(40))
        field.assertTextContains("ü".repeat(30))
        field.performTextReplacement(" Kitchen\u202E phone ")
        button(R.string.save).performClick()
        row(R.string.phone_name).assertTextContains("Kitchen phone")
        assertEquals("Kitchen phone", choices.phoneName)
        compose.waitUntil(5_000) { "rename Kitchen phone" in macs.calls }
    }

    @Test
    fun hiddenFilesAreShownAtOnce() {
        row(R.string.show_hidden).assertIsOff().performClick()
        row(R.string.show_hidden).assertIsOn()
        back()
        compose.onNodeWithText("Internal storage").performClick()
        wait(hasText(".nomedia"))
        // Whoever sees them can also make one.
        icon(R.string.new_folder).performClick()
        compose.onNode(hasSetTextAction()).performTextInput(".secret")
        button(R.string.create).performClick()
        wait(hasText(".secret"))
        back()
        tab(R.string.settings)
        row(R.string.show_hidden).performClick()
        tab(R.string.files)
        compose.onNodeWithText("Internal storage").performClick()
        wait(hasText("Documents"))
        compose.onNodeWithText(".nomedia").assertDoesNotExist()
    }

    @Test
    fun anOpenFolderIsReadAgain() {
        back()
        compose.onNodeWithText("Internal storage").performClick()
        wait(hasText("Documents"))
        // The settings can be opened from the other tab too.
        tab(R.string.macs)
        tab(R.string.settings)
        row(R.string.show_hidden).performClick()
        tab(R.string.files)
        wait(hasText(".nomedia"))
    }

    /** Both tabs show the Macs, and for a moment both are on the screen. */
    @Test
    fun macsAreLookedForInBothTabs() {
        compose.waitUntil(5_000) { macs.looks.lastOrNull() == true }
        for (one in listOf(R.string.macs, R.string.settings, R.string.macs)) {
            tab(one)
            compose.waitForIdle()
            Thread.sleep(200)
            assertEquals(string(one), true, macs.looks.last())
        }
        tab(R.string.files)
        compose.waitUntil(5_000) { !macs.looks.last() }
    }

    @Test
    fun hiddenFilesNeedAccessToAllFiles() {
        choices.showHidden(true)
        compose.runOnUiThread {
            shared = FileAccess.Photos
            access.refresh()
        }
        row(R.string.show_hidden).assertIsOff().assertIsNotEnabled().assertTextContains(string(R.string.show_hidden_no_access))
        row(R.string.settings_sees).assertTextContains(string(R.string.sees_photos))
        assertTrue("it comes back with the access", choices.showsHidden)
    }

    @Test
    fun whatMacsSeeCanBeChanged() {
        row(R.string.settings_sees).assertTextContains(string(R.string.sees_all)).performClick()
        assertEquals("only Android can take it away", listOf("all files"), asked)
        row(R.string.settings_sees).assertIsDisplayed()
        compose.runOnUiThread {
            shared = FileAccess.Photos
            access.refresh()
        }
        row(R.string.settings_sees).performClick()
        button(R.string.access_open).assertIsDisplayed()
        back()
        row(R.string.settings_sees).assertIsDisplayed()
    }

    @Test
    fun aMacIsRemovedAfterAQuestion() {
        val remove = compose.onNodeWithContentDescription(string(R.string.mac_action, string(R.string.mac_remove), "Studio Mac"))
        remove.performScrollTo().performClick()
        compose.onNodeWithText(string(R.string.mac_remove_title, "Studio Mac")).assertIsDisplayed()
        button(R.string.cancel).performClick()
        remove.performClick()
        // The other one is still there behind the question.
        compose.onAllNodesWithText(string(R.string.mac_remove)).onLast().performClick()
        wait(hasText(string(R.string.settings_no_macs)))
    }

    @Test
    fun aCameraThatFailsIsStillAllowed() {
        compose.runOnUiThread { camera.state = CameraState.Broken }
        row(R.string.permission_camera).assertTextContains(string(R.string.permission_allowed))
        compose.runOnUiThread { camera.state = CameraState.Missing }
        compose.onNodeWithText(string(R.string.permission_camera)).assertDoesNotExist()
    }

    @Test
    fun permissionsSayWhatAndroidAllows() {
        row(R.string.permission_notifications).assertTextContains(string(R.string.permission_notifications_open)).performClick()
        row(R.string.permission_camera).assertTextContains(string(R.string.permission_camera_open)).performClick()
        assertEquals(listOf("notifications", "camera"), asked)
        compose.runOnUiThread {
            notifications.isOpen = false
            camera.state = CameraState.Refused
        }
        row(R.string.permission_notifications).assertTextContains(string(R.string.permission_notifications_off))
        row(R.string.permission_camera).assertTextContains(string(R.string.permission_camera_off))
        compose.runOnUiThread {
            notifications.isAllowed = true
            camera.state = CameraState.Allowed
        }
        asked.clear()
        row(R.string.permission_notifications).assertTextContains(string(R.string.permission_allowed)).performClick()
        row(R.string.permission_camera).assertTextContains(string(R.string.permission_allowed)).performClick()
        assertEquals("only Android can take them away", listOf("app settings", "app settings"), asked)
    }

    @Test
    fun theThemeIsUsedAtOnce() {
        row(R.string.theme).assertTextContains(string(R.string.as_phone)).performClick()
        button(R.string.theme_dark).performClick()
        row(R.string.theme).assertTextContains(string(R.string.theme_dark))
        assertEquals(ThemeChoice.Dark, choices.theme)
        assertEquals("it stays", ThemeChoice.Dark, Choices(compose.activity, "test_settings").theme)
    }

    @Test
    fun theColoursOfTheWallpaperCanBeUsed() {
        assumeTrue(hasWallpaperColors)
        row(R.string.wallpaper).assertIsOff().performClick()
        row(R.string.wallpaper).assertIsOn()
        assertTrue("it stays", Choices(compose.activity, "test_settings").usesWallpaper)
    }

    @Test
    fun thePageKeepsItsPlace() {
        row(R.string.licences).assertIsDisplayed()
        tab(R.string.macs)
        tab(R.string.settings)
        compose.onNodeWithText(string(R.string.licences)).assertIsDisplayed()
    }

    @Test
    fun theLicencesAreInTheApp() {
        row(R.string.licences).performClick()
        wait(hasText("Mozilla Public License", substring = true))
        icon(R.string.back).performClick()
        row(R.string.licences).assertIsDisplayed()
        // The same page as before, and then the one below it.
        back()
        compose.onNodeWithText("Internal storage").assertIsDisplayed()
        assertFalse(compose.activity.isFinishing)
    }
}
