// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.ime
import androidx.compose.material3.TopAppBar
import android.animation.ValueAnimator
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.LargeFlexibleTopAppBar
import androidx.compose.material3.ListItemColors
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.ListItemShapes
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.TopAppBarScrollBehavior
import androidx.compose.material3.toShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import freight.commander.R

/** Lines of text get hard to read on tablets if they are longer. */
private val Widest = 560.dp

private val WidestPhone = 480.dp
private val NarrowestPhone = 360.dp

/** On a lower screen, buttons that always stay would leave no room for the text above them. */
private val LowestWithButtons = 480.dp

/**
 * A name of a file, folder or device next to text in the language of the app. Without this, a name
 * such as "photo (1).jpg" would get another order between Arabic texts, and an Arabic name with a
 * number everywhere else.
 */
@Composable
fun shown(name: String): String =
    if (LocalLayoutDirection.current == LayoutDirection.Rtl || name.any(::isRightToLeft)) "\u2068$name\u2069" else name

private fun isRightToLeft(letter: Char): Boolean = when (letter.directionality) {
    CharDirectionality.RIGHT_TO_LEFT, CharDirectionality.RIGHT_TO_LEFT_ARABIC -> true
    else -> false
}

/** For a name that is being typed. Its first letter says in which direction it runs. */
@Composable
fun typedStyle(): TextStyle = LocalTextStyle.current.copy(textDirection = TextDirection.ContentOrLtr)

/** Whether the text is so large that things next to each other get too narrow. */
@Composable
fun isLargeText(): Boolean = LocalDensity.current.fontScale >= 1.5f

/** Whether there is little room from top to bottom, also because the text is large. */
@Composable
fun isLowWindow(): Boolean {
    val area = LocalArea.current
    return (area.standing?.start ?: area.height) / LocalDensity.current.fontScale < LowestWithButtons
}

/** How wide the page is for its text. Large text needs more of it. */
@Composable
private fun roomForText(): Dp = LocalArea.current.width / LocalDensity.current.fontScale

/** Whether a sentence and two buttons fit next to each other. */
@Composable
fun isWideWindow(): Boolean = roomForText() >= WidestPhone

/** Whether only the text fits, and nothing that is there for the look or floats above it. */
@Composable
fun isNarrowWindow(): Boolean = roomForText() < NarrowestPhone

/**
 * One thing to read, and what to do next below it. The text scrolls if it is long.
 *
 * @param name what a screen reader says when the page appears or its meaning changes
 * @param isTab whether the name also stands above the page, in large letters
 * @param below how much of the window is used by something below this page
 * @param centered whether the text stands in the middle of the height, because there is little of it
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Step(
    name: String,
    actions: @Composable ColumnScope.() -> Unit,
    modifier: Modifier = Modifier,
    topBar: @Composable () -> Unit = {},
    isTab: Boolean = false,
    centered: Boolean = false,
    snackbar: SnackbarHostState? = null,
    below: Dp = 0.dp,
    content: @Composable ColumnScope.() -> Unit,
) {
    val standing = LocalArea.current.standing
    val isLow = isLowWindow() && standing == null
    val scrolling = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    Scaffold(
        modifier.then(if (isTab) Modifier.nestedScroll(scrolling.nestedScrollConnection) else Modifier).semantics { paneTitle = name },
        topBar = { if (isTab && standing == null) LargeBar(name, scrolling) else topBar() },
        snackbarHost = { if (snackbar != null) Messages(snackbar) },
        bottomBar = {
            if (!isLow) {
                // What there is to tap has the lower half for itself, or what the keyboard leaves of it.
                val keyboard = WindowInsets.ime.asPaddingValues().calculateBottomPadding()
                val half = if (standing == null) 0.dp else LocalArea.current.height - standing.end - below - LocalBelow.current - keyboard
                Box(
                    Modifier.fillMaxWidth().heightIn(min = half.coerceAtLeast(0.dp)),
                    contentAlignment = if (standing == null) Alignment.Center else Alignment.TopCenter,
                ) {
                    Column(
                        Modifier.widthIn(max = Widest).fillMaxWidth().navigationBarsPadding()
                            .padding(horizontal = 24.dp, vertical = 16.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                        content = actions,
                    )
                }
            }
        },
    ) { insets ->
        Box(
            Modifier.fillMaxSize().padding(insets),
            contentAlignment = if (centered) Alignment.Center else Alignment.TopCenter,
        ) {
            Column(
                Modifier.widthIn(max = Widest).fillMaxWidth().verticalScroll(rememberScrollState())
                    .padding(horizontal = 24.dp, vertical = 16.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                content()
                if (isLow) actions()
            }
        }
    }
}

/** What a page is about. With large text, long words would no longer fit in large letters. */
@Composable
fun Title(text: String, isLarge: Boolean = false) {
    Text(
        text,
        Modifier.semantics { heading() },
        fontWeight = FontWeight.SemiBold,
        style = MaterialTheme.typography.run { if (isLarge && !isLargeText()) displaySmall else headlineMedium },
    )
}

