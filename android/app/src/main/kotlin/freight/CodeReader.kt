// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.LuminanceSource
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import java.nio.ByteBuffer

/**
 * Finds a QR code in the pictures of the camera. It happens here on the phone, and no picture is
 * kept: the next one overwrites the last one.
 */
class CodeReader {
    private val reader = QRCodeReader()
    private var pixels = ByteArray(0)

    /**
     * @param light how light each pixel is, line by line
     * @param stride how many bytes there are from one line to the next
     * @return the text of the code, if there is one
     */
    fun read(light: ByteBuffer, stride: Int, width: Int, height: Int): String? {
        val size = light.remaining()
        // The last line can be shorter.
        if (width <= 0 || stride < width || size < stride * (height - 1) + width) return null
        if (pixels.size < stride * height) pixels = ByteArray(stride * height)
        light.get(pixels, 0, minOf(size, pixels.size))
        val picture = PlanarYUVLuminanceSource(pixels, stride, height, 0, 0, width, height, false)
        // Some terminals turn black and white around.
        return find(picture) ?: find(picture.invert())
    }

    private fun find(picture: LuminanceSource): String? = try {
        reader.decode(BinaryBitmap(HybridBinarizer(picture)), HINTS).text
    } catch (_: ReaderException) {
        null
    } catch (_: IllegalArgumentException) {
        // From a picture that only looks a little like a code.
        null
    } finally {
        reader.reset()
    }

    private companion object {
        val HINTS = mapOf(DecodeHintType.TRY_HARDER to true)
    }
}
