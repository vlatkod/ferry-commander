// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import freight.commander.R
import freight.core.phoneName
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** What opens in the browser. The app itself never goes to the internet. */
private enum class Web(val address: String) {
    Help("https://vlatkod.github.io/freight-commander/support.html"),
    Problem("https://github.com/vlatkod/freight-commander/issues"),
    Privacy("https://vlatkod.github.io/freight-commander/privacy.html"),
    Source("https://github.com/vlatkod/freight-commander"),
}

private enum class Asked { Name, Language, Theme }

/**
 * Everything that can be chosen, on one page. Each row shows how it is now, and counts at once.
 *
 * Android doesn't ask this app about the local network: it does so only for apps that are made for
 * Android 17. The row for it has to come with that.
 */
@Composable
fun SettingsScreen(
    choices: Choices,
    language: AppLanguage,
    access: FileAccess,
    macs: MacList,
    camera: CameraAccess,
    notifications: NotificationAccess,
    requests: AccessRequests,
    scroll: ScrollState,
    snackbar: SnackbarHostState,
    onChangeAccess: () -> Unit,
    onLicences: () -> Unit,
    onBack: () -> Unit,
) {
    val context = LocalContext.current
    val activity = LocalActivity.current
    val resources = LocalResources.current
    val scope = rememberCoroutineScope()
    val title = stringResource(R.string.settings)
    BackHandler(onBack = onBack)
    var asked by rememberSaveable { mutableStateOf<Asked?>(null) }
    var removing by rememberSaveable { mutableStateOf<String?>(null) }
    val rows = macs.macs
    // It has to say which ones are nearby.
    DisposableEffect(macs) {
        macs.shown(true)
        onDispose { macs.shown(false) }
    }
    val name = choices.phoneName ?: remember(context) { context.ownName() }
    // Android makes the screen again after a change.
    val chosenLanguage = remember(LocalConfiguration.current) { language.chosen }

    fun open(web: Web) {
        try {
            context.startActivity(Intent(Intent.ACTION_VIEW, web.address.toUri()))
        } catch (_: ActivityNotFoundException) {
            // Then it can be typed on another device.
            scope.launch { snackbar.showSnackbar(resources.getString(R.string.web_none, web.address)) }
        }
    }
    Scaffold(
        Modifier.semantics { paneTitle = title },
        topBar = { PageTopBar(title, onBack) },
        snackbarHost = { SnackbarHost(snackbar) },
    ) { insets ->
        Box(Modifier.fillMaxSize().padding(insets), contentAlignment = Alignment.TopCenter) {
            Column(
                Modifier.widthIn(max = 640.dp).fillMaxWidth().verticalScroll(scroll).padding(bottom = 16.dp),
            ) {
                Section(R.string.settings_phone)
                Setting(R.drawable.ic_phone, stringResource(R.string.phone_name), shown(name)) { asked = Asked.Name }

                Section(R.string.files)
                val sees = when (access) {
                    FileAccess.AllFiles -> R.string.sees_all
                    FileAccess.Photos -> R.string.sees_photos
                    FileAccess.ChosenPhotos -> R.string.sees_chosen
                    FileAccess.Nothing -> R.string.sees_nothing
                }
                Setting(
                    R.drawable.ic_folder,
                    stringResource(R.string.settings_sees),
                    stringResource(sees),
                    isProblem = access == FileAccess.Nothing,
                    onClick = onChangeAccess,
                )
                HiddenFiles(choices, canShow = access == FileAccess.AllFiles)

                Section(R.string.settings_macs)
                rows?.forEach { mac -> RememberedMac(mac) { removing = mac.id } }
                if (rows?.isEmpty() == true) {
                    Text(
                        stringResource(R.string.settings_no_macs),
                        Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }

                Section(R.string.settings_permissions)
                Permission(
                    R.drawable.ic_bell,
                    R.string.permission_notifications,
                    notifications.isAllowed,
                    notifications.isOpen,
                    R.string.permission_notifications_open,
                    R.string.permission_notifications_off,
                ) { if (notifications.isAllowed) requests.openAppSettings() else notifications.ask() }
                if (camera.state != CameraState.Missing) {
                    val isCameraAllowed = camera.state == CameraState.Allowed || camera.state == CameraState.Broken
                    Permission(
                        R.drawable.ic_camera,
                        R.string.permission_camera,
                        isCameraAllowed,
                        camera.state == CameraState.NotAsked,
                        R.string.permission_camera_open,
                        R.string.permission_camera_off,
                    ) { if (isCameraAllowed) requests.openAppSettings() else camera.ask() }
                }

                Section(R.string.settings_look)
                val languageName = Languages.find { it.first == chosenLanguage }?.second ?: stringResource(R.string.as_phone)
                Setting(R.drawable.ic_language, stringResource(R.string.language), languageName) { asked = Asked.Language }
                Setting(R.drawable.ic_theme, stringResource(R.string.theme), name(choices.theme)) { asked = Asked.Theme }

                Section(R.string.settings_help)
                Setting(R.drawable.ic_help, stringResource(R.string.help), stringResource(R.string.help_about)) { open(Web.Help) }
                Setting(R.drawable.ic_flag, stringResource(R.string.report), stringResource(R.string.report_about)) { open(Web.Problem) }
                Setting(R.drawable.ic_shield, stringResource(R.string.privacy), stringResource(R.string.privacy_about)) { open(Web.Privacy) }
                Setting(R.drawable.ic_code, stringResource(R.string.source_code), "GitHub · MPL-2.0") { open(Web.Source) }
                Setting(R.drawable.ic_document, stringResource(R.string.licences), stringResource(R.string.licences_about), onClick = onLicences)
                About()
            }
        }
    }
    when (asked) {
        Asked.Name -> PhoneNameDialog(name, onClose = { asked = null }) {
            asked = null
            choices.rename(it)
            macs.rename(it)
        }
        Asked.Language -> ChoiceDialog(
            stringResource(R.string.language),
            listOf(null to stringResource(R.string.as_phone)) + Languages,
            chosenLanguage,
            onClose = { asked = null },
        ) {
            asked = null
            if (language.choose(it)) activity?.recreate()
        }
        Asked.Theme -> ChoiceDialog(
            stringResource(R.string.theme),
            ThemeChoice.entries.map { it to name(it) },
            choices.theme,
            onClose = { asked = null },
        ) {
            asked = null
            choices.use(it)
        }
        null -> {}
    }
    rows?.find { it.id == removing }?.let { mac -> RemoveQuestion(mac, macs) { removing = null } }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun PageTopBar(title: String, onBack: () -> Unit) {
    TopAppBar(
        title = { Text(title, Modifier.semantics { heading() }) },
        navigationIcon = { IconButton(onBack) { Icon(painterResource(R.drawable.ic_back), stringResource(R.string.back)) } },
    )
}

@Composable
private fun name(theme: ThemeChoice): String = stringResource(
    when (theme) {
        ThemeChoice.Phone -> R.string.as_phone
        ThemeChoice.Light -> R.string.theme_light
        ThemeChoice.Dark -> R.string.theme_dark
    },
)

@Composable
private fun Section(@StringRes title: Int) {
    Text(
        stringResource(title),
        Modifier.padding(horizontal = 16.dp).padding(top = 24.dp, bottom = 4.dp).semantics { heading() },
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
    )
}

/** The icon, and what a row is about. */
@Composable
private fun Row(
    @DrawableRes icon: Int,
    title: String,
    value: String,
    modifier: Modifier,
    isProblem: Boolean = false,
    isPale: Boolean = false,
    end: @Composable () -> Unit = {},
) {
    val quiet = MaterialTheme.colorScheme.onSurfaceVariant
    Row(
        Modifier.fillMaxWidth().then(modifier).heightIn(min = 64.dp).padding(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(painterResource(icon), contentDescription = null, tint = quiet)
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.bodyLarge, color = if (isPale) quiet else MaterialTheme.colorScheme.onSurface)
            Text(value, style = MaterialTheme.typography.bodyMedium, color = if (isProblem) MaterialTheme.colorScheme.error else quiet)
        }
        end()
    }
}

@Composable
private fun Setting(@DrawableRes icon: Int, title: String, value: String, isProblem: Boolean = false, onClick: () -> Unit) =
    Row(icon, title, value, Modifier.clickable(role = Role.Button, onClick = onClick), isProblem)

@Composable
private fun HiddenFiles(choices: Choices, canShow: Boolean) {
    val isOn = canShow && choices.showsHidden
    Row(
        R.drawable.ic_eye,
        stringResource(R.string.show_hidden),
        stringResource(if (canShow) R.string.show_hidden_about else R.string.show_hidden_no_access),
        Modifier.toggleable(isOn, enabled = canShow, role = Role.Switch, onValueChange = choices::showHidden),
        isPale = !canShow,
    ) { Switch(isOn, onCheckedChange = null, enabled = canShow) }
}

@Composable
private fun RememberedMac(mac: MacRow, onRemove: () -> Unit) {
    val name = mac.shownName()
    val remove = stringResource(R.string.mac_remove)
    val description = stringResource(R.string.mac_action, remove, name)
    Row(
        R.drawable.ic_mac,
        shown(name),
        stringResource(status(mac)),
        // Read together. The button is another element.
        Modifier.semantics(mergeDescendants = true) {},
    ) { TextButton(onRemove, Modifier.semantics { contentDescription = description }) { Text(remove) } }
}

/** What Android allows, or what doesn't work without it. */
@Composable
private fun Permission(
    @DrawableRes icon: Int,
    @StringRes title: Int,
    isAllowed: Boolean,
    isOpen: Boolean,
    @StringRes open: Int,
    @StringRes off: Int,
    onClick: () -> Unit,
) {
    val text = if (isAllowed) R.string.permission_allowed else if (isOpen) open else off
    Setting(icon, stringResource(title), stringResource(text), isProblem = !isAllowed && !isOpen, onClick)
}

@Composable
private fun PhoneNameDialog(old: String, onClose: () -> Unit, onSave: (String) -> Unit) {
    var value by rememberSaveable(stateSaver = TextFieldValue.Saver) { mutableStateOf(TextFieldValue(old, TextRange(0, old.length))) }
    var isEmpty by rememberSaveable { mutableStateOf(false) }
    val problem = if (isEmpty) stringResource(R.string.name_empty) else null
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }

    fun save() {
        // As the Macs show it: without what can't be seen.
        val name = phoneName(value.text)
        if (name.isEmpty()) isEmpty = true else onSave(name)
    }
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text(stringResource(R.string.phone_name)) },
        text = {
            // With large text on a small screen, the keyboard leaves too little room.
            Column(Modifier.verticalScroll(rememberScrollState())) {
                OutlinedTextField(
                    value,
                    onValueChange = {
                        if (it.text != value.text) isEmpty = false
                        value = fitting(it, value)
                    },
                    Modifier.fillMaxWidth().focusRequester(focus).semantics { if (problem != null) error(problem) },
                    textStyle = typedStyle(),
                    label = { Text(stringResource(R.string.name)) },
                    supportingText = { Text(problem ?: stringResource(R.string.phone_name_about)) },
                    isError = isEmpty,
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { save() }),
                )
            }
        },
        dismissButton = { TextButton(onClose) { Text(stringResource(R.string.cancel)) } },
        confirmButton = { TextButton(::save) { Text(stringResource(R.string.save)) } },
    )
}

