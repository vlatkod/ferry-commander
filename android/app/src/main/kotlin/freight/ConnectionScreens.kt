// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.ui.semantics.onClick
import android.animation.ValueAnimator
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.SegmentedListItem
import androidx.compose.material3.WavyProgressIndicatorDefaults
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.text.font.FontWeight
import android.Manifest.permission
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.annotation.StringRes
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathMeasure
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import freight.commander.R
import freight.core.ConnectionState
import freight.core.MacCopy
import java.text.NumberFormat

/** Whether Android shows notifications of this app. */
interface NotificationAccess {
    val isAllowed: Boolean

    /** Android's question was never shown, so nobody has said no. */
    val isOpen: Boolean get() = false

    /** Only for the first connection. After that, the person has to want it. */
    fun askOnce()

    fun ask()
}

@Composable
fun rememberNotificationAccess(memory: Memory, macs: MacList): NotificationAccess {
    val context = LocalContext.current
    val activity = checkNotNull(LocalActivity.current)
    val sign = remember(context) { ConnectionNotification(context.applicationContext) }
    var isAllowed by remember { mutableStateOf(sign.isVisible) }
    var wasAsked by remember { mutableStateOf(memory.hasAskedForNotifications) }
    // The person has tapped on "Allow", and Android could explain why the app asks.
    var couldExplain by rememberSaveable { mutableStateOf<Boolean?>(null) }
    // Without a sign, opening Android's settings ends the connection. With one, it comes back.
    var interrupted by rememberSaveable { mutableStateOf<String?>(null) }
    fun look() {
        val before = isAllowed
        isAllowed = sign.isVisible
        // What was there already doesn't show by itself now.
        if (isAllowed && !before) macs.signAgain()
    }
    fun openSettings() {
        interrupted = macs.macs.orEmpty().find { it.isWanted }?.id
        context.startActivity(
            Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName),
        )
    }
    fun noteQuestion() {
        memory.hasAskedForNotifications = true
        wasAsked = true
    }
    fun canExplain() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
        activity.shouldShowRequestPermissionRationale(permission.POST_NOTIFICATIONS)
    val question = rememberLauncherForActivityResult(RequestPermission()) { wasAllowed ->
        look()
        // Then Android has shown no question: it was answered for good, or only our kind of
        // notification is off. Only its settings help.
        if (couldExplain != null && !isAllowed && (wasAllowed || couldExplain == false && !canExplain())) openSettings()
        couldExplain = null
    }
    LifecycleResumeEffect(Unit) {
        look()
        val mac = interrupted
        interrupted = null
        if (isAllowed && mac != null && macs.macs.orEmpty().any { it.id == mac && !it.isWanted }) macs.connect(mac)
        onPauseOrDispose {}
    }
    return remember(context, question) {
        object : NotificationAccess {
            override val isAllowed get() = isAllowed
            override val isOpen get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && !isAllowed && !wasAsked

            override fun askOnce() {
                if (isAllowed || memory.hasAskedForNotifications) return
                noteQuestion()
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) question.launch(permission.POST_NOTIFICATIONS)
            }

            override fun ask() {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    noteQuestion()
                    couldExplain = canExplain()
                    question.launch(permission.POST_NOTIFICATIONS)
                } else {
                    openSettings()
                }
            }
        }
    }
}

/** Whether the phone gets power now. */
@Composable
private fun isCharging(): Boolean {
    val context = LocalContext.current
    var isCharging by remember { mutableStateOf(true) }
    DisposableEffect(context) {
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) {
                isCharging = intent.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) != 0
            }
        }
        // Android says at once how it is.
        context.registerReceiver(receiver, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        onDispose { context.unregisterReceiver(receiver) }
    }
    return isCharging
}

