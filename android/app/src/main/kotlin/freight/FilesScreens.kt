// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.content.Context
import android.graphics.Bitmap
import android.text.format.Formatter
import androidx.activity.compose.BackHandler
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import freight.commander.R
import freight.core.FileProblem
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.DecimalStyle
import java.time.format.FormatStyle
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** What the pages with files need. Tests have their own. */
interface FilesOnScreen {
    val browser: Browser
    val details: Details
    val changes: Changes

    /** Shows a file in another app. Returns what went wrong. */
    suspend fun open(context: Context, row: Entry): Event?
}

/** So long a row has to be on the screen before its picture is loaded. Fast scrolling needs none. */
private const val SETTLED = 160L
private const val SEARCH = "?"

/** The first tab. */
@Composable
fun FilesScreen(files: FilesOnScreen, access: FileAccess, snackbar: SnackbarHostState, onChangeAccess: () -> Unit) {
    val browser = files.browser
    val changes = files.changes
    val worker = changes.worker
    val canChange = access == FileAccess.AllFiles
    val resources = LocalResources.current
    LifecycleResumeEffect(browser, access) {
        browser.refresh()
        onPauseOrDispose {}
    }
    LaunchedEffect(browser.event) {
        val event = browser.event ?: return@LaunchedEffect
        val text = when (event) {
            is Event.StorageRemoved -> resources.getString(R.string.storage_removed, event.name)
            Event.FolderGone -> resources.getString(R.string.folder_gone)
            Event.NoAppToOpen -> resources.getString(R.string.open_no_app)
            Event.IsAnApp -> resources.getString(R.string.open_is_app)
            Event.FileGone -> resources.getString(R.string.open_gone)
            Event.Busy -> resources.getString(R.string.busy)
            Event.SameFolder -> resources.getString(R.string.same_folder)
            Event.IntoItself -> resources.getString(R.string.into_itself)
        }
        snackbar.showSnackbar(text)
        browser.event = null
    }
    FinishedJob(changes, snackbar)
    var seen by rememberSaveable { mutableIntStateOf(worker.changes) }
    LaunchedEffect(worker.changes) {
        if (seen != worker.changes) browser.changed()
        seen = worker.changes
    }
    LaunchedEffect(canChange) { if (!canChange) changes.endAll() }
    BackHandler(browser.place != null) { browser.back() }
    // The last one that is there comes first.
    BackHandler(changes.selected.isNotEmpty()) { changes.endSelection() }
    val note: (@Composable () -> Unit)? = when (access) {
        FileAccess.Photos -> R.string.only_photos
        FileAccess.ChosenPhotos -> R.string.only_chosen
        else -> null
    }?.let { text -> { Note(R.drawable.ic_photo, stringResource(text), R.string.change, onChangeAccess) } }
    val place = browser.place
    if (place == null) {
        StartPage(browser, changes, access, note, snackbar)
    } else {
        FolderPage(files, place, canChange, note, snackbar)
    }
    ChangeDialogs(changes)
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
private fun StartPage(
    browser: Browser,
    changes: Changes,
    access: FileAccess,
    note: (@Composable () -> Unit)?,
    snackbar: SnackbarHostState,
) {
    val title = stringResource(R.string.files)
    Scaffold(
        Modifier.semantics { paneTitle = title },
        topBar = { TopAppBar(title = { Text(title, Modifier.semantics { heading() }) }) },
        bottomBar = { ChangeBars(changes) },
        snackbarHost = { SnackbarHost(snackbar) },
    ) { insets ->
        Column(
            Modifier.fillMaxSize().padding(insets).verticalScroll(rememberScrollState()).padding(vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (note != null) Box(Modifier.padding(horizontal = 16.dp)) { note() }
            val storages = browser.storages
            storages?.forEach { StorageRow(it) { browser.open(Place(it.id), isStart = true) } }
            if (storages?.isEmpty() == true) {
                Message(R.drawable.ic_sd_card, stringResource(R.string.storage_none), action = R.string.try_again, onAction = browser::refresh)
            }
            // Without all files, only the pictures are there.
            val shortcuts = browser.shortcuts.filterKeys { access == FileAccess.AllFiles || it.isForPictures }
            if (shortcuts.isNotEmpty()) {
                Text(
                    stringResource(R.string.shortcuts),
                    Modifier.padding(horizontal = 16.dp).padding(top = 8.dp).semantics { heading() },
                    style = MaterialTheme.typography.titleSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                FlowRow(Modifier.padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    shortcuts.forEach { (shortcut, place) ->
                        AssistChip(
                            onClick = { browser.open(place, isStart = true) },
                            label = { Text(stringResource(name(shortcut))) },
                            leadingIcon = { Icon(painterResource(icon(shortcut)), contentDescription = null, Modifier.size(18.dp)) },
                        )
                    }
                }
            }
        }
    }
}

@StringRes
private fun name(shortcut: Shortcut): Int = when (shortcut) {
    Shortcut.Camera -> R.string.shortcut_camera
    Shortcut.Downloads -> R.string.shortcut_downloads
    Shortcut.Screenshots -> R.string.shortcut_screenshots
    Shortcut.Documents -> R.string.shortcut_documents
    Shortcut.Music -> R.string.shortcut_music
}

@DrawableRes
private fun icon(shortcut: Shortcut): Int = when (shortcut) {
    Shortcut.Camera -> R.drawable.ic_camera
    Shortcut.Downloads -> R.drawable.ic_download
    Shortcut.Screenshots -> R.drawable.ic_screenshot
    Shortcut.Documents -> R.drawable.ic_document
    Shortcut.Music -> R.drawable.ic_music
}

@Composable
private fun StorageRow(storage: Storage, onOpen: () -> Unit) {
    val used = if (storage.capacity == 0uL) 0f else 1f - (storage.free.toDouble() / storage.capacity.toDouble()).toFloat()
    val isAlmostFull = used > 0.95f
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onOpen).padding(horizontal = 16.dp, vertical = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(painterResource(if (storage.isInternal) R.drawable.ic_phone else R.drawable.ic_sd_card), contentDescription = null)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(shown(storage.name), style = MaterialTheme.typography.bodyLarge)
            // The text below says the same.
            LinearProgressIndicator(
                progress = { used },
                Modifier.fillMaxWidth().clearAndSetSemantics {},
                color = if (isAlmostFull) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary,
            )
            Text(
                stringResource(R.string.storage_free, size(storage.free), size(storage.capacity)),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
internal fun size(bytes: ULong): String = Formatter.formatShortFileSize(LocalContext.current, bytes.toLong())

/** The day in the way that is usual where the person is. */
@Composable
private fun rememberDays(): DateTimeFormatter {
    val configuration = LocalConfiguration.current
    return remember(configuration) {
        val locale = configuration.locales[0]
        // Some languages have digits of their own. Sizes and counts use them too.
        DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM).withLocale(locale)
            .withDecimalStyle(DecimalStyle.of(locale)).withZone(ZoneId.systemDefault())
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun FolderPage(
    files: FilesOnScreen,
    place: Place,
    canChange: Boolean,
    note: (@Composable () -> Unit)?,
    snackbar: SnackbarHostState,
) {
    val browser = files.browser
    val changes = files.changes
    val selected = changes.selected
    val context = LocalContext.current
    val storageName = browser.storage?.name.orEmpty()
    val title = place.names.lastOrNull() ?: storageName
    var isSorting by rememberSaveable { mutableStateOf(false) }
    var menu by remember { mutableStateOf<Entry?>(null) }
    // Keeps where each folder was scrolled to.
    val positions = rememberSaveableStateHolder()
    fun positionOf(place: Place) = "${place.storage}${place.path}|${browser.orderOf(place)}"
    val query = browser.query
    val listed = browser.listed

    LaunchedEffect(query == null) { if (query == null) positions.removeState(SEARCH) }
    val scope = rememberCoroutineScope()
    var opening by remember { mutableStateOf<Job?>(null) }

    fun open(row: Entry) {
        if (row.item.isFolder) {
            positions.removeState(positionOf(row.place))
            browser.open(row.place)
        } else if (opening?.isActive != true) {
            opening = scope.launch { files.open(context, row)?.let { browser.event = it } }
        }
    }
    Scaffold(
        Modifier.semantics { paneTitle = title },
        topBar = {
            Column {
                if (selected.isNotEmpty()) {
                    SelectionBar(changes, selected.size)
                    if (query == null) Crumbs(place, storageName, isEnabled = false) {}
                } else if (query == null) {
                    TopAppBar(
                        title = { Text(shown(title), Modifier.semantics { heading() }, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        navigationIcon = { BackButton(browser) },
                        actions = {
                            IconButton(browser::startSearch) {
                                Icon(painterResource(R.drawable.ic_search), stringResource(R.string.search))
                            }
                            IconButton({ isSorting = true }) {
                                Icon(painterResource(R.drawable.ic_sort), stringResource(R.string.sort))
                            }
                            if (canChange) {
                                IconButton(changes::askForFolder) {
                                    Icon(painterResource(R.drawable.ic_new_folder), stringResource(R.string.new_folder))
                                }
                            }
                        },
                    )
                    Crumbs(place, storageName) { browser.open(it) }
                } else {
                    TopAppBar(
                        title = { SearchField(query, stringResource(R.string.search_in, title), browser::search) },
                        navigationIcon = { BackButton(browser) },
                    )
                }
                // Always as high, so that nothing jumps.
                Box(Modifier.fillMaxWidth().height(4.dp)) {
                    if (listed.isLoading) {
                        val text = stringResource(if (query.isNullOrBlank()) R.string.folder_loading else R.string.search_running)
                        LinearProgressIndicator(Modifier.fillMaxWidth().semantics { contentDescription = text })
                    }
                }
            }
        },
        bottomBar = { ChangeBars(changes) },
        snackbarHost = { SnackbarHost(snackbar) },
    ) { insets ->
        val isSearch = !query.isNullOrBlank()
        positions.SaveableStateProvider(if (isSearch) SEARCH else positionOf(place)) {
            // Another text or order starts at the top.
            key(if (isSearch) "$query|${browser.order}" else "") {
                Listing(
                    files.details,
                    listed,
                    storageName,
                    isSearch,
                    insets,
                    note,
                    onOpen = ::open,
                    onMenu = { menu = it },
                    onRetry = browser::refresh,
                    changes = changes.takeIf { canChange },
                )
            }
        }
    }
    if (isSorting) {
        SortDialog(browser.order, onClose = { isSorting = false }) {
            isSorting = false
            browser.sortBy(it)
        }
    }
    menu?.let { row ->
        RowMenu(row, isFound = !query.isNullOrBlank(), changes.takeIf { canChange }, onClose = { menu = null }, onOpen = ::open) {
            browser.open(it)
        }
    }
}

@Composable
private fun BackButton(browser: Browser) {
    IconButton({ browser.back() }) { Icon(painterResource(R.drawable.ic_back), stringResource(R.string.back)) }
}

@Composable
private fun SearchField(query: String, hint: String, onChange: (String) -> Unit) {
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    // What is typed must not wait for anything.
    var text by rememberSaveable { mutableStateOf(query) }
    LaunchedEffect(Unit) { if (query.isEmpty()) focus.requestFocus() }
    TextField(
        text,
        onValueChange = {
            text = it
            onChange(it)
        },
        // The hint disappears with the first letter.
        Modifier.fillMaxWidth().focusRequester(focus).semantics { contentDescription = hint },
        textStyle = typedStyle(),
        placeholder = { Text(hint, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        trailingIcon = {
            if (text.isNotEmpty()) {
                IconButton({
                    text = ""
                    onChange("")
                    focus.requestFocus()
                }) { Icon(painterResource(R.drawable.ic_close), stringResource(R.string.clear)) }
            }
        },
        singleLine = true,
        keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(onSearch = { keyboard?.hide() }),
        colors = TextFieldDefaults.colors(
            focusedContainerColor = Color.Transparent,
            unfocusedContainerColor = Color.Transparent,
            focusedIndicatorColor = Color.Transparent,
            unfocusedIndicatorColor = Color.Transparent,
        ),
    )
}

/** The way from the storage to the open folder. */
@Composable
private fun Crumbs(place: Place, storageName: String, isEnabled: Boolean = true, onOpen: (Place) -> Unit) {
    val scroll = rememberScrollState()
    LaunchedEffect(place, scroll.maxValue) { scroll.scrollTo(scroll.maxValue) }
    val label = stringResource(R.string.folder_path)
    val colors = ButtonDefaults.textButtonColors(disabledContentColor = MaterialTheme.colorScheme.onSurfaceVariant)
    Row(
        Modifier.fillMaxWidth().semantics { contentDescription = label }.horizontalScroll(scroll).padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val names = listOf(storageName) + place.names
        names.forEachIndexed { index, name ->
            if (index > 0) Icon(painterResource(R.drawable.ic_chevron), contentDescription = null, Modifier.size(16.dp))
            // The last one is open already.
            TextButton({ onOpen(place.upTo(index)) }, enabled = isEnabled && index < names.lastIndex, colors = colors) {
                Text(shown(name), maxLines = 1)
            }
        }
    }
}

private class ShownRows(var rows: List<Entry>)

@Composable
private fun Listing(
    details: Details,
    listed: Listed,
    storageName: String,
    isSearch: Boolean,
    insets: PaddingValues,
    note: (@Composable () -> Unit)?,
    onOpen: (Entry) -> Unit,
    onMenu: (Entry) -> Unit,
    onRetry: () -> Unit,
    changes: Changes?,
) {
    if (listed.rows.isEmpty()) {
        Column(Modifier.fillMaxSize().padding(insets).imePadding().verticalScroll(rememberScrollState())) {
            if (note != null) Box(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) { note() }
            when {
                listed.isLoading -> {}
                listed.problem is FileProblem.Denied -> Message(R.drawable.ic_lock, stringResource(R.string.folder_denied))
                listed.problem != null -> Message(
                    R.drawable.ic_folder,
                    stringResource(R.string.folder_problem),
                    stringResource(R.string.folder_problem_body),
                    R.string.try_again,
                    onRetry,
                )
                isSearch -> Message(
                    R.drawable.ic_search,
                    stringResource(R.string.search_nothing),
                    stringResource(R.string.search_nothing_body),
                )
                else -> Message(R.drawable.ic_folder, stringResource(R.string.folder_empty))
            }
        }
        return
    }
    val days = rememberDays()
    val selected = changes?.selected.orEmpty().mapTo(HashSet()) { it.place }
    val clip = changes?.clip
    val list = rememberLazyListState()
    // The list follows its first row. Whoever is at the top wants to see what is first now.
    val shown = remember { ShownRows(listed.rows) }
    SideEffect {
        // Before the list is laid out with the new rows.
        val isAtTop = list.firstVisibleItemIndex == 0 && list.firstVisibleItemScrollOffset == 0
        if (shown.rows !== listed.rows && isAtTop) list.requestScrollToItem(0)
        shown.rows = listed.rows
    }
    LazyColumn(Modifier.fillMaxSize().imePadding(), list, contentPadding = insets) {
        if (note != null) item("note", "note") { Box(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) { note() } }
        if (isSearch) {
            item("found", "found") {
                // Spoken once everything is found. The place is there before, so that nothing jumps.
                val count = listed.rows.size
                Text(
                    if (listed.isLoading) "" else pluralStringResource(R.plurals.items, count, count),
                    Modifier.padding(horizontal = 16.dp, vertical = 8.dp).semantics { liveRegion = LiveRegionMode.Polite },
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        items(listed.rows, key = { it.place.path }, contentType = { "row" }) { row ->
            val folderName = if (isSearch) (listOf(storageName) + row.folder.names).map { shown(it) }.joinToString(" › ") else null
            val use = when {
                selected.isNotEmpty() -> if (row.place in selected) RowUse.Selected else RowUse.NotSelected
                clip == null -> RowUse.Open
                // Only folders where the files can go.
                row.item.isFolder && row.place !in clip.items -> RowUse.Target
                else -> RowUse.Nothing
            }
            FileRow(details, row, folderName, days, use, onOpen, onMenu, onSelect = changes?.let { it::toggle })
        }
        if (listed.unreadable > 0uL) {
            item("unreadable", "unreadable") {
                val count = listed.unreadable.toInt()
                Text(
                    pluralStringResource(R.plurals.folder_unreadable, count, count),
                    Modifier.padding(16.dp),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

/** What tapping a row does. */
private enum class RowUse { Open, NotSelected, Selected, Target, Nothing }

@Composable
private fun FileRow(
    details: Details,
    row: Entry,
    folderName: String?,
    days: DateTimeFormatter,
    use: RowUse,
    onOpen: (Entry) -> Unit,
    onMenu: (Entry) -> Unit,
    onSelect: ((Entry) -> Unit)?,
) {
    val item = row.item
    val kind = remember(row) { kind(item, typeOf(item.name)) }
    val edge = with(LocalDensity.current) { 48.dp.roundToPx() }
    var picture by remember(row) { mutableStateOf(details.knownPicture(row)) }
    var count by remember(row) { mutableStateOf(details.knownCount(row)) }
    LaunchedEffect(row) {
        when (kind) {
            Kind.Photo, Kind.Video -> if (picture == null) {
                delay(SETTLED)
                picture = details.picture(row, kind, edge)
            }
            Kind.Folder -> if (count == null) {
                delay(SETTLED)
                count = details.count(row)
            }
            else -> {}
        }
    }
    val isSelecting = use == RowUse.Selected || use == RowUse.NotSelected
    val touch = when {
        isSelecting && onSelect != null ->
            Modifier.toggleable(use == RowUse.Selected, role = Role.Checkbox) { onSelect(row) }
        use == RowUse.Open && onSelect != null -> Modifier.combinedClickable(
            onLongClickLabel = stringResource(R.string.select),
            onLongClick = { onSelect(row) },
            onClick = { onOpen(row) },
        )
        else -> Modifier.clickable(enabled = use != RowUse.Nothing) { onOpen(row) }
    }
    val color = if (use == RowUse.Selected) MaterialTheme.colorScheme.secondaryContainer else Color.Transparent
    Row(
        Modifier.fillMaxWidth().heightIn(min = 72.dp).background(color).then(touch)
            .alpha(if (use == RowUse.Nothing) 0.5f else 1f).padding(start = 16.dp, end = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (use == RowUse.Selected) Check() else Picture(kind, picture)
        Column(Modifier.weight(1f)) {
            Text(shown(item.name), maxLines = if (isLargeText()) 2 else 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge)
            // Always as many lines, also before the count is there, so that the row keeps its height.
            val lines = if (isLargeText()) 2 else 1
            Text(
                folderName ?: facts(row, days, count),
                minLines = lines,
                maxLines = lines,
                overflow = TextOverflow.Ellipsis,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        if (use == RowUse.Open) {
            IconButton({ onMenu(row) }) {
                Icon(painterResource(R.drawable.ic_more), stringResource(R.string.more, item.name))
            }
        } else {
            // The text stays where it is.
            Spacer(Modifier.size(48.dp))
        }
    }
}

/** Instead of the picture. */
@Composable
private fun Check() {
    val colors = MaterialTheme.colorScheme
    Box(Modifier.size(48.dp).background(colors.primary, RoundedCornerShape(12.dp)), contentAlignment = Alignment.Center) {
        Icon(painterResource(R.drawable.ic_check), contentDescription = null, tint = colors.onPrimary)
    }
}

/** The date, and the size of a file or how much is in a folder. */
@Composable
private fun facts(row: Entry, days: DateTimeFormatter, count: ULong?): String {
    val date = row.item.modified?.let { days.format(Instant.ofEpochSecond(it)) }
    val amount = row.item.size?.let { size(it) }
        ?: count?.let { pluralStringResource(R.plurals.items, it.toInt(), it.toInt()) }
    return listOfNotNull(date, amount).joinToString(" · ")
}

@Composable
private fun Picture(kind: Kind, picture: Bitmap?) {
    val colors = MaterialTheme.colorScheme
    Box(
        Modifier.size(48.dp).clip(RoundedCornerShape(12.dp)).background(if (kind == Kind.Folder) colors.primaryContainer else colors.surfaceContainerHigh),
        contentAlignment = Alignment.Center,
    ) {
        if (picture != null) {
            Image(remember(picture) { picture.asImageBitmap() }, contentDescription = null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
        }
        // Pictures can be as bright as the sign.
        if (picture != null && kind == Kind.Video) Box(Modifier.size(32.dp).background(Color.Black.copy(alpha = 0.6f), CircleShape))
        if (picture == null || kind == Kind.Video) {
            Icon(
                painterResource(
                    when (kind) {
                        Kind.Folder -> R.drawable.ic_folder
                        Kind.Photo -> R.drawable.ic_photo
                        Kind.Video -> R.drawable.ic_video
                        Kind.Music -> R.drawable.ic_music
                        Kind.Package -> R.drawable.ic_box
                        Kind.Document -> R.drawable.ic_document
                    },
                ),
                // Only this tells a folder from a file.
                contentDescription = if (kind == Kind.Folder) stringResource(R.string.folder) else null,
                tint = when {
                    picture != null -> Color.White
                    kind == Kind.Folder -> colors.onPrimaryContainer
                    else -> colors.onSurfaceVariant
                },
            )
        }
    }
}

/** Instead of a list. */
@Composable
private fun Message(@DrawableRes icon: Int, title: String, body: String? = null, @StringRes action: Int? = null, onAction: () -> Unit = {}) {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 48.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(painterResource(icon), contentDescription = null, Modifier.size(40.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        // Spoken, such as when a search has found nothing.
        Explanation(title, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, centered = true)
        if (body != null) Explanation(body, centered = true)
        if (action != null) TextButton(onAction) { Text(stringResource(action)) }
    }
}

@Composable
private fun SortDialog(order: SortOrder, onClose: () -> Unit, onChoose: (SortOrder) -> Unit) {
    AlertDialog(
        onDismissRequest = onClose,
        confirmButton = { TextButton(onClose) { Text(stringResource(R.string.close)) } },
        title = { Text(stringResource(R.string.sort)) },
        text = {
            Column(Modifier.selectableGroup().verticalScroll(rememberScrollState())) {
                for (one in SortOrder.entries) {
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 48.dp).selectable(one == order, role = Role.RadioButton) { onChoose(one) },
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(one == order, onClick = null)
                        val name = when (one) {
                            SortOrder.Name -> R.string.sort_name
                            SortOrder.Newest -> R.string.sort_newest
                            SortOrder.Largest -> R.string.sort_largest
                        }
                        Text(stringResource(name), style = MaterialTheme.typography.bodyLarge)
                    }
                }
            }
        },
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun RowMenu(
    row: Entry,
    isFound: Boolean,
    changes: Changes?,
    onClose: () -> Unit,
    onOpen: (Entry) -> Unit,
    onShow: (Place) -> Unit,
) {
    val days = rememberDays()
    ModalBottomSheet(onDismissRequest = onClose) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).navigationBarsPadding()) {
            Text(
                shown(row.item.name),
                Modifier.padding(horizontal = 24.dp).semantics { heading() },
                style = MaterialTheme.typography.titleMedium,
            )
            Text(
                facts(row, days, count = null),
                Modifier.padding(horizontal = 24.dp).padding(bottom = 8.dp),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            MenuItem(R.drawable.ic_open, R.string.open) {
                onClose()
                onOpen(row)
            }
            if (isFound) {
                MenuItem(R.drawable.ic_folder, R.string.show_in_folder) {
                    onClose()
                    onShow(row.folder)
                }
            }
            if (changes != null) {
                val actions = listOf(
                    Triple(R.drawable.ic_check, R.string.select) { changes.toggle(row) },
                    Triple(R.drawable.ic_rename, R.string.rename) { changes.askForName(row) },
                    Triple(R.drawable.ic_move, R.string.move) { changes.pickUp(Task.Move, listOf(row)) },
                    Triple(R.drawable.ic_copy, R.string.copy) { changes.pickUp(Task.Copy, listOf(row)) },
                    Triple(R.drawable.ic_delete, R.string.delete) { changes.askToDelete(listOf(row)) },
                )
                for ((icon, text, act) in actions) {
                    MenuItem(icon, text) {
                        onClose()
                        act()
                    }
                }
            }
        }
    }
}

@Composable
private fun MenuItem(@DrawableRes icon: Int, @StringRes text: Int, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 24.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(painterResource(icon), contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(stringResource(text), style = MaterialTheme.typography.bodyLarge)
    }
}
