// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

package freight

import android.app.KeyguardManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import androidx.annotation.StringRes
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import freight.commander.R
import freight.core.ConnectionState
import java.util.UUID
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.launch

private const val CHANNEL = "connection"
private const val ID = 1

/**
 * What the person has tapped in the notification. Other apps can open this one too, so the
 * notification also says something that only this process knows.
 */
enum class FromNotification {
    Show, Stop;

    fun intent(context: Context): Intent = Intent(context, MainActivity::class.java)
        .setAction(name)
        .putExtra(SECRET, secret)
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)

    companion object {
        private const val SECRET = "secret"
        private val secret = UUID.randomUUID().toString()

        fun read(intent: Intent): FromNotification? {
            // Anything can be in an intent of another app.
            // Android opens the app from the list of the last ones with what it was opened with before.
            if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return null
            val isOurs = runCatching { intent.getStringExtra(SECRET) == secret }.getOrDefault(false)
            return entries.find { isOurs && it.name == intent.action }
        }
    }
}

/** The notification that belongs to each connection. */
class ConnectionNotification(private val context: Context) : ConnectionSign {
    private val manager by lazy {
        context.getSystemService(NotificationManager::class.java).apply {
            val channel = NotificationChannel(CHANNEL, context.getString(R.string.notify_channel), NotificationManager.IMPORTANCE_LOW)
            channel.description = context.getString(R.string.notify_channel_about)
            channel.setShowBadge(false)
            createNotificationChannel(channel)
        }
    }

    override val isVisible: Boolean
        get() = manager.areNotificationsEnabled() &&
            manager.getNotificationChannel(CHANNEL)?.importance != NotificationManager.IMPORTANCE_NONE

    override fun show(): Boolean = try {
        // Makes sure of the channel.
        manager
        context.startForegroundService(Intent(context, ConnectionService::class.java))
        true
    } catch (_: IllegalStateException) {
        // The app isn't on the screen any more.
        false
    }
}

/**
 * Keeps the app running while a Mac is connected, and shows that. Only this app can reach it. If
 * Android ends it, nothing starts it again: only the person does that.
 */
