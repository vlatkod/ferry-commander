// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.Modifier
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.graphics.Color.TRANSPARENT
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.toArgb
import androidx.core.graphics.drawable.toDrawable

/** As Android has them for three buttons at the bottom. */
private val LightBar = Color.argb(0xe6, 0xff, 0xff, 0xff)
private val DarkBar = Color.argb(0x80, 0x1b, 0x1b, 0x1b)

class MainActivity : ComponentActivity() {
    private val app get() = application as FreightApp
    private val files: FilesModel by viewModels()
    private var wish by mutableStateOf<Wish?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // After turning the phone, it was done already.
        if (savedInstanceState == null) wish = Wish.read(intent)
        // Android 11 only knows the theme of the phone. This is seen until the first page is drawn.
        val theme = app.choices.theme
        if (theme != ThemeChoice.Phone || app.choices.usesWallpaper) {
            val isDark = if (theme == ThemeChoice.Phone) resources.configuration.isNightModeActive else theme == ThemeChoice.Dark
            window.setBackgroundDrawable(colors(this, isDark, app.choices.usesWallpaper).background.toArgb().toDrawable())
        }
        setContent {
            val isDark = app.choices.theme.isDark()
            // The icons of the system above and below have to go with the app, and not with the phone.
            LaunchedEffect(isDark) {
                enableEdgeToEdge(SystemBarStyle.auto(TRANSPARENT, TRANSPARENT) { isDark }, SystemBarStyle.auto(LightBar, DarkBar) { isDark })
            }
            FreightTheme(isDark, app.choices.usesWallpaper) {
                // Pages are see-through while they move.
                Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
                    App(
                        app.access,
                        app.memory,
                        app.choices,
                        app.language,
                        rememberAccessRequests(app.access, app.memory),
                        files,
                        app.macs,
                        rememberCameraAccess(app.memory),
                        rememberNotificationAccess(app.memory, app.macs),
                        wish,
                        onWishDone = { wish = null },
                        fold = rememberFold(this@MainActivity),
                    )
                }
            }
        }
    }

    /** Android 12 and older know no language of a single app. */
    override fun attachBaseContext(base: Context) {
        super.attachBaseContext(base)
        AppLanguage(base).configuration()?.let(::applyOverrideConfiguration)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        Wish.read(intent)?.let { wish = it }
    }

    override fun onStart() {
        super.onStart()
        app.macs.inFront(true)
    }

    override fun onStop() {
        // Turning the phone also stops the screen.
        if (!isChangingConfigurations) app.macs.inFront(false)
        super.onStop()
    }

    override fun onResume() {
        super.onResume()
        app.access.refresh()
    }
}
