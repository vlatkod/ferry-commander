// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import android.view.View
import androidx.compose.foundation.border
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.input.pointer.isCtrlPressed
import androidx.compose.ui.input.pointer.isSecondaryPressed
import androidx.compose.ui.input.pointer.isShiftPressed
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp

/** What a key does with the files. Arrows, Enter and Tab do the same as everywhere in Android. */
enum class FileKey { SelectAll, Copy, Cut, Paste, Delete, Rename, Search, Menu }

/** Only these keys alone, or with Ctrl alone. Whoever holds another one too wants something else. */
internal fun fileKey(event: KeyEvent): FileKey? {
    // A key that is held down must not do it again and again.
    if (event.type != KeyEventType.KeyDown || event.nativeKeyEvent.repeatCount > 0) return null
    if (event.isAltPressed || event.isMetaPressed) return null
    if (event.isShiftPressed) return FileKey.Menu.takeIf { event.key == Key.F10 && !event.isCtrlPressed }
    return if (event.isCtrlPressed) {
        when (event.key) {
            Key.A -> FileKey.SelectAll
            Key.C -> FileKey.Copy
            Key.X -> FileKey.Cut
            Key.V -> FileKey.Paste
            Key.F -> FileKey.Search
            else -> null
        }
    } else {
        when (event.key) {
            Key.Delete -> FileKey.Delete
            Key.F2 -> FileKey.Rename
            Key.Menu -> FileKey.Menu
            else -> null
        }
    }
}

/** What the keys are about: the row with the focus, unless something is selected. */
class FileKeys(private val browser: Browser, private val changes: Changes) {
    /** The row with the focus. */
    var row: Entry? = null
        private set

    /** While something is being typed, no key does anything to the files. */
    var isTyping = false

    /** Opens the menu of a row. Each folder has its own. */
    var onMenu: ((Entry) -> Unit)? = null

    /** Opens a file where a tap only shows what it is. */
    var onOpen: ((Entry) -> Unit)? = null

    /** The row that gets the focus as soon as it is there. */
    var next by mutableStateOf<Place?>(null)

    // It loses the focus a moment before it leaves the list.
    private var last: Place? = null
    private var before = emptyList<Entry>()

    fun focused(row: Entry) {
        this.row = row
        last = row.place
        next = null
    }

    /** Nobody was there, or is there any more. */
    fun forget() {
        last = null
    }

    fun left(row: Entry) {
        if (this.row?.place == row.place) this.row = null
    }

    /** If the row with the focus has gone, the one in its place gets it. Or it has another name now. */
    fun listed(rows: List<Entry>) {
        val at = before.indexOfFirst { it.place == last }
        if (at >= 0 && rows.isNotEmpty() && rows.none { it.place == last }) {
            next = changes.renamed?.takeIf { it.first == last }?.second ?: rows[at.coerceAtMost(rows.lastIndex)].place
        }
        before = rows
    }

    /** Somebody has opened another folder with a key, and goes on from there. */
    fun moved(from: Place, to: Place, rows: List<Entry>) {
        val isAbove = from.storage == to.storage && from.names.size > to.names.size && from.names.take(to.names.size) == to.names
        next = if (isAbove) to.child(from.names[to.names.size]) else rows.firstOrNull()?.place
    }

    /** Does what the key is for. Returns whether there was anything to do. */
    fun press(key: FileKey, canChange: Boolean): Boolean {
        if (isTyping || browser.place == null || changes.naming != null || changes.toDelete != null) return false
        if (key == FileKey.Search) {
            if (browser.query != null || changes.isSelecting) return false
            browser.startSearch()
            return true
        }
        if (key == FileKey.Menu) {
            if (changes.isSelecting || changes.clip != null) return false
            val row = here() ?: return false
            onMenu?.invoke(row) ?: return false
            return true
        }
        if (!canChange) return false
        // While something is picked up, it can only be put down.
        if (changes.clip != null) {
            if (key != FileKey.Paste) return false
            changes.putDown()
            return true
        }
        if (key == FileKey.SelectAll) return changes.selectAll()
        val rows = changes.selected.ifEmpty { listOfNotNull(here()) }
        if (rows.isEmpty()) return false
        when (key) {
            FileKey.Copy -> changes.pickUp(Task.Copy, rows)
            FileKey.Cut -> changes.pickUp(Task.Move, rows)
            FileKey.Delete -> changes.askToDelete(rows)
            FileKey.Rename -> changes.askForName(rows.singleOrNull() ?: return false)
            else -> return false
        }
        return true
    }

    /** It has to be in the list still, or a key would do something to what nobody sees. */
    private fun here() = row?.takeIf { row -> browser.listed.rows.any { it.place == row.place } }
}

val LocalFileKeys = compositionLocalOf<FileKeys?> { null }

