// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.material3.ColorScheme
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import org.junit.Assert.assertTrue
import org.junit.Test

class ThemeTest {
    /** Text needs a contrast of 4.5 to 1. */
    @Test
    fun textCanBeReadInBothThemes() {
        for ((name, colors) in listOf("light" to Light, "dark" to Dark)) {
            for ((what, pair) in pairs(colors)) {
                val contrast = contrast(pair.first, pair.second)
                assertTrue("$what, $name: $contrast", contrast >= 4.5f)
            }
        }
    }

    private fun pairs(colors: ColorScheme) = mapOf(
        "background" to (colors.onBackground to colors.background),
        "surface" to (colors.onSurface to colors.surfaceContainerHighest),
        "details" to (colors.onSurfaceVariant to colors.surfaceContainerHighest),
        "primary" to (colors.onPrimary to colors.primary),
        "primary on background" to (colors.primary to colors.background),
        "primary container" to (colors.onPrimaryContainer to colors.primaryContainer),
        "tertiary container" to (colors.onTertiaryContainer to colors.tertiaryContainer),
        "error" to (colors.error to colors.background),
        "error container" to (colors.onErrorContainer to colors.errorContainer),
        "error in a dialog" to (colors.error to colors.surfaceContainerHigh),
        "button in a dialog" to (colors.primary to colors.surfaceContainerHigh),
        "selected" to (colors.onSurface to colors.secondaryContainer),
        "details of what is selected" to (colors.onSurfaceVariant to colors.secondaryContainer),
        "connection" to (colors.onSecondaryContainer to colors.secondaryContainer),
        "message" to (colors.inverseOnSurface to colors.inverseSurface),
    )

    private fun contrast(one: Color, two: Color): Float {
        val (dark, light) = listOf(one.luminance(), two.luminance()).sorted()
        return (light + 0.05f) / (dark + 0.05f)
    }
}
