// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import freight.core.FileItem
import org.junit.Assert.assertEquals
import org.junit.Test

class PlacesTest {
    @Test
    fun aPathLeadsUpAndDown() {
        val top = Place(1uL)
        val camera = top.child("DCIM").child("Camera")
        assertEquals("/DCIM/Camera", camera.path)
        assertEquals(listOf("DCIM", "Camera"), camera.names)
        assertEquals(top.child("DCIM"), camera.parent)
        assertEquals(top, camera.parent?.parent)
        assertEquals(null, top.parent)
        assertEquals(listOf(top, top.child("DCIM"), camera), (0..2).map(camera::upTo))
    }

    @Test
    fun picturesStartWithTheNewest() {
        fun order(path: String) = usualOrder(Place(1uL, path))
        assertEquals(SortOrder.Newest, order("/DCIM/Camera"))
        assertEquals(SortOrder.Newest, order("/Pictures"))
        assertEquals(SortOrder.Name, order("/"))
        assertEquals(SortOrder.Name, order("/Download/Pictures"))
    }

    @Test
    fun foldersComeFirstInEveryOrder() {
        val top = Place(1uL)
        val rows = listOf(
            FileItem("b", 5uL, 30), FileItem("a", 5uL, 10), FileItem("c", 9uL, null),
            FileItem("z", null, 20), FileItem("y", null, 40),
        ).map { Entry(top, it) }
        fun names(order: SortOrder) = rows.sorted(order) { it }.joinToString("") { it.item.name }
        assertEquals("yzabc", names(SortOrder.Name))
        // One without a date comes last.
        assertEquals("yzbac", names(SortOrder.Newest))
        assertEquals("yzcab", names(SortOrder.Largest))
    }

    @Test
    fun theKindDecidesAboutThePicture() {
        fun kindOf(type: String?) = kind(FileItem("x", 1uL, null), type)
        assertEquals(Kind.Photo, kindOf("image/heic"))
        assertEquals(Kind.Video, kindOf("video/mp4"))
        assertEquals(Kind.Music, kindOf("audio/flac"))
        assertEquals(Kind.Package, kindOf("application/zip"))
        assertEquals(Kind.Document, kindOf("application/pdf"))
        assertEquals(Kind.Document, kindOf(null))
        assertEquals(Kind.Folder, kind(FileItem("x.jpg", null, null), "image/jpeg"))
    }
}
