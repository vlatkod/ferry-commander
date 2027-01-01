// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.runtime.setValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.getValue
import androidx.compose.foundation.layout.navigationBars
import android.app.Activity
import android.view.Gravity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.Measurable
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogWindowProvider
import androidx.window.layout.FoldingFeature
import androidx.window.layout.WindowInfoTracker

/**
 * A fold that divides the window.
 *
 * @param isStanding whether the phone stands half-folded, with one half above the other one.
 *   Otherwise the halves are next to each other
 * @param start from the top or from the left
 * @param end is the same as [start] if the screen has no gap there
 */
@Immutable
data class Fold(val isStanding: Boolean, val start: Dp, val end: Dp)

/** How much room the window has. The kind of device doesn't count, and large text needs more room. */
@Immutable
data class Room(val width: Dp, val height: Dp, val fold: Fold? = null, val textScale: Float = 1f) {
    private val isLow = height < 480.dp
    private val widthForText = width / textScale.coerceIn(1f, 1.5f)
    // A window can also have the fold near its edge. Less than this is no use to anybody.
    private fun Fold.hasRoom(all: Dp, before: Dp = 0.dp) = minOf(start, all - end) - before >= 240.dp
    val standing: Fold? = fold?.takeIf { it.isStanding && it.hasRoom(height) }

    /** A fold from top to bottom. */
    val book: Fold? = fold?.takeIf { !it.isStanding && it.hasRoom(width, before = if (isLow) 0.dp else RAIL) }

    /** The tabs are at the side, and not at the bottom. */
    val hasRail: Boolean = width >= 600.dp && !isLow && standing == null

    /** How many things are shown at the same time: places and folder, or also the details of a file. */
    val areas: Int = when {
        standing != null || book != null -> 2
        widthForText < 840.dp -> 1
        widthForText < 1200.dp -> 2
        else -> 3
    }

    /** Where there is room for a menu next to what it is about. */
    val isWide: Boolean = width >= 600.dp
}

/** The window. */
val LocalRoom = compositionLocalOf { Room(400.dp, 800.dp) }

/** What a page has of the window: all of it, or one of several areas. */
val LocalArea = compositionLocalOf { Room(400.dp, 800.dp) }

/** How much of the window is before the page, for the tabs at the side. */
val LocalStart = compositionLocalOf { 0.dp }

/** Whether the emblem is already on the other half. */
val LocalHasEmblem = compositionLocalOf { false }

/** How much of the window is used below a page that has it for itself. */
val LocalBelow = compositionLocalOf { 0.dp }

/** What is always on the screen, such as how the Mac is. With two areas, it has its place in one of them. */
val LocalBar = compositionLocalOf<(@Composable () -> Unit)?> { null }

/** The fold of the phone, as long as it divides the window of the app. */
@Composable
fun rememberFold(activity: Activity): Fold? {
    val density = LocalDensity.current
    val feature = produceState<FoldingFeature?>(null, activity) {
        WindowInfoTracker.getOrCreate(activity).windowLayoutInfo(activity).collect { info ->
            value = info.displayFeatures.filterIsInstance<FoldingFeature>().firstOrNull()
        }
    }.value ?: return null
    val isAcross = feature.orientation == FoldingFeature.Orientation.HORIZONTAL
    // A screen that lies flat has no upper and lower half.
    if (isAcross && feature.state != FoldingFeature.State.HALF_OPENED && !feature.isSeparating) return null
    return with(density) {
        if (isAcross) {
            Fold(isStanding = true, feature.bounds.top.toDp(), feature.bounds.bottom.toDp())
        } else {
            Fold(isStanding = false, feature.bounds.left.toDp(), feature.bounds.right.toDp())
        }
    }
}

/** How wide the tabs at the side are, with what the system needs there. */
@Composable
internal fun railWidth(): Dp =
    RAIL + WindowInsets.safeDrawing.only(WindowInsetsSides.Start).asPaddingValues().calculateStartPadding(LocalLayoutDirection.current)

internal val RAIL = 80.dp

