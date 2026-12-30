// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.Manifest.permission
import android.app.NotificationManager
import android.content.ComponentName
import android.os.Build
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import freight.core.ConnectionState
import freight.core.KnownMac
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/** The button in Android's real quick settings, while the app isn't on the screen. */
@RunWith(AndroidJUnit4::class)
class ConnectionTileTest {
    private val tests = InstrumentationRegistry.getInstrumentation()
    private val app = tests.targetContext.applicationContext as FreightApp
    private val manager = app.getSystemService(NotificationManager::class.java)
    private val tile = ComponentName(app, ConnectionTile::class.java)
    private val macs = FakeMacs(listOf(KnownMac("1", "Studio Mac")), ConnectionNotification(app))
    private lateinit var before: MacList
    private lateinit var access: AccessState

    private fun shell(command: String): String =
        ParcelFileDescriptor.AutoCloseInputStream(tests.uiAutomation.executeShellCommand(command)).bufferedReader().readText()

    @Before
    fun add() {
        // Some small images for tests have no quick settings.
        assumeTrue("com.android.systemui" in shell("pm list packages"))
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            tests.uiAutomation.grantRuntimePermission(app.packageName, permission.POST_NOTIFICATIONS)
        }
        tests.runOnMainSync {
            before = app.macs
            app.macs = macs.list
            access = app.access
            app.access = AccessState { FileAccess.AllFiles }
        }
        shell("cmd statusbar add-tile ${tile.flattenToString()}")
    }

    @After
    fun remove() {
        // This runs even after a test that was skipped.
        if (!::access.isInitialized) return
        shell("cmd statusbar remove-tile ${tile.flattenToString()}")
        shell("cmd statusbar collapse")
        tests.runOnMainSync {
            macs.list.disconnectAll()
            app.macs = before
            app.access = access
        }
    }

    private fun until(why: String, what: () -> Boolean) {
        val end = SystemClock.elapsedRealtime() + 15_000
        while (!what()) {
            assertTrue(why, SystemClock.elapsedRealtime() < end)
            SystemClock.sleep(100)
        }
    }

    private fun isShown() = manager.activeNotifications.isNotEmpty()

    @Test
    fun oneTapConnectsAndAnotherOneDisconnects() {
        assertEquals("only Android may use it", permission.BIND_QUICK_SETTINGS_TILE, app.packageManager.getServiceInfo(tile, 0).permission)
        shell("cmd statusbar expand-settings")
        SystemClock.sleep(2_000)
        shell("cmd statusbar click-tile ${tile.flattenToString()}")
        until("it connects") { "connect 1" in macs.calls }
        macs.show("1", ConnectionState.Connected)
        until("the connection is visible") { isShown() }
        shell("cmd statusbar click-tile ${tile.flattenToString()}")
        until("it disconnects") { !isShown() }
    }
}
