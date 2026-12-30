// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import freight.core.FileItem
import freight.core.FileProblem
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Where files come from. Every call can take long. Only tests have another one than [PhoneFiles]. */
interface FileSource {
    fun storages(): List<Storage>

    fun isFolder(place: Place): Boolean

    /** Calls [page] with everything in the folder, bit by bit. Returns how many items can't be read. */
    fun read(place: Place, page: (List<FileItem>) -> Unit): ULong

    /** Calls [found] often, also with nothing, until it throws or everything was looked at. */
    fun search(place: Place, text: String, found: (List<Entry>) -> Unit)

    /** Puts the rows in order, by the rules of the person's language. */
    fun sort(rows: List<Entry>, order: SortOrder): List<Entry>
}

/** What outlasts the app being ended in the background. */
interface BrowserMemory {
    /** The storage, the path, and how far back leads through folders. */
    var place: Place?
    var base: Int
    var query: String?

    /** This one stays for good. */
    var order: SortOrder?
}

/** A list on the screen. */
data class Listed(
    val rows: List<Entry> = emptyList(),
    val isLoading: Boolean = false,
    val unreadable: ULong = 0uL,
    val problem: FileProblem? = null,
)

/** Something that happened and is said once. */
sealed interface Event {
    data class StorageRemoved(val name: String) : Event
    data object FolderGone : Event
    data object NoAppToOpen : Event
    data object FileGone : Event
}

