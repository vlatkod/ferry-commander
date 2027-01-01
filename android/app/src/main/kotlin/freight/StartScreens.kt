// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.graphics.drawable.AdaptiveIconDrawable
import androidx.annotation.StringRes
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.toShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import freight.commander.R
import kotlin.math.roundToInt

@Composable
fun WelcomeScreen(onStart: () -> Unit) {
    Step(
        deviceText(R.string.welcome_title),
        topBar = {},
        actions = { Button(onStart, Modifier.fillMaxWidth()) { Text(stringResource(R.string.welcome_start)) } },
        centered = true,
    ) {
        if (!LocalHasEmblem.current) Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { Emblem() }
        Title(deviceText(R.string.welcome_title), isLarge = true)
        Explanation(stringResource(R.string.welcome_body))
        Text(
            stringResource(R.string.welcome_free),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/** The icon of the app on a shape that turns very slowly, unless the person has turned animations off. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun Emblem() {
    val isLow = isLowWindow()
    val turn = rememberInfiniteTransition(label = "turn").animateFloat(
        0f, 360f, infiniteRepeatable(tween(60_000, easing = LinearEasing)), label = "turn",
    )
    Box(Modifier.size(if (isLow) 128.dp else 216.dp), contentAlignment = Alignment.Center) {
        Box(
            Modifier.fillMaxSize().graphicsLayer { rotationZ = turn.value }
                .background(MaterialTheme.colorScheme.primaryContainer, MaterialShapes.Cookie12Sided.toShape()),
        )
        Logo(if (isLow) 72.dp else 120.dp)
    }
}

/** The icon of the app, as Android puts it together. */
@Composable
internal fun Logo(size: Dp = 96.dp) {
    val icon = LocalResources.current.getDrawable(R.mipmap.ic_launcher, LocalContext.current.theme) as AdaptiveIconDrawable
    Canvas(Modifier.size(size).clip(RoundedCornerShape(percent = 25))) {
        // The parts of the icon are half as large again as what is seen of them.
        val edge = this.size.width.roundToInt()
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
        AccessPoint(R.string.access_point_folders, isShared = true)
        AccessPoint(R.string.access_point_media, isShared = true)
        AccessPoint(R.string.access_point_private, isShared = false)
    }
}

@Composable
private fun Choice(@StringRes text: Int, onClick: () -> Unit) {
    TextButton(onClick, Modifier.fillMaxWidth()) { Text(stringResource(text)) }
}

@Composable
private fun AccessPoint(@StringRes text: Int, isShared: Boolean) {
    val colors = MaterialTheme.colorScheme
    Point(stringResource(text), if (isShared) colors.secondaryContainer else colors.surfaceContainerHighest, CircleShape) {
        Icon(
            painterResource(if (isShared) R.drawable.ic_check else R.drawable.ic_lock),
            contentDescription = null,
            Modifier.size(20.dp),
            tint = if (isShared) colors.onSecondaryContainer else colors.onSurfaceVariant,
        )
    }
}

/** The files, as long as nothing is shared. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun NoAccessScreen(snackbar: SnackbarHostState, below: Dp, onChangeAccess: () -> Unit) {
    Step(
        stringResource(R.string.files),
        actions = { Button(onChangeAccess, Modifier.fillMaxWidth()) { Text(stringResource(R.string.no_access_fix)) } },
        isTab = true,
        centered = true,
        snackbar = snackbar,
        below = below,
    ) {
        Badge(R.drawable.ic_lock, isWarning = true)
        Title(stringResource(R.string.no_access_title))
        Explanation(stringResource(R.string.no_access_body))
    }
}
