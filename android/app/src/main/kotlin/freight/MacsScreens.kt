// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.foundation.layout.width
import androidx.compose.ui.unit.DpOffset
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.ListItemShapes
import androidx.compose.material3.SegmentedListItem
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import freight.commander.R
import freight.core.ConnectionEnd
import freight.core.ConnectionState
import freight.core.ConnectionTrouble

/** Says the news about the Macs, on whatever page the person is. */
@Composable
fun News(macs: MacList, snackbar: SnackbarHostState) {
    val resources = LocalResources.current
    val isTablet = LocalIsTablet.current
    LaunchedEffect(macs.news) {
        val news = macs.news ?: return@LaunchedEffect
        fun forDevice(@StringRes text: Int) = if (isTablet) forTablets(text) else text
        fun say(@StringRes text: Int, name: String, vararg more: String) =
            resources.getString(forDevice(text), name.ifEmpty { resources.getString(R.string.mac_unnamed) }, *more)
        val text = when (news) {
            is MacNews.Added -> say(R.string.mac_added, news.name)
            is MacNews.Removed -> say(R.string.mac_removed, news.name)
            is MacNews.NotRemoved -> say(R.string.mac_not_removed, news.name)
            MacNews.NoKey -> resources.getString(forDevice(R.string.mac_no_key))
            is MacNews.Ended -> {
                val why = resources.getString(forDevice(if (news.hasLeft) R.string.mac_left else status(news.mac)))
                say(R.string.mac_action, news.mac.name, why)
            }
        }
        val isShort = news is MacNews.Added || news is MacNews.Removed
        snackbar.showSnackbar(text, duration = if (isShort) SnackbarDuration.Short else SnackbarDuration.Long)
        macs.wasSaid(news)
    }
}

/** The Macs that the person has added. One tap connects. */
@Composable
fun MacsScreen(
    macs: MacList,
    access: FileAccess,
    notifications: NotificationAccess,
    snackbar: SnackbarHostState,
    below: Dp,
    onChangeAccess: () -> Unit,
) {
    val title = stringResource(R.string.macs_title)
    ListShown(macs)
    var removing by rememberSaveable { mutableStateOf<String?>(null) }
    val rows = macs.macs
    val note: (@Composable () -> Unit)? = if (access != FileAccess.Nothing) null else {
        { Note(R.drawable.ic_lock, stringResource(R.string.macs_no_access), R.string.no_access_fix, onChangeAccess) }
    }
    if (rows?.isEmpty() == true) {
        Alone {
            Step(
                title,
                actions = { Button({ macs.add() }, Modifier.fillMaxWidth()) { Text(stringResource(R.string.macs_scan)) } },
                isTab = true,
                centered = true,
                snackbar = snackbar,
                below = below,
            ) {
                note?.invoke()
                Badge(R.drawable.ic_mac)
                Title(stringResource(R.string.macs_none))
                Explanation(stringResource(R.string.macs_none_body))
            }
        }
        return
    }
    if (LocalRoom.current.areas > 1 && rows != null) {
        // A Mac stays there when its connection ends.
        var last by rememberSaveable { mutableStateOf<String?>(null) }
        LaunchedEffect(macs.opened) { macs.opened?.let { last = it } }
        val shown = rows.find { it.id == macs.opened } ?: rows.find { it.id == last } ?: rows.toShow() ?: rows.first()
        Areas(
            side = {
                TabPage(title, snackbar) {
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        note?.invoke()
                        Group(
                            rows.map { mac ->
                                { shapes ->
                                    MacChoice(shapes, mac, isChosen = mac == shown, onOpen = { macs.open(mac.id) }, onRemove = { removing = mac.id })
                                }
                            },
                        )
                        if (note == null) Group(listOf { shapes -> SeenByAll(shapes, access, onChangeAccess) })
                        FilledTonalButton({ macs.add() }, Modifier.fillMaxWidth()) { Text(stringResource(R.string.macs_scan)) }
                    }
                }
            },
            // Another Mac begins at the top.
            main = { key(shown.id) { ConnectionScreen(shown, macs, access, notifications, onBack = null, onChangeAccess) } },
        )
    } else {
        val canFloat = !isNarrowWindow() && !isLowWindow()
        TabPage(
            title,
            snackbar,
            // With little room, it would cover the cards.
            button = if (rows == null || !canFloat) null else {
                {
                    ExtendedFloatingActionButton({ macs.add() }, containerColor = MaterialTheme.colorScheme.tertiaryContainer) {
                        Icon(painterResource(R.drawable.ic_scan), contentDescription = null)
                        Text(stringResource(R.string.macs_scan), Modifier.padding(start = 12.dp))
                    }
                }
            },
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                note?.invoke()
                rows?.forEach { mac -> key(mac.id) { MacCard(mac, macs, onRemove = { removing = mac.id }) } }
                if (rows != null && !canFloat) {
                    FilledTonalButton({ macs.add() }, Modifier.fillMaxWidth()) { Text(stringResource(R.string.macs_scan)) }
                }
                // While a note says that they see nothing, it has the button for that.
                if (rows != null && note == null) Group(listOf { shapes -> SeenByAll(shapes, access, onChangeAccess) })
            }
        }
    }
    val isOpen = LocalIsOpen.current
    // A question that something else has covered is over.
    LaunchedEffect(isOpen) { if (!isOpen) removing = null }
    rows?.find { it.id == removing }?.let { mac -> RemoveQuestion(mac, macs) { removing = null } }
}