/** What is open in the files. Used only on the main thread, and waits for nothing there. */
class Browser(
    private val source: FileSource,
    private val memory: BrowserMemory,
    private val scope: CoroutineScope,
    private val background: CoroutineDispatcher,
) {
    /** Nothing until they are known. */
    var storages by mutableStateOf<List<Storage>?>(null)
        private set

    var shortcuts by mutableStateOf<Map<Shortcut, Place>>(emptyMap())
        private set

    /** The open folder. Nothing on the first page. */
    var place by mutableStateOf(memory.place)
        private set
    var folder by mutableStateOf(Listed(isLoading = true))
        private set

    /** What is searched for. Nothing while there is no search. */
    var query by mutableStateOf(memory.query)
        private set
    var found by mutableStateOf<Listed?>(null)
        private set
    var event by mutableStateOf<Event?>(null)
    private var chosenOrder by mutableStateOf(memory.order)

    /** Folders that were open before, so that they appear at once. */
    private val known = LinkedHashMap<Place, Listed>(16, 0.75f, true)
    private var reading: Job? = null
    private var searching: Job? = null
    private var looking: Job? = null

    val order: SortOrder get() = chosenOrder ?: place?.let(::usualOrder) ?: SortOrder.Name
    val storage: Storage? get() = storages?.find { it.id == place?.storage }

    /** Looks at everything again that is on the screen. What is there stays until then. */
    fun refresh() {
        looking?.cancel()
        looking = scope.launch {
            val before = storages.orEmpty()
            val now = withContext(background) { runCatching(source::storages).getOrDefault(emptyList()) }
            storages = now
            shortcuts = withContext(background) { shortcuts(now) }
            val open = place ?: return@launch
            if (now.none { it.id == open.storage }) {
                showStart()
                val name = before.find { it.id == open.storage }?.name
                if (name != null) event = Event.StorageRemoved(name)
                return@launch
            }
            read(open)
            query?.let(::search)
        }
    }

    private fun shortcuts(storages: List<Storage>): Map<Shortcut, Place> {
        val storage = storages.find { it.isInternal } ?: return emptyMap()
        return Shortcut.entries.mapNotNull { shortcut ->
            val places = shortcut.paths.map { Place(storage.id, it) }
            places.find(source::isFolder)?.let { shortcut to it }
        }.toMap()
    }

    /** @param isStart whether back leads from there to the first page, and not to the folder above */
    fun open(next: Place, isStart: Boolean = false) {
        val depth = next.names.size
        memory.base = if (isStart) depth else minOf(memory.base, depth)
        show(next)
    }

    private fun show(next: Place) {
        endSearch()
        place = next
        memory.place = next
        folder = known[next]?.copy(isLoading = true) ?: Listed(isLoading = true)
        read(next)
    }

    private fun showStart() {
        reading?.cancel()
        endSearch()
        place = null
        memory.place = null
    }

    /** One step back. Returns whether there was one. */
    fun back(): Boolean {
        val open = place ?: return false
        val above = open.parent
        when {
            query != null -> endSearch()
            above != null && open.names.size > memory.base -> show(above)
            else -> {
                showStart()
                refresh()
            }
        }
        return true
    }

    fun sortBy(order: SortOrder) {
        chosenOrder = order
        memory.order = order
        val open = place ?: return
        // Those have the old order.
        known.clear()
        read(open)
        query?.let(::search)
    }

    private fun read(open: Place) {
        reading?.cancel()
        val order = order
        reading = scope.launch {
            val old = known[open]
            if (old == null && folder.rows.isEmpty()) folder = Listed(isLoading = true)
            val rows = ArrayList<Entry>()
            val pace = Pace()
            val result = runCatching {
                withContext(background) {
                    val unreadable = source.read(open) { page ->
                        ensureActive()
                        page.mapTo(rows) { Entry(open, it) }
                        // Slow storage shows what it has. What was known already stays until the end.
                        if (old == null && rows.isNotEmpty() && pace.isDue()) {
                            val part = Listed(source.sort(rows, order), isLoading = true)
                            scope.launch { if (reading?.isActive == true && place == open && folder.isLoading) folder = part }
                        }
                    }
                    Listed(source.sort(rows, order), unreadable = unreadable)
                }
            }
            ensureActive()
            val problem = result.exceptionOrNull()
            when (problem) {
                null -> {
                    folder = result.getOrThrow()
                    remember(open, folder)
                }
                is FileProblem.Gone -> {
                    known -= open
                    event = Event.FolderGone
                    val above = open.parent
                    if (above == null) showStart() else open(above)
                }
                else -> {
                    known -= open
                    folder = Listed(problem = problem as? FileProblem ?: FileProblem.Storage())
                }
            }
        }
    }

    private fun remember(place: Place, listed: Listed) {
        known[place] = listed
        val all = known.entries.iterator()
        // From the one that wasn't open for the longest time.
        while (known.values.sumOf { it.rows.size } > MOST_KNOWN && all.hasNext()) {
            if (all.next().key == place) break
            all.remove()
        }
    }

    fun startSearch() {
        query = ""
        memory.query = ""
        found = null
    }

    fun search(text: String) {
        query = text
        memory.query = text
        searching?.cancel()
        val open = place
        val wanted = text.trim()
        if (open == null || wanted.isEmpty()) {
            found = null
            return
        }
        val order = order
        found = (found ?: Listed()).copy(isLoading = true)
        searching = scope.launch {
            // While somebody types.
            delay(TYPING)
            val rows = ArrayList<Entry>()
            val pace = Pace()
            val mine = searching
            val all = withContext(background) {
                source.search(open, wanted) { more ->
                    ensureActive()
                    rows += more
                    if (rows.isNotEmpty() && pace.isDue()) {
                        val part = Listed(source.sort(rows, order), isLoading = true)
                        scope.launch { if (mine === searching && mine?.isActive == true) found = part }
                    }
                }
                Listed(source.sort(rows, order))
            }
            found = all
        }
    }

    private fun endSearch() {
        searching?.cancel()
        searching = null
        query = null
        memory.query = null
        found = null
    }

    /** Says when it is time to show something again. */
    private class Pace {
        private var last = System.nanoTime()

        fun isDue(): Boolean {
            val now = System.nanoTime()
            return (now - last >= SHOW_AFTER).also { if (it) last = now }
        }
    }

    private companion object {
        const val MOST_KNOWN = 30_000
        const val TYPING = 250L
        const val SHOW_AFTER = 300_000_000L
    }
}
