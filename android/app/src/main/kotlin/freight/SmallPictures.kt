// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.graphics.ImageDecoder
import android.graphics.Rect
import android.os.CancellationSignal
import kotlin.math.min
import android.content.ContentUris
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.media.ThumbnailUtils
import android.net.Uri
import android.provider.MediaStore
import android.util.Size
import androidx.core.graphics.createBitmap
import androidx.core.graphics.scale
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import kotlin.math.max
import kotlin.math.roundToInt

/**
 * Makes the small pictures that a Mac asks for. Android keeps those that it has made, for all apps
 * together, so this keeps none.
 */
class SmallPictures(private val context: Context) {
    /**
     * A small JPEG with nothing in it but the picture: no place, date or camera.
     *
     * The files can be damaged in every way. Then there is just no picture.
     */
    fun make(path: String, edge: Int): ByteArray? {
        val file = File(path)
        val type = typeOf(file.name).orEmpty()
        val isVideo = type.startsWith("video/")
        if (!isVideo && !type.startsWith("image/")) return null
        return try {
            val size = Size(edge, edge)
            // The gallery keeps no picture that is larger than half of the screen. On a small one,
            // that can be much less than the Mac needs.
            val kept = known(file)?.let { load(it, size) }?.takeIf { max(it.width, it.height) * 2 >= edge }
            val picture = kept
                ?: if (isVideo) {
                    ThumbnailUtils.createVideoThumbnail(file, size, null)
                } else {
                    if (isTooLarge(path)) return null
                    ThumbnailUtils.createImageThumbnail(file, size, null)
                }
            picture.toJpeg(edge)
        } catch (_: IOException) {
            null
        } catch (_: RuntimeException) {
            null
        } catch (_: OutOfMemoryError) {
            null
        }
    }

    /**
     * A picture that fills a square. Its shorter side has to be long enough for that, also if it is
     * very long, and the small picture that cameras put into a photo isn't.
     */
    @Throws(IOException::class)
    fun fill(file: File, isVideo: Boolean, edge: Int, signal: CancellationSignal): Bitmap {
        val around = Size(edge * 16 / 9, edge * 16 / 9)
        val kept = known(file)?.let { load(it, around, signal) }?.takeIf { min(it.width, it.height) * 4 >= edge * 3 }
        if (kept != null) return kept
        if (isVideo) return ThumbnailUtils.createVideoThumbnail(file, around, signal)
        return ImageDecoder.decodeBitmap(ImageDecoder.createSource(file)) { decoder, info, _ ->
            if (signal.isCanceled || info.size.width.toLong() * info.size.height > MOST_PIXELS) throw IOException()
            val scale = (edge.toFloat() / min(info.size.width, info.size.height)).coerceAtMost(1f)
            val width = (info.size.width * scale).roundToInt().coerceAtLeast(1)
            val height = (info.size.height * scale).roundToInt().coerceAtLeast(1)
            val side = min(width, height)
            decoder.setTargetSize(width, height)
            decoder.crop = Rect((width - side) / 2, (height - side) / 2, (width + side) / 2, (height + side) / 2)
        }
    }

    private fun load(uri: Uri, size: Size, signal: CancellationSignal? = null): Bitmap? = try {
        context.contentResolver.loadThumbnail(uri, size, signal)
    } catch (_: IOException) {
        null
    }

    /**
     * What Android's gallery calls this file. Nothing if it doesn't know it as it is now: its
     * picture would show what the file was before.
     */
    internal fun known(file: File): Uri? {
        @Suppress("DEPRECATION")
        val path = MediaStore.Files.FileColumns.DATA
        val columns = arrayOf(
            MediaStore.Files.FileColumns._ID,
            MediaStore.Files.FileColumns.MEDIA_TYPE,
            MediaStore.Files.FileColumns.SIZE,
            MediaStore.Files.FileColumns.DATE_MODIFIED,
        )
        val all = MediaStore.Files.getContentUri(MediaStore.VOLUME_EXTERNAL)
        context.contentResolver.query(all, columns, "$path = ?", arrayOf(file.path), null)?.use {
            if (!it.moveToFirst()) return null
            if (it.getLong(2) != file.length() || it.getLong(3) != file.lastModified() / 1000) return null
            val kind = when (it.getInt(1)) {
                MediaStore.Files.FileColumns.MEDIA_TYPE_IMAGE -> MediaStore.Images.Media.EXTERNAL_CONTENT_URI
                MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO -> MediaStore.Video.Media.EXTERNAL_CONTENT_URI
                else -> return null
            }
            return ContentUris.withAppendedId(kind, it.getLong(0))
        }
        return null
    }

    /** A small file can claim to be larger than any camera makes one. */
    private fun isTooLarge(path: String): Boolean {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(path, bounds)
        return bounds.outWidth.toLong() * bounds.outHeight > MOST_PIXELS
    }

    private fun Bitmap.toJpeg(edge: Int): ByteArray? {
        val longest = max(width, height)
        val scale = if (longest > edge) edge.toFloat() / longest else 1f
        val size = Size(max((width * scale).roundToInt(), 1), max((height * scale).roundToInt(), 1))
        // JPEG has nothing to see through, and Android would make that black.
        val flat = createBitmap(size.width, size.height)
        val small = if (scale < 1f) scale(size.width, size.height) else this
        Canvas(flat).apply {
            drawColor(Color.WHITE)
            drawBitmap(small, 0f, 0f, null)
        }
        val bytes = ByteArrayOutputStream()
        if (!flat.compress(Bitmap.CompressFormat.JPEG, 80, bytes)) return null
        // They would only be freed some time later, and there can be hundreds in a minute.
        if (small !== this) small.recycle()
        flat.recycle()
        recycle()
        return bytes.toByteArray()
    }

    private companion object {
        const val MOST_PIXELS = 400_000_000L
    }
}
