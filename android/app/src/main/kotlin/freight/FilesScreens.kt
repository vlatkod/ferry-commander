// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.ui.semantics.selected
import android.content.Context
import android.graphics.Bitmap
import android.text.format.Formatter
import androidx.activity.compose.BackHandler
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.ScrollableState
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridItemSpanScope
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.ListItemShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Scaffold
import androidx.compose.material3.ScaffoldDefaults
import androidx.compose.material3.SegmentedListItem
import androidx.compose.material3.SheetValue
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.ToggleButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.SaveableStateHolder
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.scale
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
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

    /** Whether names that start with a dot are there too. */
    val showsHidden: Boolean

    /** Whether folders with nothing but photos and videos are shown as a grid. */
    val showsGrid: Boolean
    fun showGrid(isOn: Boolean)

    /** Shows a file in another app. Returns what went wrong. */
    suspend fun open(context: Context, row: Entry): Event?
}

/** So long a row has to be on the screen before its picture is loaded. Fast scrolling needs none. */
private const val SETTLED = 160L

/** What is open in the files. Nothing is the first page. */
private data class Spot(val place: Place?) {
    val level: Int get() = place?.let { it.names.size + 1 } ?: 0
}

/** The first tab. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FilesScreen(files: FilesOnScreen, access: FileAccess, snackbar: SnackbarHostState, onChangeAccess: () -> Unit) {
    val browser = files.browser
    val changes = files.changes
    val worker = changes.worker
    val canChange = access == FileAccess.AllFiles
    val isOpen = LocalIsOpen.current
    val resources = LocalResources.current
    val isTablet = LocalIsTablet.current
    LifecycleResumeEffect(browser, access) {
        browser.refresh()
        onPauseOrDispose {}
    }
    LaunchedEffect(browser.event) {
        val event = browser.event ?: return@LaunchedEffect
        val text = when (event) {
            is Event.StorageRemoved -> resources.getString(R.string.storage_removed, event.name)
            Event.FolderGone -> resources.getString(R.string.folder_gone)
            Event.NoAppToOpen -> resources.getString(if (isTablet) R.string.tablet_open_no_app else R.string.open_no_app)
            Event.IsAnApp -> resources.getString(R.string.open_is_app)
            Event.FileGone -> resources.getString(R.string.open_gone)
            Event.Busy -> resources.getString(R.string.busy)
            Event.SameFolder -> resources.getString(R.string.same_folder)
            Event.IntoItself -> resources.getString(R.string.into_itself)
        }
        snackbar.showSnackbar(text)
        browser.event = null
    }
    if (isOpen) FinishedJob(changes, snackbar)
    var seen by rememberSaveable { mutableIntStateOf(worker.changes) }
    LaunchedEffect(worker.changes) {
        if (seen != worker.changes) browser.changed()
        seen = worker.changes
    }
    LaunchedEffect(canChange) { if (!canChange) changes.endAll() }
    val note: (@Composable () -> Unit)? = when (access) {
        FileAccess.Photos -> R.string.only_photos
        FileAccess.ChosenPhotos -> R.string.only_chosen
        else -> null
    }?.let { text -> { Note(R.drawable.ic_photo, stringResource(text), R.string.change, onChangeAccess) } }
    // Keeps where each folder was scrolled to.
    val positions = rememberSaveableStateHolder()
    val place = browser.place
    LaunchedEffect(place) { changes.endOtherSelection() }
    val isInFolder = place != null
    val endsOnlySomething = browser.query != null || changes.isSelecting
    val keys = remember(browser, changes) { FileKeys(browser, changes) }
    val room = LocalRoom.current
    val isSplit = room.areas > 1
    // The places are always there then, and something has to be next to them.
    val last = remember(isSplit, browser.storages) { arrayOfNulls<Place>(1) }
    LaunchedEffect(isSplit, place == null, browser.storages) {
        val first = browser.storages?.let { all -> all.find { it.isInternal } ?: all.firstOrNull() }?.let { Place(it.id) }
        // One that has just closed, because nothing can be read there, would close again and again.
        if (isSplit && place == null && first != null && last[0] != first) browser.open(first, isStart = true)
    }
    SideEffect { if (place != null) last[0] = place }
    // Next to the places, back goes up to the top of the storage.
    val up = browser.above ?: if (isSplit) place?.parent else null
    val isBelow = if (isSplit) up != null else isInFolder
    fun goBack() {
        if (isSplit && browser.above == null && !endsOnlySomething) up?.let { browser.open(it, isStart = true) } else browser.back()
    }
    // The file whose details are on the screen, if there is room for them.
    var looked by rememberSaveable(place?.storage?.toLong(), place?.path) { mutableStateOf<String?>(null) }
    // It is the same file, also with another name.
    LaunchedEffect(changes.renamed) { changes.renamed?.let { (from, to) -> if (place == from.parent && looked == from.path) looked = to.path } }
    val folder = @Composable {
        Scaffold(
            // They stay where they are while the folders move.
            bottomBar = { ChangeBars(changes) },
            snackbarHost = {
                Box(Modifier.windowInsetsPadding(WindowInsets.navigationBars.only(WindowInsetsSides.Horizontal))) { Messages(snackbar) }
            },
            contentWindowInsets = WindowInsets.navigationBars.only(WindowInsetsSides.Bottom),
        ) { insets ->
            Pages(
                Spot(place),
                level = { it.level },
                Modifier.fillMaxSize(),
                previous = Spot(up).takeIf { isBelow && !endsOnlySomething },
                onBack = ::goBack,
            ) { spot ->
                val bottom = insets.calculateBottomPadding()
                when {
                    spot.place != null -> FolderPage(
                        files, spot.place, canChange, note.takeIf { !isSplit }, positions, bottom,
                        onBack = (::goBack).takeIf { isBelow || endsOnlySomething },
                        // Two rows that look chosen would say nothing about what a button does.
                        looked = looked.takeIf { room.areas > 2 && !changes.isSelecting && changes.clip == null },
                        onLook = { row: Entry -> looked = row.place.path }.takeIf { room.areas > 2 },
                    )
                    !isSplit -> StartPage(browser, changes, access, note, bottom, place = null)
                }
            }
        }
    }
    Areas(
        side = {
            // Otherwise another bar is below it, which keeps clear of the system.
            val isLast = LocalBar.current == null && room.hasRail
            val system = WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding()
            StartPage(browser, changes, access, note, bottom = if (isLast) system else 0.dp, place)
        },
        main = { CompositionLocalProvider(LocalFileKeys provides keys, folder) },
        more = { DetailsPage(files, looked, changes.takeIf { canChange }) },
    )
    ListenForKeys(keys, browser, isOpen, canChange)
    BackHandler(isOpen && endsOnlySomething) { if (changes.isSelecting) changes.endSelection() else browser.back() }
    if (isOpen) ChangeDialogs(changes)
}

/** The bars of a folder or the first page. The other ones are the same for all of them. */
@Composable
private fun topInsets(): WindowInsets = ScaffoldDefaults.contentWindowInsets.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal)

