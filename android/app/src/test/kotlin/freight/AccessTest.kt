// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.Manifest.permission
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AccessTest {
    private fun access(sdk: Int, vararg granted: String, managesAll: Boolean = false) =
        fileAccess(sdk, managesAll) { it in granted }

    @Test
    fun allFilesWinOverEverything() {
        for (sdk in 30..37) {
            assertEquals(FileAccess.AllFiles, access(sdk, managesAll = true))
            assertEquals(FileAccess.Nothing, access(sdk))
            // The place in photos says nothing about the photos.
            assertEquals(FileAccess.Nothing, access(sdk, permission.ACCESS_MEDIA_LOCATION))
        }
    }

    @Test
    fun whatIsAskedForIsEnoughForPhotos() {
        for (sdk in 30..37) {
            val asked = photoPermissions(sdk)
            assertEquals(FileAccess.Photos, access(sdk, *asked.toTypedArray()))
            assertTrue(permission.ACCESS_MEDIA_LOCATION in asked)
            assertFalse(permission.ACCESS_MEDIA_LOCATION == asked.first())
        }
    }

    @Test
    fun aSelectionIsNotAllPhotos() {
        val chosen = permission.READ_MEDIA_VISUAL_USER_SELECTED
        assertEquals(FileAccess.ChosenPhotos, access(34, chosen))
        assertEquals(FileAccess.ChosenPhotos, access(36, permission.READ_MEDIA_IMAGES))
        // Older versions don't know this, and an old permission means nothing on newer ones.
        assertEquals(FileAccess.Nothing, access(33, chosen))
        assertEquals(FileAccess.Nothing, access(33, permission.READ_EXTERNAL_STORAGE))
    }

    private class Remembered(override var hasRefusedPhotos: Boolean = false) : RefusalMemory

    /** Android as it is: it wants an explanation only between the first and the second refusal. */
    private class Android(val memory: RefusalMemory) {
        var refusals = 0

        /** Asks. Android shows the question only if there were fewer than two refusals. */
        fun ask(says: Boolean?): Refusal {
            val wantedBefore = refusals == 1
            val isShown = refusals < 2
            val hasAccess = isShown && says == true
            if (hasAccess) refusals = 0
            if (isShown && says == false) refusals += 1
            return memory.answer(hasAccess, wantedBefore, wantsNow = refusals == 1)
        }
    }

    @Test
    fun aRefusalForGoodIsNoticed() {
        val android = Android(Remembered())
        assertEquals(Refusal.Refused, android.ask(says = false))
        assertEquals(Refusal.ForGood, android.ask(says = false))
        // Now the question isn't shown any more, also after the next start.
        assertEquals(Refusal.ForGood, android.ask(says = false))
        assertEquals(Refusal.ForGood, android.ask(says = true))
    }

    @Test
    fun closingTheQuestionIsNoRefusal() {
        val android = Android(Remembered())
        repeat(3) { assertEquals(Refusal.Refused, android.ask(says = null)) }
        assertEquals(Refusal.None, android.ask(says = true))
    }

    /** That counts as the first refusal for Android, but the app wasn't there. */
    @Test
    fun aRefusalAfterAccessWasTakenBackIsRemembered() {
        val android = Android(Remembered())
        assertEquals(Refusal.None, android.ask(says = true))
        android.refusals = 1
        assertEquals(Refusal.ForGood, android.ask(says = false))
        assertEquals(Refusal.ForGood, android.ask(says = false))
        // Allowed in Android's settings, and taken back by asking anew.
        android.refusals = 0
        assertEquals(Refusal.None, android.ask(says = true))
        assertEquals(Refusal.Refused, android.ask(says = false))
    }
}
