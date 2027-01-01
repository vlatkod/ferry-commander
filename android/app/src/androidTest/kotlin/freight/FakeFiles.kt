// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import android.content.Context
import android.graphics.Bitmap
import freight.core.ChangeProblem
import freight.core.FileItem
import freight.core.FileProblem
import freight.core.JobProgress
import freight.core.JobReport
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Semaphore
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob

/** Files that are only in the memory. */
class FakeFiles(private val sorter: PhoneFiles) : FilesOnScreen, FileSource, FileChanger, Details {
    @Volatile var storages = listOf(Storage(1uL, "Internal storage", isInternal = true, 128_000_000_000uL, 64_000_000_000uL))
    val folders = ConcurrentHashMap<Place, List<FileItem>>()
    val opened = mutableListOf<Entry>()
    val asked = AtomicInteger()

    private val scope = CoroutineScope(Dispatchers.Main + SupervisorJob())
    private val memory = Nowhere()
    override val browser = Browser(this, memory, scope, Dispatchers.IO)
    override val changes = Changes(browser, this, Worker(memory, scope, Dispatchers.IO), memory, scope, Dispatchers.IO) { showsHidden }

    /** As the settings say. */
    var hidden: () -> Boolean = { false }
    override val showsHidden: Boolean get() = hidden()
    override var showsGrid by mutableStateOf(true)
    override fun showGrid(isOn: Boolean) {
        showsGrid = isOn
    }

    override fun arePictures(rows: List<Entry>) = sorter.arePictures(rows)

    /** With this, a job goes on until it is stopped or a permit comes. */
    @Volatile var gate: Semaphore? = null
    @Volatile var problem: ChangeProblem? = null
    override val details: Details get() = this

    override suspend fun open(context: Context, row: Entry): Event? {
        opened += row
        return Event.NoAppToOpen
    }

    override fun storages() = storages
    override fun isFolder(place: Place) = folders.containsKey(place)

    override fun read(place: Place, page: (List<FileItem>) -> Unit): ULong {
        val (hidden, others) = (folders[place] ?: throw FileProblem.Gone()).partition { it.name.startsWith('.') && !showsHidden }
        page(others)
        return hidden.size.toULong()
    }

    override fun search(place: Place, text: String, found: (List<Entry>) -> Unit) = folders.forEach { (folder, items) ->
        found(items.filter { it.name.contains(text, ignoreCase = true) }.map { Entry(folder, it) })
    }

    override fun rename(item: Place, name: String) = put(item.parent!!, name, take(item))

    override fun createFolder(parent: Place, name: String) {
        put(parent, name, FileItem(name, null, null))
        folders[parent.child(name)] = emptyList()
    }

    private fun take(place: Place): FileItem {
        val items = folders[place.parent!!] ?: throw ChangeProblem.Files(FileProblem.Gone())
        val item = items.find { it.name == place.names.last() } ?: throw ChangeProblem.Files(FileProblem.Gone())
        folders[place.parent!!] = items - item
        return item
    }

    private fun put(parent: Place, name: String, item: FileItem) {
        folders[parent] = folders.getValue(parent) + item.copy(name = name)
    }

    override fun copy(items: List<Place>, into: Place) = work(items, into, keeps = true)
    override fun move(items: List<Place>, into: Place) = work(items, into, keeps = false)
    override fun delete(rows: List<Entry>) = work(rows.map { it.place }, into = null, keeps = false)

    @Volatile var report: JobReport? = null

    private fun work(items: List<Place>, into: Place?, keeps: Boolean) = object : FileWork {
        @Volatile private var isStopped = false

        override fun run(): JobReport {
            gate?.acquire()
            problem?.let { throw it }
            if (isStopped) return JobReport(0u, items.size.toUInt(), 0u, ChangeProblem.Stopped(), emptyList())
            report?.let { return it }
            for (item in items) {
                val file = if (keeps) folders.getValue(item.parent!!).first { it.name == item.names.last() } else take(item)
                if (into != null) put(into, file.name, file)
            }
            return JobReport(items.size.toUInt(), 0u, 0u, null, emptyList())
        }

        override fun progress() = JobProgress(1uL, 2uL)

        override fun stop() {
            isStopped = true
            gate?.release()
        }

        override fun close() = Unit
    }

    override fun nameProblem(name: String, others: List<String>) = freight.core.nameProblem(name, others)

    override fun sort(rows: List<Entry>, order: SortOrder) = sorter.sort(rows, order)

    override fun knownPicture(row: Entry, edge: Int): Bitmap? = null
    override fun knownCount(row: Entry): ULong? = null

    override suspend fun picture(row: Entry, kind: Kind, edge: Int): Bitmap {
        asked.incrementAndGet()
        return Bitmap.createBitmap(edge, edge, Bitmap.Config.ARGB_8888)
    }

    override suspend fun count(row: Entry): ULong? = folders[row.place]?.size?.toULong()

    private class Nowhere : BrowserMemory, ClipMemory, WorkMemory {
        override var clip: Clip? = null
        override var running: Task? = null
        override var place: Place? = null
        override var base = 0
        override var query: String? = null
        override var storageName: String? = null
        override var order: SortOrder? = null
    }
}
