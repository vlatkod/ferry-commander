// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.content.Context
import android.media.MediaScannerConnection
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * Tells Android's gallery about files that Macs have copied to this phone. They come one by one, and
 * there can be thousands, so it is told about several at once.
 */
class Gallery(
    private val pause: Long = 1_000,
    private val scan: (Array<String>) -> Unit,
) {
    constructor(context: Context) : this(scan = { MediaScannerConnection.scanFile(context, it, null, null) })

    private val waiting = LinkedHashSet<String>()
    private val timer by lazy { Executors.newSingleThreadScheduledExecutor() }

    /** Returns at once. On any thread. */
    fun tell(path: String) {
        synchronized(waiting) {
            if (waiting.isEmpty()) timer.schedule(::scanAll, pause, TimeUnit.MILLISECONDS)
            waiting += path
        }
    }

    private fun scanAll() {
        val paths = synchronized(waiting) { waiting.toTypedArray().also { waiting.clear() } }
        // One message to Android can't be of any size.
        for (some in paths.toList().chunked(MOST)) scan(some.toTypedArray())
    }

    private companion object {
        const val MOST = 200
    }
}
