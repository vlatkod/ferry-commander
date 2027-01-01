// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.ui.graphics.luminance
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/** The colours of the wallpaper are only known on a phone. */
@RunWith(AndroidJUnit4::class)
class WallpaperTest {
    @Test
    fun everythingCanBeReadInTheColoursOfTheWallpaper() {
        assumeTrue(hasWallpaperColors)
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        for (isDark in listOf(false, true)) {
            val colors = colors(context, isDark, fromWallpaper = true)
            val pairs = listOf(
                Triple("page", colors.onBackground, colors.background),
                Triple("details", colors.onSurfaceVariant, colors.background),
                Triple("name of a group", colors.primary, colors.background),
                Triple("card", colors.onSurface, colors.surfaceBright),
                Triple("details on a card", colors.onSurfaceVariant, colors.surfaceBright),
                Triple("error on a card", colors.error, colors.surfaceBright),
                Triple("button", colors.onPrimary, colors.primary),
                Triple("first icon", colors.onPrimaryContainer, colors.primaryContainer),
                Triple("second icon", colors.onSecondaryContainer, colors.secondaryContainer),
                Triple("third icon", colors.onTertiaryContainer, colors.tertiaryContainer),
                Triple("tabs", colors.onSurfaceVariant, colors.surfaceContainerHigh),
            )
            for ((what, front, back) in pairs) {
                val (dark, light) = listOf(front.luminance(), back.luminance()).sorted()
                val contrast = (light + 0.05f) / (dark + 0.05f)
                assertTrue("$what, dark: $isDark: $contrast", contrast >= 4.5f)
            }
            val (dark, light) = listOf(colors.tertiary.luminance(), colors.surfaceBright.luminance()).sorted()
            assertTrue("progress, dark: $isDark", (light + 0.05f) / (dark + 0.05f) >= 3f)
        }
    }
}
