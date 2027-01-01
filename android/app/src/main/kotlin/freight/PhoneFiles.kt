// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.app.Application
import android.content.Context
import android.icu.text.Collator
import android.icu.text.RuleBasedCollator
import android.media.MediaScannerConnection
import android.os.Environment
import android.os.storage.StorageManager
import android.os.storage.StorageVolume
import android.webkit.MimeTypeMap
import androidx.core.content.edit
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.viewModelScope
import freight.commander.R
import freight.core.FileItem
import freight.core.FileJob
import freight.core.FilePlace
import freight.core.FileTask
import freight.core.Files
import freight.core.JobReport
import freight.core.ListedFile
import freight.core.StoragePlace
import freight.core.storageId
import java.io.File
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private fun Context.volumes(): List<StorageVolume> =
    getSystemService(StorageManager::class.java).storageVolumes.filter { volume ->
        volume.directory != null && volume.state in setOf(Environment.MEDIA_MOUNTED, Environment.MEDIA_MOUNTED_READ_ONLY)
    }

private fun Context.place(volume: StorageVolume): StoragePlace {
    val path = checkNotNull(volume.directory).path
    val name = if (volume.isPrimary) getString(R.string.storage_internal) else volume.getDescription(this)
    return StoragePlace(storageId(volume.isPrimary, volume.uuid, path), name, volume.isRemovable, path)
}

/** The storages that are there now. */
fun Context.storagePlaces(): List<StoragePlace> = volumes().map(::place)

/**
 * The files on this phone, read by the shared Rust code.
 *
 * @param showsHidden whether names that start with a dot are there too. Asked on any thread.
 */
class PhoneFiles(private val context: Context, val showsHidden: () -> Boolean = { false }) : FileSource, FileChanger {
    private class Opened(val places: List<StoragePlace>, val files: Files)

    @Volatile private var opened = Opened(emptyList(), Files(emptyList()))

    override fun storages(): List<Storage> {
        val volumes = context.volumes()
        val places = volumes.map(context::place)
        if (places != opened.places) opened = Opened(places, Files(places))
        val spaces = opened.files.spaces().associateBy { it.id }
        return volumes.zip(places).mapNotNull { (volume, place) ->
            spaces[place.id]?.let { Storage(place.id, place.name, volume.isPrimary, it.capacity, it.free) }
        }
    }

    override fun isFolder(place: Place): Boolean = file(place)?.isDirectory == true

    override fun read(place: Place, page: (List<FileItem>) -> Unit): ULong =
        opened.files.open(place.storage, place.path, showsHidden()).use { reader ->
            while (true) page(reader.next() ?: break)
            reader.unreadable()
        }

    override fun search(place: Place, text: String, found: (List<Entry>) -> Unit) =
        opened.files.search(place.storage, place.path, text, showsHidden()).use { search ->
            while (true) {
                val more = search.next() ?: break
                found(more.map { Entry(Place(place.storage, it.folder), it.item) })
            }
        }

    /** How many items a folder has. Calls [goOn] in between, which can throw to end it. */
    fun count(place: Place, goOn: () -> Unit): ULong = opened.files.count(place.storage, place.path, showsHidden()).use { count ->
        while (count.next()) goOn()
        count.items()
    }

    override fun rename(item: Place, name: String) = opened.files.rename(item.forCore(), name)

    override fun createFolder(parent: Place, name: String) = opened.files.createFolder(parent.forCore(), name)

    override fun copy(items: List<Place>, into: Place) = transfer(FileTask.Copy(into.forCore()), items, into)

    override fun move(items: List<Place>, into: Place) = transfer(FileTask.Move(into.forCore()), items, into)

    private fun transfer(task: FileTask, items: List<Place>, into: Place): FileWork =
        Job(opened.files.job(task, items.map { it.forCore() })) { report -> tellGallery(report.arrived.map(into::child)) }

    override fun delete(rows: List<Entry>): FileWork =
        Job(opened.files.deletion(rows.map { ListedFile(it.place.forCore(), it.item.size, it.item.modified) }))

    private class Job(private val job: FileJob, private val after: (JobReport) -> Unit = {}) : FileWork, AutoCloseable by job {
        override fun run() = job.run().also(after)
        override fun progress() = job.progress()
        override fun stop() = job.stop()
    }

    /** Android notices by itself what is moved, renamed or deleted, but not what is copied. */
    private fun tellGallery(copies: List<Place>) {
        val paths = copies.mapNotNull { file(it)?.path }
        if (paths.isNotEmpty()) MediaScannerConnection.scanFile(context, paths.toTypedArray(), null, null)
    }

