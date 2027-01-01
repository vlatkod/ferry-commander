// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.os.CancellationSignal
import org.junit.Assert.assertFalse
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.media.ExifInterface
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.MediaMuxer
import android.media.MediaScannerConnection
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.ByteArrayInputStream
import java.io.File
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class SmallPicturesTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val pictures = SmallPictures(context)

    // The gallery looks into this folder too, and the app needs no permission for it.
    @Suppress("DEPRECATION")
    private val folder = File(context.externalMediaDirs.first(), "pictures").apply { mkdirs() }

    @After
    fun clean() {
        folder.deleteRecursively()
    }

    private fun picture(name: String, width: Int, height: Int, color: Int, format: Bitmap.CompressFormat): File {
        val file = File(folder, name)
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888).apply { eraseColor(color) }
        file.outputStream().use { bitmap.compress(format, 90, it) }
        return file
    }

    private fun jpeg(name: String, width: Int, height: Int, color: Int) =
        picture(name, width, height, color, Bitmap.CompressFormat.JPEG)

    private fun scan(file: File) {
        val done = CountDownLatch(1)
        MediaScannerConnection.scanFile(context, arrayOf(file.path), null) { _, _ -> done.countDown() }
        assertTrue(done.await(20, TimeUnit.SECONDS))
    }

    private fun decode(bytes: ByteArray?): Bitmap {
        assertNotNull(bytes)
        // The Mac only takes what begins like a picture.
        assertArrayEquals(byteArrayOf(-1, -40, -1), bytes!!.copyOf(3))
        assertTrue("${bytes.size}", bytes.size < 500_000)
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
    }

    private fun assertColor(expected: Int, picture: Bitmap) {
        val seen = picture.getPixel(picture.width / 2, picture.height / 2)
        for (part in listOf<(Int) -> Int>(Color::red, Color::green, Color::blue)) {
            assertEquals("${Integer.toHexString(seen)}", part(expected).toDouble(), part(seen).toDouble(), 12.0)
        }
    }

    @Test
    fun aPhotoIsSmallAndUprightAndSaysNothingAboutItself() {
        val file = jpeg("turned.jpg", 1600, 800, Color.RED)
        ExifInterface(file.path).apply {
            setAttribute(ExifInterface.TAG_ORIENTATION, "6")
            setAttribute(ExifInterface.TAG_MAKE, "Secret")
            setAttribute(ExifInterface.TAG_GPS_LATITUDE, "46/1,3/1,0/1")
            setAttribute(ExifInterface.TAG_GPS_LATITUDE_REF, "N")
            saveAttributes()
        }
        // First unknown to the gallery, then known.
        for (round in 1..2) {
            assertEquals("the gallery knows it", round == 2, pictures.known(file) != null)
            val bytes = pictures.make(file.path, 512)
            val small = decode(bytes)
            assertEquals("$round", 256 to 512, small.width to small.height)
            assertColor(Color.RED, small)
            val exif = ExifInterface(ByteArrayInputStream(bytes))
            assertNull(exif.getAttribute(ExifInterface.TAG_MAKE))
            assertNull(exif.getAttribute(ExifInterface.TAG_GPS_LATITUDE))
            scan(file)
        }
    }

    @Test
    fun aChangedPhotoNeverShowsTheOldOne() {
        val file = jpeg("a.jpg", 900, 900, Color.RED)
        scan(file)
        assertColor(Color.RED, decode(pictures.make(file.path, 512)))
        jpeg("a.jpg", 901, 900, Color.BLUE)
        file.setLastModified(file.lastModified() + 5_000)
        assertNull(pictures.known(file))
        assertColor(Color.BLUE, decode(pictures.make(file.path, 512)))
        scan(file)
        assertNotNull(pictures.known(file))
        assertColor(Color.BLUE, decode(pictures.make(file.path, 512)))
    }

    @Test
    fun whatCanBeSeenThroughGetsAWhiteGround() {
        val file = picture("a.png", 40, 30, Color.TRANSPARENT, Bitmap.CompressFormat.PNG)
        val small = decode(pictures.make(file.path, 512))
        assertEquals(40 to 30, small.width to small.height)
        assertColor(Color.WHITE, small)
    }

    @Test
    fun aVideoGivesOneOfItsPictures() {
        val file = File(folder, "a.mp4")
        video(file)
        for (round in 1..2) {
            assertEquals("the gallery knows it", round == 2, pictures.known(file) != null)
            val small = decode(pictures.make(file.path, 128))
            assertEquals("$round", 128 to 96, small.width to small.height)
            scan(file)
        }
    }

    @Test
    fun otherAndDamagedFilesHaveNone() {
        File(folder, "a.txt").writeText("text")
        File(folder, "damaged.jpg").writeBytes(ByteArray(5_000) { it.toByte() })
        File(folder, "empty.png").writeBytes(ByteArray(0))
        File(folder, "damaged.mp4").writeBytes(ByteArray(5_000) { 7 })
        // A picture that says it is far larger than its bytes.
        val png = picture("huge.png", 10, 10, Color.RED, Bitmap.CompressFormat.PNG)
        val bytes = png.readBytes()
        for (place in listOf(16, 20)) byteArrayOf(0, 1, 0, 0).copyInto(bytes, place)
        val sum = java.util.zip.CRC32().apply { update(bytes, 12, 17) }.value
        for (index in 0..3) bytes[29 + index] = (sum shr (24 - 8 * index)).toByte()
        png.writeBytes(bytes)
        for (name in listOf("a.txt", "damaged.jpg", "empty.png", "damaged.mp4", "huge.png", "gone.jpg")) {
            assertNull(name, pictures.make(File(folder, name).path, 512))
        }
    }

    /** A moment of grey, 320 to 240. */
    private fun video(file: File) {
        val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, 320, 240).apply {
            setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible)
            setInteger(MediaFormat.KEY_BIT_RATE, 200_000)
            setInteger(MediaFormat.KEY_FRAME_RATE, 10)
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1)
        }
        val codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
        val muxer = MediaMuxer(file.path, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
        try {
            codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            codec.start()
            val info = MediaCodec.BufferInfo()
            var (sent, track) = 0 to -1
            while (true) {
                if (sent <= FRAMES) {
                    val input = codec.dequeueInputBuffer(10_000)
                    if (input >= 0) {
                        val buffer = codec.getInputBuffer(input)!!
                        val size = if (sent < FRAMES) buffer.capacity() else 0
                        buffer.put(ByteArray(size) { 127 })
                        val flags = if (sent == FRAMES) MediaCodec.BUFFER_FLAG_END_OF_STREAM else 0
                        codec.queueInputBuffer(input, 0, size, sent * 100_000L, flags)
                        sent++
                    }
                }
                val output = codec.dequeueOutputBuffer(info, 10_000)
                if (output == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                    track = muxer.addTrack(codec.outputFormat)
                    muxer.start()
                } else if (output >= 0) {
                    val isConfig = info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0
                    if (info.size > 0 && !isConfig) muxer.writeSampleData(track, codec.getOutputBuffer(output)!!, info)
                    codec.releaseOutputBuffer(output, false)
                    if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) break
                }
            }
            muxer.stop()
        } finally {
            muxer.release()
            codec.release()
        }
    }

    private companion object {
        const val FRAMES = 10
    }

    @Test
    fun aTileIsFilledAlsoByAVeryLongPicture() {
        val signal = CancellationSignal()
        for ((width, height) in listOf(1_080 to 2_400, 4_000 to 500, 900 to 900)) {
            val file = jpeg("$width.jpg", width, height, Color.RED)
            val picture = pictures.fill(file, isVideo = false, edge = 360, signal)
            assertEquals("$width × $height", 360 to 360, picture.width to picture.height)
        }
        // A small one isn't made larger.
        assertEquals(40, pictures.fill(jpeg("small.jpg", 40, 60, Color.RED), isVideo = false, edge = 360, signal).width)
    }

    @Test
    fun theViewOfPhotosIsKept() {
        val choices = testChoices(context)
        assertTrue(choices.showsGrid)
        choices.showGrid(false)
        assertFalse(Choices(context, "test_settings") {}.showsGrid)
    }
}
