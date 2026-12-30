// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.RequestMultiplePermissions
import androidx.activity.result.contract.ActivityResultContracts.StartActivityForResult
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext

/** Asks Android for access. Only when the person has tapped something. */
interface AccessRequests {
    /** How it ended the last time. */
    var refusal: Refusal

    /** The person has just answered the question about photos and shares some. */
    var isAccepted: Boolean

    /** Opens the page in Android's settings with the switch for all files. */
    fun openAllFiles()

    /** Shows Android's question about photos and videos. */
    fun askForPhotos()

    /** Opens the page of this app in Android's settings, for permissions that were refused for good. */
    fun openAppSettings()
}

@Composable
fun rememberAccessRequests(access: AccessState, memory: Memory): AccessRequests {
    val context = LocalContext.current
    val activity = checkNotNull(LocalActivity.current)
    // Android can end the app while its settings are open.
    var refusal by rememberSaveable { mutableStateOf(Refusal.None) }
    var isAccepted by rememberSaveable { mutableStateOf(false) }
    var wantedBefore by rememberSaveable { mutableStateOf(false) }

    val settings = rememberLauncherForActivityResult(StartActivityForResult()) {
        access.refresh()
        if (access.current != FileAccess.Nothing) {
            refusal = Refusal.None
        } else if (refusal == Refusal.None) {
            refusal = Refusal.Refused
        }
    }
    val question = rememberLauncherForActivityResult(RequestMultiplePermissions()) {
        access.refresh()
        // It may be the same access as before, with other photos.
        isAccepted = access.current != FileAccess.Nothing
        refusal = memory.answer(isAccepted, wantedBefore, activity.wantsExplanation())
    }
    LaunchedEffect(access.current) {
        // Also if it was allowed in Android's settings. All files say nothing about photos.
        if (access.current == FileAccess.Photos || access.current == FileAccess.ChosenPhotos) memory.hasRefusedPhotos = false
    }
    return remember(context, activity, settings, question) {
        object : AccessRequests {
            override var refusal: Refusal
                get() = refusal
                set(value) {
                    refusal = value
                }
            override var isAccepted: Boolean
                get() = isAccepted
                set(value) {
                    isAccepted = value
                }

            override fun openAllFiles() = open(
                Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, context.ownPage()),
                // Some phones have only the list of all apps.
                Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION),
                appSettings(),
            )

            override fun askForPhotos() {
                wantedBefore = activity.wantsExplanation()
                question.launch(photoPermissions().toTypedArray())
            }

            override fun openAppSettings() = open(appSettings())

            private fun appSettings() = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, context.ownPage())

            private fun open(vararg pages: Intent) {
                for (page in pages) {
                    try {
                        settings.launch(page)
                        return
                    } catch (_: ActivityNotFoundException) {
                        // The next one is less exact.
                    }
                }
            }
        }
    }
}

private fun Context.ownPage(): Uri = Uri.fromParts("package", packageName, null)

/** Only about photos: the place in them belongs to the same question. */
private fun Activity.wantsExplanation(): Boolean =
    shouldShowRequestPermissionRationale(photoPermissions().first())