/** Esc goes back, as far as there is a way back. It never closes the app. Android itself does this only with some keyboards. */
@Composable
fun EscGoesBack() {
    val view = LocalView.current
    val dispatcher = LocalOnBackPressedDispatcherOwner.current?.onBackPressedDispatcher ?: return
    DisposableEffect(view, dispatcher) {
        val listener = View.OnUnhandledKeyEventListener { _, event ->
            val isEsc = event.keyCode == android.view.KeyEvent.KEYCODE_ESCAPE && event.hasNoModifiers() && dispatcher.hasEnabledCallbacks()
            if (isEsc && event.action == android.view.KeyEvent.ACTION_DOWN && event.repeatCount == 0) dispatcher.onBackPressed()
            isEsc
        }
        view.addOnUnhandledKeyEventListener(listener)
        onDispose { view.removeOnUnhandledKeyEventListener(listener) }
    }
}

/** Listens as long as the files are open. Fields, menus and dialogs come first, and keep what they use. */
@Composable
fun ListenForKeys(keys: FileKeys, browser: Browser, isOpen: Boolean, canChange: Boolean) {
    val view = LocalView.current
    val mayChange by rememberUpdatedState(canChange)
    DisposableEffect(view, keys, isOpen) {
        val listener = View.OnUnhandledKeyEventListener { _, event -> fileKey(KeyEvent(event))?.let { keys.press(it, mayChange) } == true }
        if (isOpen) view.addOnUnhandledKeyEventListener(listener)
        onDispose { view.removeOnUnhandledKeyEventListener(listener) }
    }
    val mode = LocalInputModeManager.current
    val rows = browser.listed.rows
    val place = browser.place
    val last = remember(keys) { arrayOfNulls<Place>(1) }
    LaunchedEffect(keys, place, rows) {
        val from = last[0]
        if (from != null && place != null && from != place) {
            // The rows come a moment after the folder.
            if (rows.isEmpty()) return@LaunchedEffect
            keys.forget()
            if (mode.inputMode == InputMode.Keyboard && !keys.isTyping) keys.moved(from, place, rows)
        }
        last[0] = place
        if (mode.inputMode != InputMode.Keyboard || keys.isTyping) keys.forget()
        keys.listed(rows)
    }
}

/**
 * What a keyboard and a mouse do with a row, besides what everything that can be tapped does.
 *
 * @param onSelect selects the row, or doesn't any more
 * @param onSelectTo selects all rows from the last selected one to this one
 */
@Composable
internal fun Modifier.keysAndMouse(
    row: Entry,
    shape: Shape,
    color: Color,
    onSelect: (() -> Unit)?,
    onSelectTo: (() -> Unit)?,
    onMenu: (() -> Unit)?,
): Modifier {
    val keys = LocalFileKeys.current
    val requester = remember { FocusRequester() }
    var hasRing by remember { mutableStateOf(false) }
    val select by rememberUpdatedState(onSelect)
    val selectTo by rememberUpdatedState(onSelectTo)
    val menu by rememberUpdatedState(onMenu)
    val isOpen = LocalIsOpen.current
    val isNext = isOpen && keys?.next == row.place
    LaunchedEffect(isNext) { if (isNext) requester.requestFocus() }
    DisposableEffect(keys, row) { onDispose { keys?.left(row) } }
    return focusRequester(requester)
        .onFocusChanged {
            hasRing = it.isFocused
            if (it.hasFocus) keys?.focused(row) else keys?.left(row)
        }
        .then(if (hasRing) Modifier.border(3.dp, color, shape) else Modifier)
        .onPreviewKeyEvent { event ->
            // Also where nothing can be selected. Otherwise it would open the file, as Enter does.
            val isSpace = hasRing && event.key == Key.Spacebar
            val open = keys?.onOpen?.takeIf { hasRing && menu != null && !row.item.isFolder && (event.key == Key.Enter || event.key == Key.NumPadEnter) }
            if (event.type == KeyEventType.KeyDown && event.nativeKeyEvent.repeatCount == 0) {
                if (isSpace) select?.invoke()
                open?.invoke(row)
            }
            isSpace || open != null
        }
        .pointerInput(Unit) {
            awaitPointerEventScope {
                while (true) {
                    val event = awaitPointerEvent(PointerEventPass.Initial)
                    if (event.type != PointerEventType.Press || event.changes.first().type != PointerType.Mouse) continue
                    val action = when {
                        event.buttons.isSecondaryPressed -> menu ?: {}
                        event.keyboardModifiers.isShiftPressed -> selectTo
                        event.keyboardModifiers.isCtrlPressed -> select
                        else -> null
                    } ?: continue
                    // So that it isn't a tap too.
                    event.changes.forEach { it.consume() }
                    action()
                }
            }
        }
}
