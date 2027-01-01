// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.app.UiModeManager
import android.content.Context
import android.os.Build
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit

/** Light or dark, or whatever the phone has now. */
enum class ThemeChoice { Phone, Light, Dark }

/** What the person has chosen in the settings. The screens follow at once. Used on the main thread. */
class Choices(
    private val context: Context,
    name: String = "settings",
    private val tellAndroid: (ThemeChoice) -> Unit = { context.useNightMode(it) },
) {
    private val values = context.getSharedPreferences(name, Context.MODE_PRIVATE)

    /** How Macs call this phone. Nothing as long as it has its own name there. */
    var phoneName: String? by mutableStateOf(values.getString("phone_name", null))
        private set

    /** Only on this phone, and only with access to all files. Macs have a setting of their own. */
    var showsHidden: Boolean by mutableStateOf(values.getBoolean("shows_hidden", false))
        private set
    var theme: ThemeChoice by mutableStateOf(
        ThemeChoice.entries.find { it.name == values.getString("theme", null) } ?: ThemeChoice.Phone,
    )
        private set

    /** The colours of the wallpaper instead of those of the app. */
    var usesWallpaper: Boolean by mutableStateOf(values.getBoolean("uses_wallpaper", false))
        private set

    /** How folders with nothing but photos and videos are shown. One choice for all of them. */
    var showsGrid: Boolean by mutableStateOf(values.getBoolean("shows_grid", true))
        private set

    /** Android knows nothing of a choice from before it had Android 12. */
    fun handOver() {
        if (theme != ThemeChoice.Phone) tellAndroid(theme)
    }

    fun rename(name: String) {
        phoneName = name
        values.edit { putString("phone_name", name) }
    }

    fun showHidden(isOn: Boolean) {
        showsHidden = isOn
        values.edit { putBoolean("shows_hidden", isOn) }
    }

    fun showGrid(isOn: Boolean) {
        showsGrid = isOn
        values.edit { putBoolean("shows_grid", isOn) }
    }

    fun useWallpaper(isOn: Boolean) {
        usesWallpaper = isOn
        values.edit { putBoolean("uses_wallpaper", isOn) }
    }

    fun use(theme: ThemeChoice) {
        this.theme = theme
        values.edit { putString("theme", theme.name) }
        tellAndroid(theme)
    }
}

/** So that Android also draws the first moment of the app like this. It remembers that itself. */
private fun Context.useNightMode(theme: ThemeChoice) {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return
    getSystemService(UiModeManager::class.java).setApplicationNightMode(
        when (theme) {
            // For a single app, this means whatever the phone has.
            ThemeChoice.Phone -> UiModeManager.MODE_NIGHT_AUTO
            ThemeChoice.Light -> UiModeManager.MODE_NIGHT_NO
            ThemeChoice.Dark -> UiModeManager.MODE_NIGHT_YES
        },
    )
}
