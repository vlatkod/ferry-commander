// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import freight.commander.R
import freight.core.ConnectionEnd
import freight.core.ConnectionState
import freight.core.ConnectionTrouble

/** Says the news about the Macs, on whatever page the person is. */
@Composable
fun News(macs: MacList, snackbar: SnackbarHostState) {
    val resources = LocalResources.current
    LaunchedEffect(macs.news) {
        val news = macs.news ?: return@LaunchedEffect
        fun say(@StringRes text: Int, name: String, vararg more: String) =
            resources.getString(text, name.ifEmpty { resources.getString(R.string.mac_unnamed) }, *more)
        val text = when (news) {
            is MacNews.Added -> say(R.string.mac_added, news.name)
            is MacNews.Removed -> say(R.string.mac_removed, news.name)
            is MacNews.NotRemoved -> say(R.string.mac_not_removed, news.name)
            MacNews.NoKey -> resources.getString(R.string.mac_no_key)
            is MacNews.Ended -> {
                val why = resources.getString(if (news.hasLeft) R.string.mac_left else status(news.mac))
                say(R.string.mac_action, news.mac.name, why)
            }
        }
        val isShort = news is MacNews.Added || news is MacNews.Removed
        snackbar.showSnackbar(text, duration = if (isShort) SnackbarDuration.Short else SnackbarDuration.Long)
        macs.wasSaid(news)
    }
}