/** What a list keeps free: the bars, and a little at the sides. */
private fun PaddingValues.forList(bottom: Dp, direction: LayoutDirection) = PaddingValues(
    start = calculateStartPadding(direction) + 12.dp,
    top = calculateTopPadding(),
    end = calculateEndPadding(direction) + 12.dp,
    bottom = calculateBottomPadding() + bottom,
)

/** @param place what is open next to it */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun StartPage(browser: Browser, changes: Changes, access: FileAccess, note: (@Composable () -> Unit)?, bottom: Dp, place: Place?) {
    val title = stringResource(R.string.files)
    val storages = browser.storages
    val internal = storages?.find { it.isInternal }
    // Whoever looks for a place to put files needs no search, and without a storage there is nothing to find.
    val hasSearch = changes.clip == null && (storages == null || internal != null)
    val scroll = rememberScrollState()
    Scaffold(
        Modifier.semantics { paneTitle = title },
        topBar = {
            TopBars(isLifted = scroll.canScrollBackward) {
                if (hasSearch) {
                    SearchBar(title, internal) { storage ->
                        browser.open(Place(storage.id), isStart = true)
                        browser.startSearch()
                    }
                } else {
                    TopAppBar(
                        title = { Text(title, Modifier.semantics { heading() }) },
                        colors = TopAppBarDefaults.topAppBarColors(containerColor = Color.Transparent),
                    )
                }
            }
        },
        contentWindowInsets = topInsets(),
    ) { insets ->
        Box(Modifier.padding(insets).fillMaxSize().verticalScroll(scroll), contentAlignment = Alignment.TopCenter) {
            BoxWithConstraints(Modifier.widthIn(max = WIDE_PLACES).padding(horizontal = 16.dp)) {
                // Large text needs the whole line.
                val areSideBySide = maxWidth / LocalDensity.current.fontScale >= 560.dp
                Column(
                    Modifier.fillMaxWidth().padding(top = 8.dp, bottom = bottom + 16.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    note?.invoke()
                    if (storages?.isEmpty() == true) {
                        Message(R.drawable.ic_sd_card, stringResource(R.string.storage_none), action = R.string.try_again, onAction = browser::refresh)
                    }
                    fun open(storage: Storage) = browser.open(Place(storage.id), isStart = true)
                    if (areSideBySide) {
                        for (two in storages.orEmpty().chunked(2)) {
                            Row(Modifier.height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                for (storage in two) {
                                    StorageCard(storage, RoundedCornerShape(20.dp), storage.id == place?.storage, Modifier.weight(1f).fillMaxHeight()) { open(storage) }
                                }
                            }
                        }
                    } else {
                        Group(storages.orEmpty().map { storage -> { shapes -> StorageCard(storage, shapes.shape, storage.id == place?.storage) { open(storage) } } })
                    }
                    // Without all files, only the pictures are there.
                    val shortcuts = browser.shortcuts.filterKeys { access == FileAccess.AllFiles || it.isForPictures }
                    if (shortcuts.isNotEmpty()) {
                        Text(
                            stringResource(R.string.shortcuts),
                            Modifier.padding(start = 16.dp, top = 16.dp, bottom = 4.dp).semantics { heading() },
                            style = MaterialTheme.typography.titleSmall,
                            color = MaterialTheme.colorScheme.primary,
                        )
                        Shortcuts(shortcuts.keys.toList()) { browser.open(shortcuts.getValue(it), isStart = true) }
                    }
            }
            }
        }
    }
}

/** What stays above the content, which goes under it when it is scrolled. */
@Composable
private fun TopBars(isLifted: Boolean, content: @Composable ColumnScope.() -> Unit) {
    val colors = MaterialTheme.colorScheme
    val color by animateColorAsState(
        if (isLifted) colors.surfaceContainerHigh else colors.background,
        MaterialTheme.motionScheme.defaultEffectsSpec(),
        label = "bar",
    )
    // What goes under it can't be tapped.
    Column(Modifier.fillMaxWidth().background(color).pointerInput(Unit) {}, content = content)
}

/** Looks like a field, and leads to the search. */
@Composable
private fun SearchBar(title: String, storage: Storage?, onSearch: (Storage) -> Unit) {
    Box(
        // Only screen readers need the name of the page here, to find its top.
        Modifier.fillMaxWidth().windowInsetsPadding(topInsets()).semantics {
            contentDescription = title
            heading()
        }.padding(horizontal = 16.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        Surface(
            onClick = { if (storage != null) onSearch(storage) },
            Modifier.widthIn(max = WIDE_PLACES).fillMaxWidth().semantics { role = Role.Button },
            shape = CircleShape,
            color = MaterialTheme.colorScheme.surfaceBright,
        ) {
            Row(
                Modifier.heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(painterResource(R.drawable.ic_search), contentDescription = null)
                // The name of the storage comes a moment later.
                Text(
                    storage?.let { stringResource(R.string.search_in, it.name) }.orEmpty(),
                    maxLines = if (isLargeText()) 2 else 1,
                    overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

/** Tiles in full rows, two or three next to each other, or all of them if there is room. With long names or large text, they are fewer. */
@Composable
private fun Shortcuts(all: List<Shortcut>, onOpen: (Shortcut) -> Unit) {
    val names = all.associateWith { stringResource(name(it)) }
    val style = MaterialTheme.typography.titleSmall
    val measurer = rememberTextMeasurer()
    BoxWithConstraints {
        val widest = with(LocalDensity.current) {
            remember(names, style, measurer, this) { names.values.maxOf { measurer.measure(it, style, maxLines = 1).size.width } }.toDp()
        }
        // The space between the tiles, and inside on both sides.
        fun fits(columns: Int) = widest + 28.dp <= (maxWidth - 8.dp * (columns - 1)) / columns
        val rows = when {
            maxWidth >= 560.dp && fits(all.size) -> listOf(all)
            !fits(2) -> all.chunked(1)
            all.size == 3 && fits(3) -> listOf(all)
            all.size == 5 && fits(3) -> listOf(all.take(2), all.drop(2))
            else -> all.chunked(2)
        }
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for (row in rows) {
                Row(Modifier.height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (one in row) {
                        val (back, front) = colors(one)
                        Surface(
                            onClick = { onOpen(one) },
                            Modifier.weight(1f).fillMaxHeight().semantics { role = Role.Button },
                            shape = MaterialTheme.shapes.extraLarge,
                            color = back,
                            contentColor = front,
                        ) {
                            Column(
                                Modifier.heightIn(min = if (rows.size == all.size && all.size > 1) 88.dp else 104.dp).padding(14.dp),
                                verticalArrangement = Arrangement.SpaceBetween,
                            ) {
                                Icon(painterResource(icon(one)), contentDescription = null, Modifier.size(28.dp))
                                Text(names.getValue(one), Modifier.padding(top = 8.dp), style = style)
                            }
                        }
                    }
                }
            }
        }
    }
}

/** The tile, and what is on it. */
@Composable
private fun colors(shortcut: Shortcut): Pair<Color, Color> = MaterialTheme.colorScheme.run {
    when (shortcut) {
        Shortcut.Camera -> primary to onPrimary
        Shortcut.Downloads -> tertiaryContainer to onTertiaryContainer
        Shortcut.Screenshots -> secondaryContainer to onSecondaryContainer
        Shortcut.Documents -> primaryContainer to onPrimaryContainer
        Shortcut.Music -> surfaceContainerHighest to onSurface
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
private fun StorageCard(storage: Storage, shape: Shape, isOpen: Boolean, modifier: Modifier = Modifier, onOpen: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val used = if (storage.capacity == 0uL) 0f else 1f - (storage.free.toDouble() / storage.capacity.toDouble()).toFloat()
    val isAlmostFull = used > 0.95f
    Surface(
        onOpen,
        modifier.fillMaxWidth().semantics {
            role = Role.Button
            if (isOpen) selected = true
        },
        shape = shape,
        color = if (isOpen) colors.primaryContainer else colors.surfaceBright,
    ) {
        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically) {
                val icon = if (storage.isInternal) R.drawable.ic_phone else R.drawable.ic_sd_card
                RowIcon(icon, if (isAlmostFull) Tint.Problem else if (isOpen) Tint.Full else if (storage.isInternal) Tint.First else Tint.Second)
                Box(Modifier.weight(1f)) { RowTitle(shown(storage.name)) }
                Icon(painterResource(R.drawable.ic_chevron), contentDescription = null, tint = colors.onSurfaceVariant)
            }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    stringResource(R.string.storage_free, size(storage.free)),
                    Modifier.alignByBaseline(),
                    fontWeight = FontWeight.SemiBold,
                    style = MaterialTheme.typography.run { if (storage.isInternal) displaySmall else titleLarge },
                )
                Text(
                    stringResource(R.string.storage_of, size(storage.capacity)),
                    Modifier.alignByBaseline(),
                    style = MaterialTheme.typography.bodyMedium,
                    color = if (isAlmostFull) colors.error else colors.onSurfaceVariant,
                )
            }
            // The text says the same.
            LinearProgressIndicator(
                progress = { used },
                Modifier.fillMaxWidth().height(10.dp).clearAndSetSemantics {},
                color = if (isAlmostFull) colors.error else colors.primary,
                trackColor = if (isAlmostFull) colors.errorContainer else if (isOpen) colors.surfaceBright else colors.primaryContainer,
                drawStopIndicator = {},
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

/** What a folder shows. The one that leaves keeps it for a moment. */
private data class OnPage(val listed: Listed, val query: String?, val storageName: String)

/**
 * It can also be a folder that is leaving, or that the gesture for going back shows.
 *
 * @param bottom what the bars there need, which the last row can be scrolled clear of
 * @param onBack is nothing where there is no way back
 * @param looked the path of the file whose details are shown next to the folder
 * @param onLook shows the details of a file instead of opening it
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun FolderPage(
    files: FilesOnScreen,
    place: Place,
    canChange: Boolean,
    note: (@Composable () -> Unit)?,
    positions: SaveableStateHolder,
    bottom: Dp,
    onBack: (() -> Unit)?,
    looked: String?,
    onLook: ((Entry) -> Unit)?,
) {
    val browser = files.browser
    val changes = files.changes
    val context = LocalContext.current
    // Asked here, together with what is in the folder. From outside, it would come a moment later.
    val isOpen = browser.place == place
    val held = remember { arrayOfNulls<OnPage>(1) }
    val storageName = browser.storages?.find { it.id == place.storage }?.name
    val page = if (isOpen) {
        OnPage(browser.listed, browser.query, storageName.orEmpty()).also { held[0] = it }
    } else {
        held[0] ?: OnPage(browser.lastSeen(place) ?: Listed(isLoading = true), null, storageName.orEmpty())
    }
    val (listed, query) = page
    val isSelecting = isOpen && changes.isSelecting
    val title = place.names.lastOrNull() ?: page.storageName
    var isSorting by rememberSaveable { mutableStateOf(false) }
    var menu by remember { mutableStateOf<Entry?>(null) }
    var isLifted by remember { mutableStateOf(false) }
    // On a phone that stands half-folded, it would lie across the fold.
    val isMenuBeside = LocalRoom.current.run { isWide && standing == null }
    fun positionOf(place: Place) = "${place.storage}${place.path}|${browser.orderOf(place)}"
    val search = "?${place.storage}${place.path}"

    LaunchedEffect(query == null) { if (query == null) positions.removeState(search) }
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
    val keys = LocalFileKeys.current
    DisposableEffect(keys, isOpen, onLook != null) {
        val show = { row: Entry -> menu = row }
        if (isOpen && keys != null) {
            keys.onMenu = show
            keys.onOpen = if (onLook == null) null else { row -> open(row) }
        }
        onDispose { if (keys?.onMenu === show) keys.onMenu = null }
    }
    Scaffold(
        Modifier.semantics { paneTitle = title },
        topBar = {
            TopBars(isLifted) {
                if (isSelecting) {
                    SelectionBar(changes, changes.selected.size)
                } else if (query == null) {
                    TopAppBar(
                        title = { Text(shown(title), Modifier.semantics { heading() }, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        navigationIcon = { if (onBack != null) BackButton(onBack) },
                        actions = {
                            IconButton(browser::startSearch) {
                                Icon(painterResource(R.drawable.ic_search), stringResource(R.string.search))
                            }
                            if (canChange) {
                                IconButton(changes::askForFolder) {
                                    Icon(painterResource(R.drawable.ic_new_folder), stringResource(R.string.new_folder))
                                }
                            }
                        },
                        colors = TopAppBarDefaults.topAppBarColors(containerColor = Color.Transparent),
                    )
                } else {
                    TopAppBar(
                        title = { SearchField(query, stringResource(R.string.search_in, title), browser::search) },
                        navigationIcon = { if (onBack != null) BackButton(onBack) },
                        colors = TopAppBarDefaults.topAppBarColors(containerColor = Color.Transparent),
                    )
                }
                // The top of a storage has no way to show.
                if (query == null && place.parent != null) Crumbs(place, page.storageName, isEnabled = !isSelecting) { browser.open(it) }
                // Always as high, so that nothing jumps.
                Box(Modifier.fillMaxWidth().windowInsetsPadding(topInsets().only(WindowInsetsSides.Horizontal)).height(4.dp)) {
                    if (listed.isLoading) {
                        val text = stringResource(if (query.isNullOrBlank()) R.string.folder_loading else R.string.search_running)
                        LinearProgressIndicator(Modifier.fillMaxWidth().semantics { contentDescription = text })
                    }
                }
            }
        },
        contentWindowInsets = topInsets(),
    ) { insets ->
        val isSearch = !query.isNullOrBlank()
        positions.SaveableStateProvider(if (isSearch) search else positionOf(place)) {
            // Another text or order starts at the top.
            key(if (isSearch) "$query|${browser.order}" else "") {
                Listing(
                    files.details,
                    listed,
                    page.storageName,
                    isSearch,
                    isGrid = listed.isPictures && files.showsGrid && !isSearch,
                    insets.forList(bottom + 16.dp, LocalLayoutDirection.current),
                    note,
                    tools = {
                        Tools(
                            browser.orderOf(place),
                            isGrid = files.showsGrid.takeIf { listed.isPictures },
                            onGrid = files::showGrid,
                            onSort = { isSorting = true },
                            // While something is picked up, a tap only opens folders.
                            onSelect = (changes::startSelection).takeIf { canChange && !isSelecting && changes.clip == null },
                        )
                    },
                    onOpen = { if (onLook == null || it.item.isFolder) open(it) else onLook(it) },
                    onMenu = { menu = it },
                    menu = { row ->
                        if (isMenuBeside && menu == row) {
                            RowDropdown(row, isSearch, changes.takeIf { canChange }, onClose = { menu = null }, onOpen = ::open) { browser.open(it) }
                        }
                    },
                    looked = looked,
                    onRetry = browser::refresh,
                    changes = changes.takeIf { canChange },
                    isSelecting,
                    onLift = { isLifted = it },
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
    menu?.takeIf { !isMenuBeside }?.let { row ->
        RowMenu(row, files.details, isFound = !query.isNullOrBlank(), changes.takeIf { canChange }, onClose = { menu = null }, onOpen = ::open) {
            browser.open(it)
        }
    }
}

/** What is right above the files, and goes away with them. */
@Composable
private fun Tools(order: SortOrder, isGrid: Boolean?, onGrid: (Boolean) -> Unit, onSort: () -> Unit, onSelect: (() -> Unit)?) {
    // With large text, they need two lines.
    FlowRow(
        Modifier.fillMaxWidth().padding(start = 4.dp, top = 4.dp, bottom = 4.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        val sort = stringResource(R.string.sort)
        val now = stringResource(name(order))
        FilledTonalButton(
            onSort,
            Modifier.clearAndSetSemantics {
                contentDescription = "$sort: $now"
                role = Role.Button
                onClick {
                    onSort()
                    true
                }
            },
            colors = ButtonDefaults.filledTonalButtonColors(
                containerColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                contentColor = MaterialTheme.colorScheme.onSurface,
            ),
            contentPadding = PaddingValues(start = 16.dp, end = 12.dp),
        ) {
            Text(now)
            Icon(painterResource(R.drawable.ic_down), contentDescription = null, Modifier.padding(start = 4.dp).size(20.dp))
        }
        Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
            if (onSelect != null) {
                IconButton(onSelect) { Icon(painterResource(R.drawable.ic_pick), stringResource(R.string.select)) }
            }
            if (isGrid != null) ViewChoice(isGrid, onGrid)
        }
    }
}

/** Grid or list. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun ViewChoice(isGrid: Boolean, onGrid: (Boolean) -> Unit) {
    val label = stringResource(R.string.view)
    Row(
        Modifier.selectableGroup().semantics { contentDescription = label },
        horizontalArrangement = Arrangement.spacedBy(ButtonGroupDefaults.ConnectedSpaceBetween),
    ) {
        for (one in listOf(true, false)) {
            ToggleButton(
                checked = one == isGrid,
                onCheckedChange = { onGrid(one) },
                Modifier.semantics { role = Role.RadioButton },
                shapes = if (one) ButtonGroupDefaults.connectedLeadingButtonShapes() else ButtonGroupDefaults.connectedTrailingButtonShapes(),
                contentPadding = PaddingValues(horizontal = 14.dp),
            ) {
                Icon(
                    painterResource(if (one) R.drawable.ic_grid else R.drawable.ic_list),
                    stringResource(if (one) R.string.view_grid else R.string.view_list),
                    Modifier.size(20.dp),
                )
            }
        }
    }
}

@Composable
private fun BackButton(onBack: () -> Unit) {
    IconButton(onBack) { Icon(painterResource(R.drawable.ic_back), stringResource(R.string.back)) }
}

@Composable
private fun SearchField(query: String, hint: String, onChange: (String) -> Unit) {
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    // What is typed must not wait for anything.
    var text by rememberSaveable { mutableStateOf(query) }
    val isOpen by rememberUpdatedState(LocalIsOpen.current)
    LaunchedEffect(Unit) { if (query.isEmpty()) focus.requestFocus() }
    val keys = LocalFileKeys.current
    DisposableEffect(keys) { onDispose { keys?.isTyping = false } }
    TextField(
        text,
        onValueChange = {
            // A letter can still come while the page leaves.
            if (isOpen) {
                text = it
                onChange(it)
            }
        },
        // The hint disappears with the first letter.
        Modifier.fillMaxWidth().focusRequester(focus).onFocusChanged { keys?.isTyping = it.isFocused }.semantics { contentDescription = hint },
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
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier.fillMaxWidth().windowInsetsPadding(topInsets().only(WindowInsetsSides.Horizontal))
            .semantics { contentDescription = label }.horizontalScroll(scroll).padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val names = listOf(storageName) + place.names
        names.forEachIndexed { index, name ->
            if (index > 0) Icon(painterResource(R.drawable.ic_chevron), contentDescription = null, Modifier.size(16.dp))
            // The last one is open already.
            val isLast = index == names.lastIndex
            TextButton(
                { onOpen(place.upTo(index)) },
                enabled = isEnabled && !isLast,
                colors = ButtonDefaults.textButtonColors(
                    contentColor = scheme.onSurfaceVariant,
                    disabledContentColor = if (isLast) scheme.primary else scheme.onSurfaceVariant,
                ),
                contentPadding = PaddingValues(horizontal = 8.dp),
            ) {
                Text(shown(name), fontWeight = if (isLast) FontWeight.SemiBold else null, maxLines = 1)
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
    isGrid: Boolean,
    insets: PaddingValues,
    note: (@Composable () -> Unit)?,
    tools: @Composable () -> Unit,
    onOpen: (Entry) -> Unit,
    onMenu: (Entry) -> Unit,
    menu: @Composable (Entry) -> Unit,
    looked: String?,
    onRetry: () -> Unit,
    changes: Changes?,
    isSelecting: Boolean,
    onLift: (Boolean) -> Unit,
) {
    if (listed.rows.isEmpty()) {
        LaunchedEffect(Unit) { onLift(false) }
        Column(Modifier.fillMaxSize().padding(insets).imePadding().verticalScroll(rememberScrollState())) {
            if (note != null) Box(Modifier.padding(horizontal = 4.dp, vertical = 8.dp)) { note() }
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
    val selected = if (isSelecting) changes?.selectedPlaces.orEmpty() else emptySet()
    val clip = changes?.clip
    fun use(row: Entry) = when {
        isSelecting -> if (row.place in selected) RowUse.Selected else RowUse.NotSelected
        clip == null -> RowUse.Open
        // Only folders where the files can go.
        row.item.isFolder && row.place !in clip.items -> RowUse.Target
        else -> RowUse.Nothing
    }
    val last = listed.rows.lastIndex
    val unreadable: (@Composable () -> Unit)? = if (listed.unreadable == 0uL) null else {
        {
            val count = listed.unreadable.toInt()
            Text(
                pluralStringResource(R.plurals.folder_unreadable, count, count),
                Modifier.padding(horizontal = 4.dp, vertical = 16.dp),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
    val top: (@Composable () -> Unit)? = note?.let { { Box(Modifier.padding(horizontal = 4.dp, vertical = 8.dp)) { it() } } }
    // The other view begins with what is on the screen now.
    val at = rememberSaveable { intArrayOf(0, 0, if (isGrid) 1 else 0) }
    // How far into that line it was says nothing about the other view.
    if (at[2] != if (isGrid) 1 else 0) at[1] = 0
    at[2] = if (isGrid) 1 else 0
    // It begins where the bar ends, and doesn't lie under it with its first row further down. Otherwise the arrows
    // of a keyboard wouldn't find the way from one to the other.
    val whole = Modifier.padding(top = insets.calculateTopPadding()).fillMaxSize().imePadding()
    val inside = insets.withoutTop(LocalLayoutDirection.current)
    if (isGrid) {
        BoxWithConstraints(whole) {
            val columns = if (maxWidth < 600.dp) 3 else 5
            val edge = with(LocalDensity.current) { (maxWidth / columns).roundToPx() }
            val grid = remember { LazyGridState(at[0], at[1]) }
            KeepPlace(at, grid, grid::firstVisibleItemIndex, grid::firstVisibleItemScrollOffset)
            StayAtTop(listed.rows, grid, { grid.firstVisibleItemIndex == 0 && grid.firstVisibleItemScrollOffset == 0 }) { grid.requestScrollToItem(0) }
            Lift(grid, onLift)
            val line: LazyGridItemSpanScope.() -> GridItemSpan = { GridItemSpan(maxLineSpan) }
            LazyVerticalGrid(
                GridCells.Fixed(columns),
                Modifier.fillMaxSize(),
                grid,
                contentPadding = inside,
                horizontalArrangement = Arrangement.spacedBy(TILE_GAP),
                verticalArrangement = Arrangement.spacedBy(TILE_GAP),
            ) {
                if (top != null) item("note", line, "note") { top() }
                item("tools", line, "tools") { tools() }
                itemsIndexed(listed.rows, key = { _, row -> row.place.path }, contentType = { _, _ -> "tile" }) { index, row ->
                    val isInLast = index >= last - last % columns
                    FileTile(
                        details, row, edge, days, use(row), row.place.path == looked, onOpen, onMenu, menu, changes,
                        RoundedCornerShape(
                            topStart = if (index == 0) OUTER else TILE,
                            topEnd = if (index == minOf(columns - 1, last)) OUTER else TILE,
                            bottomStart = if (isInLast && index % columns == 0) OUTER else TILE,
                            bottomEnd = if (index == last) OUTER else TILE,
                        ),
                    )
                }
                if (unreadable != null) item("unreadable", line, "unreadable") { unreadable() }
            }
        }
        return
    }
    val list = remember { LazyListState(at[0], at[1]) }
    KeepPlace(at, list, list::firstVisibleItemIndex, list::firstVisibleItemScrollOffset)
    StayAtTop(listed.rows, list, { list.firstVisibleItemIndex == 0 && list.firstVisibleItemScrollOffset == 0 }) { list.requestScrollToItem(0) }
    Lift(list, onLift)
    LazyColumn(
        whole,
        list,
        contentPadding = inside,
        verticalArrangement = Arrangement.spacedBy(ListItemDefaults.SegmentedGap),
    ) {
        if (top != null) item("note", "note") { top() }
        if (isSearch) {
            item("found", "found") {
                // Spoken once everything is found. The place is there before, so that nothing jumps.
                val count = listed.rows.size
                Text(
                    if (listed.isLoading) "" else pluralStringResource(R.plurals.items, count, count),
                    Modifier.padding(horizontal = 4.dp, vertical = 8.dp).semantics { liveRegion = LiveRegionMode.Polite },
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        } else {
            item("tools", "tools") { tools() }
        }
        itemsIndexed(listed.rows, key = { _, row -> row.place.path }, contentType = { _, _ -> "row" }) { index, row ->
            val folderName = if (isSearch) (listOf(storageName) + row.folder.names).map { shown(it) }.joinToString(" › ") else null
            FileRow(details, row, folderName, days, use(row), row.place.path == looked, onOpen, onMenu, menu, changes, isFirst = index == 0, isLast = index == last)
        }
        if (unreadable != null) item("unreadable", "unreadable") { unreadable() }
    }
}

private fun PaddingValues.withoutTop(direction: LayoutDirection) =
    PaddingValues(calculateStartPadding(direction), 0.dp, calculateEndPadding(direction), calculateBottomPadding())

/** Notes where the list is, without composing anything again for that. */
@Composable
private fun KeepPlace(at: IntArray, list: Any, index: () -> Int, offset: () -> Int) {
    LaunchedEffect(list) {
        snapshotFlow { index() to offset() }.collect { (index, offset) ->
            at[0] = index
            at[1] = offset
        }
    }
}

/** A list follows its first row. Whoever is at the top wants to see what is first now. */
@Composable
private fun StayAtTop(rows: List<Entry>, list: Any, isAtTop: () -> Boolean, goThere: () -> Unit) {
    val shown = remember(list) { ShownRows(rows) }
    SideEffect {
        // Before the list is laid out with the new rows.
        if (shown.rows !== rows && isAtTop()) goThere()
        shown.rows = rows
    }
}

@Composable
private fun Lift(list: ScrollableState, onLift: (Boolean) -> Unit) {
    val isLifted by remember(list) { derivedStateOf { list.canScrollBackward } }
    LaunchedEffect(isLifted) { onLift(isLifted) }
}

private val TILE_GAP = 3.dp
private val TILE = 6.dp
private val OUTER = 16.dp
private val INNER = 4.dp
private val SELECTED = 28.dp

/** What tapping a row does. */
private enum class RowUse {
    Open, NotSelected, Selected, Target, Nothing;

    val isSelecting: Boolean get() = this == Selected || this == NotSelected
}

/** It is always the same element, or a keyboard would lose its place when a selection begins. */
@Composable
private fun Modifier.touch(
    row: Entry,
    use: RowUse,
    shape: Shape,
    onOpen: (Entry) -> Unit,
    onMenu: (Entry) -> Unit,
    changes: Changes?,
    isMenuOnHold: Boolean,
): Modifier {
    val isSelecting = use.isSelecting && changes != null
    val canSelect = changes != null && (isSelecting || use == RowUse.Open)
    val select = { changes?.toggle(row) ?: Unit }
    val menu = { onMenu(row) }
    // Where nothing can be selected, it can be the menu.
    val hold = if (use != RowUse.Open) null else if (canSelect) select else menu.takeIf { isMenuOnHold }
    val color = MaterialTheme.colorScheme.primary
    return keysAndMouse(
        row, shape, color,
        onSelect = select.takeIf { canSelect },
        onSelectTo = { changes?.selectTo(row) ?: Unit }.takeIf { canSelect },
        onMenu = menu.takeIf { use == RowUse.Open },
    ).semantics { if (isSelecting) toggleableState = ToggleableState(use == RowUse.Selected) }.combinedClickable(
        enabled = use != RowUse.Nothing,
        role = if (isSelecting) Role.Checkbox else null,
        onLongClickLabel = when {
            hold == null -> null
            canSelect -> stringResource(R.string.select)
            else -> stringResource(R.string.more, row.item.name)
        },
        onLongClick = hold,
        onClick = { if (isSelecting) select() else onOpen(row) },
    )
}

/** The small picture of a photo or video, as soon as it is there. */
@Composable
private fun rememberPicture(details: Details, row: Entry, kind: Kind, edge: Int): Bitmap? {
    var picture by remember(row, edge) { mutableStateOf(if (kind.isPicture) details.knownPicture(row, edge) else null) }
    LaunchedEffect(row, edge) {
        if (kind.isPicture && picture == null) {
            delay(SETTLED)
            picture = details.picture(row, kind, edge)
        }
    }
    return picture
}

/** A photo or video in the grid. */
@Composable
private fun FileTile(
    details: Details,
    row: Entry,
    edge: Int,
    days: DateTimeFormatter,
    use: RowUse,
    isLooked: Boolean,
    onOpen: (Entry) -> Unit,
    onMenu: (Entry) -> Unit,
    menu: @Composable (Entry) -> Unit,
    changes: Changes?,
    shape: Shape,
) {
    val name = row.item.name
    val kind = remember(row) { kind(row.item, typeOf(name)) }
    val picture = rememberPicture(details, row, kind, edge)
    val colors = MaterialTheme.colorScheme
    val isSelected = use == RowUse.Selected
    val scale = animateFloatAsState(if (isSelected) 0.84f else 1f, MaterialTheme.motionScheme.fastSpatialSpec(), label = "size")
    val said = listOfNotNull(name, if (kind == Kind.Video) stringResource(R.string.video) else null, facts(row, days, count = null))
    val more = stringResource(R.string.more, name)
    Box(
        Modifier.aspectRatio(1f).clip(shape).background(if (isSelected) colors.primaryContainer else Color.Transparent)
            .touch(row, use, shape, onOpen, onMenu, changes, isMenuOnHold = true)
            .semantics {
                if (isLooked) selected = true
                set(SemanticsProperties.Text, said.map(::AnnotatedString))
                // There is no room for a button. With a finger, it is the list, a selection or a long press.
                if (use == RowUse.Open) {
                    customActions = listOf(
                        CustomAccessibilityAction(more) {
                            onMenu(row)
                            true
                        },
                    )
                }
            },
    ) {
        Box(
            Modifier.fillMaxSize().graphicsLayer {
                scaleX = scale.value
                scaleY = scale.value
            }.clip(if (isSelected) RoundedCornerShape(20.dp) else shape)
                .alpha(if (use == RowUse.Nothing) 0.5f else if (name.startsWith('.')) 0.6f else 1f).background(colors.secondaryContainer),
            contentAlignment = Alignment.Center,
        ) {
            PictureAndSign(kind, picture, colors.onSecondaryContainer)
            // Names are there before the pictures, and a damaged file never has one.
            if (picture == null) {
                Text(
                    shown(name),
                    Modifier.align(Alignment.BottomCenter).padding(6.dp).clearAndSetSemantics {},
                    color = colors.onSecondaryContainer,
                    textAlign = TextAlign.Center,
                    maxLines = 1,
                    overflow = TextOverflow.MiddleEllipsis,
                    style = MaterialTheme.typography.labelSmall,
                )
            }
        }
        if (use.isSelecting) Tick(isSelected, Modifier.padding(8.dp))
        // A frame, because the picture is everything else.
        if (isLooked) Box(Modifier.fillMaxSize().border(4.dp, colors.primary, shape))
        menu(row)
    }
}

@Composable
private fun Tick(isSelected: Boolean, modifier: Modifier) {
    val colors = MaterialTheme.colorScheme
    Box(
        modifier.size(26.dp).background(if (isSelected) colors.primary else Color.Black.copy(alpha = 0.6f), CircleShape)
            .border(2.dp, if (isSelected) colors.primary else Color.White, CircleShape),
        contentAlignment = Alignment.Center,
    ) {
        if (isSelected) Icon(painterResource(R.drawable.ic_check), contentDescription = null, Modifier.size(18.dp), tint = colors.onPrimary)
    }
}

@Composable
private fun FileRow(
    details: Details,
    row: Entry,
    folderName: String?,
    days: DateTimeFormatter,
    use: RowUse,
    isLooked: Boolean,
    onOpen: (Entry) -> Unit,
    onMenu: (Entry) -> Unit,
    menu: @Composable (Entry) -> Unit,
    changes: Changes?,
    isFirst: Boolean,
    isLast: Boolean,
) {
    val item = row.item
    val kind = remember(row) { kind(item, typeOf(item.name)) }
    val edge = with(LocalDensity.current) { 48.dp.roundToPx() }
    val picture = rememberPicture(details, row, kind, edge)
    var count by remember(row) { mutableStateOf(details.knownCount(row)) }
    LaunchedEffect(row) {
        if (kind == Kind.Folder && count == null) {
            delay(SETTLED)
            count = details.count(row)
        }
    }
    val colors = MaterialTheme.colorScheme
    val isSelected = use == RowUse.Selected
    val spring = MaterialTheme.motionScheme.fastSpatialSpec<Dp>()
    val top by animateDpAsState(if (isSelected || isLooked) SELECTED else if (isFirst) OUTER else INNER, spring, label = "top")
    val bottom by animateDpAsState(if (isSelected || isLooked) SELECTED else if (isLast) OUTER else INNER, spring, label = "bottom")
    val shape = RoundedCornerShape(top.coerceAtLeast(0.dp), top.coerceAtLeast(0.dp), bottom.coerceAtLeast(0.dp), bottom.coerceAtLeast(0.dp))
    Row(
        Modifier.fillMaxWidth().heightIn(min = 68.dp).clip(shape)
            .background(if (isSelected || isLooked) colors.primaryContainer else colors.surfaceBright).touch(row, use, shape, onOpen, onMenu, changes, isMenuOnHold = false)
            .semantics { if (isLooked) selected = true }
            .alpha(if (use == RowUse.Nothing) 0.5f else 1f).padding(start = 12.dp, end = 4.dp, top = 8.dp, bottom = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        // Hidden ones are paler, but not their names, which have to be easy to read.
        Box(Modifier.alpha(if (item.name.startsWith('.')) 0.6f else 1f)) {
            if (isSelected) Check() else Picture(kind, picture)
        }
        Column(Modifier.weight(1f)) {
            Text(
                shown(item.name),
                color = if (isSelected || isLooked) colors.onPrimaryContainer else colors.onSurface,
                fontWeight = FontWeight.Medium,
                maxLines = if (isLargeText()) 2 else 1,
                overflow = TextOverflow.Ellipsis,
                style = MaterialTheme.typography.bodyLarge,
            )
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
            Box {
                IconButton({ onMenu(row) }) {
                    Icon(painterResource(R.drawable.ic_more), stringResource(R.string.more, item.name))
                }
                menu(row)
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
    Box(Modifier.size(48.dp).background(colors.primary, CircleShape), contentAlignment = Alignment.Center) {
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
        Modifier.size(48.dp).clip(RoundedCornerShape(12.dp)).background(if (kind == Kind.Folder) colors.primaryContainer else colors.secondaryContainer),
        contentAlignment = Alignment.Center,
    ) {
        PictureAndSign(kind, picture, if (kind == Kind.Folder) colors.onPrimaryContainer else colors.onSecondaryContainer)
    }
}

/** The picture, or a sign for what it is. */
@Composable
private fun PictureAndSign(kind: Kind, picture: Bitmap?, tint: Color) {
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
            tint = if (picture != null) Color.White else tint,
        )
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
        Badge(icon)
        // Spoken, such as when a search has found nothing.
        Explanation(title, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, centered = true)
        if (body != null) Explanation(body, centered = true)
        if (action != null) TextButton(onAction) { Text(stringResource(action)) }
    }
}

@Composable
private fun SortDialog(order: SortOrder, onClose: () -> Unit, onChoose: (SortOrder) -> Unit) {
    ChoiceDialog(stringResource(R.string.sort), SortOrder.entries.map { it to stringResource(name(it)) }, order, onClose, onChoose)
}

@StringRes
private fun name(order: SortOrder): Int = when (order) {
    SortOrder.Name -> R.string.sort_name
    SortOrder.Newest -> R.string.sort_newest
    SortOrder.Largest -> R.string.sort_largest
}

private fun actionsOf(
    row: Entry,
    isFound: Boolean,
    changes: Changes?,
    onOpen: (Entry) -> Unit,
    onShow: (Place) -> Unit,
): List<MenuAction> = buildList {
    add(MenuAction(R.drawable.ic_open, R.string.open) { onOpen(row) })
    if (isFound) add(MenuAction(R.drawable.ic_folder_outline, R.string.show_in_folder) { onShow(row.folder) })
    if (changes != null) {
        add(MenuAction(R.drawable.ic_check, R.string.select) { changes.toggle(row) })
        addAll(changesOf(row, changes))
    }
}

private fun changesOf(row: Entry, changes: Changes): List<MenuAction> = listOf(
    MenuAction(R.drawable.ic_rename, R.string.rename) { changes.askForName(row) },
    MenuAction(R.drawable.ic_move, R.string.move) { changes.pickUp(Task.Move, listOf(row)) },
    MenuAction(R.drawable.ic_copy, R.string.copy) { changes.pickUp(Task.Copy, listOf(row)) },
    MenuAction(R.drawable.ic_delete, R.string.delete, isDangerous = true) { changes.askToDelete(listOf(row)) },
)

/** The same in a wide window, next to the file. */
@Composable
private fun RowDropdown(
    row: Entry,
    isFound: Boolean,
    changes: Changes?,
    onClose: () -> Unit,
    onOpen: (Entry) -> Unit,
    onShow: (Place) -> Unit,
) = DropdownMenu(expanded = true, onDismissRequest = onClose, shape = RoundedCornerShape(16.dp)) {
    for (item in actionsOf(row, isFound, changes, onOpen, onShow)) {
        val color = if (item.isDangerous) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface
        DropdownMenuItem(
            text = { Text(stringResource(item.text), color = color) },
            onClick = {
                onClose()
                item.act()
            },
            leadingIcon = { Icon(painterResource(item.icon), contentDescription = null, tint = color) },
        )
    }
}

/** The file that was tapped last, or what is selected. Only where there is room next to the folder. */
@Composable
private fun DetailsPage(files: FilesOnScreen, path: String?, changes: Changes?) {
    val browser = files.browser
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val rows = browser.listed.rows
    val looked = remember(rows, path) { if (path == null) null else rows.find { it.place.path == path } }
    val several = changes?.selected.orEmpty()
    val one = several.singleOrNull() ?: looked.takeIf { several.isEmpty() }
    val title = stringResource(R.string.details)
    var opening by remember { mutableStateOf<Job?>(null) }
    Column(
        Modifier.fillMaxSize().semantics { paneTitle = title }.verticalScroll(rememberScrollState())
            .windowInsetsPadding(ScaffoldDefaults.contentWindowInsets).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        if (one == null && several.isEmpty()) {
            Message(R.drawable.ic_document, stringResource(R.string.details_none))
            return@Column
        }
        if (one != null) {
            val kind = remember(one) { kind(one.item, typeOf(one.item.name)) }
            val colors = MaterialTheme.colorScheme
            BoxWithConstraints(
                Modifier.fillMaxWidth().aspectRatio(4f / 3f).clip(RoundedCornerShape(28.dp)).background(colors.secondaryContainer),
                contentAlignment = Alignment.Center,
            ) {
                PictureAndSign(kind, rememberPicture(files.details, one, kind, with(LocalDensity.current) { maxWidth.roundToPx() }), colors.onSecondaryContainer)
            }
        }
        Text(
            one?.let { shown(it.item.name) } ?: pluralStringResource(R.plurals.selected, several.size, several.size),
            Modifier.semantics { heading() },
            fontWeight = FontWeight.SemiBold,
            style = MaterialTheme.typography.titleLarge,
        )
        val isSelecting = several.isNotEmpty()
        if (one != null && !isSelecting) {
            Button(
                { if (opening?.isActive != true) opening = scope.launch { files.open(context, one)?.let { browser.event = it } } },
                Modifier.fillMaxWidth(),
            ) { Text(stringResource(R.string.open)) }
        }
        val days = rememberDays()
        val place = one?.folder
        Group(
            buildList {
                // How much is in a folder would take long to find out.
                val sizes = if (one != null) listOf(one.item.size) else several.map { it.item.size }
                if (null !in sizes) add { shapes -> Fact(shapes, R.drawable.ic_box, R.string.details_size, size(sizes.sumOf { it ?: 0uL })) }
                one?.item?.modified?.let { date ->
                    add { shapes -> Fact(shapes, R.drawable.ic_clock, R.string.details_date, days.format(Instant.ofEpochSecond(date))) }
                }
                if (place != null) {
                    add { shapes ->
                        val name = place.names.lastOrNull() ?: browser.storages?.find { it.id == place.storage }?.name.orEmpty()
                        Fact(shapes, R.drawable.ic_folder_outline, R.string.details_where, shown(name))
                    }
                }
            },
        )
        if (one != null && !isSelecting && changes != null && changes.clip == null) {
            Group(changesOf(one, changes).map { item -> { shapes -> MenuRow(item, shapes) {} } })
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Fact(shapes: ListItemShapes, @DrawableRes icon: Int, @StringRes title: Int, value: String) = SegmentedListItem(
    shapes,
    Modifier.semantics(mergeDescendants = true) {},
    leadingContent = { RowIcon(icon, Tint.Second) },
    overlineContent = { Text(stringResource(title), style = MaterialTheme.typography.bodyMedium) },
    colors = rowColors(),
) { RowTitle(value) }

private val WIDE_PLACES = 760.dp

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun RowMenu(
    row: Entry,
    details: Details,
    isFound: Boolean,
    changes: Changes?,
    onClose: () -> Unit,
    onOpen: (Entry) -> Unit,
    onShow: (Place) -> Unit,
) {
    val days = rememberDays()
    val items = actionsOf(row, isFound, changes, onOpen, onShow)
    val colors = MaterialTheme.colorScheme
    // Half open, the last row would lie in the area for gestures.
    val state = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded))
    // With its handle, it stays below the fold of a phone that stands half-folded.
    val most = LocalRoom.current.run { if (standing == null) Dp.Unspecified else height - standing.end - 48.dp }
    ModalBottomSheet(onClose, sheetState = state, containerColor = colors.surfaceContainer) {
        Column(Modifier.heightIn(max = most).fillMaxWidth().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 16.dp)) {
            Row(
                Modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, bottom = 16.dp),
                horizontalArrangement = Arrangement.spacedBy(16.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val kind = remember(row) { kind(row.item, typeOf(row.item.name)) }
                Picture(kind, rememberPicture(details, row, kind, with(LocalDensity.current) { 48.dp.roundToPx() }))
                Column(Modifier.weight(1f)) {
                    Text(shown(row.item.name), Modifier.semantics { heading() }, style = MaterialTheme.typography.titleMedium)
                    Text(
                        facts(row, days, remember(row) { details.knownCount(row) }),
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.onSurfaceVariant,
                    )
                }
            }
            Group(items.map { item -> { shapes -> MenuRow(item, shapes, onClose) } })
        }
    }
}

private class MenuAction(
    @DrawableRes val icon: Int,
    @StringRes val text: Int,
    val isDangerous: Boolean = false,
    val act: () -> Unit,
)

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun MenuRow(item: MenuAction, shapes: ListItemShapes, onClose: () -> Unit) {
    val color = if (item.isDangerous) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface
    SegmentedListItem(
        onClick = {
            onClose()
            item.act()
        },
        shapes,
        leadingContent = { Icon(painterResource(item.icon), contentDescription = null, tint = color) },
        colors = rowColors(),
    ) { RowTitle(stringResource(item.text), color) }
}
