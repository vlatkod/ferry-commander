// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import freight.core.ChangeProblem
import freight.core.FileProblem
import freight.core.JobProgress
import freight.core.JobReport
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

enum class Task { Copy, Move, Delete }

/** Something that the core does to several files. Every call but [stop] and [progress] can take long. */
interface FileWork : AutoCloseable {
    /** Returns when it is done. Throws a [ChangeProblem] if nothing was changed. */
    fun run(): JobReport

    fun progress(): JobProgress

    fun stop()
}

/** Remembers that something is going on, in case Android ends the app meanwhile. */
interface WorkMemory {
    var running: Task?
}

/** What became of a job. It is said once. */
sealed interface Outcome {
    val task: Task

    data class Done(override val task: Task, val report: JobReport) : Outcome
    data class Failed(override val task: Task, val problem: ChangeProblem) : Outcome

    /** Android ended the app before the job was done. */
    data class Interrupted(override val task: Task) : Outcome
}

/**
 * Does one job after the other. It belongs to the whole app, so a job goes on when the phone is
 * turned or the screen is closed. Used only on the main thread.
 */
class Worker(
    private val memory: WorkMemory,
    private val scope: CoroutineScope,
    private val background: CoroutineDispatcher,
) {
    /** What is going on. Nothing most of the time. */
    var task by mutableStateOf<Task?>(null)
        private set

    /** How much of it is done, from 0 to 1. Nothing as long as that isn't known. */
    var progress by mutableStateOf<Float?>(null)
        private set
    var outcome by mutableStateOf<Outcome?>(null)

    /** Goes up whenever files have changed. */
    var changes by mutableStateOf(0)
        private set
    private var work: FileWork? = null
    private var isStopped = false

    init {
        memory.running?.let {
            outcome = Outcome.Interrupted(it)
            memory.running = null
        }
    }

    /** Returns whether it was started. Only one job runs at a time. */
    fun start(task: Task, prepare: () -> FileWork): Boolean {
        if (this.task != null) return false
        this.task = task
        progress = null
        outcome = null
        isStopped = false
        scope.launch {
            val result = runCatching {
                withContext(background) {
                    memory.running = task
                    prepare()
                }.use { work ->
                    this@Worker.work = work
                    if (isStopped) work.stop()
                    val watcher = launch {
                        while (true) {
                            val now = work.progress()
                            if (now.total > 0uL) progress = (now.done.toDouble() / now.total.toDouble()).toFloat().coerceIn(0f, 1f)
                            delay(PACE)
                        }
                    }
                    try {
                        withContext(background) { work.run() }
                    } finally {
                        watcher.cancel()
                        this@Worker.work = null
                    }
                }
            }
            withContext(background) { memory.running = null }
            outcome = result.fold(
                { Outcome.Done(task, it) },
                { Outcome.Failed(task, it as? ChangeProblem ?: ChangeProblem.Files(FileProblem.Storage())) },
            )
            this@Worker.task = null
            changes += 1
        }
        return true
    }

    /** What is done stays done. */
    fun stop() {
        isStopped = true
        work?.stop()
    }

    private companion object {
        const val PACE = 200L
    }
}
