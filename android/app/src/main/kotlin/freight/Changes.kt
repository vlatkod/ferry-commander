// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import freight.core.ChangeProblem
import freight.core.FileProblem
import freight.core.NameProblem
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Changes files. Every call can take long, and throws a [ChangeProblem] if it changed nothing. */
interface FileChanger {
    fun rename(item: Place, name: String)

    fun createFolder(parent: Place, name: String)

    fun copy(items: List<Place>, into: Place): FileWork

    fun move(items: List<Place>, into: Place): FileWork

    /** Deletes only files that still are what the person has seen in the list. */
    fun delete(rows: List<Entry>): FileWork

    /** Why the name can't be used. Answers at once. */
    fun nameProblem(name: String, others: List<String>): NameProblem?
}

/** What was picked up, to be put into another folder. */
data class Clip(val task: Task, val items: List<Place>)

interface ClipMemory {
    var clip: Clip?
}

/** Why a name isn't taken. */
sealed interface NameIssue {
    data class Wrong(val problem: NameProblem) : NameIssue

    /** The app doesn't show such files, so it would seem to be gone. */
    data object Hidden : NameIssue
    data class Failed(val problem: ChangeProblem) : NameIssue
}

/** The question for a name. */
data class Naming(
    /** The folder that it is for. */
    val folder: Place,
    /** What gets another name. Nothing for a new folder. */
    val item: Entry? = null,
    val issue: NameIssue? = null,
    val isBusy: Boolean = false,
)

