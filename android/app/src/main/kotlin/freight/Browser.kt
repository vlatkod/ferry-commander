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
import kotlinx.coroutines.currentCoroutineContext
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

    /** Whether all of them are photos or videos. */
    fun arePictures(rows: List<Entry>): Boolean
}

/** What outlasts the app being ended in the background. */
interface BrowserMemory {
    /** The storage, the path, and how far back leads through folders. */
    var place: Place?
    var base: Int
    var query: String?

    /** The name of the storage, to say which one is gone. */
    var storageName: String?

    /** This one stays for good. */
    var order: SortOrder?
}

/** A list on the screen. */
data class Listed(
    val rows: List<Entry> = emptyList(),
    val isLoading: Boolean = false,
    val unreadable: ULong = 0uL,
    val problem: FileProblem? = null,
    /** Whether there is nothing but photos and videos. Never for what was found. */
    val isPictures: Boolean = false,
)

/** Something that happened and is said once. */
sealed interface Event {
    data class StorageRemoved(val name: String) : Event
    data object FolderGone : Event
    data object NoAppToOpen : Event
    data object IsAnApp : Event
    data object FileGone : Event

    /** Only one job runs at a time. */
    data object Busy : Event
    data object SameFolder : Event
    data object IntoItself : Event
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

    /** The list on the screen: what was found, or what is in the folder. */
    val listed: Listed get() = if (query.isNullOrBlank()) folder else found ?: Listed(isLoading = true)
    private var chosenOrder by mutableStateOf(memory.order)

    /** Folders that were open before, so that they appear at once. */
    private val known = LinkedHashMap<Place, Listed>(16, 0.75f, true)
    private var reading: Job? = null
    private var searching: Job? = null
    private var looking: Job? = null

    /** What [found] is for, as long as it is complete. */
    private var foundFor: Pair<Place, String>? = null

    val order: SortOrder get() = place?.let(::orderOf) ?: SortOrder.Name
    val storage: Storage? get() = storages?.find { it.id == place?.storage }

    /** The order in which a folder is shown. */
    fun orderOf(place: Place): SortOrder = chosenOrder ?: usualOrder(place)

    /** Looks at everything again that is on the screen. What is there stays until then. */
    fun refresh() {
        looking?.cancel()
        looking = scope.launch {
            val now = lookForStorages()
            shortcuts = withContext(background) { shortcuts(now) }
            val open = place ?: return@launch
            read(open)
            // One that is still going on would only have to begin again.
            if (searching?.isActive != true) query?.let(::search)
        }
    }

    /** Files were changed. What other folders had doesn't count any more. */
    fun changed() {
        known.keys.retainAll { it == place }
        refresh()
    }

    /** Other items are shown now, so a search that is still going on has to begin again. */
    fun showsOthers() {
        searching?.cancel()
        searching = null
        foundFor = null
        changed()
    }

    /** Also leaves the open folder if its storage is gone, and says so. */
    private suspend fun lookForStorages(): List<Storage> {
        val now = withContext(background) { runCatching(source::storages).getOrDefault(emptyList()) }
        currentCoroutineContext().ensureActive()
        storages = now
        val open = place ?: return now
        val storage = now.find { it.id == open.storage }
        if (storage == null) {
            // Remembered, because Android can have ended the app meanwhile.
            val name = memory.storageName
            showStart()
            if (name != null) event = Event.StorageRemoved(name)
        } else {
            memory.storageName = storage.name
        }
        return now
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
        memory.storageName = storages?.find { it.id == next.storage }?.name ?: memory.storageName
        folder = known[next]?.copy(isLoading = true) ?: Listed(isLoading = true)
        read(next)
    }

    private fun showStart() {
        reading?.cancel()
        endSearch()
        place = null
        memory.place = null
    }

    /** The folder that one step back leads to. Nothing for the first page. */
    val above: Place? get() = place?.let { open -> open.parent.takeIf { open.names.size > memory.base } }

    /** What a folder had when it was open, to show it at once. */
    fun lastSeen(place: Place): Listed? = known[place]

    /** One step back. Returns whether there was one. */
    fun back(): Boolean {
        if (place == null) return false
        val above = above
        when {
            query != null -> endSearch()
            above != null -> show(above)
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
            // A damaged card can have a name twice. Only one of them can be opened.
            val names = HashSet<String>()
            val pace = Pace()
            val result = runCatching {
                withContext(background) {
                    val unreadable = source.read(open) { page ->
                        ensureActive()
                        page.filter { names.add(it.name) }.mapTo(rows) { Entry(open, it) }
                        // Slow storage shows what it has. What was known already stays until the end.
                        if (old == null && rows.isNotEmpty() && pace.isDue()) {
                            val part = pace.show { Listed(source.sort(rows, order), isLoading = true, isPictures = source.arePictures(rows)) }
                            scope.launch { if (reading?.isActive == true && place == open && folder.isLoading) folder = part }
                        }
                    }
                    Listed(source.sort(rows, order), unreadable = unreadable, isPictures = source.arePictures(rows))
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
                    // A card that was taken out comes here before Android tells about it.
                    lookForStorages()
                    if (place == open) {
                        event = Event.FolderGone
                        val above = open.parent
                        if (above == null) showStart() else open(above)
                    }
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
        val wish = open to wanted
        // The same search again, for example after a file was opened: what is there stays until the end.
        val stays = foundFor == wish
        found = (found ?: Listed()).copy(isLoading = true)
        searching = scope.launch {
            // While somebody types.
            delay(TYPING)
            if (!stays) foundFor = null
            val rows = ArrayList<Entry>()
            val paths = HashSet<Pair<Place, String>>()
            val pace = Pace()
            val mine = searching
            val result = runCatching {
                withContext(background) {
                    source.search(open, wanted) { more ->
                        ensureActive()
                        more.filterTo(rows) { paths.add(it.folder to it.item.name) }
                        if (!stays && rows.isNotEmpty() && pace.isDue()) {
                            val part = pace.show { Listed(source.sort(rows, order), isLoading = true) }
                            scope.launch { if (mine === searching && mine?.isActive == true) found = part }
                        }
                    }
                    Listed(source.sort(rows, order))
                }
            }
            ensureActive()
            // The storage can have been taken out a moment ago.
            found = result.getOrElse { Listed(problem = it as? FileProblem ?: FileProblem.Storage()) }
            foundFor = wish.takeIf { result.isSuccess }
        }
    }

    fun endSearch() {
        searching?.cancel()
        searching = null
        query = null
        memory.query = null
        found = null
        foundFor = null
    }

    /** Says when it is time to show something again. Sorting many rows takes a small part of the time. */
    private class Pace {
        private var next = System.nanoTime() + SHOW_AFTER

        fun isDue(): Boolean = System.nanoTime() - next >= 0

        fun show(make: () -> Listed): Listed {
            val start = System.nanoTime()
            val listed = make()
            val end = System.nanoTime()
            next = end + maxOf(SHOW_AFTER, (end - start) * 5)
            return listed
        }
    }

    private companion object {
        const val MOST_KNOWN = 30_000
        const val TYPING = 250L
        const val SHOW_AFTER = 300_000_000L
    }
}