/** At the end, nothing more can be typed. Of a long name that is pasted, the beginning stays. */
internal fun fitting(new: TextFieldValue, old: TextFieldValue): TextFieldValue {
    fun length(text: String) = text.codePointCount(0, text.length)
    return when {
        length(new.text) <= LONGEST_NAME || new.text.length < old.text.length -> new
        length(old.text) >= LONGEST_NAME && new.text != old.text -> old
        else -> TextFieldValue(new.text.substring(0, new.text.offsetByCodePoints(0, LONGEST_NAME)), TextRange(LONGEST_NAME * 2))
    }
}

/** The app itself. */
@Composable
private fun About() {
    val version = version(LocalContext.current)
    Row(
        Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}.padding(horizontal = 16.dp, vertical = 16.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Logo(40.dp)
        Column(Modifier.weight(1f)) {
            Text("Freight Commander", style = MaterialTheme.typography.bodyLarge)
            for (text in listOf(stringResource(R.string.version, version), stringResource(R.string.about_free))) {
                Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

private fun version(context: Context): String = context.packageManager.getPackageInfo(context.packageName, 0).versionName.orEmpty()

/** In characters. The core knows it too, and cuts what is longer. */
private const val LONGEST_NAME = 30

/** As `scripts/licenses.py` writes it. Some of the texts have shorter lines like this. */
private val BETWEEN_LICENCES = "\n\n" + "-".repeat(60) + "\n\n"

/** The licences of everything in the app. They are part of it, so this works without a network. */
@Composable
fun LicencesScreen(onBack: () -> Unit) {
    val title = stringResource(R.string.licences)
    BackHandler(onBack = onBack)
    val context = LocalContext.current
    val parts by produceState(emptyList<String>()) {
        value = withContext(Dispatchers.IO) {
            context.assets.open("licenses.txt").bufferedReader().use { it.readText() }.split(BETWEEN_LICENCES)
        }
    }
    Scaffold(Modifier.semantics { paneTitle = title }, topBar = { PageTopBar(title, onBack) }) { insets ->
        // These texts are always in English.
        CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
            LazyColumn(Modifier.fillMaxSize(), contentPadding = insets) {
                items(parts) { part ->
                    // The first one is about the app itself, and has no name.
                    val lines = if (part == parts.first()) listOf(part) else part.split("\n", limit = 2)
                    Column(Modifier.padding(horizontal = 16.dp, vertical = 12.dp)) {
                        if (lines.size > 1) {
                            Text(lines[0], Modifier.semantics { heading() }, style = MaterialTheme.typography.titleSmall)
                        }
                        Text(lines.last(), style = MaterialTheme.typography.bodySmall)
                    }
                }
            }
        }
    }
}
