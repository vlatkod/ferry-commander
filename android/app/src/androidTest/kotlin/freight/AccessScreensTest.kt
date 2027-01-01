// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.activity.compose.setContent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import freight.commander.R
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** The ways through the first screens, with answers that no phone has to give. */
@RunWith(AndroidJUnit4::class)
class AccessScreensTest {
    @get:Rule val compose = createAndroidComposeRule<MainActivity>()

    private var shared = FileAccess.Nothing
    private val access = AccessState { shared }
    private lateinit var memory: Memory
    private lateinit var choices: Choices
    private lateinit var language: AppLanguage
    private lateinit var files: FakeFiles

    /** Notes what the app asks for, and lets a test answer. */
    private val requests = object : AccessRequests {
        override var refusal by mutableStateOf(Refusal.None)
        override var isAccepted by mutableStateOf(false)
        val asked = mutableListOf<String>()

        override fun openAllFiles() {
            asked += "all files"
        }

        override fun askForPhotos() {
            asked += "photos"
        }

        override fun openAppSettings() {
            asked += "app settings"
        }
    }

    @Before
    fun startForTheFirstTime() {
        val context = compose.activity.applicationContext
        context.deleteSharedPreferences("test")
        memory = Memory(context, "test")
        choices = testChoices(context)
        language = testLanguage(context)
        files = FakeFiles(PhoneFiles(context))
        show()
    }

    /** As if the app were opened again. */
    private fun show() = compose.runOnUiThread {
        compose.activity.setContent { FreightTheme { App(access, memory, choices, language, requests, files, FakeMacs().list, NoCamera, Notified) } }
    }

    private fun share(now: FileAccess) = compose.runOnUiThread {
        shared = now
        access.refresh()
    }

    private fun text(id: Int) = compose.onNodeWithText(compose.activity.getString(id))
    private fun tap(id: Int) = text(id).performClick()

    /** The title, and not the tab with the same name. */
    private fun filesPage() =
        compose.onNode(SemanticsMatcher.expectValue(SemanticsProperties.PaneTitle, compose.activity.getString(R.string.files)))

    @Test
    fun nothingIsAskedForAtTheStart() {
        text(R.string.welcome_title).assertIsDisplayed()
        tap(R.string.welcome_start)
        text(R.string.access_title).assertIsDisplayed()
        assertEquals(emptyList<String>(), requests.asked)
        assertTrue(memory.isWelcomed)
    }

    @Test
    fun allFilesAreAllowed() {
        tap(R.string.welcome_start)
        tap(R.string.access_open)
        assertEquals(listOf("all files"), requests.asked)
        share(FileAccess.AllFiles)
        filesPage().assertIsDisplayed()
        text(R.string.no_access_title).assertDoesNotExist()
        text(R.string.change).assertDoesNotExist()
        // The welcome comes only once.
        show()
        filesPage().assertIsDisplayed()
    }

    @Test
    fun afterARefusalThereIsAWayOn() {
        tap(R.string.welcome_start)
        tap(R.string.access_photos)
        requests.refusal = Refusal.Refused
        text(R.string.no_access_title).assertIsDisplayed()
        text(R.string.access_app_settings).assertIsDisplayed()
        // Asking again is up to the person.
        assertEquals(listOf("photos"), requests.asked)
        tap(R.string.access_photos)
        assertEquals(listOf("photos", "photos"), requests.asked)

        // The app opens without access too, and shows how to change that.
        compose.onNodeWithContentDescription(compose.activity.getString(R.string.back)).performClick()
        filesPage().assertIsDisplayed()
        text(R.string.no_access_title).assertIsDisplayed()
        tap(R.string.no_access_fix)
        text(R.string.access_title).assertIsDisplayed()
    }

    @Test
    fun afterARefusalForGoodOnlyTheSettingsHelp() {
        tap(R.string.welcome_start)
        tap(R.string.access_photos)
        requests.refusal = Refusal.ForGood
        text(R.string.no_access_for_good).assertIsDisplayed()
        text(R.string.access_photos).assertDoesNotExist()
        tap(R.string.access_app_settings)
        assertEquals(listOf("photos", "app settings"), requests.asked)
        share(FileAccess.Photos)
        text(R.string.only_photos).assertIsDisplayed()
    }

    @Test
    fun accessThatIsTakenBackIsNoticedAtOnce() {
        share(FileAccess.AllFiles)
        // An app that has access already doesn't ask.
        tap(R.string.welcome_start)
        filesPage().assertIsDisplayed()
        share(FileAccess.Nothing)
        text(R.string.no_access_title).assertIsDisplayed()
        share(FileAccess.Photos)
        text(R.string.only_photos).assertIsDisplayed()
        text(R.string.no_access_title).assertDoesNotExist()
    }

    /** The same kind of access, with other photos. */
    @Test
    fun choosingOtherPhotosLeadsBackToTheFiles() {
        share(FileAccess.ChosenPhotos)
        tap(R.string.welcome_start)
        repeat(2) {
            tap(R.string.change)
            tap(R.string.access_other_photos)
            requests.isAccepted = true
            text(R.string.only_chosen).assertIsDisplayed()
        }
    }

    /** The page was open meanwhile, and nothing was shared for a moment. */
    @Test
    fun theSameAccessAgainLeadsBackToTheFiles() {
        share(FileAccess.Photos)
        tap(R.string.welcome_start)
        tap(R.string.change)
        text(R.string.access_title).assertIsDisplayed()
        share(FileAccess.Nothing)
        text(R.string.access_title).assertIsDisplayed()
        share(FileAccess.Photos)
        text(R.string.only_photos).assertIsDisplayed()
    }

    @Test
    fun aSelectionOfPhotosCanBeChanged() {
        share(FileAccess.ChosenPhotos)
        tap(R.string.welcome_start)
        text(R.string.only_chosen).assertIsDisplayed()
        tap(R.string.change)
        // The page stays until something is different.
        text(R.string.access_title).assertIsDisplayed()
        tap(R.string.access_other_photos)
        assertEquals(listOf("photos"), requests.asked)
        share(FileAccess.Photos)
        text(R.string.only_photos).assertIsDisplayed()
        tap(R.string.change)
        text(R.string.access_photos).assertDoesNotExist()
        text(R.string.access_other_photos).assertDoesNotExist()
    }
}

/** For tests that have nothing to do with Macs. */
object NoCamera : CameraAccess {
    override val state = CameraState.Missing
    override fun ask() = Unit
    override fun failed() = Unit
}
