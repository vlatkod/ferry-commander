// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import freight.commander.R
import freight.core.ChangeProblem
import freight.core.FileItem
import freight.core.FileProblem
import freight.core.JobProgress
import freight.core.JobReport
import freight.core.NameProblem
import java.util.concurrent.CopyOnWriteArrayList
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

class ChangesTest {
    private val top = Place(1uL)
    private val trips = top.child("Trips")
    private val card = Place(2uL)

    /** Notes what it should do. */
    private inner class FakeChanger : FileChanger {
        val done = CopyOnWriteArrayList<String>()
        @Volatile var problem: Exception? = null
        @Volatile var report = JobReport(1u, 0u, 0u, null, emptyList())

        /** With this, a job waits for a permit. */
        @Volatile var gate: Semaphore? = null
        @Volatile var isStopped = false

        override fun rename(item: Place, name: String) {
            problem?.let { throw it }
            done += "rename ${item.path} $name"
        }

        override fun createFolder(parent: Place, name: String) {
            problem?.let { throw it }
            done += "create ${parent.path} $name"
        }

        override fun copy(items: List<Place>, into: Place) = work("Copy", items, into)
        override fun move(items: List<Place>, into: Place) = work("Move", items, into)
        override fun delete(rows: List<Entry>) = work("Delete", rows.map { it.place }, null)

        fun work(task: String, items: List<Place>, into: Place?) = object : FileWork {
            override fun run(): JobReport {
                gate?.acquire()
                problem?.let { throw it }
                done += "$task ${items.joinToString { it.path }} ${into?.let { "${it.storage}${it.path}" }}"
                return report
            }

            override fun progress() = JobProgress(1uL, 4uL)

            override fun stop() {
                isStopped = true
                gate?.release()
            }

            override fun close() {
                done += "closed"
            }
        }

        override fun nameProblem(name: String, others: List<String>): NameProblem? = when {
            name.isEmpty() -> NameProblem.Empty
            name == ".." -> NameProblem.Reserved
            others.any { it.equals(name, ignoreCase = true) } -> NameProblem.Taken
            else -> null
        }
    }

    private object Items : FileSource {
        val folders = mapOf(
            Place(1uL) to listOf(FileItem("Trips", null, 0), FileItem("a.txt", 1uL, 0), FileItem("b.txt", 1uL, 0)),
            Place(1uL, "/Trips") to listOf(FileItem("In", null, 0), FileItem("a.txt", 1uL, 0)),
            Place(1uL, "/Trips/In") to emptyList(),
            Place(2uL) to emptyList(),
        )

        override fun storages() = listOf(
            Storage(1uL, "Internal storage", isInternal = true, 100uL, 50uL),
            Storage(2uL, "SD card", isInternal = false, 100uL, 50uL),
        )

        override fun isFolder(place: Place) = place in folders

        /** The date of all files. */
        @Volatile var changed = 0L

        override fun read(place: Place, page: (List<FileItem>) -> Unit): ULong {
            val items = folders[place] ?: throw FileProblem.Gone()
            page(items.map { it.copy(modified = changed) })
            return 0uL
        }

        override fun search(place: Place, text: String, found: (List<Entry>) -> Unit) = folders.forEach { (folder, items) ->
            found(items.filter { text in it.name }.map { Entry(folder, it) })
        }

        override fun sort(rows: List<Entry>, order: SortOrder) = rows.sorted(order) { it }
        override fun arePictures(rows: List<Entry>) = rows.all { it.item.name.endsWith(".jpg") }
    }

    private class Nowhere : BrowserMemory, ClipMemory, WorkMemory {
        override var place: Place? = null
        override var base = 0
        override var query: String? = null
        override var storageName: String? = null
        override var order: SortOrder? = null
        override var clip: Clip? = null
        @Volatile override var running: Task? = null
    }

    private val main = Executors.newSingleThreadExecutor().asCoroutineDispatcher()
    private val scope = CoroutineScope(main + SupervisorJob())
    private val changer = FakeChanger()
    private val memory = Nowhere()

    @After
    fun end() {
        changer.gate?.release(1_000)
        scope.cancel()
        main.close()
    }

    private class Shown(val browser: Browser, val changes: Changes) {
        val worker get() = changes.worker

        fun row(name: String) = browser.listed.rows.first { it.item.name == name }
        fun select(vararg names: String) = names.forEach { changes.toggle(row(it)) }

        suspend fun open(place: Place) {
            browser.open(place)
            until { !browser.folder.isLoading }
        }
    }

    private var showsHidden = false

    private fun test(run: suspend Shown.() -> Unit) = runBlocking {
        withContext(main) {
            val browser = Browser(Items, memory, scope, Dispatchers.IO)
            val shown = Shown(browser, Changes(browser, changer, Worker(memory, scope, Dispatchers.IO), memory, scope, Dispatchers.IO) { showsHidden })
            browser.refresh()
            until { browser.storages != null }
            shown.open(top)
            shown.run()
        }
    }

