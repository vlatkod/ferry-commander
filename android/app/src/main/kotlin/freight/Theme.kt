// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

// The colours of design/android.html: navy and the orange of the cargo.

internal val Light = lightColorScheme(
    primary = Color(0xFF2A4F92),
    onPrimary = Color.White,
    primaryContainer = Color(0xFFD8E3FF),
    onPrimaryContainer = Color(0xFF0B2A5E),
    secondary = Color(0xFF434852),
    onSecondary = Color.White,
    secondaryContainer = Color(0xFFD8E3FF),
    onSecondaryContainer = Color(0xFF0B2A5E),
    tertiary = Color(0xFF9A4300),
    onTertiary = Color.White,
    tertiaryContainer = Color(0xFFFFE5D3),
    onTertiaryContainer = Color(0xFF9A4300),
    error = Color(0xFFBA1A1A),
    onError = Color.White,
    errorContainer = Color(0xFFFFDAD6),
    onErrorContainer = Color(0xFF5C0008),
    background = Color(0xFFF8F9FF),
    onBackground = Color(0xFF191C22),
    surface = Color(0xFFF8F9FF),
    onSurface = Color(0xFF191C22),
    surfaceVariant = Color(0xFFE2E5F0),
    onSurfaceVariant = Color(0xFF434852),
    surfaceContainerLowest = Color.White,
    surfaceContainerLow = Color(0xFFF2F4FB),
    surfaceContainer = Color(0xFFECEEF7),
    surfaceContainerHigh = Color(0xFFE7EAF4),
    surfaceContainerHighest = Color(0xFFE2E5F0),
    inverseSurface = Color(0xFF2E3037),
    inverseOnSurface = Color(0xFFF0F0F7),
    inversePrimary = Color(0xFFAFC6FF),
    outline = Color(0xFF737782),
    outlineVariant = Color(0xFFC4C7D2),
)

internal val Dark = darkColorScheme(
    primary = Color(0xFFAFC6FF),
    onPrimary = Color(0xFF0A2C63),
    primaryContainer = Color(0xFF2A4478),
    onPrimaryContainer = Color(0xFFD8E3FF),
    secondary = Color(0xFFC3C6D1),
    onSecondary = Color(0xFF22242B),
    secondaryContainer = Color(0xFF2A4478),
    onSecondaryContainer = Color(0xFFD8E3FF),
    tertiary = Color(0xFFFFB68A),
    onTertiary = Color(0xFF4A2509),
    tertiaryContainer = Color(0xFF4A2509),
    onTertiaryContainer = Color(0xFFFFB68A),
    error = Color(0xFFFFB4AB),
    onError = Color(0xFF5C0008),
    errorContainer = Color(0xFF7A1512),
    onErrorContainer = Color(0xFFFFDAD6),
    background = Color(0xFF111319),
    onBackground = Color(0xFFE3E3EB),
    surface = Color(0xFF111319),
    onSurface = Color(0xFFE3E3EB),
    surfaceVariant = Color(0xFF2A2D36),
    onSurfaceVariant = Color(0xFFC3C6D1),
    surfaceContainerLowest = Color(0xFF0C0E13),
    surfaceContainerLow = Color(0xFF181B21),
    surfaceContainer = Color(0xFF1D2027),
    surfaceContainerHigh = Color(0xFF24272F),
    surfaceContainerHighest = Color(0xFF2A2D36),
    inverseSurface = Color(0xFFE3E3EB),
    inverseOnSurface = Color(0xFF22242B),
    inversePrimary = Color(0xFF2A4F92),
    outline = Color(0xFF8D909B),
    outlineVariant = Color(0xFF454852),
)

/** Whether the app is dark now. */
@Composable
fun ThemeChoice.isDark(): Boolean = when (this) {
    ThemeChoice.Phone -> isSystemInDarkTheme()
    ThemeChoice.Light -> false
    ThemeChoice.Dark -> true
}

/** Always the app's own colours, not those of the wallpaper: orange means a copy that is running. */
@Composable
fun FreightTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    val colors: ColorScheme = if (dark) Dark else Light
    MaterialTheme(colorScheme = colors, content = content)
}
