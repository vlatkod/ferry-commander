// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class RoomTest {
    private val book = Fold(isStanding = false, 401.dp, 401.dp)
    private val standing = Fold(isStanding = true, 401.dp, 401.dp)

    private fun areas(width: Int, height: Int, fold: Fold? = null, textScale: Float = 1f) =
        Room(width.dp, height.dp, fold, textScale).areas

    @Test
    fun widerWindowsShowMore() {
        assertEquals(1, areas(412, 915))
        assertEquals(1, areas(839, 1280))
        assertEquals(2, areas(840, 1280))
        assertEquals(2, areas(1199, 800))
        assertEquals(3, areas(1200, 800))
        // A phone on its side, too.
        assertEquals(2, areas(915, 412))
    }

    @Test
    fun aFoldMakesTwoAreas() {
        assertEquals(2, areas(802, 802, book))
        assertEquals(2, areas(802, 802, standing))
        // A small phone that folds in the middle, too.
        assertEquals(2, areas(412, 915, standing))
        // Half of a narrow window is too little.
        assertEquals(1, areas(412, 915, Fold(isStanding = false, 206.dp, 206.dp)))
        assertNull(Room(412.dp, 915.dp, book).book)
    }

    /** As when two apps share the screen. */
    @Test
    fun aFoldNearTheEdgeDividesNothing() {
        val late = Fold(isStanding = false, 441.dp, 441.dp)
        assertEquals(1, areas(617, 800, late))
        assertEquals(2, areas(882, 800, late))
        assertNull(Room(800.dp, 600.dp, standing.copy(start = 401.dp, end = 401.dp)).standing)
        // Places next to the tabs need more.
        assertNull(Room(620.dp, 800.dp, Fold(isStanding = false, 300.dp, 300.dp)).book)
    }

    @Test
    fun dialogsAreInTheMiddleOfOneHalf() {
        fun Room.middle(isTyped: Boolean = false, isToLeft: Boolean = false) =
            shift(isTyped, isToLeft).let { (width / 2 + it.x).value to (height / 2 + it.y).value }
        val open = Room(820.dp, 800.dp, Fold(isStanding = false, 400.dp, 420.dp))
        assertEquals(620f to 400f, open.middle())
        assertEquals(200f to 400f, open.middle(isToLeft = true))
        val stands = Room(800.dp, 820.dp, Fold(isStanding = true, 400.dp, 420.dp))
        assertEquals(400f to 620f, stands.middle())
        // Above the keyboard.
        assertEquals(400f to 200f, stands.middle(isTyped = true))
        assertEquals(400f to 410f, Room(800.dp, 820.dp).middle())
    }

    @Test
    fun theDeviceIsATabletByItsSize() {
        assertTrue(isTablet(1600, 2560, 320))
        assertTrue(isTablet(1920, 1200, 240))
        assertFalse(isTablet(1080, 2400, 420))
        assertFalse(isTablet(1440, 3120, 560))
    }

    @Test
    fun theTabsAreAtTheSideWhereThereIsRoom() {
        assertFalse(Room(599.dp, 900.dp).hasRail)
        assertTrue(Room(600.dp, 900.dp).hasRail)
        assertFalse(Room(915.dp, 412.dp).hasRail)
        assertFalse(Room(802.dp, 802.dp, standing).hasRail)
        assertTrue(Room(802.dp, 802.dp, book).hasRail)
    }

    @Test
    fun largeTextNeedsMoreRoom() {
        assertEquals(1, areas(1024, 768, textScale = 2f))
        assertEquals(2, areas(1280, 800, textScale = 1.3f))
        // A fold stays where it is.
        assertEquals(2, areas(802, 802, book, textScale = 2f))
    }
}
