// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.content.Context
import android.content.Intent
import java.util.UUID

/**
 * What the person has tapped in the notification or the quick settings. Other apps can open the
 * activity too, so ours also says something that only this process knows.
 */
enum class Wish {
    Show, Stop, Access, Add, Connect;

    fun intent(context: Context): Intent = Intent(context, MainActivity::class.java)
        .setAction(name)
        .putExtra(SECRET, secret)
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)

    companion object {
        private const val SECRET = "secret"
        private val secret = UUID.randomUUID().toString()

        fun read(intent: Intent): Wish? {
            // Android opens the app from the list of the last ones with what it was opened with before.
            if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return null
            // Anything can be in an intent of another app.
            val isOurs = runCatching { intent.getStringExtra(SECRET) == secret }.getOrDefault(false)
            return entries.find { isOurs && it.name == intent.action }
        }
    }
}
