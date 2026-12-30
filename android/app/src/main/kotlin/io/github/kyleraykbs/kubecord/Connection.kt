package io.github.kyleraykbs.kubecord

import android.annotation.SuppressLint
import android.app.AlarmManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import androidx.core.content.getSystemService

/**
 * Keeps the Rust side's connection to Discord alive while no screen is up.
 *
 * Discord only pushes to its own app, so ours has to stay connected. Discord
 * drops a connection that is silent for longer than its heartbeat (about
 * 41 s), and the phone's timers stop while it sleeps: an alarm wakes it for
 * each beat, a wakelock holds it for the moment that takes, and between beats
 * nothing runs. While the phone is awake the Rust side is first and the alarm
 * is moved on before it goes off.
 */
class Connection(private val context: Context, private val bridge: Bridge) {
    enum class State { CONNECTING, CONNECTED, OFFLINE, STOPPED }

    @Volatile var state = State.CONNECTING
        private set

    /** Told of every new [state], from any thread. */
    @Volatile var onState: (State) -> Unit = {}

    private val alarms = context.getSystemService<AlarmManager>()!!
    private val awake = context.getSystemService<PowerManager>()!!
        .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "kubecord:connection").apply { setReferenceCounted(false) }
    private var online = true
    private var linked = State.CONNECTING

    fun watchNetwork() {
        context.getSystemService<ConnectivityManager>()!!.registerDefaultNetworkCallback(
            object : ConnectivityManager.NetworkCallback() {
                // Also called right after a network becomes the default one.
                // Blocked: battery saving keeps us off it.
                override fun onBlockedStatusChanged(network: Network, blocked: Boolean) =
                    network(if (blocked) null else network.toString())

                override fun onLost(network: Network) = network(null)
            },
        )
    }

    private fun network(id: String?) {
        if (id != null) hold()
        bridge.ask("network", "id" to id)
        show { online = id != null }
    }

    fun onEvent(event: Event) {
        when (event.type) {
            "due" -> wakeIn(event.inMs)
            "quiet" -> release()
            "link" -> {
                if (event.state == "connecting") hold()
                val now = when (event.state) {
                    "connected" -> State.CONNECTED
                    "signedOut", "stopped" -> State.STOPPED
                    else -> State.CONNECTING
                }
                if (now == State.STOPPED) rest()
                show { linked = now }
            }
        }
    }

    private fun show(change: () -> Unit) = synchronized(this) {
        change()
        val now = if (linked != State.STOPPED && !online) State.OFFLINE else linked
        if (now != state) {
            state = now
            onState(now)
        }
    }

    /** Until the Rust side says it is done, and never for long. */
    private fun hold() = synchronized(awake) { awake.acquire(HOLD_MS) }

    private fun release() = synchronized(awake) { if (awake.isHeld) awake.release() }

    /** The alarm went off. */
    fun woken() {
        hold()
        bridge.ask("awake")
    }

    @SuppressLint("MissingPermission") // Exempt from battery saving, or not exact.
    private fun wakeIn(ms: Long) {
        val at = SystemClock.elapsedRealtime() + ms + LATER_MS
        // Exact ones are for apps exempt from battery saving. Without that
        // the system may be minutes late, and the connection may drop.
        val exact = Build.VERSION.SDK_INT < 31 || alarms.canScheduleExactAlarms()
        runCatching {
            if (exact) {
                alarms.setExactAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, at, alarm())
            } else {
                alarms.setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, at, alarm())
            }
        }.onFailure { Log.w(TAG, "no alarm for the connection", it) }
    }

    /** Nothing to keep alive any more. */
    fun rest() {
        alarms.cancel(alarm())
        release()
    }

    private fun alarm() = PendingIntent.getBroadcast(
        context, 0, Intent(context, AlarmReceiver::class.java),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

    companion object {
        const val TAG = "kubecord"
        private const val HOLD_MS = 20_000L

        /** Leaves the Rust side's own timer the first go. */
        private const val LATER_MS = 1_000L
    }
}

class AlarmReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) = context.kubecord.connection.woken()
}

/** Holds the process in place for [Connection], from logging in to logging out. */
class ConnectionService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val app = kubecord
        val type = if (Build.VERSION.SDK_INT >= 34) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0
        up = true
        try {
            val state = app.connection.state
            ServiceCompat.startForeground(this, Notifications.CONNECTED_ID, app.notifications.connected(state), type)
            // It changed in between.
            app.connection.state.let { if (it != state) app.notifications.showConnected(it) }
        } catch (refused: IllegalStateException) {
            // Restarted at a moment Android does not allow it; the next
            // start (opening the app, a reboot) puts it right.
            Log.w(Connection.TAG, "the connection may not run in the background now", refused)
            up = false
            stopSelf()
            return START_NOT_STICKY
        }
        if (!app.tokens.saved) {
            stopSelf()
            return START_NOT_STICKY
        }
        return START_STICKY
    }

    override fun onDestroy() {
        up = false
        super.onDestroy()
    }

    companion object {
        /** It runs, so its notification is up, or will be: Android may hold
         * that back for its first seconds and does not list it until then. */
        @Volatile var up = false
            private set

        /** Starts it if someone is logged in. */
        fun start(context: Context) {
            if (!context.kubecord.tokens.saved) return
            try {
                ContextCompat.startForegroundService(context, Intent(context, ConnectionService::class.java))
            } catch (refused: IllegalStateException) {
                Log.w(Connection.TAG, "the connection may not start in the background now", refused)
            }
        }

        fun stop(context: Context) {
            context.stopService(Intent(context, ConnectionService::class.java))
        }
    }
}

/** After a restart of the phone or an update of the app. */
class RestartReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.action) {
            Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED -> ConnectionService.start(context)
        }
    }
}
