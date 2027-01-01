// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import freight.core.FileItem

/** A folder on a storage. The path starts with a slash, which alone is the top. */
data class Place(val storage: ULong, val path: String = "/") {
    val names: List<String> get() = path.split('/').filter { it.isNotEmpty() }
    val parent: Place? get() = if (path == "/") null else copy(path = path.substringBeforeLast('/').ifEmpty { "/" })

    fun child(name: String) = copy(path = if (path == "/") "/$name" else "$path/$name")

    /** Whether the other one is this one or somewhere in it. */
    fun contains(other: Place) = storage == other.storage && other.names.take(names.size) == names

    /** The folder itself after [count] of its names. */
    fun upTo(count: Int) = copy(path = "/" + names.take(count).joinToString("/"))
}

/** A storage of the phone that is there now. */
data class Storage(
    val id: ULong,
    val name: String,
    val isInternal: Boolean,
    val capacity: ULong,
    val free: ULong,
)

enum class SortOrder { Name, Newest, Largest }

/** Folders that most phones have. The first path that is there counts. */
enum class Shortcut(val isForPictures: Boolean, vararg val paths: String) {
    Camera(true, "/DCIM/Camera"),
    Downloads(false, "/Download"),
    Screenshots(true, "/Pictures/Screenshots", "/DCIM/Screenshots"),
    Documents(false, "/Documents"),
    Music(false, "/Music"),
}

/** Until the person chooses an order: the newest first where pictures are. */
fun usualOrder(place: Place): SortOrder =
    if (place.names.firstOrNull() in setOf("DCIM", "Pictures")) SortOrder.Newest else SortOrder.Name

val FileItem.isFolder: Boolean get() = size == null

/** Something in a list, with the folder that it is in. */
data class Entry(val folder: Place, val item: FileItem) {
    val place: Place get() = folder.child(item.name)
}

/**
 * Puts folders first. Names decide where the order itself doesn't.
 *
 * @param key makes something from a name that is quick to compare, because each is compared often
 */
fun <K : Comparable<K>> List<Entry>.sorted(order: SortOrder, key: (String) -> K): List<Entry> {
    class Keyed(val row: Entry, val key: K)
    val compare = compareByDescending<Keyed> { it.row.item.isFolder }.let { folders ->
        when (order) {
            SortOrder.Name -> folders
            SortOrder.Newest -> folders.thenByDescending { it.row.item.modified ?: Long.MIN_VALUE }
            SortOrder.Largest -> folders.thenByDescending { it.row.item.size ?: 0uL }
        }
    }.thenBy { it.key }.thenBy { it.row.item.name }
    return map { Keyed(it, key(it.item.name)) }.sortedWith(compare).map { it.row }
}

enum class Kind {
    Folder, Photo, Video, Music, Package, Document;

    val isPicture: Boolean get() = this == Photo || this == Video
}

/** @param type what kind of file Android thinks it is, such as image/png */
fun kind(item: FileItem, type: String?): Kind = when {
    item.isFolder -> Kind.Folder
    type == null -> Kind.Document
    type.startsWith("image/") -> Kind.Photo
    type.startsWith("video/") -> Kind.Video
    type.startsWith("audio/") -> Kind.Music
    type in setOf("application/zip", "application/vnd.android.package-archive", "application/x-7z-compressed") ->
        Kind.Package
    else -> Kind.Document
}
