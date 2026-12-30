// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.Manifest.permission
import android.app.KeyguardManager
import android.app.Notification
import android.app.NotificationManager
import android.content.Intent
import android.os.Build
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import freight.commander.R
import freight.core.ConnectionState
import freight.core.KnownMac
import freight.core.MacCopy
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/** The real service and its notification, with a Mac that is only in the memory. */
@RunWith(AndroidJUnit4::class)
class ConnectionServiceTest {
    private val tests = InstrumentationRegistry.getInstrumentation()
    private val app = tests.targetContext.applicationContext as FreightApp
    private val manager = app.getSystemService(NotificationManager::class.java)
    private val macs = FakeMacs(listOf(KnownMac("1", "Secret Mac")), ConnectionNotification(app))
    private lateinit var before: MacList
    private lateinit var activity: ActivityScenario<MainActivity>

    @Before
    fun connect() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            tests.uiAutomation.grantRuntimePermission(app.packageName, permission.POST_NOTIFICATIONS)
        }
        onMain {
            before = app.macs
            app.macs = macs.list
        }
        activity = ActivityScenario.launch(MainActivity::class.java)
        until { macs.list.macs != null }
        onMain { macs.list.connect("1") }
        macs.show("1", ConnectionState.Connected)
        until { title() == app.getString(R.string.connection_to, "Secret Mac") }
    }

    @After
    fun end() {
        onMain { macs.list.disconnectAll() }
        until { shown() == null }
        activity.close()
        onMain { app.macs = before }
    }

    private fun onMain(what: () -> Unit) = tests.runOnMainSync(what)

    private fun until(what: () -> Boolean) {
        val end = SystemClock.elapsedRealtime() + 10_000
        while (true) {
            var isSo = false
            onMain { isSo = what() }
            if (isSo) return
            assertTrue("it never happens", SystemClock.elapsedRealtime() < end)
            SystemClock.sleep(50)
        }
    }

    private fun shown(): Notification? = manager.activeNotifications.singleOrNull()?.notification
    private fun Notification.text(key: String) = extras.getCharSequence(key)?.toString()
    private fun title() = shown()?.text(Notification.EXTRA_TITLE)
    private fun copy(isComplete: Boolean) = MacCopy(true, "private.jpg", 2uL, 5uL, 20uL, 50uL, 7uL, isComplete)

    @Test
    fun theNotificationShowsTheConnectionAndNothingPrivate() {
        macs.copying("1", copy(isComplete = false))
        until { title() == app.getString(R.string.copy_to_mac, "Secret Mac") }
        val notification = shown()!!
        assertTrue(notification.flags and Notification.FLAG_FOREGROUND_SERVICE != 0)
        assertEquals(400, notification.extras.getInt(Notification.EXTRA_PROGRESS))
        assertFalse("no names of files", notification.extras.keySet().any { "private" in notification.extras.getCharSequence(it).toString() })
        // What a locked phone shows.
        assertEquals(Notification.VISIBILITY_PRIVATE, notification.visibility)
        assertEquals(app.getString(R.string.connection_to_mac), notification.publicVersion.text(Notification.EXTRA_TITLE))
        assertNull(notification.publicVersion.text(Notification.EXTRA_TEXT))

        // During a copy, it asks first.
        notification.actions.first().actionIntent.send()
        until { macs.list.leaving == "1" }
        macs.copying("1", copy(isComplete = true))
        until { title() == app.getString(R.string.copy_done) && macs.list.leaving == null }
        shown()!!.actions.first().actionIntent.send()
        until { shown() == null }
    }

    private fun shell(command: String): String =
        ParcelFileDescriptor.AutoCloseInputStream(tests.uiAutomation.executeShellCommand(command)).bufferedReader().readText()

    private fun isAwake() = "freight:copy" in shell("dumpsys power").substringAfter("Wake Locks:").substringBefore("Suspend Blockers:")

    @Test
    fun aLockedPhoneNamesNoMac() {
        val keyguard = app.getSystemService(KeyguardManager::class.java)
        try {
            // Emulators often have none.
            shell("locksettings set-disabled false")
            shell("input keyevent KEYCODE_SLEEP")
            SystemClock.sleep(1_000)
            shell("input keyevent KEYCODE_WAKEUP")
            SystemClock.sleep(1_000)
            assumeTrue("this phone has a lock", keyguard.isKeyguardLocked)
            until { title() == app.getString(R.string.connection_to_mac) }
            assertNull(shown()!!.text(Notification.EXTRA_TEXT))
            assertEquals(Notification.VISIBILITY_PUBLIC, shown()!!.visibility)
        } finally {
            shell("wm dismiss-keyguard")
        }
        until { title() == app.getString(R.string.connection_to, "Secret Mac") }
    }

    @Test
    fun thePhoneStaysAwakeOnlyDuringACopy() {
        assertFalse(isAwake())
        macs.copying("1", copy(isComplete = false))
        until { isAwake() }
        macs.show("1", ConnectionState.Looking(again = true, trouble = null))
        until { !isAwake() }
        macs.show("1", ConnectionState.Connected)
        macs.copying("1", copy(isComplete = false))
        until { isAwake() }
        macs.copying("1", copy(isComplete = true))
        until { !isAwake() }
    }

    @Test
    fun itComesBackAndEndsOnlyWithTheConnection() {
        // As if the person had swiped it away.
        onMain { shown()!!.deleteIntent.send() }
        until { title() == app.getString(R.string.connection_to, "Secret Mac") }
        // Twice, as quickly as a person can.
        val stop = shown()!!.actions.first().actionIntent
        onMain {
            stop.send()
            stop.send()
        }
        until { shown() == null }
        SystemClock.sleep(1_500)
        assertNull(shown())
    }

    @Test
    fun noOtherAppCanUseIt() {
        val service = app.packageManager.getServiceInfo(android.content.ComponentName(app, ConnectionService::class.java), 0)
        assertFalse(service.exported)
        val ours = FromNotification.Stop.intent(app)
        assertEquals(FromNotification.Stop, FromNotification.read(ours))
        assertNull("from the last apps", FromNotification.read(Intent(ours).addFlags(Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY)))
        // What another app can send to the activity.
        assertNull(FromNotification.read(Intent(ours).replaceExtras(null as android.os.Bundle?)))
        assertNull(FromNotification.read(Intent(ours).putExtra("secret", "a guess")))
        assertNull(FromNotification.read(Intent(ours).putExtra("secret", 1)))
    }
}
