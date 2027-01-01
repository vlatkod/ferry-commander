// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.runtime.State
import androidx.compose.runtime.produceState
import androidx.annotation.DrawableRes
import androidx.annotation.PluralsRes
import androidx.annotation.StringRes
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.MutableTransitionState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.slideInVertically
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.keepScreenOn
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import freight.commander.R
import freight.core.ChangeProblem
import freight.core.FileProblem
import freight.core.NameProblem
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** Instead of the title, while something is selected. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SelectionBar(changes: Changes, count: Int) {
    TopAppBar(
        colors = TopAppBarDefaults.topAppBarColors(containerColor = Color.Transparent),
        title = {
            Text(
                pluralStringResource(R.plurals.selected, count, count),
                Modifier.semantics { liveRegion = LiveRegionMode.Polite },
            )
        },
        navigationIcon = {
            IconButton(changes::endSelection) { Icon(painterResource(R.drawable.ic_close), stringResource(R.string.close)) }
        },
        actions = {
            IconButton(changes::toggleAll) {
                Icon(painterResource(R.drawable.ic_select_all), stringResource(if (changes.isAllSelected) R.string.select_none else R.string.select_all))
            }
        },
    )
}

/** What floats at the bottom: the job that runs, and what can be done with the selected or picked files. */
@Composable
fun ChangeBars(changes: Changes) {
    val task = changes.worker.task
    val clip = changes.clip
    val isSelecting = changes.isSelecting
    if (task == null && !isSelecting && clip == null) return
    Column(
        Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 16.dp).padding(top = 8.dp, bottom = 12.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (task != null) Floating { JobBar(task, changes.worker) }
        if (isSelecting) {
            val colors = MaterialTheme.colorScheme
            Floating(colors.primary, colors.onPrimary) { Actions(changes, changes.selected) }
        } else if (clip != null) {
            val colors = MaterialTheme.colorScheme
            Floating(colors.primaryContainer, colors.onPrimaryContainer) { ClipBar(changes, clip) }
        }
    }
}

/** Comes up from the bottom edge, and stays above the files. */
@Composable
private fun Floating(
    color: Color = MaterialTheme.colorScheme.surfaceBright,
    contentColor: Color = MaterialTheme.colorScheme.onSurface,
    content: @Composable () -> Unit,
) {
    val motion = MaterialTheme.motionScheme
    AnimatedVisibility(
        remember { MutableTransitionState(false) }.apply { targetState = true },
        // On a low screen, bars that are wide leave more room for the files.
        if (isLowWindow()) Modifier else Modifier.widthIn(max = WIDEST_BAR),
        enter = slideInVertically(motion.defaultSpatialSpec()) { it / 2 } + fadeIn(motion.defaultEffectsSpec()),
    ) {
        Surface(shape = MaterialTheme.shapes.extraLarge, color = color, contentColor = contentColor, shadowElevation = 6.dp, content = content)
    }
}

private val WIDEST_BAR = 440.dp

@Composable
private fun JobBar(task: Task, worker: Worker) {
    val text = stringResource(
        when (task) {
            Task.Copy -> R.string.copying
            Task.Move -> R.string.moving
            Task.Delete -> R.string.deleting
        },
    )
    // It appears where "Copy here" was, so the second tap of a double one would cancel the job.
    val canStop by isNoDoubleTap()
    Row(
        // Android would slow the app down with the screen off.
        Modifier.fillMaxWidth().keepScreenOn().padding(start = 20.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(text, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, style = MaterialTheme.typography.bodyMedium)
            val progress = worker.progress
            val modifier = Modifier.fillMaxWidth().semantics { contentDescription = text }
            if (progress == null) {
                LinearProgressIndicator(modifier, color = MaterialTheme.colorScheme.tertiary)
            } else {
                LinearProgressIndicator({ progress }, modifier, color = MaterialTheme.colorScheme.tertiary)
            }
        }
        TextButton(worker::stop, enabled = canStop) { Text(stringResource(R.string.cancel)) }
    }
}