    @Test
    fun aSelectionBelongsToItsList() = test {
        select("a.txt", "Trips")
        assertEquals(listOf("Trips", "a.txt"), changes.selected.map { it.item.name })
        select("Trips")
        assertEquals(listOf("a.txt"), changes.selected.map { it.item.name })
        changes.toggleAll()
        assertEquals(3, changes.selected.size)
        changes.toggleAll()
        assertTrue(changes.selected.isEmpty())
        // The same name in another folder is another file.
        select("a.txt")
        open(trips)
        assertTrue(changes.selected.isEmpty())
        select("a.txt")
        assertEquals(listOf(trips.child("a.txt")), changes.selected.map { it.place })
    }

    @Test
    fun selectingCanBeginWithNothing() = test {
        assertFalse(changes.isSelecting)
        changes.startSelection()
        assertTrue(changes.isSelecting)
        assertTrue(changes.selected.isEmpty())
        select("a.txt")
        assertTrue(changes.isSelecting)
        select("a.txt")
        assertFalse(changes.isSelecting)
        changes.startSelection()
        open(trips)
        assertFalse(changes.isSelecting)
        // What was selected can be gone meanwhile.
        select("a.txt")
        open(top)
        assertFalse(changes.isSelecting)
    }

    @Test
    fun whatIsPickedUpGoesWhereItIsPutDown() = test {
        select("a.txt", "b.txt")
        changes.pickUp(Task.Move, changes.selected)
        assertTrue(changes.selected.isEmpty())
        open(trips)
        // It stays until it is used, also if Android ends the app.
        assertEquals(Clip(Task.Move, listOf(top.child("a.txt"), top.child("b.txt"))), memory.clip)
        changes.putDown()
        assertNull(changes.clip)
        assertNull(memory.clip)
        until { worker.task == null }
        assertEquals(listOf("Move /a.txt, /b.txt 1/Trips", "closed"), changer.done)
        assertEquals(Outcome.Done(Task.Move, changer.report), worker.outcome)
        assertEquals(1, worker.changes)
        assertNull(memory.running)
    }

    @Test
    fun whatMakesNoSenseIsSaidBefore() = test {
        changes.pickUp(Task.Move, listOf(row("a.txt")))
        changes.putDown()
        assertEquals(Event.SameFolder, browser.event)
        // A copy next to the original is fine.
        changes.pickUp(Task.Copy, listOf(row("a.txt")))
        changes.putDown()
        until { worker.task == null }
        assertEquals("Copy /a.txt 1/", changer.done.first())
        for (task in listOf(Task.Copy, Task.Move)) {
            open(top)
            changes.pickUp(task, listOf(row("Trips")))
            open(trips.child("In"))
            browser.event = null
            changes.putDown()
            assertEquals(Event.IntoItself, browser.event)
        }
        // On another storage, the same path is another folder.
        assertFalse(trips.contains(Place(2uL, "/Trips/In")))
        assertFalse(trips.contains(top.child("Trips 2")))
        assertEquals(2, changer.done.size)
        // It can still be put somewhere else.
        open(card)
        changes.putDown()
        until { worker.task == null }
        assertEquals("Move /Trips 2/", changer.done[2])
    }

    @Test
    fun onlyOneJobRunsAndItCanBeStopped() = test {
        changer.gate = Semaphore(0)
        changer.report = JobReport(0u, 1u, 0u, ChangeProblem.Stopped(), emptyList())
        changes.askToDelete(listOf(row("a.txt")))
        changes.delete(isAgreed = true)
        assertEquals(Task.Delete, worker.task)
        until { worker.progress == 0.25f }
        assertEquals(Task.Delete, memory.running)
        changes.pickUp(Task.Copy, listOf(row("b.txt")))
        assertNull(changes.clip)
        assertEquals(Event.Busy, browser.event)
        changes.askToDelete(listOf(row("b.txt")))
        assertNull(changes.toDelete)
        worker.stop()
        until { worker.task == null }
        assertTrue(changer.isStopped)
        assertEquals(Outcome.Done(Task.Delete, changer.report), worker.outcome)
    }

    /** Somebody taps Cancel before the job was even prepared. */
    @Test
    fun aJobThatIsStoppedAtOnceIsStopped() = test {
        changer.gate = Semaphore(0)
        worker.start(Task.Copy) {
            Thread.sleep(50)
            changer.copy(emptyList(), top)
        }
        worker.stop()
        until { worker.task == null }
        assertTrue(changer.isStopped)
    }

    @Test
    fun nothingIsDeletedWithoutAYes() = test {
        changes.askToDelete(listOf(row("Trips")))
        changes.delete(isAgreed = false)
        assertNull(worker.task)
        assertNull(changes.toDelete)
        // Nor without a question.
        changes.delete(isAgreed = true)
        assertNull(worker.task)
        assertTrue(changer.done.isEmpty())
    }

