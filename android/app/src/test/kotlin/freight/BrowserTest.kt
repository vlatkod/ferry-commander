// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import freight.core.FileItem
import freight.core.FileProblem
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.Semaphore
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BrowserTest {
    private val phone = Storage(1uL, "Internal storage", isInternal = true, 100uL, 50uL)
    private val card = Storage(2uL, "SD card", isInternal = false, 100uL, 50uL)
    private val top = Place(1uL)

    private class FakeSource : FileSource {
        @Volatile var storages = emptyList<Storage>()
        val folders = ConcurrentHashMap<Place, List<FileItem>>()
        val problems = ConcurrentHashMap<Place, FileProblem>()

        /** With this, every page after the first needs a permit. */
        @Volatile var gate: Semaphore? = null

        override fun storages() = storages
        override fun isFolder(place: Place) = folders.containsKey(place)

        override fun read(place: Place, page: (List<FileItem>) -> Unit): ULong {
            problems[place]?.let { throw it }
            val items = folders[place] ?: throw FileProblem.Gone()
            items.chunked(2).forEachIndexed { index, part ->
                if (index > 0) gate?.acquire()
                page(part)
            }
            return 0uL
        }

        val searches = AtomicInteger()

        override fun search(place: Place, text: String, found: (List<Entry>) -> Unit) {
            searches.incrementAndGet()
            if (storages.isNotEmpty() && storages.none { it.id == place.storage }) throw FileProblem.Gone()
            for ((folder, items) in folders) {
                if (!folder.path.startsWith(place.path)) continue
                found(items.filter { text in it.name }.map { Entry(folder, it) })
                gate?.acquire()
            }
        }

        override fun sort(rows: List<Entry>, order: SortOrder) = rows.sorted(order) { it }
        override fun arePictures(rows: List<Entry>) = rows.all { it.item.name.endsWith(".jpg") }
    }

    private class FakeMemory : BrowserMemory {
        override var place: Place? = null
        override var base = 0
        override var query: String? = null
        override var storageName: String? = null
        override var order: SortOrder? = null
    }

    private val main = Executors.newSingleThreadExecutor().asCoroutineDispatcher()
    private val scope = CoroutineScope(main + SupervisorJob())
    private val source = FakeSource()
    private val memory = FakeMemory()

    @After
    fun end() {
        source.gate?.release(1_000)
        scope.cancel()
        main.close()
    }

    private fun folder(name: String) = FileItem(name, null, null)
    private fun file(name: String, modified: Long = 0) = FileItem(name, 1uL, modified)

    private fun test(run: suspend (Browser) -> Unit) = runBlocking {
        withContext(main) { run(Browser(source, memory, scope, Dispatchers.IO)) }
    }

    private suspend fun until(what: () -> Boolean) = withTimeout(5_000) { while (!what()) delay(5) }
    private fun Listed.names() = rows.map { it.item.name }

    private suspend fun Browser.openAndWait(place: Place, isStart: Boolean = false) {
        open(place, isStart)
        until { !folder.isLoading }
    }

    private fun somePlaces() {
        source.storages = listOf(phone, card)
        source.folders[top] = listOf(folder("DCIM"), file("b"), file("a"))
        source.folders[top.child("DCIM")] = listOf(folder("Camera"))
        source.folders[top.child("DCIM").child("Camera")] = listOf(file("old", 1), file("new", 2))
        source.folders[Place(2uL)] = listOf(file("on the card"))
    }

    @Test
    fun backGoesUpAndThenToTheStart() = test { browser ->
        somePlaces()
        assertFalse(browser.back())
        browser.refresh()
        until { browser.storages?.size == 2 && browser.shortcuts.isNotEmpty() }
        assertEquals(mapOf(Shortcut.Camera to top.child("DCIM").child("Camera")), browser.shortcuts)
        browser.openAndWait(top, isStart = true)
        assertEquals(listOf("DCIM", "a", "b"), browser.folder.names())
        browser.openAndWait(top.child("DCIM"))
        browser.openAndWait(top.child("DCIM").child("Camera"))
        assertEquals(listOf("new", "old"), browser.folder.names())
        val way = generateSequence { browser.place?.path.also { browser.back() } }.toList()
        assertEquals(listOf("/DCIM/Camera", "/DCIM", "/"), way)
    }

    @Test
    fun backFromAShortcutLeadsToTheStart() = test { browser ->
        somePlaces()
        browser.refresh()
        val camera = top.child("DCIM").child("Camera")
        browser.openAndWait(camera, isStart = true)
        assertTrue(browser.back())
        assertNull(browser.place)
        // Whoever goes up by the path has left the shortcut.
        browser.openAndWait(camera, isStart = true)
        browser.openAndWait(top)
        browser.openAndWait(top.child("DCIM"))
        browser.back()
        assertEquals(top, browser.place)
    }

    @Test
    fun aFolderThatWasOpenAppearsAtOnce() = test { browser ->
        somePlaces()
        browser.openAndWait(top)
        browser.openAndWait(top.child("DCIM"))
        source.folders[top] = listOf(file("a"), file("b"), file("c"))
        source.gate = Semaphore(0)
        browser.back()
        assertEquals(listOf("DCIM", "a", "b"), browser.folder.names())
        assertTrue(browser.folder.isLoading)
        // Nothing half read replaces it.
        delay(400)
        assertEquals(listOf("DCIM", "a", "b"), browser.folder.names())
        source.gate?.release(10)
        until { !browser.folder.isLoading }
        assertEquals(listOf("a", "b", "c"), browser.folder.names())
    }

    @Test
    fun slowStorageShowsWhatItHas() = test { browser ->
        source.storages = listOf(phone)
        source.folders[top] = List(10) { file("$it") }
        val gate = Semaphore(0)
        source.gate = gate
        browser.open(top)
        delay(350)
        gate.release()
        until { browser.folder.rows.isNotEmpty() }
        assertEquals(4, browser.folder.rows.size)
        assertTrue(browser.folder.isLoading)
        gate.release(10)
        until { !browser.folder.isLoading }
        assertEquals(10, browser.folder.rows.size)
    }

    @Test
    fun aCardThatIsTakenOutLeadsToTheStart() = test { browser ->
        somePlaces()
        browser.refresh()
        until { browser.storages != null }
        browser.openAndWait(Place(2uL), isStart = true)
        source.storages = listOf(phone)
        browser.refresh()
        until { browser.place == null }
        assertEquals(Event.StorageRemoved("SD card"), browser.event)
        assertNull(memory.place)
        // The other storage stays open.
        browser.event = null
        browser.openAndWait(top, isStart = true)
        browser.refresh()
        until { !browser.folder.isLoading }
        assertEquals(top, browser.place)
        assertNull(browser.event)
    }

    @Test
    fun aFolderThatIsGoneLeadsToTheOneAbove() = test { browser ->
        somePlaces()
        browser.refresh()
        val camera = top.child("DCIM").child("Camera")
        browser.openAndWait(camera, isStart = true)
        source.folders -= camera
        source.folders -= top.child("DCIM")
        browser.refresh()
        until { browser.place == top && !browser.folder.isLoading }
        assertEquals(Event.FolderGone, browser.event)
    }

    @Test
    fun aFolderThatIsClosedSaysSo() = test { browser ->
        somePlaces()
        source.problems[top.child("DCIM")] = FileProblem.Denied()
        browser.openAndWait(top.child("DCIM"))
        assertTrue(browser.folder.problem is FileProblem.Denied)
        assertEquals(top.child("DCIM"), browser.place)
    }

    @Test
    fun aFolderWithNothingButPicturesIsKnown() = test { browser ->
        somePlaces()
        val photos = top.child("Photos")
        source.folders[photos] = listOf(file("a.jpg"), file("b.jpg"))
        browser.openAndWait(photos)
        assertTrue(browser.listed.isPictures)
        browser.search("a")
        until { !browser.listed.isLoading }
        assertFalse("found files can be anything", browser.listed.isPictures)
        browser.endSearch()
        source.folders[photos] = listOf(file("a.jpg"), file("b.txt"))
        browser.changed()
        until { !browser.listed.isPictures }
    }

    @Test
    fun theChosenOrderWinsAndStays() = test { browser ->
        somePlaces()
        val camera = top.child("DCIM").child("Camera")
        source.folders[camera] = listOf(file("a", 1), file("b", 2))
        browser.openAndWait(camera)
        assertEquals(listOf("b", "a"), browser.folder.names())
        browser.sortBy(SortOrder.Name)
        until { browser.folder.names() == listOf("a", "b") }
        assertEquals(SortOrder.Name, memory.order)
        assertEquals(SortOrder.Name, Browser(source, memory, scope, Dispatchers.IO).order)
    }

    @Test
    fun aSearchShowsWhatItFindsMeanwhile() = test { browser ->
        somePlaces()
        browser.openAndWait(top)
        browser.startSearch()
        assertEquals("", browser.query)
        browser.search("o")
        browser.search("ol")
        browser.search("old")
        assertTrue(browser.found!!.isLoading)
        until { browser.found?.isLoading == false }
        val row = browser.found!!.rows.single()
        assertEquals("/DCIM/Camera/old", row.place.path)
        // The first step back ends only the search.
        browser.back()
        assertNull(browser.query)
        assertEquals(top, browser.place)
    }

    @Test
    fun aSearchThatWasLeftShowsNothing() = test { browser ->
        somePlaces()
        browser.openAndWait(top)
        source.gate = Semaphore(0)
        browser.search("a")
        until { source.searches.get() == 1 }
        browser.back()
        source.gate?.release(100)
        delay(100)
        assertNull(browser.found)
    }

    /** Whoever comes back from a file wants to be where they were. */
    @Test
    fun theSameSearchAgainKeepsWhatIsThere() = test { browser ->
        source.storages = listOf(phone)
        source.folders[top] = listOf(file("one a"), file("two a"))
        source.folders[top.child("b")] = listOf(file("three a"))
        source.folders[top.child("c")] = listOf(file("four a"))
        browser.openAndWait(top)
        browser.search("a")
        until { browser.found?.isLoading == false }
        assertEquals(4, browser.found?.rows?.size)
        val gate = Semaphore(0)
        source.gate = gate
        browser.refresh()
        until { source.searches.get() == 2 }
        // A second time doesn't begin again.
        browser.refresh()
        delay(400)
        gate.release()
        delay(100)
        assertEquals(4, browser.found?.rows?.size)
        assertEquals(2, source.searches.get())
        gate.release(10)
        until { browser.found?.isLoading == false }
        assertEquals(4, browser.found?.rows?.size)
    }

    @Test
    fun aSearchOnACardThatIsGoneEnds() = test { browser ->
        somePlaces()
        browser.refresh()
        until { browser.storages != null }
        browser.openAndWait(Place(2uL), isStart = true)
        source.storages = listOf(phone)
        browser.search("card")
        until { browser.found?.isLoading == false }
        assertTrue(browser.found?.problem is FileProblem.Gone)
    }

    /** Android tells about it later than the first read fails. */
    @Test
    fun aCardThatIsTakenOutWhileItIsReadIsNamed() = test { browser ->
        somePlaces()
        browser.refresh()
        until { browser.storages != null }
        val card = Place(2uL)
        source.storages = listOf(phone)
        source.folders -= card
        browser.open(card, isStart = true)
        until { browser.place == null }
        assertEquals(Event.StorageRemoved("SD card"), browser.event)
        assertEquals(listOf(phone), browser.storages)
    }

    @Test
    fun aCardThatIsGoneAfterTheAppWasEndedIsNamed() {
        somePlaces()
        source.storages = listOf(phone)
        memory.place = Place(2uL)
        memory.storageName = "SD card"
        test { browser ->
            browser.refresh()
            until { browser.place == null }
            assertEquals(Event.StorageRemoved("SD card"), browser.event)
        }
    }

    @Test
    fun aNameThatIsThereTwiceIsShownOnce() = test { browser ->
        source.storages = listOf(phone)
        source.folders[top] = listOf(file("a"), file("a"), file("b"), file("a"))
        browser.openAndWait(top)
        assertEquals(listOf("a", "b"), browser.folder.names())
        browser.search("a")
        until { browser.found?.isLoading == false }
        assertEquals(listOf("a"), browser.found?.names())
    }

    @Test
    fun theOpenFolderIsThereAfterTheAppWasEnded() {
        somePlaces()
        memory.place = top.child("DCIM")
        memory.query = "Cam"
        test { browser ->
            assertEquals(top.child("DCIM"), browser.place)
            browser.refresh()
            until { browser.found?.isLoading == false && !browser.folder.isLoading }
            assertEquals(listOf("Camera"), browser.found?.names())
            assertEquals(listOf("Camera"), browser.folder.names())
        }
    }
}
