// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Test

class GalleryTest {
    private val scans = LinkedBlockingQueue<List<String>>()

    private fun next() = checkNotNull(scans.poll(5, TimeUnit.SECONDS)) { "nothing was scanned" }

    @Test
    fun everyFileIsScannedAndSeveralAtOnce() {
        val gallery = Gallery(pause = 50) { scans += it.toList() }
        val paths = (1..450).map { "/storage/emulated/0/DCIM/$it.jpg" }
        paths.forEach(gallery::tell)
        gallery.tell(paths.first())
        val scanned = ArrayList<String>()
        var count = 0
        while (scanned.size < paths.size) {
            scanned += next()
            count += 1
        }
        assertEquals(paths, scanned.distinct())
        assertEquals("not one by one: $count", true, count < 45)
        // One that comes later.
        gallery.tell("/storage/emulated/0/late.jpg")
        assertEquals(listOf("/storage/emulated/0/late.jpg"), next())
    }
}
