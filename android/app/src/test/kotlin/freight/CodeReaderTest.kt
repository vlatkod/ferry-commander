// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.qrcode.QRCodeWriter
import java.nio.ByteBuffer
import java.util.Random
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class CodeReaderTest {
    /** One like those of the Mac app, with as many addresses as fit. */
    private val text =
        "FRGT1:YPFSS4V3ARGZNXZIOG5AGTEV3YTXBOICJOKN2JTPXAAUVE64EV" +
            "XLOAAEYCUACFAG7UDSMRLEQORMDYH7DY6VY642XE"
    private val reader = CodeReader()

    /** A picture like that of a camera, whose lines are longer than the picture is wide. */
    private class Picture(val width: Int, val height: Int, val stride: Int = width + 64) {
        val light = ByteArray(stride * height)

        fun fill(light: Int) = this.light.fill(light.toByte())
        fun set(x: Int, y: Int, light: Int) {
            this.light[y * stride + x] = light.toByte()
        }
    }

    private fun picture(square: Int, dark: Int, light: Int, squareHeight: Int = square): Picture {
        val code = QRCodeWriter().encode(text, BarcodeFormat.QR_CODE, 0, 0, mapOf(EncodeHintType.MARGIN to 4))
        val picture = Picture(1280, 720)
        picture.fill(light)
        val left = (picture.width - code.width * square) / 2
        val top = (picture.height - code.height * squareHeight) / 2
        for (y in 0 until code.height * squareHeight) {
            for (x in 0 until code.width * square) {
                picture.set(left + x, top + y, if (code[x / square, y / squareHeight]) dark else light)
            }
        }
        return picture
    }

    private fun read(picture: Picture, bytes: ByteArray = picture.light) =
        reader.read(ByteBuffer.wrap(bytes), picture.stride, picture.width, picture.height)

    @Test
    fun codesOfTheMacAppAreRead() {
        for (square in listOf(4, 8, 12)) assertEquals(text, read(picture(square, dark = 20, light = 235)))
    }

    /** In a terminal, the picture can be dark, and the squares are never exactly square. */
    @Test
    fun codesInATerminalAreRead() {
        assertEquals(text, read(picture(8, dark = 30, light = 120, squareHeight = 9)))
        assertEquals("black and white the other way round", text, read(picture(8, dark = 220, light = 25)))
    }

    @Test
    fun aShortLastLineIsNoProblem() {
        val picture = picture(8, dark = 20, light = 235)
        assertEquals(text, read(picture, picture.light.copyOf(picture.light.size - 64)))
        assertNull(read(picture, picture.light.copyOf(picture.light.size / 2)))
    }

    @Test
    fun picturesWithoutACodeAreNothing() {
        val picture = Picture(1280, 720)
        assertNull(read(picture))
        val random = Random(7)
        repeat(20) {
            random.nextBytes(picture.light)
            assertNull(read(picture))
        }
        // The one after them is read again.
        assertEquals(text, read(picture(8, dark = 20, light = 235)))
    }
}
