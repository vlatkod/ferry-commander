// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.graphics.Bitmap
import android.media.ThumbnailUtils
import android.os.CancellationSignal
import android.util.LruCache
import android.util.Size
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** What a row shows later than the name. Only for rows that are on the screen. */
interface Details {
    /** What is known already. */
    fun knownPicture(row: Entry): Bitmap?
    fun knownCount(row: Entry): ULong?

    /** A small picture of a photo or video. Nothing if there is none. */
    suspend fun picture(row: Entry, kind: Kind, edge: Int): Bitmap?

    /** How many items are in a folder, whose date changes with them. Nothing if it can't be read. */
    suspend fun count(row: Entry): ULong?
}

class PhoneDetails(private val files: PhoneFiles) : Details {
    private val pictures = object : LruCache<Entry, Bitmap>(24 * 1024 * 1024) {
        override fun sizeOf(key: Entry, value: Bitmap): Int = value.allocationByteCount
    }
    /** With hidden items, there are more. */
    private val counts = LruCache<Pair<Entry, Boolean>, ULong>(2_000)

    /** Those that have no picture, so that nobody tries again whenever they come into view. */
    private val without = LruCache<Entry, Unit>(2_000)

    // The rest of the app needs the processor and the storage too.
    private val few = Dispatchers.IO.limitedParallelism(3)

    override fun knownPicture(row: Entry): Bitmap? = pictures[row]
    override fun knownCount(row: Entry): ULong? = counts[row to files.showsHidden()]

    override suspend fun picture(row: Entry, kind: Kind, edge: Int): Bitmap? = pictures[row] ?: if (without[row] != null) null else withContext(few) {
        val file = files.file(row.place) ?: return@withContext null
        val signal = CancellationSignal()
        // The row can leave the screen while this waits for the storage.
        val watch = launch(Dispatchers.Unconfined) {
            try {
                awaitCancellation()
            } finally {
                signal.cancel()
            }
        }
        // Files can be damaged in every way. Then there is just no picture.
        val picture = try {
            when (kind) {
                Kind.Photo -> ThumbnailUtils.createImageThumbnail(file, Size(edge, edge), signal)
                Kind.Video -> ThumbnailUtils.createVideoThumbnail(file, Size(edge, edge), signal)
                else -> null
            }
        } catch (_: IOException) {
            null
        } catch (_: RuntimeException) {
            null
        } catch (_: OutOfMemoryError) {
            // It says that it is larger than anything a phone can show.
            null
        } finally {
            watch.cancel()
        }
        ensureActive()
        if (picture != null) pictures.put(row, picture) else if (file.canRead()) without.put(row, Unit)
        picture
    }

    override suspend fun count(row: Entry): ULong? = knownCount(row) ?: withContext(few) {
        val which = row to files.showsHidden()
        val count = runCatching { files.count(row.place) { ensureActive() } }
        ensureActive()
        count.getOrNull()?.also { if (files.showsHidden() == which.second) counts.put(which, it) }
    }
}
