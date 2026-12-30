// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.content.Context
import androidx.annotation.StringRes
import freight.commander.R
import freight.core.ConnectionState
import freight.core.MacCopy
import java.text.NumberFormat

/** The Mac that a bar or a notification is about: one that copies something, or is connected at least. */
fun List<MacRow>.toShow(): MacRow? {
    val wanted = filter { it.isWanted }
    return wanted.find { it.isCopying } ?: wanted.find { it.state == ConnectionState.Connected } ?: wanted.firstOrNull()
}

/** How much is done, from 0 to 1. */
val MacCopy.fraction: Float
    get() = when {
        bytes > 0uL -> (bytesDone.toDouble() / bytes.toDouble()).toFloat()
        files > 0uL -> (filesDone.toDouble() / files.toDouble()).toFloat()
        else -> 0f
    }

/** What a connection is doing, in a few words. Some of them name the Mac, which is their only value. */
@StringRes
fun MacRow.headline(): Int {
    val copy = copy
    return when {
        state != ConnectionState.Connected -> if (isCopying) R.string.copy_paused else status(this)
        copy == null -> R.string.connection_to
        copy.isComplete -> R.string.copy_done
        // The Mac still compares, names and perhaps deletes originals.
        copy.bytes > 0uL && copy.bytesDone >= copy.bytes -> R.string.copy_checking
        copy.isToMac -> R.string.copy_to_mac
        else -> R.string.copy_to_phone
    }
}

/** A number as people write it here. */
fun number(number: ULong): String = NumberFormat.getIntegerInstance().format(number.toLong())

/** For the right form of a word next to a number. */
fun ULong.quantity(): Int = coerceAtMost(Int.MAX_VALUE.toULong()).toInt()

/** Not every Mac has a name. */
fun MacRow.shownName(context: Context): String = name.ifEmpty { context.getString(R.string.mac_unnamed) }
