// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.WideNavigationRailItem
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.ShortNavigationBar
import androidx.compose.material3.ShortNavigationBarItem
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import freight.commander.R

private enum class Page { Welcome, Access, Main }

private enum class Tab(@StringRes val text: Int, @DrawableRes val icon: Int, @DrawableRes val chosen: Int) {
    Files(R.string.files, R.drawable.ic_folder_outline, R.drawable.ic_folder),
    Macs(R.string.macs, R.drawable.ic_mac, R.drawable.ic_mac),
    Settings(R.string.settings, R.drawable.ic_settings_outline, R.drawable.ic_settings),
}

/** What is on the whole screen. */
private sealed class Stop(val level: Int) {
    data object Welcome : Stop(0)
    data object Access : Stop(2)
    data object Tabs : Stop(1)
    data object AddMac : Stop(2)
    data class Connection(val mac: String) : Stop(3)
    data object Licences : Stop(2)
}

/** Everything on the screen. */
@Composable
fun App(
    access: AccessState,
    memory: Memory,
    choices: Choices,
    language: AppLanguage,
    requests: AccessRequests,
    files: FilesOnScreen,
    macs: MacList,
    camera: CameraAccess,
    notifications: NotificationAccess,
    wish: Wish? = null,
    onWishDone: () -> Unit = {},
    fold: Fold? = null,
    isTablet: Boolean = LocalContext.current.isTablet(),
) = BoxWithConstraints {
    val room = Room(maxWidth, maxHeight, fold, LocalDensity.current.fontScale)
    CompositionLocalProvider(LocalRoom provides room, LocalArea provides room, LocalIsTablet provides isTablet) {
        Everything(access, memory, choices, language, requests, files, macs, camera, notifications, wish, onWishDone)
    }
}