/** What the person is about to change. Used only on the main thread, and waits for nothing there. */
class Changes(
    private val browser: Browser,
    private val changer: FileChanger,
    val worker: Worker,
    private val memory: ClipMemory,
    private val scope: CoroutineScope,
    private val background: CoroutineDispatcher,
    private val showsHidden: () -> Boolean = { false },
) {
    /** What is selected, and in which list. It means nothing in another one. */
    private data class Selection(val folder: Place?, val query: String?, val places: Set<Place>)

    private var selection by mutableStateOf<Selection?>(null)
    var clip by mutableStateOf(memory.clip)
        private set
    var naming by mutableStateOf<Naming?>(null)
        private set

    /** What was renamed last, and what it is now. */
    var renamed by mutableStateOf<Pair<Place, Place>?>(null)
        private set

    /** Those that are deleted if the person agrees. */
    var toDelete by mutableStateOf<List<Entry>?>(null)
        private set

    /** The selected rows that are still there. */
    val selected: List<Entry> by derivedStateOf {
        val now = selection?.takeIf(::isOfThisList)
        if (now == null || now.places.isEmpty()) emptyList() else browser.listed.rows.filter { it.place in now.places }
    }
    val selectedPlaces: Set<Place> by derivedStateOf { selected.mapTo(HashSet()) { it.place } }

    /** Whether tapping a row selects it. Nothing has to be selected yet. */
    val isSelecting: Boolean by derivedStateOf {
        selection.let { it != null && isOfThisList(it) && (it.places.isEmpty() || selected.isNotEmpty()) }
    }

    private fun isOfThisList(selection: Selection) = selection.folder == browser.place && selection.query == browser.query

    val isAllSelected: Boolean get() = selected.size == browser.listed.rows.size

    /** Whether there is a folder to put something into. */
    val isInFolder: Boolean get() = browser.place != null

    /** Selects a row, or doesn't any more. */
    fun toggle(row: Entry) {
        val before = selectedPlaces.toHashSet()
        if (!before.remove(row.place)) before += row.place
        select(before)
        from = row.place
    }

    // Where a selection of several rows in a line begins.
    private var from: Place? = null

    /** Selects all rows between the last one that was selected and this one, too. */
    fun selectTo(row: Entry) {
        val rows = browser.listed.rows
        val here = rows.indexOfFirst { it.place == row.place }
        val start = rows.indexOfFirst { it.place == from && it.place in selectedPlaces }
        if (here < 0 || start < 0) return if (row.place in selectedPlaces) Unit else toggle(row)
        select(selectedPlaces + rows.subList(minOf(here, start), maxOf(here, start) + 1).map { it.place })
    }

    /** Returns whether there is anything to select. */
    fun selectAll(): Boolean {
        val rows = browser.listed.rows
        if (rows.isEmpty()) return false
        select(rows.mapTo(HashSet()) { it.place })
        return true
    }

    /** Lets the person select rows, without a long press on one. */
    fun startSelection() {
        selection = Selection(browser.place, browser.query, emptySet())
    }

    /** Selects everything in the list, or nothing if that is so already. */
    fun toggleAll() {
        val rows = browser.listed.rows
        select(if (isAllSelected) emptySet() else rows.mapTo(HashSet()) { it.place })
    }

    private fun select(places: Set<Place>) {
        selection = if (places.isEmpty()) null else Selection(browser.place, browser.query, places)
    }

    fun endSelection() {
        selection = null
    }

    /** One in a folder that was left must not wait there. */
    fun endOtherSelection() {
        if (selection?.folder != browser.place) selection = null
    }

    /** Remembers what to move or copy, until it is put down somewhere. */
    fun pickUp(task: Task, rows: List<Entry>) {
        if (isBusy()) return
        val places = rows.map { it.place }
        keep(Clip(task, if (task == Task.Move) outermost(places) else places))
        endSelection()
        browser.endSearch()
    }

    fun cancelClip() = keep(null)

    private fun keep(next: Clip?) {
        clip = next
        memory.clip = next
    }

    /** Copies or moves what was picked up into the open folder. */
    fun putDown() {
        val into = browser.place ?: return
        val clip = clip ?: return
        if (isBusy()) return
        when {
            clip.items.any { it.contains(into) } -> browser.event = Event.IntoItself
            clip.task == Task.Move && clip.items.all { it.parent == into } -> browser.event = Event.SameFolder
            else -> {
                worker.start(clip.task) {
                    if (clip.task == Task.Move) changer.move(clip.items, into) else changer.copy(clip.items, into)
                }
                keep(null)
            }
        }
    }

    fun askToDelete(rows: List<Entry>) {
        if (!isBusy()) toDelete = rows
    }

    /** The answer to that question. */
    fun delete(isAgreed: Boolean) {
        val rows = toDelete ?: return
        toDelete = null
        if (!isAgreed || isBusy()) return
        val places = outermost(rows.map { it.place }).toSet()
        worker.start(Task.Delete) { changer.delete(rows.filter { it.place in places }) }
        endSelection()
    }

    private fun isBusy(): Boolean {
        val isBusy = worker.task != null
        if (isBusy) browser.event = Event.Busy
        return isBusy
    }

    fun askForFolder() {
        naming = browser.place?.let { Naming(it) }
    }

    fun askForName(row: Entry) {
        naming = Naming(row.folder, row)
    }

    /** The person is still writing, so the last problem doesn't count any more. */
    fun clearIssue() {
        naming = naming?.copy(issue = null)
    }

    fun endNaming() {
        if (naming?.isBusy != true) naming = null
    }

    /** Uses this name, or says why not. */
    fun name(text: String) {
        val asked = naming?.takeIf { !it.isBusy } ?: return
        val name = text.trim()
        val item = asked.item
        if (name == item?.item?.name) return endNaming()
        val others = browser.folder.rows.filter { it.folder == asked.folder && it.place != item?.place }.map { it.item.name }
        val issue = changer.nameProblem(name, others)?.let(NameIssue::Wrong)
            ?: NameIssue.Hidden.takeIf { name.startsWith('.') && !showsHidden() }
        naming = asked.copy(issue = issue, isBusy = issue == null)
        if (issue != null) return
        scope.launch {
            val problem = runCatching {
                withContext(background) {
                    if (item == null) changer.createFolder(asked.folder, name) else changer.rename(item.place, name)
                }
            }.exceptionOrNull()
            naming = problem?.let {
                asked.copy(
                    issue = when (it) {
                        is ChangeProblem.Name -> NameIssue.Wrong(it.problem)
                        is ChangeProblem -> NameIssue.Failed(it)
                        else -> NameIssue.Failed(ChangeProblem.Files(FileProblem.Storage()))
                    },
                )
            }
            if (problem == null) endSelection()
            if (problem == null && item != null) renamed = item.place to asked.folder.child(name)
            browser.changed()
        }
    }

    /** Without access to all files nothing can be changed. A job that runs says so itself. */
    fun endAll() {
        endSelection()
        cancelClip()
        toDelete = null
        endNaming()
    }
}

/** Leaves out what is in a folder that is there too, because it goes with the folder. */
fun outermost(places: List<Place>): List<Place> {
    val all = places.toSet()
    return places.filter { place -> generateSequence(place.parent) { it.parent }.none { it in all } }
}