/** Asks before a Mac is forgotten. */
@Composable
internal fun RemoveQuestion(mac: MacRow, macs: MacList, onClose: () -> Unit) {
    Question(
        onDismissRequest = onClose,
        title = { Text(stringResource(R.string.mac_remove_title, mac.shownName())) },
        text = { Text(stringResource(R.string.mac_remove_body), Modifier.verticalScroll(rememberScrollState())) },
        confirmButton = {
            TextButton({
                onClose()
                macs.remove(mac)
            }) { Text(stringResource(R.string.mac_remove), color = MaterialTheme.colorScheme.error) }
        },
        dismissButton = { TextButton(onClose) { Text(stringResource(R.string.cancel)) } },
    )
}

@Composable
internal fun MacRow.shownName() = name.ifEmpty { stringResource(R.string.mac_unnamed) }

/** A Mac in the list next to its page, which has the buttons. */
@Composable
private fun MacChoice(shapes: ListItemShapes, mac: MacRow, isChosen: Boolean, onOpen: () -> Unit, onRemove: () -> Unit) {
    val name = mac.shownName()
    val colors = MaterialTheme.colorScheme
    val front = if (isChosen) colors.onPrimaryContainer else colors.onSurfaceVariant
    SegmentedListItem(
        onClick = onOpen,
        shapes = shapes,
        modifier = Modifier.semantics { if (isChosen) selected = true },
        leadingContent = { RowIcon(R.drawable.ic_mac, if (isChosen) Tint.Full else if (mac.isWanted || mac.isNearby) Tint.First else Tint.Second) },
        trailingContent = { MacMenu(name, front, onRemove) },
        // The page next to it says the whole reason.
        supportingContent = {
            Text(deviceText(status(mac)), color = front, maxLines = if (isLargeText()) 4 else 2, overflow = TextOverflow.Ellipsis)
        },
        colors = if (isChosen) ListItemDefaults.segmentedColors(containerColor = colors.primaryContainer) else rowColors(),
    ) { RowTitle(shown(name), if (isChosen) colors.onPrimaryContainer else Color.Unspecified) }
}

/** A Mac with its state and one button. Whoever wants to end a connection finds that on its page. */
@Composable
private fun MacCard(mac: MacRow, macs: MacList, onRemove: () -> Unit) {
    val name = mac.shownName()
    val colors = MaterialTheme.colorScheme
    val isHere = mac.isWanted || mac.isNearby
    Column(
        Modifier.fillMaxWidth().background(if (isHere) colors.primaryContainer else colors.surfaceBright, RoundedCornerShape(28.dp))
            .padding(20.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        // Why a connection has ended can take a few sentences.
        val isLong = mac.state is ConnectionState.Ended
        // Read together, or nobody would know which Mac is connected. The button is another element.
        Column(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}, verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                if (!isNarrowWindow()) {
                    Badge(
                        R.drawable.ic_mac,
                        size = 72.dp,
                        back = if (isHere) colors.primary else colors.surfaceContainerHighest,
                        front = if (isHere) colors.onPrimary else colors.onSurfaceVariant,
                    )
                }
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        shown(name),
                        color = if (isHere) colors.onPrimaryContainer else colors.onSurface,
                        fontWeight = FontWeight.SemiBold,
                        style = MaterialTheme.typography.titleLarge,
                    )
                    if (!isLong) MacState(mac)
                }
                MacMenu(name, if (isHere) colors.onPrimaryContainer else colors.onSurfaceVariant, onRemove)
            }
            if (isLong) MacState(mac)
        }
        val trouble = (mac.state as? ConnectionState.Looking)?.trouble
        if (trouble != null) Help(trouble, name, if (isHere) colors.onPrimaryContainer else colors.onSurface)
        MacButton(mac, name, macs)
    }
}

@Composable
private fun MacState(mac: MacRow) {
    val colors = MaterialTheme.colorScheme
    val isConnected = mac.state == ConnectionState.Connected
    Row(
        Modifier.background(if (mac.isWanted || mac.isNearby) colors.surfaceBright else colors.surfaceContainerHigh, RoundedCornerShape(16.dp))
            .padding(horizontal = 12.dp, vertical = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(8.dp).background(if (isConnected) colors.primary else colors.onSurfaceVariant, CircleShape))
        Text(
            deviceText(status(mac)),
            // A connection takes a while, and the person may look at the Mac.
            Modifier.semantics { liveRegion = LiveRegionMode.Polite },
            color = colors.onSurface,
            style = MaterialTheme.typography.labelLarge,
        )
    }
}

