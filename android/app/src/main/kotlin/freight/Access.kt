// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.Manifest.permission
import android.annotation.SuppressLint
import android.app.AppOpsManager
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.Environment
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/** Which files the person shares with the app, and so with their Macs. */
enum class FileAccess {
    AllFiles,

    /** All photos and videos. */
    Photos,

    /** Some photos and videos that the person has picked, on Android 14 and later. */
    ChosenPhotos,
    Nothing,
}

// The names of permissions are only text. What an older version doesn't know is never granted there.
/** What to ask Android for if the person wants to share only photos and videos. */
@SuppressLint("InlinedApi")
fun photoPermissions(sdk: Int = Build.VERSION.SDK_INT): List<String> = when {
    sdk >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE ->
        listOf(permission.READ_MEDIA_IMAGES, permission.READ_MEDIA_VIDEO, permission.READ_MEDIA_VISUAL_USER_SELECTED)
    sdk >= Build.VERSION_CODES.TIRAMISU -> listOf(permission.READ_MEDIA_IMAGES, permission.READ_MEDIA_VIDEO)
    else -> listOf(permission.READ_EXTERNAL_STORAGE)
} + permission.ACCESS_MEDIA_LOCATION

/** @param managesAll whether "All files access" is on in Android's settings */
@SuppressLint("InlinedApi")
fun fileAccess(sdk: Int, managesAll: Boolean, isGranted: (String) -> Boolean): FileAccess = when {
    managesAll -> FileAccess.AllFiles
    sdk < Build.VERSION_CODES.TIRAMISU ->
        if (isGranted(permission.READ_EXTERNAL_STORAGE)) FileAccess.Photos else FileAccess.Nothing
    isGranted(permission.READ_MEDIA_IMAGES) && isGranted(permission.READ_MEDIA_VIDEO) -> FileAccess.Photos
    // Android asks for both together, but only one can be allowed with a computer.
    isGranted(permission.READ_MEDIA_IMAGES) || isGranted(permission.READ_MEDIA_VIDEO) -> FileAccess.ChosenPhotos
    sdk >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE && isGranted(permission.READ_MEDIA_VISUAL_USER_SELECTED) ->
        FileAccess.ChosenPhotos
    else -> FileAccess.Nothing
}

fun Context.fileAccess(): FileAccess =
    fileAccess(Build.VERSION.SDK_INT, Environment.isExternalStorageManager()) {
        checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED
    }

/** What the person shares now. It can change at any time, also while the app is on the screen. */
class AccessState(private val changed: () -> Unit = {}, private val look: () -> FileAccess) {
    var current by mutableStateOf(look())
        private set

    fun refresh() {
        val now = look()
        if (now == current) return
        current = now
        changed()
    }
}

/**
 * Calls [changed] on the main thread when "All files access" is turned on or off. The app can be
 * next to Android's settings on the screen, so coming back isn't enough. If a permission is taken
 * away, Android usually ends the app anyway.
 */
fun Context.watchAllFilesAccess(changed: () -> Unit) {
    val operations = getSystemService(AppOpsManager::class.java)
    operations.startWatchingMode("android:manage_external_storage", packageName) { _, _ -> mainExecutor.execute(changed) }
}

/** How the question about photos ended. */
enum class Refusal {
    None,

    /** The person can still be asked. */
    Refused,

    /** Android doesn't show the question any more. Only its settings help. */
    ForGood,
}

/** What the app remembers about Android's question about photos. */
interface RefusalMemory {
    /** The person has refused, also when the app ran the last time. */
    var hasRefusedPhotos: Boolean
}

/**
 * Says how the question about photos ended, and remembers it for the next time.
 *
 * Android doesn't tell whether it has shown the question. It wants an explanation after the first
 * refusal only, so that is what tells them apart.
 *
 * @param wantedBefore whether Android wanted an explanation before the question
 * @param wantsNow whether it wants one now
 */
fun RefusalMemory.answer(hasAccess: Boolean, wantedBefore: Boolean, wantsNow: Boolean): Refusal {
    if (hasAccess) {
        hasRefusedPhotos = false
        return Refusal.None
    }
    val isForGood = !wantsNow && (wantedBefore || hasRefusedPhotos)
    // Closing the question without an answer is no refusal.
    if (wantedBefore || wantsNow) hasRefusedPhotos = true
    return if (isForGood) Refusal.ForGood else Refusal.Refused
}