/**
 * One connection: what it does, what the Mac can see, and how to end it.
 *
 * @param onBack is nothing if the page is next to the list of the Macs
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ConnectionScreen(
    mac: MacRow,
    macs: MacList,
    access: FileAccess,
    notifications: NotificationAccess,
    onBack: (() -> Unit)?,
    onChangeAccess: () -> Unit,
) {
    val name = mac.shownName()
    val isConnected = mac.state == ConnectionState.Connected
    val copy = mac.copy
    val ask by rememberUpdatedState(notifications::askOnce)
    val isOpen = LocalIsOpen.current
    LaunchedEffect(isConnected, isOpen) { if (isConnected && isOpen) ask() }
    Step(
        name,
        topBar = {
            TopAppBar(
                title = { Text(shown(name), Modifier.semantics { heading() }, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                navigationIcon = {
                    if (onBack != null) IconButton(onBack) { Icon(painterResource(R.drawable.ic_back), stringResource(R.string.back)) }
                },
            )
        },
        actions = {
            if (mac.isWanted) {
                OutlinedButton({ macs.leave(mac.id) }, Modifier.fillMaxWidth()) {
                    Text(stringResource(if (isConnected || mac.isCopying) R.string.mac_disconnect else R.string.cancel))
                }
            } else {
                Button({ macs.connect(mac.id) }, Modifier.fillMaxWidth()) { Text(stringResource(R.string.mac_connect)) }
            }
        },
    ) {
        Link(if (mac.isWanted) copy else null, isConnected)
        Column(
            Modifier.fillMaxWidth(),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            val headline = if (isConnected && copy == null) R.string.connection_ready else mac.headline()
            Text(
                deviceText(headline, name),
                Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                fontWeight = FontWeight.SemiBold,
                style = MaterialTheme.typography.headlineSmall,
                textAlign = TextAlign.Center,
            )
            when {
                mac.isCopying && !isConnected -> Explanation(stringResource(R.string.copy_paused_body), centered = true)
                isConnected && copy == null -> Explanation(
                    stringResource(if (notifications.isAllowed) R.string.connection_ready_body else R.string.connection_ready_here, name),
                    centered = true,
                )
                isConnected && copy?.isComplete == true -> Explanation(
                    pluralStringResource(R.plurals.copy_sum, copy.files.quantity(), number(copy.files), size(copy.bytes)),
                    centered = true,
                )
            }
        }
        if (copy != null && mac.isCopying) CopyProgress(copy, deviceText(mac.headline(), name), isConnected)
        (mac.state as? ConnectionState.Looking)?.trouble?.let { Help(it, name) }
        if (mac.isWanted && !notifications.isAllowed) {
            Note(R.drawable.ic_bell, stringResource(R.string.connection_notify), R.string.connection_notify_allow, notifications::ask)
        }
        if (mac.isCopying && !isCharging()) Hint(R.string.copy_charge)
        Seen(name, access, onChangeAccess)
    }
}

/** The files of a copy, as far as they are done. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun CopyProgress(copy: MacCopy, name: String, isRunning: Boolean) {
    val percent = remember { NumberFormat.getPercentInstance() }
    // Without animations it stands still, and is flat while nothing moves.
    val isMoving = isRunning && ValueAnimator.areAnimatorsEnabled()
    Column(
        Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceBright, RoundedCornerShape(28.dp)).padding(20.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        FlowRow(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            itemVerticalAlignment = Alignment.Bottom,
        ) {
            Text(
                percent.format(copy.fraction),
                // The line below says the same to who asks. Here, each percent would be spoken.
                Modifier.clearAndSetSemantics {},
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                // Large text would need more than the whole line.
                style = MaterialTheme.typography.run { if (isNarrowWindow()) headlineLarge else displayLarge }.copy(fontFeatureSettings = "tnum"),
            )
            Text(
                pluralStringResource(R.plurals.copy_count, copy.files.quantity(), number(copy.filesDone), number(copy.files)),
                Modifier.padding(bottom = 8.dp),
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        LinearWavyProgressIndicator(
            progress = { copy.fraction },
            Modifier.fillMaxWidth().padding(vertical = 12.dp).semantics { contentDescription = name },
            color = MaterialTheme.colorScheme.tertiary,
            amplitude = { if (isRunning) WavyProgressIndicatorDefaults.indicatorAmplitude(it) else 0f },
            waveSpeed = if (isMoving) WavyProgressIndicatorDefaults.LinearDeterminateWavelength else 0.dp,
        )
        val speed = copy.speed.takeIf { isRunning }
        val (done, all) = size(copy.bytesDone) to size(copy.bytes)
        Text(
            if (speed == null) stringResource(R.string.copy_bytes, done, all) else stringResource(R.string.copy_speed, done, all, size(speed)),
            fontWeight = FontWeight.Medium,
            style = MaterialTheme.typography.bodyMedium,
        )
        // The end of a name says what it is, so that stays.
        copy.file?.let { file ->
            Text(
                file,
                Modifier.fillMaxWidth(),
                style = MaterialTheme.typography.bodyMedium.copy(textDirection = TextDirection.Content),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.MiddleEllipsis,
            )
        }
    }
}

@Composable
private fun Hint(@StringRes text: Int) {
    val front = MaterialTheme.colorScheme.onTertiaryContainer
    Row(
        Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.tertiaryContainer, RoundedCornerShape(20.dp)).padding(16.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(painterResource(R.drawable.ic_bolt), contentDescription = null, tint = front)
        Text(deviceText(text), color = front, style = MaterialTheme.typography.bodyMedium)
    }
}

/** What the Mac can see. A tap leads to where that can be changed. */
@Composable
private fun Seen(name: String, access: FileAccess, onChange: () -> Unit) {
    val change = stringResource(R.string.change)
    SegmentedListItem(
        onClick = onChange,
        shapes = ListItemDefaults.segmentedShapes(0, 1),
        modifier = Modifier.semantics { onClick(label = change, action = null) },
        leadingContent = { RowIcon(access.icon(), if (access == FileAccess.Nothing) Tint.Problem else Tint.Second) },
        overlineContent = { Text(stringResource(R.string.sees, name), style = MaterialTheme.typography.bodyMedium) },
        colors = rowColors(),
    ) { RowTitle(stringResource(access.sees())) }
}