@Composable
fun Explanation(text: String, modifier: Modifier = Modifier, centered: Boolean = false) {
    Text(
        text,
        modifier,
        style = MaterialTheme.typography.bodyLarge,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        textAlign = if (centered) TextAlign.Center else TextAlign.Start,
    )
}

/** The icon that says what a page is about. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun Badge(
    @DrawableRes icon: Int,
    isWarning: Boolean = false,
    size: Dp = 96.dp,
    back: Color = MaterialTheme.colorScheme.run { if (isWarning) tertiaryContainer else primaryContainer },
    front: Color = MaterialTheme.colorScheme.run { if (isWarning) onTertiaryContainer else onPrimaryContainer },
) {
    Box(Modifier.size(size).background(back, MaterialShapes.Cookie12Sided.toShape()), contentAlignment = Alignment.Center) {
        Icon(painterResource(icon), contentDescription = null, Modifier.size(size * 0.45f), tint = front)
    }
}

/** One of several things on a page that explains something, with a sign or a number in front. */
@Composable
fun Point(text: String, back: Color, shape: Shape, sign: @Composable () -> Unit) {
    Row(
        Modifier.semantics(mergeDescendants = true) {},
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.sizeIn(minWidth = 32.dp, minHeight = 32.dp).background(back, shape), contentAlignment = Alignment.Center) { sign() }
        Text(text, style = MaterialTheme.typography.bodyLarge)
    }
}

/** Shows that something takes a while, and that nobody has to do anything here. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun Loading() {
    val waiting = stringResource(R.string.waiting)
    val modifier = Modifier.size(48.dp).semantics { contentDescription = waiting }
    if (ValueAnimator.areAnimatorsEnabled()) {
        LoadingIndicator(modifier, MaterialTheme.colorScheme.tertiary)
    } else {
        // That one would still jump from shape to shape.
        Box(modifier.padding(5.dp).background(MaterialTheme.colorScheme.tertiary, MaterialShapes.Cookie9Sided.toShape()))
    }
}

/**
 * The name of a page in large letters, which goes up into the bar when the page is scrolled. With little
 * room from top to bottom, it is there from the start.
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun LargeBar(title: String, scrolling: TopAppBarScrollBehavior) {
    val text = @Composable { Text(title, Modifier.semantics { heading() }, fontWeight = FontWeight.SemiBold) }
    val colors = TopAppBarDefaults.topAppBarColors(scrolledContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh)
    if (isLowWindow()) TopAppBar(text, colors = colors, scrollBehavior = scrolling) else LargeFlexibleTopAppBar(text, colors = colors, scrollBehavior = scrolling)
}

/**
 * The page of a tab, in one column that scrolls.
 *
 * @param messages whether they appear here. Of two pages at the same time, only one has them
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TabPage(
    title: String,
    snackbar: SnackbarHostState,
    bottomBar: @Composable () -> Unit = {},
    button: (@Composable () -> Unit)? = null,
    messages: Boolean = true,
    content: @Composable ColumnScope.() -> Unit,
) {
    val scrolling = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    Scaffold(
        Modifier.nestedScroll(scrolling.nestedScrollConnection).semantics { paneTitle = title },
        topBar = { LargeBar(title, scrolling) },
        bottomBar = bottomBar,
        snackbarHost = { if (messages) Messages(snackbar) },
        floatingActionButton = { button?.invoke() },
    ) { insets ->
        // Next to another area, it begins where its title does.
        val alignment = if (LocalRoom.current.run { areas > 1 && standing == null }) Alignment.TopStart else Alignment.TopCenter
        Box(Modifier.fillMaxSize().padding(insets), contentAlignment = alignment) {
            Column(
                Modifier.widthIn(max = Widest).fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp)
                    // Nothing stays below the button that floats there.
                    .padding(bottom = if (button == null) 24.dp else 96.dp),
                content = content,
            )
        }
    }
}

/** Where short messages appear. Only the open page shows them, so that nobody hears them twice. */
@Composable
fun Messages(snackbar: SnackbarHostState) {
    if (LocalIsOpen.current) SnackbarHost(snackbar)
}

