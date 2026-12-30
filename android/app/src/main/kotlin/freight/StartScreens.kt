// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.graphics.drawable.AdaptiveIconDrawable
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import freight.commander.R
import freight.core.coreVersion
import kotlin.math.roundToInt

@Composable
fun WelcomeScreen(onStart: () -> Unit) {
    Step(
        stringResource(R.string.welcome_title),
        topBar = {},
        actions = { Button(onStart, Modifier.fillMaxWidth()) { Text(stringResource(R.string.welcome_start)) } },
        centered = true,
    ) {
        Logo()
        Title(stringResource(R.string.welcome_title), centered = true)
        Explanation(stringResource(R.string.welcome_body), centered = true)
        Text(
            stringResource(R.string.welcome_free),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/** The icon of the app, as Android puts it together. */
@Composable
private fun Logo() {
    val icon = LocalResources.current.getDrawable(R.mipmap.ic_launcher, LocalContext.current.theme) as AdaptiveIconDrawable
    Canvas(Modifier.size(96.dp).clip(RoundedCornerShape(24.dp))) {
        // The parts of the icon are half as large again as what is seen of them.
        val edge = size.width.roundToInt()
        val beyond = edge / 4
        drawIntoCanvas { canvas ->
            for (part in listOfNotNull(icon.background, icon.foreground)) {
                part.setBounds(-beyond, -beyond, edge + beyond, edge + beyond)
                part.draw(canvas.nativeCanvas)
            }
        }
    }
}

/** Explains which access the app needs, before Android asks. After a refusal it says how to go on. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AccessScreen(access: FileAccess, requests: AccessRequests, onBack: () -> Unit) {
    val refusal = requests.refusal
    Step(
        stringResource(if (refusal == Refusal.None) R.string.access_title else R.string.no_access_title),
        topBar = {
            TopAppBar(
                title = {},
                navigationIcon = {
                    IconButton(onBack) {
                        Icon(painterResource(R.drawable.ic_back), stringResource(R.string.back))
                    }
                },
            )
        },
        actions = {
            Button(requests::openAllFiles, Modifier.fillMaxWidth()) { Text(stringResource(R.string.access_open)) }
            when {
                refusal == Refusal.ForGood -> {}
                access == FileAccess.Nothing -> Choice(R.string.access_photos, requests::askForPhotos)
                access == FileAccess.ChosenPhotos -> Choice(R.string.access_other_photos, requests::askForPhotos)
            }
            // Also if it could be asked again: a phone of a company may never show the question.
            if (refusal != Refusal.None) Choice(R.string.access_app_settings, requests::openAppSettings)
        },
    ) {
        if (refusal == Refusal.None) {
            Badge(R.drawable.ic_folder)
            Title(stringResource(R.string.access_title))
            Explanation(stringResource(R.string.access_body))
        } else {
            Badge(R.drawable.ic_lock, isWarning = true)
            Title(stringResource(R.string.no_access_title))
            val body = if (refusal == Refusal.ForGood) R.string.no_access_for_good else R.string.no_access_body
            Explanation(stringResource(body))
        }
        Point(R.drawable.ic_check, stringResource(R.string.access_point_folders))
        Point(R.drawable.ic_check, stringResource(R.string.access_point_media))
        Point(R.drawable.ic_lock, stringResource(R.string.access_point_private))
    }
}

@Composable
private fun Choice(@StringRes text: Int, onClick: () -> Unit) {
    TextButton(onClick, Modifier.fillMaxWidth()) { Text(stringResource(text)) }
}

@Composable
private fun Point(@DrawableRes icon: Int, text: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(painterResource(icon), contentDescription = null, tint = MaterialTheme.colorScheme.primary)
        Text(text, style = MaterialTheme.typography.bodyLarge)
    }
}

/** The first tab. The files themselves come later. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FilesScreen(access: FileAccess, onChangeAccess: () -> Unit) {
    val hasNothing = access == FileAccess.Nothing
    Step(
        stringResource(R.string.files),
        topBar = { TopAppBar(title = { Text(stringResource(R.string.files)) }) },
        actions = {
            if (hasNothing) {
                Button(onChangeAccess, Modifier.fillMaxWidth()) { Text(stringResource(R.string.no_access_fix)) }
            }
        },
        centered = hasNothing,
    ) {
        when (access) {
            FileAccess.Nothing -> {
                Badge(R.drawable.ic_lock, isWarning = true)
                Title(stringResource(R.string.no_access_title), centered = true)
                Explanation(stringResource(R.string.no_access_body), centered = true)
            }
            FileAccess.Photos ->
                Note(R.drawable.ic_photo, stringResource(R.string.only_photos), R.string.change, onChangeAccess)
            FileAccess.ChosenPhotos ->
                Note(R.drawable.ic_photo, stringResource(R.string.only_chosen), R.string.change, onChangeAccess)
            FileAccess.AllFiles -> {}
        }
        if (!hasNothing) Explanation(stringResource(R.string.early))
        Text(
            stringResource(R.string.version, coreVersion()),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}