private const val DOUBLE_TAP = 500L

/** Turns true a moment after something has appeared where another button was. */
@Composable
private fun isNoDoubleTap(): State<Boolean> = produceState(false) {
    delay(DOUBLE_TAP)
    value = true
}

private class Action(@DrawableRes val icon: Int, @StringRes val text: Int, val isEnabled: Boolean = true, val act: () -> Unit)

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Actions(changes: Changes, selected: List<Entry>) {
    val isSome = selected.isNotEmpty()
    val actions = listOf(
        Action(R.drawable.ic_move, R.string.move, isSome) { changes.pickUp(Task.Move, selected) },
        Action(R.drawable.ic_copy, R.string.copy, isSome) { changes.pickUp(Task.Copy, selected) },
        // Only one can get a name.
        Action(R.drawable.ic_rename, R.string.rename, selected.size == 1) { changes.askForName(selected.first()) },
        Action(R.drawable.ic_delete, R.string.delete, isSome) { changes.askToDelete(selected) },
    )
    val front = LocalContentColor.current
    val colors = ButtonDefaults.textButtonColors(contentColor = front, disabledContentColor = front.copy(alpha = 0.5f))
    if (isLargeText()) {
        FlowRow(Modifier.fillMaxWidth().padding(8.dp)) {
            for (action in actions) {
                TextButton(action.act, enabled = action.isEnabled, colors = colors) {
                    Icon(painterResource(action.icon), contentDescription = null, Modifier.padding(end = 8.dp).size(24.dp))
                    Text(stringResource(action.text))
                }
            }
        }
    } else {
        Row(Modifier.fillMaxWidth().padding(6.dp)) {
            for (action in actions) {
                TextButton(
                    action.act,
                    Modifier.weight(1f).heightIn(min = 60.dp),
                    enabled = action.isEnabled,
                    colors = colors,
                    contentPadding = PaddingValues(4.dp),
                ) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Icon(painterResource(action.icon), contentDescription = null)
                        Text(stringResource(action.text), textAlign = TextAlign.Center, style = MaterialTheme.typography.labelMedium)
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ClipBar(changes: Changes, clip: Clip) {
    val count = clip.items.size
    val isFolder = changes.isInFolder
    // It appears where "Copy" was.
    val isReady by isNoDoubleTap()
    val text: @Composable (Modifier) -> Unit = {
        Text(
            pluralStringResource(if (isFolder) R.plurals.picked_here else R.plurals.picked, count, count),
            it.semantics { liveRegion = LiveRegionMode.Polite },
            style = MaterialTheme.typography.bodyMedium,
        )
    }
    val buttons: @Composable () -> Unit = {
        TextButton(
            { if (isReady) changes.cancelClip() },
            colors = ButtonDefaults.textButtonColors(contentColor = LocalContentColor.current),
        ) { Text(stringResource(R.string.cancel)) }
        Button({ if (isReady) changes.putDown() }, enabled = isFolder) {
            Text(stringResource(if (clip.task == Task.Move) R.string.move_here else R.string.copy_here))
        }
    }
    // Next to each other, they leave more of a low screen to the files. That needs the width.
    if (isLowWindow() && isWideWindow()) {
        Row(
            Modifier.fillMaxWidth().padding(start = 20.dp, end = 12.dp, top = 4.dp, bottom = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            text(Modifier.weight(1f))
            buttons()
        }
    } else {
        Column(Modifier.fillMaxWidth().padding(start = 20.dp, end = 12.dp, top = 16.dp, bottom = 8.dp)) {
            text(Modifier)
            FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) { buttons() }
        }
    }
}

/** Questions, and what went wrong. */
@Composable
fun ChangeDialogs(changes: Changes) {
    changes.naming?.let { naming -> key(naming.folder, naming.item) { NameDialog(naming, changes) } }
    changes.toDelete?.let { rows ->
        AlertDialog(
            onDismissRequest = { changes.delete(isAgreed = false) },
            title = {
                Text(
                    rows.singleOrNull()?.let { stringResource(R.string.delete_one, it.item.name) }
                        ?: pluralStringResource(R.plurals.delete_several, rows.size, rows.size),
                )
            },
            text = { Text(stringResource(R.string.delete_body), Modifier.verticalScroll(rememberScrollState())) },
            dismissButton = { TextButton({ changes.delete(isAgreed = false) }) { Text(stringResource(R.string.cancel)) } },
            confirmButton = {
                TextButton(
                    { changes.delete(isAgreed = true) },
                    colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.error),
                ) { Text(stringResource(R.string.delete)) }
            },
        )
    }
    FailedJob(changes)
}

/** Says shortly how a job has ended. What needs an explanation gets a dialog. */
@Composable
fun FinishedJob(changes: Changes, snackbar: SnackbarHostState) {
    val worker = changes.worker
    val resources = LocalResources.current
    val scope = rememberCoroutineScope()
    LaunchedEffect(worker.outcome) {
        val text = shortText(worker.outcome ?: return@LaunchedEffect) ?: return@LaunchedEffect
        // Said once, also if the phone is turned meanwhile.
        worker.outcome = null
        scope.launch { snackbar.showSnackbar(resources.getString(text)) }
    }
}

@Composable
fun FailedJob(changes: Changes) {
    val outcome = changes.worker.outcome
    if (outcome != null && shortText(outcome) == null) {
        AlertDialog(
            onDismissRequest = { changes.worker.outcome = null },
            title = { Text(stringResource(title(outcome))) },
            text = { Text(explanation(outcome), Modifier.verticalScroll(rememberScrollState())) },
            confirmButton = { TextButton({ changes.worker.outcome = null }) { Text(stringResource(R.string.close)) } },
        )
    }
}

@Composable
private fun NameDialog(naming: Naming, changes: Changes) {
    val old = naming.item?.item
    var value by rememberSaveable(stateSaver = TextFieldValue.Saver) {
        val name = old?.name.orEmpty()
        // The end of a file name says what kind of file it is, and mostly stays.
        val end = if (old == null || old.isFolder) name.length else name.lastIndexOf('.').takeIf { it > 0 } ?: name.length
        mutableStateOf(TextFieldValue(name, TextRange(0, end)))
    }
    val issue = naming.issue?.let { text(it) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    AlertDialog(
        onDismissRequest = changes::endNaming,
        title = { Text(stringResource(if (old == null) R.string.new_folder else R.string.rename)) },
        text = {
            // With large text on a small screen, the keyboard leaves too little room.
            Column(Modifier.verticalScroll(rememberScrollState())) {
                OutlinedTextField(
                    value,
                    onValueChange = {
                        if (it.text != value.text) changes.clearIssue()
                        value = it
                    },
                    // Otherwise only "Invalid input" is spoken.
                    Modifier.fillMaxWidth().focusRequester(focus).semantics { if (issue != null) error(issue) },
                    enabled = !naming.isBusy,
                    textStyle = typedStyle(),
                    label = { Text(stringResource(R.string.name)) },
                    supportingText = issue?.let { { Text(it) } },
                    isError = issue != null,
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { changes.name(value.text) }),
                )
            }
        },
        dismissButton = { TextButton(changes::endNaming, enabled = !naming.isBusy) { Text(stringResource(R.string.cancel)) } },
        confirmButton = {
            TextButton({ changes.name(value.text) }, enabled = !naming.isBusy) {
                Text(stringResource(if (old == null) R.string.create else R.string.rename))
            }
        },
    )
}

@Composable
private fun text(issue: NameIssue): String = when (issue) {
    NameIssue.Hidden -> stringResource(R.string.name_hidden)
    is NameIssue.Failed -> reason(issue.problem)
    is NameIssue.Wrong -> when (val problem = issue.problem) {
        NameProblem.Empty -> stringResource(R.string.name_empty)
        NameProblem.Reserved -> stringResource(R.string.name_reserved)
        NameProblem.TrailingDotOrSpace -> stringResource(R.string.name_end)
        NameProblem.TooLong -> stringResource(R.string.name_long)
        NameProblem.Taken -> stringResource(R.string.name_taken)
        is NameProblem.Forbidden ->
            // Such as a line break.
            if (problem.character.first() < ' ' || problem.character.first() == '\u007f') {
                stringResource(R.string.name_invisible)
            } else {
                stringResource(R.string.name_character, problem.character)
            }
    }
}

/** For what needs no explanation. */
@StringRes
fun shortText(outcome: Outcome): Int? = when (outcome) {
    is Outcome.Interrupted -> null
    is Outcome.Failed -> R.string.stopped.takeIf { outcome.problem is ChangeProblem.Stopped }
    is Outcome.Done -> when {
        outcome.report.kept > 0u -> null
        outcome.report.problem is ChangeProblem.Stopped -> R.string.stopped
        outcome.report.failed > 0u -> null
        else -> when (outcome.task) {
            Task.Copy -> R.string.copied
            Task.Move -> R.string.moved
            Task.Delete -> R.string.deleted
        }
    }
}

@StringRes
private fun title(outcome: Outcome): Int = when {
    outcome is Outcome.Interrupted -> R.string.interrupted
    outcome is Outcome.Failed && outcome.problem is ChangeProblem.NoSpace -> R.string.space_title
    outcome.task == Task.Copy -> R.string.not_copied
    outcome.task == Task.Move -> R.string.not_moved
    else -> R.string.not_deleted
}

@Composable
private fun explanation(outcome: Outcome): String = when (outcome) {
    is Outcome.Interrupted -> stringResource(
        when (outcome.task) {
            Task.Copy -> R.string.interrupted_copy
            Task.Move -> R.string.interrupted_move
            Task.Delete -> R.string.interrupted_delete
        },
    )
    is Outcome.Failed -> reason(outcome.problem)
    is Outcome.Done -> {
        val report = outcome.report
        val left = when (outcome.task) {
            Task.Copy -> R.plurals.left_copy
            Task.Move -> R.plurals.left_move
            Task.Delete -> R.plurals.left_delete
        }
        listOfNotNull(
            // Whoever has stopped it knows that.
            if (report.problem is ChangeProblem.Stopped) null else counted(left, report.failed),
            // Something else has filled the storage meanwhile, and a part is copied already.
            report.problem?.let { if (it is ChangeProblem.NoSpace) stringResource(R.string.why_full) else reason(it) },
            counted(R.plurals.kept, report.kept),
        ).joinToString("\n\n")
    }
}

@Composable
private fun counted(@PluralsRes text: Int, count: UInt): String? =
    if (count == 0u) null else pluralStringResource(text, count.toInt(), count.toInt())

@Composable
private fun reason(problem: ChangeProblem): String = when (problem) {
    is ChangeProblem.NoSpace -> stringResource(R.string.space_body, size(problem.needed), size(problem.free))
    is ChangeProblem.Name -> text(NameIssue.Wrong(problem.problem))
    is ChangeProblem.IntoItself -> stringResource(R.string.into_itself)
    is ChangeProblem.Full -> stringResource(R.string.why_full)
    is ChangeProblem.PartlyDeleted -> stringResource(R.string.why_partly)
    is ChangeProblem.Stopped -> stringResource(R.string.stopped)
    is ChangeProblem.Files -> stringResource(
        when (problem.problem) {
            is FileProblem.Gone -> R.string.why_gone
            is FileProblem.Denied -> R.string.why_denied
            is FileProblem.Changed -> R.string.why_changed
            is FileProblem.Storage -> R.string.why_storage
        },
    )
}