class ConnectionService : Service() {
    private val macs get() = (application as FreightApp).macs
    private val manager by lazy { getSystemService(NotificationManager::class.java) }
    private val awake by lazy {
        power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "freight:copy")
            .apply { setReferenceCounted(false) }
    }
    private val keyguard by lazy { getSystemService(KeyguardManager::class.java) }
    private val power by lazy { getSystemService(PowerManager::class.java) }
    private var isHidden by mutableStateOf(false)
    private var scope: CoroutineScope? = null
    private var last = 0

    // Only Android itself can send this.
    private val changes = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            isHidden = hides()
            // At once: somebody is about to look.
            post(macs.macs.orEmpty().filter { it.isWanted })
            macs.signChanged()
        }
    }
    private var hears = false

    override fun onBind(intent: Intent): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        last = startId
        isHidden = hides()
        val mac = macs.macs?.toShow()
        try {
            // Android expects this after every start, even if the connection is over already.
            startForeground(ID, notification(mac), ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
        } catch (_: IllegalStateException) {
            stopSelf()
            return START_NOT_STICKY
        }
        macs.signed(true)
        if (intent?.action == STOP) macs.disconnectAll()
        if (scope == null) scope = MainScope().also { it.launch { follow() } }
        if (!hears) {
            hears = true
            val filter = IntentFilter(NotificationManager.ACTION_APP_BLOCK_STATE_CHANGED)
            filter.addAction(NotificationManager.ACTION_NOTIFICATION_CHANNEL_BLOCK_STATE_CHANGED)
            filter.addAction(Intent.ACTION_SCREEN_OFF)
            filter.addAction(Intent.ACTION_SCREEN_ON)
            filter.addAction(Intent.ACTION_USER_PRESENT)
            registerReceiver(changes, filter)
        }
        // What follows below hears only of changes.
        if (macs.macs?.toShow() == null) stopSelfResult(startId)
        return START_NOT_STICKY
    }

    /** With the screen off, too: the phone can be locked a moment later, and nothing says so. */
    private fun hides() = !power.isInteractive || keyguard.isKeyguardLocked

    private fun post(wanted: List<MacRow>) {
        val mac = wanted.toShow() ?: return
        val notification = notification(mac, wanted.count { it.state == ConnectionState.Connected })
        try {
            // Like the first one. Android can show them in another order if they come in two ways, and
            // then one with a name could replace the one for a locked phone.
            startForeground(ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
        } catch (_: IllegalStateException) {
            // Android has ended the state of this service meanwhile, but not yet the service.
            manager.notify(ID, notification)
        }
    }

    private suspend fun follow() {
        snapshotFlow { macs.macs.orEmpty().filter { it.isWanted } to isHidden }.conflate().collect { (wanted, _) ->
            val mac = wanted.toShow()
            if (mac == null) {
                // Not if the person has just connected again.
                stopSelfResult(last)
                return@collect
            }
            stayAwake(mac.isCopying && mac.state == ConnectionState.Connected)
            post(wanted)
            // Nobody reads faster, and Android drops what comes too often.
            delay(PACE)
        }
    }

    /** Until the copy or the connection ends. The time is only for a Mac that hangs in the middle. */
    private fun stayAwake(isCopying: Boolean) {
        if (isCopying) awake.acquire(LONGEST_SILENCE) else if (awake.isHeld) awake.release()
    }

    override fun onDestroy() {
        scope?.cancel()
        if (hears) unregisterReceiver(changes)
        if (awake.isHeld) awake.release()
        macs.signed(false)
        super.onDestroy()
    }

    private fun notification(mac: MacRow?, count: Int = 1): Notification {
        val name = mac?.shownName(this).orEmpty()
        val copy = mac?.copy.takeIf { mac?.isCopying == true }
        // What everybody sees who picks up the locked phone: neither names nor numbers. Many people
        // let Android show everything there, so it isn't enough to call the rest private.
        val isConnected = mac == null || mac.state == ConnectionState.Connected
        val public = builder(getString(if (isConnected) R.string.connection_to_mac else status(mac)))
            // Otherwise Android can hide this too.
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .build()
        if (hides()) return public
        val title = getString(mac?.headline() ?: R.string.connection_to_mac, name)
        return builder(title).run {
            if (copy != null) {
                setContentText(resources.getQuantityString(R.plurals.copy_count, copy.files.quantity(), number(copy.filesDone), number(copy.files)))
                setProgress(STEPS, (copy.fraction * STEPS).toInt(), copy.bytes == 0uL && copy.files == 0uL)
            } else if (count > 1) {
                setContentText(getString(R.string.connection_several))
            }
            setVisibility(Notification.VISIBILITY_PRIVATE)
            setPublicVersion(public)
            addAction(action(R.string.notify_stop, if (copy != null) open(FromNotification.Stop) else tell(STOP)))
            addAction(action(R.string.notify_show, open(FromNotification.Show)))
            build()
        }
    }

    private fun builder(title: String) = Notification.Builder(this, CHANNEL)
        .setSmallIcon(R.drawable.ic_notification)
        .setContentTitle(title)
        .setCategory(Notification.CATEGORY_SERVICE)
        .setOngoing(true)
        .setOnlyAlertOnce(true)
        .setShowWhen(false)
        .setContentIntent(open(FromNotification.Show))
        // From Android 14 on, people can swipe it away, and then it comes back.
        .setDeleteIntent(tell(AGAIN))
        .apply {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
            }
        }

    private fun action(@StringRes text: Int, intent: PendingIntent) =
        Notification.Action.Builder(null as Icon?, getString(text), intent).build()

    private fun open(what: FromNotification) = PendingIntent.getActivity(
        this, 0, what.intent(this), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

    private fun tell(what: String) = PendingIntent.getService(
        this, 0, Intent(this, ConnectionService::class.java).setAction(what), PendingIntent.FLAG_IMMUTABLE,
    )

    private companion object {
        const val STOP = "stop"
        const val AGAIN = "again"
        const val PACE = 1_000L
        const val STEPS = 1_000
        const val LONGEST_SILENCE = 10 * 60_000L
    }
}
