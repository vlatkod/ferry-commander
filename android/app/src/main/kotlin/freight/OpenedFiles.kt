// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.content.ActivityNotFoundException
import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import java.io.File
import java.io.FileNotFoundException
import java.security.SecureRandom

/**
 * Hands single files to other apps, which can only read them. The address is random: it says
 * nothing about where the file is, and nobody can guess another one.
 */
class OpenedFiles : ContentProvider() {
    override fun onCreate(): Boolean = true

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        if (mode != "r") throw SecurityException("this file can only be read")
        val file = find(uri) ?: throw FileNotFoundException("not opened any more")
        return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
    }

    override fun getType(uri: Uri): String? = find(uri)?.let { typeOf(it.name) ?: UNKNOWN }

    override fun query(
        uri: Uri,
        projection: Array<String>?,
        selection: String?,
        selectionArgs: Array<String>?,
        sortOrder: String?,
    ): Cursor? {
        val file = find(uri) ?: return null
        val all = mapOf(OpenableColumns.DISPLAY_NAME to file.name, OpenableColumns.SIZE to file.length())
        val columns = (projection?.toList() ?: all.keys.toList()).filter { it in all }
        return MatrixCursor(columns.toTypedArray(), 1).apply { addRow(columns.map { all[it] }) }
    }

    override fun insert(uri: Uri, values: ContentValues?): Uri? = throw UnsupportedOperationException()

    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<String>?): Int =
        throw UnsupportedOperationException()

    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<String>?): Int =
        throw UnsupportedOperationException()

    companion object {
        private const val UNKNOWN = "application/octet-stream"
        private const val APP = "application/vnd.android.package-archive"
        private const val MOST = 100
        private val random = SecureRandom()

        /** Only in the memory: which files somebody has opened is written down nowhere. */
        private val opened = LinkedHashMap<String, File>()

        private fun find(uri: Uri): File? = synchronized(opened) { opened[uri.lastPathSegment] }

        fun address(context: Context, file: File): Uri {
            val name = ByteArray(16).also(random::nextBytes).joinToString("") { "%02x".format(it) }
            synchronized(opened) {
                opened[name] = file
                if (opened.size > MOST) opened -= opened.keys.first()
            }
            return Uri.Builder().scheme("content").authority("${context.packageName}.opened").appendPath(name).build()
        }

        /** Shows a file in the app that the person uses for it. Returns what went wrong. */
        fun show(context: Context, file: File): Event? {
            val type = typeOf(file.name) ?: UNKNOWN
            // Android would need a permission to install apps for that, and ends it without a word.
            if (type == APP) return Event.IsAnApp
            val view = Intent(Intent.ACTION_VIEW)
                .setDataAndType(address(context, file), type)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            return try {
                context.startActivity(view)
                null
            } catch (_: ActivityNotFoundException) {
                Event.NoAppToOpen
            } catch (_: SecurityException) {
                // An app that says it can, and then lets nobody in.
                Event.NoAppToOpen
            }
        }
    }
}