/** What the circle behind an icon looks like. */
enum class Tint { First, Second, Third, Problem, Full }

/** The icon at the start of a row. */
@Composable
fun RowIcon(@DrawableRes icon: Int, tint: Tint = Tint.First) {
    val colors = MaterialTheme.colorScheme
    val (back, front) = when (tint) {
        Tint.First -> colors.primaryContainer to colors.onPrimaryContainer
        Tint.Second -> colors.secondaryContainer to colors.onSecondaryContainer
        Tint.Third -> colors.tertiaryContainer to colors.onTertiaryContainer
        Tint.Problem -> colors.errorContainer to colors.onErrorContainer
        Tint.Full -> colors.primary to colors.onPrimary
    }
    Box(Modifier.size(40.dp).background(back, CircleShape), contentAlignment = Alignment.Center) {
        Icon(painterResource(icon), contentDescription = null, Modifier.size(22.dp), tint = front)
    }
}

/** Rows that belong together, with round ends. Each one gets the shapes that fit to its place. */
@Composable
fun Group(rows: List<@Composable (ListItemShapes) -> Unit>) {
    Column(verticalArrangement = Arrangement.spacedBy(ListItemDefaults.SegmentedGap)) {
        rows.forEachIndexed { index, row -> row(ListItemDefaults.segmentedShapes(index, rows.size)) }
    }
}

/** What a row is about. */
@Composable
fun RowTitle(text: String, color: Color = Color.Unspecified) = Text(text, color = color, fontWeight = FontWeight.Medium)

/** A row stands out from the page, and doesn't change its colour if it can't be used. */
@Composable
fun rowColors(): ListItemColors = MaterialTheme.colorScheme.surfaceBright.let { card ->
    ListItemDefaults.segmentedColors(containerColor = card, disabledContainerColor = card)
}

/** Lets the person choose one of a few things, with a tap. */
@Composable
fun <T> ChoiceDialog(title: String, choices: List<Pair<T, String>>, chosen: T, onClose: () -> Unit, onChoose: (T) -> Unit) {
    Question(
        onDismissRequest = onClose,
        confirmButton = { TextButton(onClose) { Text(stringResource(R.string.close)) } },
        title = { Text(title) },
        text = {
            Column(Modifier.selectableGroup().verticalScroll(rememberScrollState())) {
                for ((one, name) in choices) {
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 48.dp).selectable(one == chosen, role = Role.RadioButton) { onChoose(one) },
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(one == chosen, onClick = null)
                        Text(name, style = MaterialTheme.typography.bodyLarge)
                    }
                }
            }
        },
    )
}

/** Something to know about the whole page, with a way to change it. */
@Composable
fun Note(@DrawableRes icon: Int, text: String, @StringRes action: Int, onAction: () -> Unit) {
    val isLarge = isLargeText()
    val front = MaterialTheme.colorScheme.onTertiaryContainer
    val change = @Composable {
        TextButton(onAction, colors = ButtonDefaults.textButtonColors(contentColor = front)) {
            Text(stringResource(action), textDecoration = TextDecoration.Underline)
        }
    }
    Column(
        Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.tertiaryContainer, RoundedCornerShape(20.dp))
            .padding(start = 16.dp, end = if (isLarge) 16.dp else 4.dp, top = 4.dp, bottom = 4.dp),
        horizontalAlignment = Alignment.End,
    ) {
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(painterResource(icon), contentDescription = null, tint = front)
            Text(text, Modifier.weight(1f).padding(vertical = 8.dp), color = front, style = MaterialTheme.typography.bodyMedium)
            if (!isLarge) change()
        }
        if (isLarge) change()
    }
}