@StringRes
internal fun status(mac: MacRow): Int = when (val state = mac.state) {
    ConnectionState.Connected -> R.string.mac_connected
    is ConnectionState.Looking -> if (state.again) R.string.mac_reconnecting else R.string.mac_connecting
    is ConnectionState.Ended -> when (state.why) {
        ConnectionEnd.HERE -> null
        ConnectionEnd.ON_THE_MAC -> R.string.mac_ended
        ConnectionEnd.REMOVED -> R.string.mac_forgotten
        ConnectionEnd.UPDATE_PHONE -> R.string.mac_update_phone
        ConnectionEnd.UPDATE_MAC -> R.string.mac_update_mac
        ConnectionEnd.KEY -> R.string.mac_no_key
    }
    null -> null
} ?: if (mac.isNearby) R.string.mac_nearby else R.string.mac_away

@Composable
private fun MacButton(mac: MacRow, name: String, macs: MacList) {
    val text = stringResource(if (mac.isWanted) R.string.connection_show else R.string.mac_connect)
    // With several Macs, "Connect" alone doesn't say which one.
    val description = stringResource(R.string.mac_action, text, name)
    val modifier = Modifier.fillMaxWidth().semantics { contentDescription = description }
    when {
        mac.isWanted -> Button({ macs.open(mac.id) }, modifier) { Text(text) }
        mac.isNearby -> Button({ macs.connect(mac.id) }, modifier) { Text(text) }
        else -> OutlinedButton({ macs.connect(mac.id) }, modifier) { Text(text) }
    }
}

@Composable
private fun MacMenu(name: String, tint: Color, onRemove: () -> Unit) {
    var isOpen by remember { mutableStateOf(false) }
    Box {
        IconButton({ isOpen = true }) {
            Icon(painterResource(R.drawable.ic_more), stringResource(R.string.mac_more, name), tint = tint)
        }
        // It ends where its button does. To the other side, it could lie across a fold.
        DropdownMenu(isOpen, onDismissRequest = { isOpen = false }, Modifier.width(MENU), DpOffset(48.dp - MENU, 0.dp)) {
            DropdownMenuItem(
                text = { Text(stringResource(R.string.mac_remove)) },
                onClick = {
                    isOpen = false
                    onRemove()
                },
                leadingIcon = { Icon(painterResource(R.drawable.ic_delete), contentDescription = null) },
            )
        }
    }
}

private val MENU = 220.dp

/** What to do if a Mac isn't found. The search goes on meanwhile. */
@Composable
internal fun Help(trouble: ConnectionTrouble, name: String, color: Color = MaterialTheme.colorScheme.onSurface) {
    val (title, points) = when (trouble) {
        ConnectionTrouble.BLOCKED -> stringResource(R.string.blocked_title) to BLOCKED
        ConnectionTrouble.NO_NETWORK -> deviceText(R.string.offline_title) to listOf(R.string.offline_body)
        ConnectionTrouble.NOT_OPEN, ConnectionTrouble.NOT_FOUND -> stringResource(R.string.missing_title, name) to MISSING
    }
    Column(
        Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(
            title,
            Modifier.semantics {
                heading()
                liveRegion = LiveRegionMode.Polite
            },
            color = color,
            style = MaterialTheme.typography.titleMedium,
        )
        Points(points, color)
    }
}

@Composable
internal fun Points(points: List<Int>, color: Color = MaterialTheme.colorScheme.onSurface) {
    val colors = MaterialTheme.colorScheme
    CompositionLocalProvider(LocalContentColor provides color) {
        if (points.size == 1) {
            Text(stringResource(points.single()), style = MaterialTheme.typography.bodyLarge)
        } else {
            points.forEachIndexed { index, point ->
                Point(stringResource(point), colors.tertiaryContainer, RoundedCornerShape(12.dp)) {
                    Text(
                        number((index + 1).toULong()),
                        color = colors.onTertiaryContainer,
                        fontWeight = FontWeight.SemiBold,
                        style = MaterialTheme.typography.labelLarge,
                    )
                }
            }
        }
    }
}

internal val BLOCKED = listOf(R.string.blocked_cable, R.string.blocked_other, R.string.blocked_vpn)
private val MISSING = listOf(R.string.missing_awake, R.string.missing_network, R.string.missing_scan)

/** Looks for Macs as long as the page is open. */
@Composable
fun ListShown(macs: MacList) {
    if (LocalIsOpen.current) {
        DisposableEffect(macs) {
            macs.shown(true)
            onDispose { macs.shown(false) }
        }
    }
}