    override fun nameProblem(name: String, others: List<String>) = freight.core.nameProblem(name, others)

    private fun Place.forCore() = FilePlace(storage, path)

    /** For the parts of Android that need a path. */
    fun file(place: Place): File? =
        opened.places.find { it.id == place.storage }?.let { File(it.path + place.path) }

    override fun arePictures(rows: List<Entry>): Boolean =
        rows.isNotEmpty() && rows.all { kind(it.item, typeOf(it.item.name)).isPicture }

    override fun sort(rows: List<Entry>, order: SortOrder): List<Entry> {
        val collator = Collator.getInstance(Locale.getDefault()) as RuleBasedCollator
        // IMG_9 comes before IMG_10.
        collator.numericCollation = true
        return rows.sorted(order, collator::getCollationKey)
    }
}

/** What kind of file it is, by the end of its name. */
fun typeOf(name: String): String? = MimeTypeMap.getSingleton()
    .getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase(Locale.ROOT))

/** Keeps the open folder while the phone is turned, and also if Android ends the app meanwhile. */
class FilesModel(app: Application, private val saved: SavedStateHandle) : AndroidViewModel(app), FilesOnScreen {
    private val settings = app.getSharedPreferences("files", Context.MODE_PRIVATE)
    private val memory = object : BrowserMemory {
        override var place: Place?
            get() = saved.get<Long>("storage")?.let { Place(it.toULong(), saved["path"] ?: "/") }
            set(value) {
                saved["storage"] = value?.storage?.toLong()
                saved["path"] = value?.path
            }
        override var base: Int
            get() = saved["base"] ?: 0
            set(value) = saved.set("base", value)
        override var query: String?
            get() = saved["query"]
            set(value) = saved.set("query", value)
        override var storageName: String?
            get() = saved["storageName"]
            set(value) = saved.set("storageName", value)
        override var order: SortOrder?
            get() = SortOrder.entries.find { it.name == settings.getString("order", null) }
            set(value) = settings.edit { putString("order", value?.name) }
    }
    private val clips = object : ClipMemory {
        override var clip: Clip?
            get() {
                val task = Task.entries.find { it.name == saved.get<String>("clip") } ?: return null
                val storages = saved.get<LongArray>("clipStorages") ?: return null
                val paths = saved.get<Array<String>>("clipPaths") ?: return null
                return Clip(task, storages.zip(paths) { storage, path -> Place(storage.toULong(), path) })
            }
            set(value) {
                // Android ends an app that wants to keep too much.
                val small = value?.takeIf { clip -> clip.items.sumOf { it.path.length } <= MOST_KEPT }
                saved["clip"] = small?.task?.name
                saved["clipStorages"] = small?.items?.map { it.storage.toLong() }?.toLongArray()
                saved["clipPaths"] = small?.items?.map { it.path }?.toTypedArray()
            }
    }
    private val freight = app as FreightApp
    override val showsHidden: Boolean get() = freight.choices.showsHidden && freight.access.current == FileAccess.AllFiles
    override val showsGrid: Boolean get() = freight.choices.showsGrid
    override fun showGrid(isOn: Boolean) = freight.choices.showGrid(isOn)
    private val files = PhoneFiles(app) { showsHidden }
    override val browser = Browser(files, memory, viewModelScope, Dispatchers.IO)
    override val details: Details = PhoneDetails(files, app).also(::addCloseable)
    override val changes = Changes(browser, files, freight.worker, clips, viewModelScope, Dispatchers.IO) { showsHidden }

    override suspend fun open(context: Context, row: Entry): Event? {
        // A card that doesn't answer must not stop the screen.
        val file = withContext(Dispatchers.IO) { files.file(row.place)?.takeIf(File::isFile) } ?: return Event.FileGone
        return OpenedFiles.show(context, file)
    }

    private val storageManager = app.getSystemService(StorageManager::class.java)
    private val watcher = object : StorageManager.StorageVolumeCallback() {
        override fun onStateChanged(volume: StorageVolume) = browser.refresh()
    }

    init {
        storageManager.registerStorageVolumeCallback(app.mainExecutor, watcher)
    }

    override fun onCleared() = storageManager.unregisterStorageVolumeCallback(watcher)

    private companion object {
        /** In characters. */
        const val MOST_KEPT = 50_000
    }
}
