// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import freight.commander.R

/** Lines of text get hard to read on tablets if they are longer. */
private val Widest = 560.dp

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

/**
 * One thing to read, and what to do next below it. The text scrolls if it is long.
 *
 * @param name what a screen reader says when the page appears or its meaning changes
 */
@Composable
fun Step(
    name: String,
    topBar: @Composable () -> Unit,
    actions: @Composable ColumnScope.() -> Unit,
    modifier: Modifier = Modifier,
    centered: Boolean = false,
    snackbar: SnackbarHostState? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val density = LocalDensity.current
    val height = with(density) { LocalWindowInfo.current.containerSize.height.toDp() }
    val isLow = height / density.fontScale < LowestWithButtons
    Scaffold(
        modifier.semantics { paneTitle = name },
        topBar = topBar,
        snackbarHost = { if (snackbar != null) SnackbarHost(snackbar) },
        bottomBar = {
            if (!isLow) {
                Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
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
                horizontalAlignment = if (centered) Alignment.CenterHorizontally else Alignment.Start,
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                content()
                if (isLow) actions()
            }
        }
    }
}

@Composable
fun Title(text: String, centered: Boolean = false) {
    Text(
        text,
        Modifier.semantics { heading() },
        style = MaterialTheme.typography.headlineMedium,
        textAlign = if (centered) TextAlign.Center else TextAlign.Start,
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
@Composable
fun Badge(@DrawableRes icon: Int, isWarning: Boolean = false) {
    val colors = MaterialTheme.colorScheme
    Box(
        Modifier.size(64.dp).background(if (isWarning) colors.tertiaryContainer else colors.primaryContainer, CircleShape),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            painterResource(icon),
            contentDescription = null,
            Modifier.size(32.dp),
            tint = if (isWarning) colors.onTertiaryContainer else colors.onPrimaryContainer,
        )
    }
}

/** Above the pages of the tabs. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TabTopBar(title: String, onSettings: () -> Unit) {
    TopAppBar(
        title = { Text(title, Modifier.semantics { heading() }) },
        actions = {
            IconButton(onSettings) { Icon(painterResource(R.drawable.ic_settings), stringResource(R.string.settings)) }
        },
    )
}

/** Lets the person choose one of a few things, with a tap. */
@Composable
fun <T> ChoiceDialog(title: String, choices: List<Pair<T, String>>, chosen: T, onClose: () -> Unit, onChoose: (T) -> Unit) {
    AlertDialog(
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

/** Something to know about the whole screen, with a way to change it. */
@Composable
fun Note(@DrawableRes icon: Int, text: String, @StringRes action: Int, onAction: () -> Unit) {
    val isLarge = isLargeText()
    Column(
        Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceContainerHigh, RoundedCornerShape(16.dp))
            .padding(start = 16.dp, end = if (isLarge) 16.dp else 4.dp, top = 4.dp, bottom = 4.dp),
        horizontalAlignment = Alignment.End,
    ) {
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(painterResource(icon), contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(text, Modifier.weight(1f).padding(vertical = 8.dp), style = MaterialTheme.typography.bodyMedium)
            if (!isLarge) TextButton(onClick = onAction) { Text(stringResource(action)) }
        }
        if (isLarge) TextButton(onClick = onAction) { Text(stringResource(action)) }
    }
}
