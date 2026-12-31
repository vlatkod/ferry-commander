// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.app.Application
import android.content.Context
import android.content.res.Configuration
import androidx.compose.runtime.snapshots.Snapshot
import androidx.core.content.edit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch

class FreightApp : Application() {
    /** Only tests replace this and the list of Macs. */
    lateinit var access: AccessState
    lateinit var memory: Memory
        private set
    lateinit var choices: Choices
        private set
    val language by lazy { AppLanguage(this) }

    /** Only made when there are files to show. */
    val worker by lazy { Worker(LastWork(this), MainScope(), Dispatchers.IO) }

    private var list: MacList? = null

    var macs: MacList
        get() = list ?: MacList(MainScope(), Dispatchers.IO, ConnectionNotification(this), memory) { events -> PhoneMacs(this, phoneName(), events) }
            .also { list = it }
        set(value) {
            list = value
        }

    override fun onCreate() {
        super.onCreate()
        tellAboutChanges()
        access = AccessState(changed = { macs.accessChanged() }) { fileAccess() }
        memory = Memory(this)
        choices = Choices(this)
        choices.handOver()
        language.handOver()
        language.apply(resources)
        watchAllFilesAccess { access.refresh() }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        // Before the notification is written again.
        language.apply(resources)
    }

    /** How Macs call this phone. */
    fun phoneName(): String = choices.phoneName ?: ownName()
}

/**
 * Compose tells about changes only once a screen was shown. The notification and the button in the
 * quick settings also need that if the person never opens the app.
 */
private fun tellAboutChanges() {
    val changes = Channel<Unit>(Channel.CONFLATED)
    MainScope().launch { for (change in changes) Snapshot.sendApplyNotifications() }
    Snapshot.registerGlobalWriteObserver { changes.trySend(Unit) }
}

/** What the app remembers about its first steps, and which Mac it was connected to. No names. */
class Memory(context: Context, name: String = "start") : RefusalMemory, LastMac {
    private val values = context.getSharedPreferences(name, Context.MODE_PRIVATE)

    var isWelcomed: Boolean
        get() = values.getBoolean("welcomed", false)
        set(value) = values.edit { putBoolean("welcomed", value) }

    /** Android's question about notifications was shown once. After that, only a tap shows it. */
    var hasAskedForNotifications: Boolean
        get() = values.getBoolean("asked_notifications", false)
        set(value) = values.edit { putBoolean("asked_notifications", value) }

    override var lastMac: String?
        get() = values.getString("last_mac", null)
        set(value) = values.edit { putString("last_mac", value) }

    /** Without this, nobody could tell it from a question that was never asked. */
    var hasRefusedCamera: Boolean
        get() = values.getBoolean("refused_camera", false)
        set(value) = values.edit { putBoolean("refused_camera", value) }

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
