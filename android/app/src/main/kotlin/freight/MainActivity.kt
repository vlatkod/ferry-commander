// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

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
        setContent {
            FreightTheme {
                App(app.access, app.memory, rememberAccessRequests(app.access, app.memory), files, app.macs, rememberCameraAccess())
            }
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
