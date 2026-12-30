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

    @Test
    fun aRefusalForGoodIsNoticed() {
        // The first refusal.
        assertEquals(Refusal.Refused, refusal(wantedBefore = false, wantsNow = true, wasRefused = false))
        // The second one is for good, and Android doesn't ask again after it.
        assertEquals(Refusal.ForGood, refusal(wantedBefore = true, wantsNow = false, wasRefused = true))
        assertEquals(Refusal.ForGood, refusal(wantedBefore = false, wantsNow = false, wasRefused = true))
        // The person has tapped beside the first question. That is no answer.
        assertEquals(Refusal.Refused, refusal(wantedBefore = false, wantsNow = false, wasRefused = false))
    }
}
