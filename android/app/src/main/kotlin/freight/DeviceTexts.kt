// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import freight.commander.R
import android.content.Context
import android.content.pm.PackageManager
import android.hardware.display.DisplayManager
import android.util.DisplayMetrics
import android.view.Display
import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.res.stringResource

/** What the texts call the device. The size of the window has nothing to do with it. */
val LocalIsTablet = staticCompositionLocalOf { false }

/** A phone that unfolds is as large as a small tablet, and still a phone. */
fun Context.isTablet(): Boolean {
    if (packageManager.hasSystemFeature(PackageManager.FEATURE_SENSOR_HINGE_ANGLE)) return false
    // That of the device itself. The configuration can be about a part of the screen, or about another one.
    val screen = getSystemService(DisplayManager::class.java).getDisplay(Display.DEFAULT_DISPLAY)?.mode ?: return false
    return isTablet(screen.physicalWidth, screen.physicalHeight, DisplayMetrics.DENSITY_DEVICE_STABLE)
}

internal fun isTablet(width: Int, height: Int, density: Int): Boolean = minOf(width, height) * DisplayMetrics.DENSITY_DEFAULT / density >= 600

/** A text that can name the device. On tablets, there is another one for those that do. */
@Composable
fun deviceText(@StringRes id: Int, vararg values: Any): String = stringResource(if (LocalIsTablet.current) forTablets(id) else id, *values)

/** The same outside of the screens, such as for the notification. */
fun Context.deviceText(@StringRes id: Int, vararg values: Any): String = getString(if (isTablet()) forTablets(id) else id, *values)

@StringRes
internal fun forTablets(@StringRes id: Int): Int = when (id) {
    R.string.welcome_title -> R.string.tablet_welcome_title
    R.string.open_no_app -> R.string.tablet_open_no_app
    R.string.copy_to_phone -> R.string.tablet_copy_to_phone
    R.string.copy_charge -> R.string.tablet_copy_charge
    R.string.mac_forgotten -> R.string.tablet_mac_forgotten
    R.string.mac_no_key -> R.string.tablet_mac_no_key
    R.string.mac_not_removed -> R.string.tablet_mac_not_removed
    R.string.blocked_body -> R.string.tablet_blocked_body
    R.string.offline_title -> R.string.tablet_offline_title
    R.string.scan_hint -> R.string.tablet_scan_hint
    R.string.closed_title -> R.string.tablet_closed_title
    R.string.busy_body -> R.string.tablet_busy_body
    R.string.unsaved_body -> R.string.tablet_unsaved_body
    R.string.elsewhere_body -> R.string.tablet_elsewhere_body
    R.string.key_title -> R.string.tablet_key_title
    R.string.settings_phone -> R.string.tablet_settings_phone
    R.string.phone_name_about -> R.string.tablet_phone_name_about
    R.string.as_phone -> R.string.tablet_as_phone
    else -> id
}