/** Mac and phone with the cord between them, which fills up. It says nothing that isn't written below. */
@Composable
private fun Link(copy: MacCopy?, isConnected: Boolean) {
    val colors = MaterialTheme.colorScheme
    val cord = if (isConnected) colors.tertiary else colors.outline
    val (whole, part) = remember { Path() to Path() }
    val measure = remember { PathMeasure() }
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.Center) {
        Canvas(Modifier.widthIn(max = 228.dp).fillMaxWidth(0.66f).aspectRatio(870f / 700f)) {
            scale(size.width / 870f, Offset.Zero) {
                whole.rewind()
                if (copy?.isToMac != false) {
                    whole.moveTo(733f, 270f)
                    whole.lineTo(733f, 145f)
                    whole.arcTo(Rect(Offset(621.5f, 145f), 111.5f), 0f, -180f, false)
                    whole.lineTo(510f, 514.5f)
                    whole.arcTo(Rect(Offset(372.5f, 514.5f), 137.5f), 0f, 180f, false)
                    whole.lineTo(235f, 420f)
                } else {
                    whole.moveTo(235f, 420f)
                    whole.lineTo(235f, 514.5f)
                    whole.arcTo(Rect(Offset(372.5f, 514.5f), 137.5f), 180f, -180f, false)
                    whole.lineTo(510f, 145f)
                    whole.arcTo(Rect(Offset(621.5f, 145f), 111.5f), 180f, 180f, false)
                    whole.lineTo(733f, 270f)
                }
                val line = Stroke(44f, cap = StrokeCap.Round)
                drawPath(whole, colors.surfaceContainerHighest, style = line)
                part.rewind()
                measure.setPath(whole, false)
                val length = when {
                    copy != null -> copy.fraction
                    isConnected -> 1f
                    else -> 0f
                }
                if (length > 0f && measure.getSegment(0f, measure.length * length, part)) drawPath(part, cord, style = line)
                device(Offset(86f, 112f), Size(298f, 224f), 40f, colors)
                drawLine(colors.onSurface, Offset(48f, 390f), Offset(422f, 390f), 30f, StrokeCap.Round)
                device(Offset(636f, 250f), Size(194f, 422f), 52f, colors)
            }
        }
    }
}

private fun DrawScope.device(at: Offset, size: Size, round: Float, colors: ColorScheme) {
    drawRoundRect(colors.surfaceBright, at, size, CornerRadius(round))
    drawRoundRect(colors.onSurface, at, size, CornerRadius(round), Stroke(22f))
}

/**
 * While a Mac is connected, this is above the tabs on every page.
 *
 * @param isInList whether the list of the Macs is on the screen, which also says how the Mac is
 */
@Composable
fun ConnectionBar(mac: MacRow, isLast: Boolean, isInList: Boolean, onOpen: () -> Unit) {
    val copy = mac.copy.takeIf { mac.isCopying }
    val text = deviceText(mac.headline(), mac.shownName())
    Column(
        Modifier.then(if (isLast) Modifier.navigationBarsPadding() else Modifier).padding(horizontal = 12.dp, vertical = 4.dp)
            .fillMaxWidth().clip(RoundedCornerShape(18.dp)).background(MaterialTheme.colorScheme.surfaceBright),
    ) {
        if (copy != null) {
            LinearProgressIndicator(
                progress = { copy.fraction },
                // The corners of the bar are round.
                Modifier.fillMaxWidth().padding(start = 18.dp, end = 18.dp, top = 6.dp).semantics { contentDescription = text },
                color = MaterialTheme.colorScheme.tertiary,
            )
        }
        Row(
            Modifier.fillMaxWidth().clickable(onClickLabel = stringResource(R.string.connection_show), onClick = onOpen)
                .heightIn(min = 48.dp).padding(horizontal = 16.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val color = MaterialTheme.colorScheme.onSecondaryContainer
            Icon(painterResource(R.drawable.ic_mac), contentDescription = null, tint = color)
            Text(
                text,
                // Spoken whenever it changes, on every page. TalkBack only notices that on the text itself, not on the row.
                Modifier.weight(1f).semantics { if (!isInList || mac.copy != null) liveRegion = LiveRegionMode.Polite },
                color = color,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                style = MaterialTheme.typography.labelLarge,
            )
            if (copy != null) {
                val percent = remember { NumberFormat.getPercentInstance() }
                Text(
                    percent.format(copy.fraction),
                    // The bar above says the same to who asks. Here, each percent would be spoken.
                    Modifier.clearAndSetSemantics {},
                    color = color,
                    style = MaterialTheme.typography.labelLarge,
                )
            }
        }
    }
}

/** Asked wherever the person is, also after a tap in the notification. */
@Composable
fun LeaveQuestion(mac: MacRow, macs: MacList) {
    Question(
        onDismissRequest = { macs.leaving = null },
        title = { Text(stringResource(R.string.leave_title)) },
        text = { Text(stringResource(R.string.leave_body), Modifier.verticalScroll(rememberScrollState())) },
        confirmButton = {
            TextButton({ macs.leaveAnyway() }) {
                Text(stringResource(R.string.mac_disconnect), color = MaterialTheme.colorScheme.error)
            }
        },
        dismissButton = { TextButton({ macs.leaving = null }) { Text(stringResource(R.string.leave_stay)) } },
    )
}
