// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.activity.compose.BackHandler
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue

private enum class Page { Welcome, Access, Files }

/** Everything on the screen. */
@Composable
fun App(access: AccessState, memory: Memory, requests: AccessRequests, files: FilesOnScreen) {
    var page by rememberSaveable { mutableStateOf(if (memory.isWelcomed) Page.Files else Page.Welcome) }
    // What was shared when the person opened the page about access.
    var before by rememberSaveable { mutableStateOf(FileAccess.Nothing) }

    fun change() {
        before = access.current
        requests.refusal = Refusal.None
        // The answer can have come after the page was left.
        requests.isAccepted = false
        page = Page.Access
    }
    when (page) {
        Page.Welcome -> WelcomeScreen(
            onStart = {
                memory.isWelcomed = true
                if (access.current == FileAccess.Nothing) change() else page = Page.Files
            },
        )
        Page.Access -> {
            // The app opens also without access.
            BackHandler { page = Page.Files }
            LaunchedEffect(access.current) {
                val now = access.current
                // Android can end the app while its settings are open, so it may have been more.
                if (now == FileAccess.Nothing) before = now
                if (now == FileAccess.AllFiles || (now != FileAccess.Nothing && now != before)) page = Page.Files
            }
            LaunchedEffect(requests.isAccepted) {
                if (requests.isAccepted) {
                    requests.isAccepted = false
                    page = Page.Files
                }
            }
            AccessScreen(access.current, requests, onBack = { page = Page.Files })
        }
        Page.Files ->
            if (access.current == FileAccess.Nothing) {
                NoAccessScreen(onChangeAccess = ::change)
            } else {
                FilesScreen(files, access.current, onChangeAccess = ::change)
            }
    }
}