@Composable
private fun Everything(
    access: AccessState,
    memory: Memory,
    choices: Choices,
    language: AppLanguage,
    requests: AccessRequests,
    files: FilesOnScreen,
    macs: MacList,
    camera: CameraAccess,
    notifications: NotificationAccess,
    wish: Wish?,
    onWishDone: () -> Unit,
) {
    EscGoesBack()
    val room = LocalRoom.current
    var page by rememberSaveable { mutableStateOf(if (memory.isWelcomed) Page.Main else Page.Welcome) }
    var tab by rememberSaveable { mutableStateOf(Tab.Files) }
    var isInLicences by rememberSaveable { mutableStateOf(false) }
    // What was shared when the person opened the page about access.
    var before by rememberSaveable { mutableStateOf(FileAccess.Nothing) }

    fun change() {
        before = access.current
        requests.refusal = Refusal.None
        // The answer can have come after the page was left.
        requests.isAccepted = false
        // There is nothing more to explain. Only Android can take it away.
        if (access.current == FileAccess.AllFiles) requests.openAllFiles() else page = Page.Access
    }
    // Here, because the page with the files isn't there while the settings are.
    var hadHidden by rememberSaveable { mutableStateOf(files.showsHidden) }
    LaunchedEffect(files.showsHidden) {
        if (hadHidden != files.showsHidden) files.browser.showsOthers()
        hadHidden = files.showsHidden
    }
    val areRead = macs.macs != null
    LaunchedEffect(wish, areRead) {
        if (wish == null || !areRead) return@LaunchedEffect
        onWishDone()
        // Somebody who sees the app for the first time gets there by the usual way.
        if (page == Page.Welcome) return@LaunchedEffect
        page = Page.Main
        isInLicences = false
        when (wish) {
            Wish.Show -> macs.open(macs.macs?.toShow()?.id)
            Wish.Stop -> macs.leaveAll()
            Wish.Access -> change()
            Wish.Add -> if (macs.adding == null) macs.add()
            Wish.Connect -> macs.last()?.let { macs.connect(it.id) }
        }
    }
    macs.macs?.find { it.id == macs.leaving }?.let { mac -> LeaveQuestion(mac, macs) }
    val opened = macs.macs?.find { it.id == macs.opened }
    // With two areas, the connection is next to the list of the Macs.
    val isNextToList = room.areas > 1
    LaunchedEffect(isNextToList, macs.opened) { if (isNextToList && macs.opened != null) tab = Tab.Macs }
    val below = if (isInLicences) Stop.Licences else Stop.Tabs
    val main = when {
        macs.adding != null -> Stop.AddMac
        opened != null && !isNextToList -> Stop.Connection(opened.id)
        else -> below
    }
    val stop = when (page) {
        Page.Welcome -> Stop.Welcome
        Page.Access -> Stop.Access
        Page.Main -> main
    }
    // One for all, so that no message covers another one. Each page has a place for it above its own bars.
    val snackbar = remember { SnackbarHostState() }
    // Each tab stays as it was left, also below a page that was opened from there.
    val kept = rememberSaveableStateHolder()
    Pages(
        stop,
        level = { it.level },
        previous = when (stop) {
            // The camera must not start only to be shown on the way.
            Stop.Access -> main.takeIf { it != Stop.AddMac }
            is Stop.Connection -> below
            Stop.Licences -> Stop.Tabs
            else -> null
        },
        // The steps for adding a Mac have a way back of their own.
        canGoBack = stop == Stop.Access || stop is Stop.Connection || stop == Stop.Licences,
        onBack = {
            when (stop) {
                // The app opens also without access.
                Stop.Access -> page = Page.Main
                is Stop.Connection -> macs.open(null)
                else -> isInLicences = false
            }
        },
    ) { shown ->
        when (shown) {
            Stop.Welcome -> Alone {
                WelcomeScreen(
                    onStart = {
                        memory.isWelcomed = true
                        if (access.current == FileAccess.Nothing) change() else page = Page.Main
                    },
                )
            }
            Stop.Access -> {
                LaunchedEffect(access.current) {
                    val now = access.current
                    // Android can end the app while its settings are open, so it may have been more.
                    if (now == FileAccess.Nothing) before = now
                    if (now == FileAccess.AllFiles || (now != FileAccess.Nothing && now != before)) page = Page.Main
                }
                LaunchedEffect(requests.isAccepted) {
                    if (requests.isAccepted) {
                        requests.isAccepted = false
                        page = Page.Main
                    }
                }
                Alone { AccessScreen(access.current, requests, onBack = { page = Page.Main }) }
            }
            Stop.AddMac -> {
                val context = LocalContext.current
                val name = choices.phoneName ?: remember(context) { context.ownName() }
                Alone { AddMacScreen(macs, access.current, camera, name) }
            }
            is Stop.Connection -> macs.macs?.find { it.id == shown.mac }?.let { mac ->
                Alone { ConnectionScreen(mac, macs, access.current, notifications, onBack = { macs.open(null) }, onChangeAccess = ::change) }
            }
            Stop.Licences -> Alone { LicencesScreen { isInLicences = false } }
            Stop.Tabs -> {
                // The buttons for selected files take the place of the tabs.
                val hasActions = tab == Tab.Files && (files.changes.isSelecting || files.changes.clip != null)
                if (LocalIsOpen.current) {
                    News(macs, snackbar)
                    // The files say it themselves.
                    if (tab != Tab.Files) {
                        FinishedJob(files.changes, snackbar)
                        FailedJob(files.changes)
                    }
                }
                Tabs(
                    tab,
                    isShown = !hasActions,
                    onChoose = {
                        tab = it
                        // Otherwise it would come back in a narrow window, above another tab.
                        if (isNextToList) macs.open(null)
                    },
                    macs.macs?.toShow(),
                    { macs.open(it) },
                ) { one, below ->
                    kept.SaveableStateProvider(one.name) {
                        when {
                            one == Tab.Macs -> MacsScreen(macs, access.current, notifications, snackbar, below, onChangeAccess = ::change)
                            one == Tab.Settings -> SettingsScreen(
                                choices, language, access.current, macs, camera, notifications, requests, snackbar,
                                onChangeAccess = ::change,
                                onLicences = { isInLicences = true },
                            )
                            access.current == FileAccess.Nothing -> Alone { NoAccessScreen(snackbar, below, onChangeAccess = ::change) }
                            else -> FilesScreen(files, access.current, snackbar, onChangeAccess = ::change)
                        }
                    }
                }
            }
        }
    }
}

