// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.annotation.DrawableRes
import androidx.annotation.PluralsRes
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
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
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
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

/** What is at the bottom: the job that runs, and what can be done with the selected or picked files. */
@Composable
fun ChangeBars(changes: Changes) {
    val task = changes.worker.task
    val selected = changes.selected
    val clip = changes.clip
    if (task == null && selected.isEmpty() && clip == null) return
    Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding()) {
            if (task != null) JobBar(task, changes.worker)
            if (selected.isNotEmpty()) {
                Actions(changes, selected)
            } else if (clip != null) {
                ClipBar(changes, clip)
            }
        }
    }
}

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
    var canStop by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(DOUBLE_TAP)
        canStop = true
    }
    Row(
        // Android would slow the app down with the screen off.
        Modifier.fillMaxWidth().keepScreenOn().padding(start = 16.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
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

private class Action(@DrawableRes val icon: Int, @StringRes val text: Int, val isEnabled: Boolean = true, val act: () -> Unit)

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Actions(changes: Changes, selected: List<Entry>) {
    val actions = listOf(
        // Only one can get a name.
        Action(R.drawable.ic_rename, R.string.rename, selected.size == 1) { changes.askForName(selected.first()) },
        Action(R.drawable.ic_move, R.string.move) { changes.pickUp(Task.Move, selected) },
        Action(R.drawable.ic_copy, R.string.copy) { changes.pickUp(Task.Copy, selected) },
        Action(R.drawable.ic_delete, R.string.delete) { changes.askToDelete(selected) },
    )
    if (isLargeText()) {
        FlowRow(Modifier.fillMaxWidth().padding(horizontal = 8.dp)) {
            for (action in actions) {
                TextButton(action.act, enabled = action.isEnabled) {
                    Icon(painterResource(action.icon), contentDescription = null, Modifier.padding(end = 8.dp).size(24.dp))
                    Text(stringResource(action.text))
                }
            }
        }
    } else {
        Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp)) {
            for (action in actions) {
                TextButton(action.act, Modifier.weight(1f).heightIn(min = 64.dp), enabled = action.isEnabled) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Icon(painterResource(action.icon), contentDescription = null)
                        Text(stringResource(action.text), textAlign = TextAlign.Center)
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
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)) {
        Text(
            pluralStringResource(if (isFolder) R.plurals.picked_here else R.plurals.picked, count, count),
            Modifier.semantics { liveRegion = LiveRegionMode.Polite },
            style = MaterialTheme.typography.bodyMedium,
        )
        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
            TextButton(changes::cancelClip) { Text(stringResource(R.string.cancel)) }
            Button(changes::putDown, enabled = isFolder) {
                Text(stringResource(if (clip.task == Task.Move) R.string.move_here else R.string.copy_here))
            }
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