/** How much of the page is before the fold, and how wide the gap is. */
@Composable
private fun halves(room: Room, fold: Fold): Pair<Dp, Dp> {
    val before = if (LocalLayoutDirection.current == LayoutDirection.Rtl) room.width - fold.end else fold.start
    return before - LocalStart.current to fold.end - fold.start
}

/** A part of the window. What is inside judges by it, and not by the whole window. */
@Composable
private fun Area(modifier: Modifier, content: @Composable () -> Unit) = BoxWithConstraints(modifier.fillMaxSize()) {
    CompositionLocalProvider(LocalArea provides Room(maxWidth, maxHeight), content)
}

/**
 * Two things at the same time. They are next to each other, and meet at the fold if there is one. On a
 * phone that stands half-folded, [main] is above the fold and [side] below it, where it is easy to tap.
 * Without room for that, there is only [main]. It is the same one, and keeps what it remembers.
 *
 * @param side where to go
 * @param main what is there
 * @param more details about it, if there is room for a third one
 */
@Composable
fun Areas(side: @Composable () -> Unit, main: @Composable () -> Unit, more: (@Composable () -> Unit)? = null) {
    val room = LocalRoom.current
    val colors = MaterialTheme.colorScheme
    val standing = room.standing
    val isSplit = room.areas > 1
    val hasMore = room.areas > 2 && more != null
    val (half, gap) = room.book?.let { halves(room, it) } ?: ((if (hasMore) 340.dp else 400.dp) to 0.dp)
    val insets = WindowInsets.safeDrawing
    val sides = @Composable {
        if (isSplit) {
            // The page is brighter than what is around it.
            MaterialTheme(remember(colors) { colors.copy(background = colors.surfaceContainerHigh, surface = colors.surfaceContainerHigh) }) {
                Area(Modifier.consumeWindowInsets(insets.only(if (standing == null) WindowInsetsSides.End else WindowInsetsSides.Top))) {
                    Column {
                        val bar = LocalBar.current
                        Box(Modifier.weight(1f).aboveBar(bar != null)) { side() }
                        bar?.invoke()
                    }
                }
            }
        }
    }
    val mains = @Composable {
        val modifier = when {
            !isSplit -> Modifier
            standing != null ->
                Modifier.clip(RoundedCornerShape(bottomStart = ROUND, bottomEnd = ROUND)).consumeWindowInsets(insets.only(WindowInsetsSides.Bottom))
            else ->
                Modifier.clip(RoundedCornerShape(topStart = ROUND))
                    .consumeWindowInsets(insets.only(if (hasMore) WindowInsetsSides.Horizontal else WindowInsetsSides.Start))
        }
        Area(modifier.background(colors.background), main)
    }
    val mores = @Composable {
        if (hasMore) Area(Modifier.background(colors.background).consumeWindowInsets(insets.only(WindowInsetsSides.Start))) { more() }
    }
    Layout(
        listOf(sides, mains, mores),
        if (isSplit) Modifier.fillMaxSize().background(colors.surfaceContainerHigh) else Modifier.fillMaxSize(),
    ) { (sideParts, mainParts, moreParts), constraints ->
        val width = constraints.maxWidth
        val height = constraints.maxHeight
        fun place(parts: List<Measurable>, at: IntRect) = parts.map { it.measure(Constraints.fixed(at.width.coerceAtLeast(0), at.height.coerceAtLeast(0))) to at.topLeft }
        val placed = when {
            !isSplit -> place(mainParts, IntRect(0, 0, width, height))
            standing != null ->
                place(mainParts, IntRect(0, 0, width, standing.start.roundToPx())) + place(sideParts, IntRect(0, standing.end.roundToPx(), width, height))
            else -> {
                val start = (half + gap).roundToPx()
                val end = if (hasMore) width - 340.dp.roundToPx() else width
                place(sideParts, IntRect(0, 0, half.roundToPx(), height)) +
                    // The line between the last two is what is behind them.
                    place(mainParts, IntRect(start, 0, if (hasMore) end - 1.dp.roundToPx() else end, height)) +
                    place(moreParts, IntRect(end, 0, width, height))
            }
        }
        layout(width, height) { for ((part, at) in placed) part.placeRelative(at) }
    }
}

