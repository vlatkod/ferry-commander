// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import freight.core.FileItem
import freight.core.FileProblem
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.Semaphore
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

        override fun search(place: Place, text: String, found: (List<Entry>) -> Unit) {
            for ((folder, items) in folders) {
                if (!folder.path.startsWith(place.path)) continue
                found(items.filter { text in it.name }.map { Entry(folder, it) })
                gate?.acquire()
            }
        }

        override fun sort(rows: List<Entry>, order: SortOrder) = rows.sorted(order) { it }
    }

    private class FakeMemory : BrowserMemory {
        override var place: Place? = null
        override var base = 0
        override var query: String? = null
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
        delay(300)
        browser.back()
        source.gate?.release(100)
        delay(100)
        assertNull(browser.found)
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