/** @param content gets how much of the window is used below it */
@Composable
private fun Tabs(
    tab: Tab,
    isShown: Boolean,
    onChoose: (Tab) -> Unit,
    mac: MacRow?,
    onOpen: (String) -> Unit,
    content: @Composable (Tab, Dp) -> Unit,
) {
    val room = LocalRoom.current
    val hasTabsBelow = !room.hasRail && (isShown || room.areas > 1)
    val isInArea = room.areas > 1
    val bar: (@Composable () -> Unit)? = mac?.takeIf { !isInArea || tab != Tab.Macs }?.let {
        { ConnectionBar(it, isLast = !hasTabsBelow, isInList = tab == Tab.Macs) { onOpen(it.id) } }
    }
    Row(Modifier.fillMaxSize().background(if (room.hasRail) MaterialTheme.colorScheme.surfaceContainerHigh else Color.Transparent)) {
        if (room.hasRail) Rail(tab, onChoose)
        Scaffold(
            if (room.hasRail) Modifier.weight(1f).consumeWindowInsets(WindowInsets.safeDrawing.only(WindowInsetsSides.Start)) else Modifier.weight(1f),
            bottomBar = {
                Column {
                    if (!isInArea) bar?.invoke()
                    if (hasTabsBelow) TabBar(tab, onChoose)
                }
            },
            containerColor = if (room.hasRail) Color.Transparent else MaterialTheme.colorScheme.background,
            contentWindowInsets = WindowInsets(0),
        ) { insets ->
            CompositionLocalProvider(LocalBar provides bar.takeIf { isInArea }, LocalStart provides if (room.hasRail) railWidth() else 0.dp) {
                Pages(
                    tab,
                    level = { 0 },
                    // The screens have bars of their own, and must not leave room for the system again.
                    Modifier.fillMaxSize().padding(insets).consumeWindowInsets(insets).then(
                        // With one area, the page is next to the tabs.
                        if (room.hasRail && !isInArea) Modifier.clip(RoundedCornerShape(topStart = 28.dp)) else Modifier,
                    ),
                    previous = Tab.Files.takeIf { tab != it },
                    onBack = { onChoose(Tab.Files) },
                ) { content(it, insets.calculateBottomPadding()) }
            }
        }
    }
}

@Composable
private fun Rail(tab: Tab, onChoose: (Tab) -> Unit) {
    Column(
        Modifier.width(railWidth()).fillMaxHeight().verticalScroll(rememberScrollState())
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Start + WindowInsetsSides.Vertical))
            .padding(vertical = 20.dp).selectableGroup(),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        for (one in Tab.entries) {
            WideNavigationRailItem(
                selected = one == tab,
                onClick = { onChoose(one) },
                icon = { Icon(painterResource(if (one == tab) one.chosen else one.icon), contentDescription = null) },
                label = { Text(stringResource(one.text)) },
                railExpanded = false,
                modifier = Modifier.width(RAIL),
            )
        }
    }
}

@Composable
private fun TabBar(tab: Tab, onChoose: (Tab) -> Unit) {
    ShortNavigationBar(containerColor = MaterialTheme.colorScheme.surfaceContainerHigh) {
        for (one in Tab.entries) {
            ShortNavigationBarItem(
                selected = one == tab,
                onClick = { onChoose(one) },
                icon = { Icon(painterResource(if (one == tab) one.chosen else one.icon), contentDescription = null) },
                label = { Text(stringResource(one.text)) },
            )
        }
    }
}
