// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.runtime.key
import androidx.compose.ui.semantics.selected
import androidx.compose.material3.ListItemDefaults
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import androidx.activity.compose.LocalActivity
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItemShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedListItem
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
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

/** The parts of the settings, which are also a list if there is room next to it. */
private enum class Part(@StringRes val title: Int, @DrawableRes val icon: Int) {
    Phone(R.string.settings_phone, R.drawable.ic_phone),
    Files(R.string.files, R.drawable.ic_folder),
    Macs(R.string.settings_macs, R.drawable.ic_mac),
    Permissions(R.string.settings_permissions, R.drawable.ic_lock),
    Look(R.string.settings_look, R.drawable.ic_palette),
    Help(R.string.settings_help, R.drawable.ic_help),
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
    snackbar: SnackbarHostState,
    onChangeAccess: () -> Unit,
    onLicences: () -> Unit,
) {
    val context = LocalContext.current
    val activity = LocalActivity.current
    val resources = LocalResources.current
    val scope = rememberCoroutineScope()
    val title = stringResource(R.string.settings)
    var asked by rememberSaveable { mutableStateOf<Asked?>(null) }
    var removing by rememberSaveable { mutableStateOf<String?>(null) }
    val rows = macs.macs
    // It has to say which ones are nearby.
    ListShown(macs)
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
    val rowsOf = @Composable { part: Part ->
        when (part) {
            Part.Phone -> Group(listOf { shapes -> Setting(shapes, R.drawable.ic_phone, stringResource(R.string.phone_name), shown(name)) { asked = Asked.Name } })

            Part.Files -> Group(
                listOf(
                    { shapes -> SeenByAll(shapes, access, onChangeAccess) },
                    { shapes -> HiddenFiles(shapes, choices, canShow = access == FileAccess.AllFiles) },
                ),
            )

            Part.Macs -> Group(
                when {
                    rows == null -> emptyList()
                    rows.isEmpty() -> listOf { shapes ->
                        SegmentedListItem(shapes, colors = rowColors()) {
                            Text(stringResource(R.string.settings_no_macs), style = MaterialTheme.typography.bodyMedium)
                        }
                    }
                    else -> rows.map { mac -> { shapes -> RememberedMac(shapes, mac) { removing = mac.id } } }
                },
            )

            Part.Permissions -> Group(
                buildList {
                    add { shapes ->
                        Permission(
                            shapes,
                            R.drawable.ic_bell,
                            R.string.permission_notifications,
                            notifications.isAllowed,
                            notifications.isOpen,
                            R.string.permission_notifications_open,
                            R.string.permission_notifications_off,
                        ) { if (notifications.isAllowed) requests.openAppSettings() else notifications.ask() }
                    }
                    if (camera.state != CameraState.Missing) {
                        add { shapes ->
                            val isCameraAllowed = camera.state == CameraState.Allowed || camera.state == CameraState.Broken
                            Permission(
                                shapes,
                                R.drawable.ic_camera,
                                R.string.permission_camera,
                                isCameraAllowed,
                                camera.state == CameraState.NotAsked,
                                R.string.permission_camera_open,
                                R.string.permission_camera_off,
                            ) { if (isCameraAllowed) requests.openAppSettings() else camera.ask() }
                        }
                    }
                },
            )

            Part.Look -> {
                val languageName = Languages.find { it.first == chosenLanguage }?.second ?: deviceText(R.string.as_phone)
                Group(
                    buildList {
                        add { shapes ->
                            Setting(shapes, R.drawable.ic_language, stringResource(R.string.language), languageName, Tint.Third) { asked = Asked.Language }
                        }
                        add { shapes -> Setting(shapes, R.drawable.ic_theme, stringResource(R.string.theme), name(choices.theme), Tint.Third) { asked = Asked.Theme } }
                        if (hasWallpaperColors) {
                            add { shapes ->
                                SwitchRow(
                                    shapes,
                                    R.drawable.ic_palette,
                                    stringResource(R.string.wallpaper),
                                    stringResource(R.string.wallpaper_about),
                                    choices.usesWallpaper,
                                    Tint.Third,
                                    onChange = choices::useWallpaper,
                                )
                            }
                        }
                    },
                )
            }
            Part.Help -> Group(
                listOf(
                    { shapes -> Link(shapes, R.drawable.ic_help, R.string.help, stringResource(R.string.help_about)) { open(Web.Help) } },
                    { shapes -> Link(shapes, R.drawable.ic_flag, R.string.report, stringResource(R.string.report_about)) { open(Web.Problem) } },
                    { shapes -> Link(shapes, R.drawable.ic_shield, R.string.privacy, stringResource(R.string.privacy_about)) { open(Web.Privacy) } },
                    { shapes -> Link(shapes, R.drawable.ic_code, R.string.source_code, "GitHub · MPL-2.0") { open(Web.Source) } },
                    { shapes -> Link(shapes, R.drawable.ic_licence, R.string.licences, stringResource(R.string.licences_about), onLicences) },
                    { shapes -> About(shapes) },
                ),
            )
        }
    }
    if (LocalRoom.current.areas > 1) {
        var chosen by rememberSaveable { mutableStateOf(Part.Phone) }
        Areas(
            side = {
                TabPage(title, snackbar, messages = false) {
                    Group(Part.entries.map { part -> { shapes -> PartRow(shapes, part, isChosen = part == chosen) { chosen = part } } })
                }
            },
            main = { key(chosen) { TabPage(deviceText(chosen.title), snackbar) { rowsOf(chosen) } } },
        )
    } else {
        TabPage(title, snackbar) {
            for (part in Part.entries) {
                Section(part.title)
                rowsOf(part)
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
            listOf(null to deviceText(R.string.as_phone)) + Languages,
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
    val isOpen = LocalIsOpen.current
    // A question that something else has covered is over.
    LaunchedEffect(isOpen) {
        if (!isOpen) {
            asked = null
            removing = null
        }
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
private fun name(theme: ThemeChoice): String = deviceText(
    when (theme) {
        ThemeChoice.Phone -> R.string.as_phone
        ThemeChoice.Light -> R.string.theme_light
        ThemeChoice.Dark -> R.string.theme_dark
    },
)

@Composable
private fun Section(@StringRes title: Int) {
    Text(
        deviceText(title),
        Modifier.padding(horizontal = 16.dp).padding(top = 24.dp, bottom = 8.dp).semantics { heading() },
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
    )
}

@Composable
private fun PartRow(shapes: ListItemShapes, part: Part, isChosen: Boolean, onClick: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    SegmentedListItem(
        onClick = onClick,
        shapes = shapes,
        modifier = Modifier.semantics { if (isChosen) selected = true },
        leadingContent = { RowIcon(part.icon, if (isChosen) Tint.Full else Tint.Second) },
        colors = if (isChosen) ListItemDefaults.segmentedColors(containerColor = colors.primaryContainer) else rowColors(),
    ) { RowTitle(deviceText(part.title), if (isChosen) colors.onPrimaryContainer else Color.Unspecified) }
}

/** What a row says below its title. */
@Composable
private fun RowText(value: String, isProblem: Boolean = false) =
    Text(value, color = if (isProblem) MaterialTheme.colorScheme.error else Color.Unspecified)

/** What every Mac can see. A tap leads to where that can be changed. */
@Composable
internal fun SeenByAll(shapes: ListItemShapes, access: FileAccess, onChange: () -> Unit) {
    val isProblem = access == FileAccess.Nothing
    Setting(shapes, access.icon(), stringResource(R.string.settings_sees), stringResource(access.sees()), isProblem = isProblem, onClick = onChange)
}

@DrawableRes
internal fun FileAccess.icon(): Int = when (this) {
    FileAccess.AllFiles -> R.drawable.ic_folder
    FileAccess.Photos, FileAccess.ChosenPhotos -> R.drawable.ic_photo
    FileAccess.Nothing -> R.drawable.ic_lock
}

@StringRes
internal fun FileAccess.sees(): Int = when (this) {
    FileAccess.AllFiles -> R.string.sees_all
    FileAccess.Photos -> R.string.sees_photos
    FileAccess.ChosenPhotos -> R.string.sees_chosen
    FileAccess.Nothing -> R.string.sees_nothing
}

@Composable
private fun Setting(
    shapes: ListItemShapes,
    @DrawableRes icon: Int,
    title: String,
    value: String,
    tint: Tint = Tint.First,
    isProblem: Boolean = false,
    onClick: () -> Unit,
) = SegmentedListItem(
    onClick = onClick,
    shapes = shapes,
    leadingContent = { RowIcon(icon, if (isProblem) Tint.Problem else tint) },
    supportingContent = { RowText(value, isProblem) },
    colors = rowColors(),
) { RowTitle(title) }

@Composable
private fun Link(shapes: ListItemShapes, @DrawableRes icon: Int, @StringRes title: Int, value: String, onClick: () -> Unit) =
    Setting(shapes, icon, stringResource(title), value, Tint.Second, onClick = onClick)

@Composable
private fun SwitchRow(
    shapes: ListItemShapes,
    @DrawableRes icon: Int,
    title: String,
    value: String,
    isOn: Boolean,
    tint: Tint = Tint.First,
    isEnabled: Boolean = true,
    onChange: (Boolean) -> Unit,
) = SegmentedListItem(
    shapes,
    Modifier.clip(shapes.shape).toggleable(isOn, enabled = isEnabled, role = Role.Switch, onValueChange = onChange),
    leadingContent = { RowIcon(icon, tint) },
    trailingContent = { Switch(isOn, onCheckedChange = null, enabled = isEnabled) },
    supportingContent = { RowText(value) },
    colors = rowColors(),
) { RowTitle(title, if (isEnabled) Color.Unspecified else MaterialTheme.colorScheme.onSurfaceVariant) }

@Composable
private fun HiddenFiles(shapes: ListItemShapes, choices: Choices, canShow: Boolean) = SwitchRow(
    shapes,
    R.drawable.ic_eye,
    stringResource(R.string.show_hidden),
    stringResource(if (canShow) R.string.show_hidden_about else R.string.show_hidden_no_access),
    isOn = canShow && choices.showsHidden,
    isEnabled = canShow,
    onChange = choices::showHidden,
)

@Composable
private fun RememberedMac(shapes: ListItemShapes, mac: MacRow, onRemove: () -> Unit) {
    val name = mac.shownName()
    val remove = stringResource(R.string.mac_remove)
    val description = stringResource(R.string.mac_action, remove, name)
    SegmentedListItem(
        shapes,
        // Read together. The button is another element.
        Modifier.semantics(mergeDescendants = true) {},
        leadingContent = { RowIcon(R.drawable.ic_mac, Tint.Third) },
        trailingContent = { TextButton(onRemove, Modifier.semantics { contentDescription = description }) { Text(remove) } },
        supportingContent = { RowText(deviceText(status(mac))) },
        colors = rowColors(),
    ) { RowTitle(shown(name)) }
}

/** What Android allows, or what doesn't work without it. */
@Composable
private fun Permission(
    shapes: ListItemShapes,
    @DrawableRes icon: Int,
    @StringRes title: Int,
    isAllowed: Boolean,
    isOpen: Boolean,
    @StringRes open: Int,
    @StringRes off: Int,
    onClick: () -> Unit,
) {
    val text = if (isAllowed) R.string.permission_allowed else if (isOpen) open else off
    Setting(shapes, icon, stringResource(title), stringResource(text), Tint.Second, isProblem = !isAllowed && !isOpen, onClick)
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
    Question(
        onDismissRequest = onClose,
        isTyped = true,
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
                    supportingText = { Text(problem ?: deviceText(R.string.phone_name_about)) },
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
private fun About(shapes: ListItemShapes) {
    val version = version(LocalContext.current)
    SegmentedListItem(
        shapes,
        Modifier.semantics(mergeDescendants = true) {},
        leadingContent = { Logo(40.dp) },
        supportingContent = {
            Column {
                Text(stringResource(R.string.version, version))
                Text(stringResource(R.string.about_free))
            }
        },
        colors = rowColors(),
    ) { RowTitle("Freight Commander") }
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
