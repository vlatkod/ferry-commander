// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.annotation.SuppressLint
import android.app.PendingIntent
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import androidx.compose.runtime.snapshotFlow
import freight.commander.R
import freight.core.ConnectionState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/** What a tap on the button does. */
sealed interface TileStep {
    data class Connect(val mac: String) : TileStep
    data object Disconnect : TileStep

    /** Something is missing, or has to be asked. */
    data class Open(val wish: Wish) : TileStep
}

fun tileStep(macs: MacList, access: FileAccess): TileStep {
    val rows = macs.macs.orEmpty()
    val last = macs.last()
    return when {
        rows.any { it.isCopying } -> TileStep.Open(Wish.Stop)
        rows.any { it.isWanted } -> TileStep.Disconnect
        access == FileAccess.Nothing -> TileStep.Open(Wish.Access)
        last == null -> TileStep.Open(Wish.Add)
        !macs.isSeen -> TileStep.Open(Wish.Connect)
        else -> TileStep.Connect(last.id)
    }
}

/** The button in the quick settings. It shows what the app shows, because both look at the same list. */
class ConnectionTile : TileService() {
    private val app get() = application as FreightApp
    private var shown: CoroutineScope? = null
    private val taps = MainScope()

    override fun onStartListening() {
        super.onStartListening()
        // The person can have changed it in Android's settings.
        app.access.refresh()
        shown?.cancel()
        shown = MainScope().also { scope ->
            scope.launch { snapshotFlow { app.macs.macs to app.access.current }.collect { (macs, access) -> show(macs, access) } }
        }
    }

    override fun onStopListening() {
        shown?.cancel()
        super.onStopListening()
    }

    override fun onDestroy() {
        shown?.cancel()
        taps.cancel()
        super.onDestroy()
    }

    private fun show(macs: List<MacRow>?, access: FileAccess) {
        val tile = qsTile ?: return
        val mac = macs?.toShow()
        tile.state = if (mac == null) Tile.STATE_INACTIVE else Tile.STATE_ACTIVE
        tile.subtitle = when {
            macs == null -> null
            // Everybody can see a locked phone, so no names there.
            mac != null && !isLocked && mac.state == ConnectionState.Connected -> mac.shownName(this)
            mac != null -> getString(status(mac))
            access == FileAccess.Nothing -> getString(R.string.tile_no_access)
            macs.isEmpty() -> getString(R.string.tile_no_mac)
            else -> getString(R.string.tile_connect)
        }
        tile.updateTile()
    }

    override fun onClick() {
        super.onClick()
        taps.launch {
            // The app can have been started only for this.
            snapshotFlow { app.macs.macs }.first { it != null }
            val step = tileStep(app.macs, app.access.current)
            // Android itself asks to unlock before it opens the app. It forgets the app if that is
            // opened right after unlocking.
            if (step is TileStep.Open) open(step.wish) else if (isLocked) unlockAndRun(::act) else act()
        }
    }

    /** Connects or disconnects. Unlocking takes a while, so it looks again what has to be done. */
    private fun act() {
        when (val step = tileStep(app.macs, app.access.current)) {
            is TileStep.Connect -> if (!app.macs.connect(step.mac)) open(Wish.Connect)
            TileStep.Disconnect -> app.macs.disconnectAll()
            is TileStep.Open -> open(step.wish)
        }
    }

    // The other one is newer than some phones.
    @Suppress("DEPRECATION")
    @SuppressLint("StartActivityAndCollapseDeprecated")
    private fun open(wish: Wish) {
        val intent = wish.intent(this)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startActivityAndCollapse(
                PendingIntent.getActivity(this, 1, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT),
            )
        } else {
            startActivityAndCollapse(intent)
        }
    }
}
