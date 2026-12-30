// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.provider.OpenableColumns
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.io.FileNotFoundException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/** What another app gets when a file is opened. */
@RunWith(AndroidJUnit4::class)
class OpenedFilesTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val resolver = context.contentResolver
    private val file = File(context.cacheDir, "secret plan.pdf").apply { writeText("text") }

    @Test
    fun oneFileCanBeReadAndNothingElse() {
        val address = OpenedFiles.address(context, file)
        assertFalse("$address", "secret" in "$address" || "cache" in "$address")
        assertNotEquals(address, OpenedFiles.address(context, file))
        assertEquals("text", resolver.openInputStream(address)!!.use { it.readBytes().decodeToString() })
        assertEquals("application/pdf", resolver.getType(address))
        resolver.query(address, null, null, null, null)!!.use {
            assertTrue(it.moveToFirst())
            assertEquals("secret plan.pdf", it.getString(it.getColumnIndexOrThrow(OpenableColumns.DISPLAY_NAME)))
            assertEquals(4, it.getLong(it.getColumnIndexOrThrow(OpenableColumns.SIZE)))
            assertEquals(2, it.columnCount)
        }
        for (mode in listOf("w", "rw", "rwt", "wa")) {
            assertThrows(SecurityException::class.java) { resolver.openFileDescriptor(address, mode) }
        }
        val other = address.buildUpon().path("/00").build()
        assertThrows(FileNotFoundException::class.java) { resolver.openInputStream(other) }
        assertNull(resolver.getType(other))
        assertThrows(UnsupportedOperationException::class.java) { resolver.delete(address, null, null) }
        assertTrue(file.exists())
    }

    @Test
    fun otherAppsGetInOnlyWithAPermission() {
        val name = "${context.packageName}.opened"
        val provider = context.packageManager.resolveContentProvider(name, 0)!!
        assertFalse(provider.exported)
        assertTrue(provider.grantUriPermissions)
        assertNull(provider.uriPermissionPatterns)
    }
}
