// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.app.Application
import android.content.Context
import androidx.core.content.edit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.MainScope

class FreightApp : Application() {
    lateinit var access: AccessState
        private set
    lateinit var memory: Memory
        private set

    /** Only made when there are files to show. */
    val worker by lazy { Worker(LastWork(this), MainScope(), Dispatchers.IO) }

    private var list: MacList? = null

    /** Only tests bring one of their own. */
    var macs: MacList
        get() = list ?: MacList(MainScope(), Dispatchers.IO, ConnectionNotification(this)) { events -> PhoneMacs(this, events) }
            .also { list = it }
        set(value) {
            list = value
        }

    override fun onCreate() {
        super.onCreate()
        access = AccessState(changed = { macs.accessChanged() }) { fileAccess() }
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

    /** Android's question about notifications was shown once. After that, only a tap shows it. */
    var hasAskedForNotifications: Boolean
        get() = values.getBoolean("asked_notifications", false)
        set(value) = values.edit { putBoolean("asked_notifications", value) }

    override var hasRefusedPhotos: Boolean
        get() = values.getBoolean("refused_photos", false)
        set(value) = values.edit { putBoolean("refused_photos", value) }
}

/** Which kind of job was running. Not with which files. */
class LastWork(context: Context, name: String = "work") : WorkMemory {
    private val values = context.getSharedPreferences(name, Context.MODE_PRIVATE)

    override var running: Task?
        get() = Task.entries.find { it.name == values.getString("running", null) }
        // Written at once, because the app can be ended at any time.
        set(value) = values.edit(commit = true) { putString("running", value?.name) }
}
