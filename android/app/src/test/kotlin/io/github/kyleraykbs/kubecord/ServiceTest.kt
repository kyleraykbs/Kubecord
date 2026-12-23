package io.github.kyleraykbs.kubecord

import android.content.Intent
import android.app.NotificationManager
import android.app.Service
import android.Manifest
import android.os.Looper
import java.util.concurrent.CopyOnWriteArrayList
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowPowerManager

/** The whole app over a made-up core, for what starts and stops it. */
class MadeUpApp : KubecordApp() {
    val asked = CopyOnWriteArrayList<JSONObject>()
    var config = JSONObject()

    override val bridge = Bridge { asked += JSONObject(it); "null" }
    override fun startCore(config: String) {
        this.config = JSONObject(config)
    }

    fun happen(event: String) = onEvent(event)
}

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], application = MadeUpApp::class)
class ServiceTest {
    private val app = RuntimeEnvironment.getApplication() as MadeUpApp
    private val started get() = shadowOf(app).nextStartedService?.component?.className

    /** A login as if saved: the Keystore is not there on the PC. */
    private fun logIn() = app.getSharedPreferences("login", 0).edit().putString("token", "x").commit()

    @Test
    fun aRestartBringsItBackOnlyWithALogin() {
        assertEquals(false, app.config.getBoolean("focused"))
        RestartReceiver().onReceive(app, Intent(Intent.ACTION_BOOT_COMPLETED))
        assertNull(started)
        logIn()
        RestartReceiver().onReceive(app, Intent(Intent.ACTION_BOOT_COMPLETED))
        assertEquals(ConnectionService::class.java.name, started)
        RestartReceiver().onReceive(app, Intent(Intent.ACTION_MY_PACKAGE_REPLACED))
        assertEquals(ConnectionService::class.java.name, started)
        RestartReceiver().onReceive(app, Intent("something else"))
        assertNull(started)
    }

    @Test
    fun itStaysAndSaysHowTheConnectionIs() {
        logIn()
        val service = Robolectric.buildService(ConnectionService::class.java).create().get()
        assertEquals(Service.START_STICKY, service.onStartCommand(null, 0, 1))
        val up = shadowOf(service).lastForegroundNotification
        assertNotNull(up)
        assertEquals(Notifications.CONNECTED, up.channelId)
        assertEquals("Listening for messages", app.notifications.connected(Connection.State.CONNECTED).extras.getString("android.title"))
    }

    /** Android holds the notification back at first, and does not list it. */
    @Test
    fun aConnectionMadeBeforeItIsUpIsSaid() {
        logIn()
        shadowOf(app).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        val system = app.getSystemService(NotificationManager::class.java)
        fun said() = system.activeNotifications.firstOrNull { it.id == Notifications.CONNECTED_ID }
            ?.notification?.extras?.getString("android.title")
        val service = Robolectric.buildService(ConnectionService::class.java).create()
        service.get().onStartCommand(null, 0, 1)
        system.cancelAll()
        assertNull(said())
        app.happen("""{"type": "link", "state": "connected"}""")
        assertEquals("Listening for messages", said())
        // Stopped: nothing is put up again.
        service.destroy()
        system.cancelAll()
        app.happen("""{"type": "link", "state": "down"}""")
        assertNull(said())
    }

    @Test
    fun theAlarmReachesTheCore() {
        AlarmReceiver().onReceive(app, Intent())
        assertTrue(app.asked.any { it.getString("do") == "awake" })
    }

    /** No screen is up: this is all there is to see and hear of a call. */
    @Test
    fun aCallRingsWithTheAppClosed() {
        shadowOf(app).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        val system = app.getSystemService(NotificationManager::class.java)
        fun ringing() = system.activeNotifications.firstOrNull { it.id == CallCenter.RING_ID }?.notification
        app.happen("""{"type": "ring", "channel": "30", "name": "Ann", "avatar": null, "group": false, "silent": false}""")
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals(CallCenter.RINGING, ringing()!!.channelId)
        assertNotNull(ringing()!!.fullScreenIntent)
        assertTrue(ShadowPowerManager.getLatestWakeLock().isHeld)
        app.happen("""{"type": "ringStopped", "channel": "30"}""")
        shadowOf(Looper.getMainLooper()).idle()
        assertNull(ringing())
        assertTrue(app.asked.none { it.getString("do") == "acceptCall" })
    }

    @Test
    fun loggingOutOfOneKeepsTheOther() {
        logIn()
        app.getSharedPreferences("login", 0).edit().putString("token.60", "y").commit()
        app.happen("""{"type": "loggedOut", "account": "main"}""")
        assertNull(shadowOf(app).nextStoppedService)
        assertEquals("60", app.tokens.front)
        app.happen("""{"type": "loggedOut", "account": "60"}""")
        assertEquals(ConnectionService::class.java.name, shadowOf(app).nextStoppedService.component!!.className)
    }

    @Test
    fun beingLoggedOutByDiscordStopsIt() {
        app.happen("""{"type": "link", "state": "signedOut"}""")
        assertEquals(ConnectionService::class.java.name, shadowOf(app).nextStoppedService.component!!.className)
        assertEquals(Connection.State.STOPPED, app.connection.state)
    }
}