    /** A search finds a folder and what is in it. */
    @Test
    fun whatIsInAFolderGoesWithIt() = test {
        val inside = Entry(trips, FileItem("a.txt", 1uL, 0))
        val rows = listOf(inside, row("Trips"), row("a.txt"))
        changes.askToDelete(rows)
        changes.delete(isAgreed = true)
        until { worker.task == null }
        assertEquals("Delete /Trips, /a.txt null", changer.done.first())
    }

    @Test
    fun whatWentWrongIsKept() = test {
        changer.problem = ChangeProblem.NoSpace(5uL, 1uL)
        changes.pickUp(Task.Copy, listOf(row("a.txt")))
        changes.putDown()
        until { worker.task == null }
        assertEquals(Outcome.Failed(Task.Copy, changer.problem as ChangeProblem), worker.outcome)
        assertEquals(listOf("closed"), changer.done)
        // Even what nobody expects ends the job.
        changer.problem = IllegalStateException()
        changes.pickUp(Task.Copy, listOf(row("a.txt")))
        changes.putDown()
        until { worker.task == null }
        assertTrue(worker.outcome is Outcome.Failed)
        assertNull(memory.running)
    }

    @Test
    fun aJobThatAndroidEndedIsSaidOnce() {
        memory.running = Task.Move
        test {
            assertEquals(Outcome.Interrupted(Task.Move), worker.outcome)
            assertNull(memory.running)
        }
        test { assertNull(worker.outcome) }
    }

    @Test
    fun aNameIsAskedForUntilItCanBeUsed() = test {
        changes.askForName(row("a.txt"))
        for ((name, problem) in listOf("" to NameProblem.Empty, " " to NameProblem.Empty, "B.txt" to NameProblem.Taken)) {
            changes.name(name)
            assertEquals(NameIssue.Wrong(problem), changes.naming?.issue)
        }
        changes.clearIssue()
        assertNull(changes.naming?.issue)
        changes.name(".a")
        assertEquals(NameIssue.Hidden, changes.naming?.issue)
        // Whoever can see such files can also have one.
        showsHidden = true
        changes.name("..")
        assertEquals(NameIssue.Wrong(NameProblem.Reserved), changes.naming?.issue)
        showsHidden = false
        // The phone knows more than the list.
        changer.problem = ChangeProblem.Name(NameProblem.Taken)
        changes.name("c.txt")
        until { changes.naming?.isBusy == false }
        assertEquals(NameIssue.Wrong(NameProblem.Taken), changes.naming?.issue)
        changer.problem = null
        // The file was written to meanwhile, and is still the same one.
        Items.changed = 5
        browser.changed()
        until { row("a.txt").item.modified == 5L }
        Items.changed = 0
        // Its own name in other letters is fine.
        changes.name(" A.txt ")
        until { changes.naming == null }
        assertEquals(listOf("rename /a.txt A.txt"), changer.done)
    }

    @Test
    fun theSameNameChangesNothing() = test {
        changes.askForName(row("a.txt"))
        changes.name("a.txt")
        assertNull(changes.naming)
        assertTrue(changer.done.isEmpty())
    }

    @Test
    fun aFolderIsCreatedInTheOpenOne() = test {
        open(trips)
        changes.askForFolder()
        changes.name("A.TXT")
        assertEquals(NameIssue.Wrong(NameProblem.Taken), changes.naming?.issue)
        changes.name("New")
        until { changes.naming == null }
        assertEquals(listOf("create /Trips New"), changer.done)
    }

    @Test
    fun withoutAccessNothingStaysSelected() = test {
        changes.pickUp(Task.Copy, listOf(row("a.txt")))
        select("b.txt")
        changes.askForName(row("a.txt"))
        changes.endAll()
        assertTrue(changes.selected.isEmpty())
        assertNull(changes.clip)
        assertNull(changes.naming)
    }

    /** Whatever isn't complete is explained. */
    @Test
    fun aShortTextIsOnlyForWhatWentWell() {
        val stopped = ChangeProblem.Stopped()
        val other = ChangeProblem.Full()
        fun done(finished: Int, failed: Int, kept: Int, problem: ChangeProblem?) =
            shortText(Outcome.Done(Task.Move, JobReport(finished.toUInt(), failed.toUInt(), kept.toUInt(), problem, emptyList())))
        assertEquals(R.string.moved, done(3, 0, 0, null))
        assertEquals(R.string.stopped, done(3, 2, 0, stopped))
        assertNull(done(3, 1, 0, other))
        assertNull(done(3, 0, 1, null))
        assertNull(done(3, 1, 1, stopped))
        assertEquals(R.string.stopped, shortText(Outcome.Failed(Task.Copy, stopped)))
        assertNull(shortText(Outcome.Failed(Task.Copy, other)))
        assertNull(shortText(Outcome.Interrupted(Task.Copy)))
    }

    private companion object {
        suspend fun until(what: () -> Boolean) = withTimeout(5_000) { while (!what()) delay(5) }
    }
}
