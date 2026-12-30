// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.app.Application
import android.content.Context
import androidx.core.content.edit

class FreightApp : Application() {
    lateinit var access: AccessState
        private set
    lateinit var memory: Memory
        private set

    override fun onCreate() {
        super.onCreate()
        access = AccessState { fileAccess() }
        memory = Memory(this)
        watchAllFilesAccess { access.refresh() }
    }
}

/** What the app remembers about its first steps. Nothing personal. */
class Memory(context: Context, name: String = "start") : RefusalMemory {
    private val values = context.getSharedPreferences(name, Context.MODE_PRIVATE)

    var isWelcomed: Boolean
        get() = values.getBoolean("welcomed", false)
        set(value) = values.edit { putBoolean("welcomed", value) }

    override var hasRefusedPhotos: Boolean
        get() = values.getBoolean("refused_photos", false)
        set(value) = values.edit { putBoolean("refused_photos", value) }
}
