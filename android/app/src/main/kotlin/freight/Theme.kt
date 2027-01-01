// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.content.Context
import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialExpressiveTheme
import androidx.compose.material3.MotionScheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext

// The colours of the icon: the blue of the sea, and the orange of the freight, which means progress.
// That one is a little darker than in the prototype, or it would be hard to see on a light page.
internal val Light = lightColorScheme(
    primary = Color(0xFF2A4F92),
    onPrimary = Color(0xFFFFFFFF),
    primaryContainer = Color(0xFFD6E2FF),
    onPrimaryContainer = Color(0xFF0B2A5E),
    secondary = Color(0xFF465777),
    onSecondary = Color(0xFFFFFFFF),
    secondaryContainer = Color(0xFFCCDAF8),
    onSecondaryContainer = Color(0xFF15233D),
    tertiary = Color(0xFFDB5A00),
    onTertiary = Color(0xFF230B00),
    tertiaryContainer = Color(0xFFFFDCC6),
    onTertiaryContainer = Color(0xFF5B2600),
    error = Color(0xFFBA1A1A),
    onError = Color(0xFFFFFFFF),
    errorContainer = Color(0xFFFFDAD6),
    onErrorContainer = Color(0xFF5C0008),
    background = Color(0xFFECEFF9),
    onBackground = Color(0xFF171B24),
    surface = Color(0xFFECEFF9),
    onSurface = Color(0xFF171B24),
    surfaceVariant = Color(0xFFD5DAEA),
    onSurfaceVariant = Color(0xFF424856),
    surfaceBright = Color(0xFFFDFCFF),
    surfaceDim = Color(0xFFD5DAEA),
    surfaceContainerLowest = Color(0xFFFFFFFF),
    surfaceContainerLow = Color(0xFFF5F6FD),
    surfaceContainer = Color(0xFFECEFF9),
    surfaceContainerHigh = Color(0xFFE0E4F1),
    surfaceContainerHighest = Color(0xFFD5DAEA),
    inverseSurface = Color(0xFF2C303A),
    inverseOnSurface = Color(0xFFF0F1F9),
    inversePrimary = Color(0xFFB0C7FF),
    outline = Color(0xFF6E7484),
    outlineVariant = Color(0xFFBCC2D2),
)

internal val Dark = darkColorScheme(
    primary = Color(0xFFB0C7FF),
    onPrimary = Color(0xFF08285C),
    primaryContainer = Color(0xFF274378),
    onPrimaryContainer = Color(0xFFDBE5FF),
    secondary = Color(0xFFBDC9E6),
    onSecondary = Color(0xFF1C2A45),
    secondaryContainer = Color(0xFF333F58),
    onSecondaryContainer = Color(0xFFDBE4FB),
    tertiary = Color(0xFFFF8F45),
    onTertiary = Color(0xFF401700),
    tertiaryContainer = Color(0xFF6A3311),
    onTertiaryContainer = Color(0xFFFFDCC6),
    error = Color(0xFFFFB4AB),
    onError = Color(0xFF690005),
    errorContainer = Color(0xFF7A1512),
    onErrorContainer = Color(0xFFFFDAD6),
    background = Color(0xFF0F1219),
    onBackground = Color(0xFFE4E6F0),
    surface = Color(0xFF0F1219),
    onSurface = Color(0xFFE4E6F0),
    surfaceVariant = Color(0xFF323847),
    onSurfaceVariant = Color(0xFFC2C7D6),
    surfaceBright = Color(0xFF1D212C),
    surfaceDim = Color(0xFF0F1219),
    surfaceContainerLowest = Color(0xFF0A0C12),
    surfaceContainerLow = Color(0xFF14171F),
    surfaceContainer = Color(0xFF0F1219),
    surfaceContainerHigh = Color(0xFF191D27),
    surfaceContainerHighest = Color(0xFF323847),
    inverseSurface = Color(0xFFE4E6F0),
    inverseOnSurface = Color(0xFF22262F),
    inversePrimary = Color(0xFF2A4F92),
    outline = Color(0xFF8C92A3),
    outlineVariant = Color(0xFF4A5061),
)

/** Whether Android can make colours from the wallpaper. */
val hasWallpaperColors: Boolean = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S

internal fun colors(context: Context, isDark: Boolean, fromWallpaper: Boolean): ColorScheme = when {
    !fromWallpaper || Build.VERSION.SDK_INT < Build.VERSION_CODES.S -> if (isDark) Dark else Light
    isDark -> dynamicDarkColorScheme(context).forPages()
    else -> dynamicLightColorScheme(context).forPages()
}

/** The cards on a page are brighter than the page. In a scheme of Android, the page is the bright one. */
private fun ColorScheme.forPages() = copy(background = surfaceContainer, surface = surfaceContainer)

/** Whether the app is dark now. */
@Composable
fun ThemeChoice.isDark(): Boolean = when (this) {
    ThemeChoice.Phone -> isSystemInDarkTheme()
    ThemeChoice.Light -> false
    ThemeChoice.Dark -> true
}

/** @param wallpaper whether the person wants the colours of the wallpaper instead of those of the app */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun FreightTheme(dark: Boolean = isSystemInDarkTheme(), wallpaper: Boolean = false, content: @Composable () -> Unit) {
    val context = LocalContext.current
    // Android tells of another wallpaper like of another language.
    val configuration = LocalConfiguration.current
    val colors = remember(context, configuration, dark, wallpaper) { colors(context, dark, wallpaper) }
    MaterialExpressiveTheme(colors, MotionScheme.expressive(), content = content)
}
