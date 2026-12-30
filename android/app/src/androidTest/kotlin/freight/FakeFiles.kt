// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.content.Context
import android.graphics.Bitmap
import freight.core.FileItem
import freight.core.FileProblem
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob

/** Files that are only in the memory. */
class FakeFiles(private val sorter: PhoneFiles) : FilesOnScreen, FileSource, Details {
    @Volatile var storages = listOf(Storage(1uL, "Internal storage", isInternal = true, 128_000_000_000uL, 64_000_000_000uL))
    val folders = ConcurrentHashMap<Place, List<FileItem>>()
    val opened = mutableListOf<Entry>()
    val asked = AtomicInteger()

    override val browser = Browser(this, Nowhere(), CoroutineScope(Dispatchers.Main + SupervisorJob()), Dispatchers.IO)
    override val details: Details get() = this

    override suspend fun open(context: Context, row: Entry): Event? {
        opened += row
        return Event.NoAppToOpen
    }

    override fun storages() = storages
    override fun isFolder(place: Place) = folders.containsKey(place)

    override fun read(place: Place, page: (List<FileItem>) -> Unit): ULong {
        page(folders[place] ?: throw FileProblem.Gone())
        return 0uL
    }

    override fun search(place: Place, text: String, found: (List<Entry>) -> Unit) = folders.forEach { (folder, items) ->
        found(items.filter { it.name.contains(text, ignoreCase = true) }.map { Entry(folder, it) })
    }

    override fun sort(rows: List<Entry>, order: SortOrder) = sorter.sort(rows, order)

    override fun knownPicture(row: Entry): Bitmap? = null
    override fun knownCount(row: Entry): ULong? = null

    override suspend fun picture(row: Entry, kind: Kind, edge: Int): Bitmap {
        asked.incrementAndGet()
        return Bitmap.createBitmap(edge, edge, Bitmap.Config.ARGB_8888)
    }

    override suspend fun count(row: Entry): ULong? = folders[row.place]?.size?.toULong()

    private class Nowhere : BrowserMemory {
        override var place: Place? = null
        override var base = 0
        override var query: String? = null
        override var storageName: String? = null
        override var order: SortOrder? = null
    }
}
