// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels

class MainActivity : ComponentActivity() {
    private val app get() = application as FreightApp
    private val files: FilesModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // After turning the phone, it was done already.
        if (savedInstanceState == null) follow(intent)
        setContent {
            FreightTheme {
                App(app.access, app.memory, rememberAccessRequests(app.access, app.memory), files, app.macs, rememberCameraAccess(), rememberNotificationAccess(app.memory, app.macs))
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        follow(intent)
    }

    /** Every app can open this one, but only the notification knows how to say more. */
    private fun follow(intent: Intent) {
        when (FromNotification.read(intent)) {
            FromNotification.Show -> app.macs.open(app.macs.macs?.toShow()?.id)
            FromNotification.Stop -> app.macs.leaveAll()
            null -> {}
        }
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
