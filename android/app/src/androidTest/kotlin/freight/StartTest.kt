// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import freight.core.NameProblem
import freight.core.coreVersion
import freight.core.nameProblem
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class StartTest {
    @get:Rule val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun theScreenShowsTextFromRust() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val version = context.packageManager.getPackageInfo(context.packageName, 0).versionName
        assertEquals(version, coreVersion())
        compose.onNodeWithText("Freight Commander").assertIsDisplayed()
        compose.onNodeWithText(context.getString(freight.commander.R.string.version, version)).assertIsDisplayed()
    }

    @Test
    fun namesAreCheckedByTheCore() {
        assertNull(nameProblem("Trip", emptyList()))
        assertEquals(NameProblem.Reserved, nameProblem("..", emptyList()))
        assertEquals(NameProblem.Taken, nameProblem("trip", listOf("Trip")))
        assertEquals(NameProblem.Forbidden("/"), nameProblem("a/b", emptyList()))
    }
}
