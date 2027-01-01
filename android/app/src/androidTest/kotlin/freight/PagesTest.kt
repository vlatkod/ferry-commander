// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.test.performClick
import org.junit.Assert.assertTrue
import androidx.activity.BackEventCompat
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedDispatcher
import androidx.activity.compose.setContent
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performTouchInput
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class PagesTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private var page by mutableStateOf(1)
    private val tapped = mutableListOf<Int>()

    /** Those on the screen, also if they can't be used. */
    private val drawn = mutableListOf<Int>()

    @Before
    fun show() = compose.runOnUiThread {
        compose.activity.setContent {
            FreightTheme {
                Pages(page, level = { it }, previous = (page - 1).takeIf { it >= 0 }, onBack = { page-- }) { one ->
                    DisposableEffect(one) {
                        drawn += one
                        onDispose { drawn -= one }
                    }
                    Text("page $one", Modifier.fillMaxSize().clickable { tapped += one })
                }
            }
        }
    }

    private fun back(act: OnBackPressedDispatcher.() -> Unit) =
        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.act() }

    private fun event(progress: Float) = BackEventCompat(0f, 0f, progress, BackEventCompat.EDGE_LEFT)

    @Test
    fun theGestureShowsWhereItLeads() {
        back { dispatchOnBackStarted(event(0f)) }
        back { dispatchOnBackProgressed(event(0.5f)) }
        compose.waitForIdle()
        assertEquals(listOf(1, 0), drawn)
        // What is only shown isn't read out, and a tap goes to the open page.
        compose.onNodeWithText("page 0").assertDoesNotExist()
        compose.onNodeWithText("page 1").performClick()
        assertEquals(listOf(1), tapped)
        assertEquals("nothing has happened yet", 1, page)
        back { onBackPressed() }
        compose.onNodeWithText("page 0").assertIsDisplayed()
        compose.onNodeWithText("page 1").assertDoesNotExist()
    }

    @Test
    fun theGestureCanBeTakenBack() {
        back { dispatchOnBackStarted(event(0f)) }
        back { dispatchOnBackProgressed(event(0.5f)) }
        back { dispatchOnBackCancelled() }
        compose.onNodeWithText("page 1").assertIsDisplayed()
        compose.onNodeWithText("page 0").assertDoesNotExist()
        assertEquals(1, page)
        // And everything still works.
        page = 2
        compose.onNodeWithText("page 2").assertIsDisplayed()
    }

    /** The way back takes a moment, in which everything can happen. */
    @Test
    fun anotherPageCanOpenWhileTheGestureIsTakenBack() {
        compose.mainClock.autoAdvance = false
        takeBack()
        page = 2
        end(2)
    }

    @Test
    fun aSecondGestureCanFollowAtOnce() {
        compose.mainClock.autoAdvance = false
        takeBack()
        back { dispatchOnBackStarted(event(0f)) }
        back { dispatchOnBackProgressed(event(0.7f)) }
        compose.mainClock.advanceTimeBy(32)
        back { onBackPressed() }
        end(0)
    }

    @Test
    fun anotherPageCanOpenDuringTheGesture() {
        for (isTakenBack in listOf(true, false)) {
            compose.mainClock.autoAdvance = false
            back { dispatchOnBackStarted(event(0f)) }
            back { dispatchOnBackProgressed(event(0.5f)) }
            compose.mainClock.advanceTimeBy(64)
            page += 2
            val next = page
            compose.mainClock.advanceTimeBy(64)
            back { dispatchOnBackProgressed(event(0.6f)) }
            compose.mainClock.advanceTimeBy(64)
            back { if (isTakenBack) dispatchOnBackCancelled() else onBackPressed() }
            end(next)
        }
    }

    private fun takeBack() {
        back { dispatchOnBackStarted(event(0f)) }
        back { dispatchOnBackProgressed(event(0.5f)) }
        compose.mainClock.advanceTimeBy(64)
        back { dispatchOnBackCancelled() }
        compose.mainClock.advanceTimeBy(48)
    }

    private fun end(wanted: Int) {
        compose.mainClock.autoAdvance = true
        compose.onNodeWithText("page $wanted").assertIsDisplayed()
        assertEquals(wanted, page)
        assertEquals(listOf(wanted), drawn)
    }

    @Test
    fun aPageThatLeavesCanNotBeTapped() {
        compose.mainClock.autoAdvance = false
        page = 0
        compose.mainClock.advanceTimeBy(64)
        assertTrue(1 in drawn)
        compose.onRoot().performTouchInput {
            down(Offset(10f, 10f))
            up()
        }
        compose.mainClock.autoAdvance = true
        compose.waitForIdle()
        assertEquals("only the page that comes", listOf<Int>(), tapped - 0)
    }
}
