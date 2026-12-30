package io.github.kyleraykbs.kubecord

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log
import org.json.JSONObject

/**
 * The real service, alarms and receivers over a core that is made up: it
 * asks for a beat every 41.25 s, as Discord does, and logs when each came.
 */
class ProbeApp : KubecordApp() {
    private var due = 0L

    override val bridge = Bridge { request ->
        when (JSONObject(request).getString("do")) {
            "resume" -> {
                Log.i(TAG, "started; exact alarms ${exact()}, exempt ${exempt()}")
                onEvent("""{"type": "link", "state": "connecting"}""")
                onEvent("""{"type": "link", "state": "connected"}""")
                next()
            }
            "awake" -> {
                val power = getSystemService(PowerManager::class.java)
                val late = SystemClock.elapsedRealtime() - due
                Log.i(TAG, "beat ${late} ms late, asleep ${!power.isInteractive}, doze ${power.isDeviceIdleMode}")
                next()
            }
        }
        "null"
    }

    override fun startCore(config: String) = Unit

    private fun next() {
        due = SystemClock.elapsedRealtime() + BEAT_MS
        onEvent("""{"type": "due", "inMs": $BEAT_MS}""")
        onEvent("""{"type": "quiet"}""")
    }

    private fun exempt() = getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(packageName)
    private fun exact() = getSystemService(android.app.AlarmManager::class.java).let {
        android.os.Build.VERSION.SDK_INT < 31 || it.canScheduleExactAlarms()
    }

    companion object {
        const val TAG = "kubecord-probe"
        private const val BEAT_MS = 41_250L
    }
}

class ProbeReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val app = context.kubecord
        when (intent.action) {
            "start" -> {
                app.tokens.save("probe", "made up", "Probe")
                ConnectionService.start(context)
                app.model.resume()
            }
            "stop" -> app.model.logOut()
        }
    }
}