/**
 * A page that is alone in the window. With a fold from top to bottom, it has one half, so that no text
 * lies across the fold. A [Step] on a phone that stands half-folded divides itself.
 */
@Composable
fun Alone(content: @Composable () -> Unit) {
    val room = LocalRoom.current
    val book = room.book
    Row(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
        val insets = if (book == null) WindowInsets(0) else WindowInsets.safeDrawing.only(WindowInsetsSides.End)
        Column((if (book == null) Modifier.weight(1f) else Modifier.width(halves(room, book).first)).fillMaxHeight().consumeWindowInsets(insets)) {
            val bar = LocalBar.current
            var below by remember { mutableStateOf(0.dp) }
            BoxWithConstraints(Modifier.weight(1f).aboveBar(bar != null)) {
                // Without a fold next to it, it has the whole window.
                val area = if (book == null) room else Room(maxWidth, maxHeight)
                CompositionLocalProvider(
                    LocalArea provides area,
                    LocalHasEmblem provides (book != null),
                    LocalBelow provides if (bar == null) 0.dp else below,
                    content = content,
                )
            }
            val density = LocalDensity.current
            if (bar != null) Box(Modifier.onSizeChanged { below = with(density) { it.height.toDp() } }) { bar() }
        }
        if (book != null) {
            Spacer(Modifier.width(book.end - book.start))
            Box(Modifier.weight(1f).fillMaxHeight(), contentAlignment = Alignment.Center) { Emblem() }
        }
    }
}

/** A bar below keeps clear of the system itself. */
@Composable
private fun Modifier.aboveBar(hasBar: Boolean) =
    if (hasBar) consumeWindowInsets(WindowInsets.navigationBars.only(WindowInsetsSides.Bottom)) else this

private val ROUND = 28.dp

/**
 * A question above everything else. In a wide window it stays narrow, and it never lies across a fold.
 *
 * @param isTyped whether the keyboard opens, which needs the lower half for itself
 */
@Composable
fun Question(
    onDismissRequest: () -> Unit,
    confirmButton: @Composable () -> Unit,
    title: @Composable () -> Unit,
    text: @Composable () -> Unit,
    dismissButton: (@Composable () -> Unit)? = null,
    isTyped: Boolean = false,
) {
    val room = LocalRoom.current
    val system = WindowInsets.safeDrawing.asPaddingValues()
    val book = room.book
    val standing = room.standing
    val most = when {
        book != null -> Modifier.widthIn(max = (minOf(book.start, room.width - book.end) - 32.dp).coerceAtMost(400.dp))
        standing != null -> {
            val half = if (isTyped) standing.start - system.calculateTopPadding() else room.height - standing.end - system.calculateBottomPadding()
            Modifier.widthIn(max = 400.dp).heightIn(max = half - 32.dp)
        }
        else -> Modifier.widthIn(max = if (room.isWide) 400.dp else 560.dp)
    }
    AlertDialog(
        onDismissRequest,
        confirmButton,
        most,
        dismissButton,
        title = {
            InOneHalf(room, isTyped)
            title()
        },
        text = text,
    )
}

/** How far a dialog is from the middle of the window, where Android puts it. */
internal fun Room.shift(isTyped: Boolean, isToLeft: Boolean): DpOffset = when {
    // The half at the end of the line.
    book != null -> DpOffset(if (isToLeft) -(width - book.start) / 2 else book.end / 2, 0.dp)
    standing != null -> DpOffset(0.dp, if (isTyped) -(height - standing.start) / 2 else standing.end / 2)
    else -> DpOffset.Zero
}

/** Moves the dialog around it. */
@Composable
private fun InOneHalf(room: Room, isTyped: Boolean) {
    val window = (LocalView.current.parent as? DialogWindowProvider)?.window ?: return
    val density = LocalDensity.current
    val isToLeft = LocalLayoutDirection.current == LayoutDirection.Rtl
    SideEffect {
        val at = with(density) { room.shift(isTyped, isToLeft).run { IntOffset(x.roundToPx(), y.roundToPx()) } }
        val now = window.attributes
        if (now.x != at.x || now.y != at.y) {
            window.attributes = now.apply {
                gravity = Gravity.CENTER
                x = at.x
                y = at.y
            }
        }
    }
}
