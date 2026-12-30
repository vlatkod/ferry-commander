// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.graphics.Bitmap
import android.media.ExifInterface
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.FixMethodOrder
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters

/**
 * What Android itself does. Taking access away isn't here, because Android ends the app then, and
 * the tests with it. So the photo comes first by its name: with all files, it would prove nothing.
 */
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
@RunWith(AndroidJUnit4::class)
class SystemAccessTest {
    private val tools = InstrumentationRegistry.getInstrumentation()
    private val context = tools.targetContext
    private val photo = File("/sdcard/DCIM/freight-test.jpg")

    private fun shell(command: String): String =
        ParcelFileDescriptor.AutoCloseInputStream(tools.uiAutomation.executeShellCommand(command))
            .use { it.readBytes().decodeToString() }

    @After
    fun clean() {
        shell("rm -f $photo")
    }

    @Test
    fun turningOnAllFilesIsNoticedWithoutComingBack() {
        val access = (context.applicationContext as FreightApp).access
        shell("appops set ${context.packageName} MANAGE_EXTERNAL_STORAGE allow")
        val end = SystemClock.uptimeMillis() + 5_000
        while (access.current != FileAccess.AllFiles && SystemClock.uptimeMillis() < end) SystemClock.sleep(20)
        assertEquals(FileAccess.AllFiles, access.current)
    }

    /**
     * Android would take it out without a word, and a move would then delete the only original.
     * With only photos shared, the app needs a permission for that. With all files it stays anyway.
     */
    @Test
    fun aPhotoKeepsThePlaceWhereItWasTaken() {
        assertFalse("Install the app again: it may use all files", Environment.isExternalStorageManager())
        // The shell can read this folder in every version. With another ending, nobody takes the
        // place out on the way.
        val own = File(@Suppress("DEPRECATION") context.externalMediaDirs.first(), "place.tmp")
        own.outputStream().use {
            Bitmap.createBitmap(8, 8, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.JPEG, 90, it)
        }
        ExifInterface(own.path).apply {
            setAttribute(ExifInterface.TAG_GPS_LATITUDE, "46/1,3/1,0/1")
            setAttribute(ExifInterface.TAG_GPS_LATITUDE_REF, "N")
            setAttribute(ExifInterface.TAG_GPS_LONGITUDE, "14/1,30/1,0/1")
            setAttribute(ExifInterface.TAG_GPS_LONGITUDE_REF, "E")
            saveAttributes()
        }
        for (one in photoPermissions()) tools.uiAutomation.grantRuntimePermission(context.packageName, one)
        // The file must not belong to this app, because Android trusts an app with its own files.
        // A new phone without a camera app doesn't have the folder yet.
        shell("mkdir -p ${photo.parent}")
        shell("cp $own $photo")
        assertEquals(shell("ls -l $own ${photo.parent}"), "$photo", shell("ls $photo").trim())
        assertNotNull(ExifInterface(own.path).latLong())
        assertNotNull("Android has taken out the place", ExifInterface(photo.path).latLong())
        assertArrayEquals(own.readBytes(), photo.readBytes())
        own.delete()
    }

    /**
     * Android leaves other files out of a folder without a word. So the phone can't tell the Mac
     * whether something is missing, only that it may be.
     */
    @Test
    fun aFolderDoesNotSayThatItHasOtherFiles() {
        assertFalse("Install the app again: it may use all files", Environment.isExternalStorageManager())
        for (one in photoPermissions()) tools.uiAutomation.grantRuntimePermission(context.packageName, one)
        val folder = File(photo.parentFile, "freight-test")
        val own = File(@Suppress("DEPRECATION") context.externalMediaDirs.first(), "hidden.tmp")
        own.outputStream().use {
            Bitmap.createBitmap(8, 8, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.JPEG, 90, it)
        }
        try {
            shell("mkdir -p $folder")
            for (name in listOf("a.jpg", "notes.pdf", "a.xmp")) shell("cp $own $folder/$name")
            assertEquals(4, shell("ls $folder $own").trim().lines().count { it.contains('.') && !it.endsWith(":") })
            assertEquals(listOf("a.jpg"), folder.list()?.sorted())
        } finally {
            shell("rm -r $folder")
            own.delete()
        }
    }

    private fun ExifInterface.latLong(): FloatArray? = FloatArray(2).takeIf(::getLatLong)
}
