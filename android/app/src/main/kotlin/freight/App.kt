// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.activity.compose.BackHandler
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Icon
import androidx.compose.material3.Scaffold
import androidx.compose.material3.ShortNavigationBar
import androidx.compose.material3.ShortNavigationBarItem
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import freight.commander.R
import freight.core.ConnectionEnd
import freight.core.ConnectionState

private enum class Page { Welcome, Access, Main }

private enum class Tab(@StringRes val text: Int, @DrawableRes val icon: Int) {
    Files(R.string.files, R.drawable.ic_folder),
    Macs(R.string.macs, R.drawable.ic_mac),
}

/** Everything on the screen. */
@Composable
fun App(
    access: AccessState,
    memory: Memory,
    requests: AccessRequests,
    files: FilesOnScreen,
    macs: MacList,
    camera: CameraAccess,
    notifications: NotificationAccess,
    wish: Wish? = null,
    onWishDone: () -> Unit = {},
) {
    var page by rememberSaveable { mutableStateOf(if (memory.isWelcomed) Page.Main else Page.Welcome) }
    var tab by rememberSaveable { mutableStateOf(Tab.Files) }
    // What was shared when the person opened the page about access.
    var before by rememberSaveable { mutableStateOf(FileAccess.Nothing) }

    fun change() {
        before = access.current
        requests.refusal = Refusal.None
        // The answer can have come after the page was left.
        requests.isAccepted = false
        page = Page.Access
    }
    val areRead = macs.macs != null
    LaunchedEffect(wish, areRead) {
        if (wish == null || !areRead) return@LaunchedEffect
        onWishDone()
        // Somebody who sees the app for the first time gets there by the usual way.
        if (page == Page.Welcome) return@LaunchedEffect
        page = Page.Main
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
    when (page) {
        Page.Welcome -> WelcomeScreen(
            onStart = {
                memory.isWelcomed = true
                if (access.current == FileAccess.Nothing) change() else page = Page.Main
            },
        )
        Page.Access -> {
            // The app opens also without access.
            BackHandler { page = Page.Main }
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
            AccessScreen(access.current, requests, onBack = { page = Page.Main })
        }
        Page.Main -> if (macs.adding != null) {
            AddMacScreen(macs, access.current, camera)
        } else if (opened != null) {
            BackHandler { macs.open(null) }
            ConnectionScreen(opened, macs, access.current, notifications, onChangeAccess = ::change)
        } else {
            BackHandler(tab == Tab.Macs) { tab = Tab.Files }
            // The buttons for selected files take the place of the tabs.
            val hasActions = tab == Tab.Files && (files.changes.selected.isNotEmpty() || files.changes.clip != null)
            val snackbar = remember { SnackbarHostState() }
            // The list of the Macs says it itself.
            if (tab == Tab.Files) Ending(macs.macs.orEmpty(), snackbar)
            Tabs(tab, isShown = !hasActions, onChoose = { tab = it }, macs.macs?.toShow(), { macs.open(it) }, snackbar) {
                when {
                    tab == Tab.Macs -> MacsScreen(macs, access.current, onChangeAccess = ::change)
                    access.current == FileAccess.Nothing -> NoAccessScreen(onChangeAccess = ::change)
                    else -> FilesScreen(files, access.current, onChangeAccess = ::change)
                }
            }
        }
    }
}

/** Says why a connection has ended. Otherwise the bar with it would only disappear. */
@Composable
private fun Ending(macs: List<MacRow>, snackbar: SnackbarHostState) {
    var last by remember { mutableStateOf<String?>(null) }
    val wanted = macs.find { it.isWanted }?.id
    LaunchedEffect(wanted) { if (wanted != null) last = wanted }
    val mac = macs.find { it.id == last && it.state is ConnectionState.Ended } ?: return
    val text = stringResource(status(mac))
    LaunchedEffect(mac.id, mac.state) {
        // Whoever has ended it here knows.
        if (mac.state != ConnectionState.Ended(ConnectionEnd.HERE)) snackbar.showSnackbar(text)
        last = null
    }
}

@Composable
private fun Tabs(
    tab: Tab,
    isShown: Boolean,
    onChoose: (Tab) -> Unit,
    mac: MacRow?,
    onOpen: (String) -> Unit,
    snackbar: SnackbarHostState,
    content: @Composable () -> Unit,
) {
    Scaffold(
        snackbarHost = { SnackbarHost(snackbar) },
        bottomBar = {
            Column {
                if (mac != null) ConnectionBar(mac, isLast = !isShown) { onOpen(mac.id) }
                if (isShown) TabBar(tab, onChoose)
            }
        },
        contentWindowInsets = WindowInsets(0),
    ) { insets ->
        // The screens have bars of their own, and must not leave room for the system again.
        Box(Modifier.fillMaxSize().padding(insets).consumeWindowInsets(insets)) { content() }
    }
}

@Composable
private fun TabBar(tab: Tab, onChoose: (Tab) -> Unit) {
    ShortNavigationBar {
        for (one in Tab.entries) {
            ShortNavigationBarItem(
                selected = one == tab,
                onClick = { onChoose(one) },
                icon = { Icon(painterResource(one.icon), contentDescription = null) },
                label = { Text(stringResource(one.text)) },
            )
        }
    }
}