/** The Macs that the person has added. One tap connects. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MacsScreen(macs: MacList, access: FileAccess, snackbar: SnackbarHostState, onChangeAccess: () -> Unit) {
    val title = stringResource(R.string.macs_title)
    DisposableEffect(macs) {
        macs.shown(true)
        onDispose { macs.shown(false) }
    }
    var removing by rememberSaveable { mutableStateOf<String?>(null) }
    val rows = macs.macs
    val note: (@Composable () -> Unit)? = if (access != FileAccess.Nothing) null else {
        { Note(R.drawable.ic_lock, stringResource(R.string.macs_no_access), R.string.no_access_fix, onChangeAccess) }
    }
    if (rows?.isEmpty() == true) {
        Step(
            title,
            topBar = { TopAppBar(title = { Text(title, Modifier.semantics { heading() }) }) },
            actions = { Button({ macs.add() }, Modifier.fillMaxWidth()) { Text(stringResource(R.string.macs_scan)) } },
            centered = true,
            snackbar = snackbar,
        ) {
            note?.invoke()
            Badge(R.drawable.ic_mac)
            Title(stringResource(R.string.macs_none), centered = true)
            Explanation(stringResource(R.string.macs_none_body), centered = true)
        }
        return
    }
    Scaffold(
        Modifier.semantics { paneTitle = title },
        topBar = { TopAppBar(title = { Text(title, Modifier.semantics { heading() }) }) },
        snackbarHost = { SnackbarHost(snackbar) },
    ) { insets ->
        Box(Modifier.fillMaxSize().padding(insets), contentAlignment = Alignment.TopCenter) {
            Column(
                Modifier.widthIn(max = 640.dp).fillMaxWidth().verticalScroll(rememberScrollState())
                    .padding(horizontal = 16.dp, vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                note?.invoke()
                rows?.forEach { mac -> key(mac.id) { MacCard(mac, macs, onRemove = { removing = mac.id }) } }
                if (rows != null) {
                    FilledTonalButton({ macs.add() }, Modifier.fillMaxWidth()) { Text(stringResource(R.string.macs_scan)) }
                }
            }
        }
    }
    rows?.find { it.id == removing }?.let { mac ->
        AlertDialog(
            onDismissRequest = { removing = null },
            title = { Text(stringResource(R.string.mac_remove_title, mac.shownName())) },
            text = { Text(stringResource(R.string.mac_remove_body), Modifier.verticalScroll(rememberScrollState())) },
            confirmButton = {
                TextButton({
                    removing = null
                    macs.remove(mac)
                }) { Text(stringResource(R.string.mac_remove), color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = { TextButton({ removing = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

@Composable
internal fun MacRow.shownName() = name.ifEmpty { stringResource(R.string.mac_unnamed) }

@Composable
private fun MacCard(mac: MacRow, macs: MacList, onRemove: () -> Unit) {
    val name = mac.shownName()
    val isLarge = isLargeText()
    val show = stringResource(R.string.connection_show)
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(MaterialTheme.colorScheme.surfaceContainer)
            .then(if (mac.isWanted) Modifier.clickable(onClickLabel = show) { macs.open(mac.id) } else Modifier)
            .padding(start = 16.dp, end = 4.dp, top = 8.dp, bottom = 8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(painterResource(R.drawable.ic_mac), contentDescription = null)
            // Read together, or nobody would know which Mac is connected. A card that can be tapped
            // does that by itself, and takes its name from here.
            Column(Modifier.weight(1f).semantics(mergeDescendants = !mac.isWanted) {}) {
                Text(shown(name), style = MaterialTheme.typography.titleMedium)
                Text(
                    stringResource(status(mac)),
                    // A connection takes a while, and the person may look at the Mac.
                    Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (!isLarge) MacButton(mac, name, macs)
            MacMenu(name, onRemove)
        }
        if (isLarge) MacButton(mac, name, macs)
        val trouble = (mac.state as? ConnectionState.Looking)?.trouble
        if (trouble != null) Help(trouble, name)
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
    val text = stringResource(
        when {
            mac.state == ConnectionState.Connected -> R.string.mac_disconnect
            mac.isWanted -> R.string.cancel
            else -> R.string.mac_connect
        },
    )
    // With several Macs, "Connect" alone doesn't say which one.
    val description = stringResource(R.string.mac_action, text, name)
    val modifier = Modifier.semantics { contentDescription = description }
    when {
        mac.isWanted -> OutlinedButton({ macs.leave(mac.id) }, modifier) { Text(text) }
        mac.isNearby -> Button({ macs.connect(mac.id) }, modifier) { Text(text) }
        else -> OutlinedButton({ macs.connect(mac.id) }, modifier) { Text(text) }
    }
}

@Composable
private fun MacMenu(name: String, onRemove: () -> Unit) {
    var isOpen by remember { mutableStateOf(false) }
    Box {
        IconButton({ isOpen = true }) {
            Icon(painterResource(R.drawable.ic_more), stringResource(R.string.mac_more, name))
        }
        DropdownMenu(isOpen, onDismissRequest = { isOpen = false }) {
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

/** What to do if a Mac isn't found. The search goes on meanwhile. */
@Composable
internal fun Help(trouble: ConnectionTrouble, name: String) {
    val (title, points) = when (trouble) {
        ConnectionTrouble.BLOCKED -> stringResource(R.string.blocked_title) to BLOCKED
        ConnectionTrouble.NO_NETWORK -> stringResource(R.string.offline_title) to listOf(R.string.offline_body)
        ConnectionTrouble.NOT_OPEN, ConnectionTrouble.NOT_FOUND -> stringResource(R.string.missing_title, name) to MISSING
    }
    Column(
        Modifier.fillMaxWidth().padding(end = 12.dp, bottom = 8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            title,
            Modifier.semantics {
                heading()
                liveRegion = LiveRegionMode.Polite
            },
            style = MaterialTheme.typography.titleSmall,
        )
        Points(points)
    }
}

@Composable
internal fun Points(points: List<Int>) {
    points.forEachIndexed { index, point ->
        Row(Modifier.semantics(mergeDescendants = true) {}, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            if (points.size > 1) Text("${number((index + 1).toULong())}.", style = MaterialTheme.typography.bodyMedium)
            Text(stringResource(point), style = MaterialTheme.typography.bodyMedium)
        }
    }
}

internal val BLOCKED = listOf(R.string.blocked_cable, R.string.blocked_other, R.string.blocked_vpn)
private val MISSING = listOf(R.string.missing_awake, R.string.missing_network, R.string.missing_scan)
