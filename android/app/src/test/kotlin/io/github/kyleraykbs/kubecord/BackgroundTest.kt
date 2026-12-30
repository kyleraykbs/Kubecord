package io.github.kyleraykbs.kubecord

import android.Manifest
import android.app.AlarmManager
import android.app.Application
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.pm.ShortcutManager
import android.os.SystemClock
import androidx.core.app.NotificationCompat.MessagingStyle
import java.util.concurrent.CopyOnWriteArrayList
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowAlarmManager
import org.robolectric.shadows.ShadowPowerManager

/** Notifications and the connection's alarms, from made-up events of the Rust side. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], application = Application::class)
class BackgroundTest {
    private val context = RuntimeEnvironment.getApplication()
    private val system = context.getSystemService(NotificationManager::class.java)
    private val asked = CopyOnWriteArrayList<JSONObject>()
    private val bridge = Bridge { asked += JSONObject(it); "null" }
    private val notifications by lazy { Notifications(context, bridge, TokenStore(context)) }

    @Before fun allow() = shadowOf(context).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)

    private fun id(at: Long) = (at shl 22).toString()

    private fun happen(event: String, on: Notifications = notifications) {
        on.onEvent(json.decodeFromString<Event>(event))
        on.settle()
    }

    private fun message(at: Long, text: String, channel: String = "10", kind: String = "dm", on: Notifications = notifications) = happen(
        """{"type": "message", "channel": "$channel", "kind": "$kind", "title": "Ann", "group": ${kind != "dm"}, "message": "${id(at)}",
            "sender": {"id": "2", "name": "Ann", "avatar": "x"}, "text": "$text", "millis": ${Notifications.sentAt(id(at))}}""",
        on,
    )

    private fun up(channel: String): Notification? = system.activeNotifications.firstOrNull { it.tag == channel }?.notification
    private fun group() = system.activeNotifications.any { it.id == Notifications.GROUP_ID }
    private fun lines(channel: String = "10") =
        MessagingStyle.extractMessagingStyleFromNotification(up(channel)!!)!!.messages.map { it.text.toString() }

    @Test
    fun aConversationIsOneNotification() {
        message(1_000, "hi")
        message(2_000, "are you there?")
        message(3_000, "look", channel = "20", kind = "mention")
        assertEquals(listOf("hi", "are you there?"), lines())
        assertEquals(Notifications.DMS, up("10")!!.channelId)
        assertEquals(Notifications.MENTIONS, up("20")!!.channelId)
        assertEquals(3, system.activeNotifications.size) // Two and their group.
        assertEquals("10", up("10")!!.shortcutId)
        val shortcuts = context.getSystemService(ShortcutManager::class.java).dynamicShortcuts.map { it.id }
        assertTrue(shortcuts.containsAll(listOf("10", "20")))
    }

    @Test
    fun readingTakesAwayWhatWasRead() {
        message(1_000, "first")
        message(2_000, "second")
        happen("""{"type": "read", "channel": "10", "upTo": "${id(1_000)}"}""")
        assertEquals(listOf("second"), lines())
        assertTrue(group())
        happen("""{"type": "read", "channel": "10", "upTo": "${id(2_000)}"}""")
        assertNull(up("10"))
        assertFalse(group())
    }

    @Test
    fun aDeletedMessageGoes() {
        message(1_000, "oops")
        message(2_000, "meant for you")
        happen("""{"type": "deleted", "channel": "10", "message": "${id(1_000)}"}""")
        assertEquals(listOf("meant for you"), lines())
    }

    /** The process ends; what is up is picked up again, and checked against what was read. */
    @Test
    fun aRestartKeepsTheConversation() {
        message(1_000, "before")
        val again = Notifications(context, bridge, TokenStore(context))
        happen("""{"type": "synced"}""", again)
        assertEquals("[\"10\"]", asked.last { it.getString("do") == "notified" }.getJSONArray("channels").toString())
        message(2_000, "after", on = again)
        assertEquals(listOf("before", "after"), lines())
        happen("""{"type": "read", "channel": "10", "upTo": "${id(2_000)}"}""", again)
        assertNull(up("10"))
    }

    @Test
    fun aReplyShowsIsSentAndClearsWhenItArrived() {
        message(1_000, "dinner?")
        notifications.reply("10", "yes")
        notifications.settle()
        assertEquals(listOf("dinner?", "yes"), lines())
        assertEquals("yes", asked.single { it.getString("do") == "reply" }.getString("text"))
        // Your own message counts as reading the channel.
        happen("""{"type": "read", "channel": "10", "upTo": "${id(5_000)}"}""")
        assertNull(up("10"))
    }

    @Test
    fun aReplyThatFailedSaysSo() {
        message(1_000, "dinner?")
        notifications.reply("10", "yes")
        happen("""{"type": "unsent", "channel": "10", "text": "yes"}""")
        val last = MessagingStyle.extractMessagingStyleFromNotification(up("10")!!)!!.messages.last()
        assertEquals("Not sent", last.person!!.name)
        assertEquals("yes", last.text)
    }

    @Test
    fun onlyTheReplyCanBeWrittenInto() {
        message(1_000, "hi")
        val notification = up("10")!!
        val (reply, read) = notification.actions.toList()
        fun mutable(intent: PendingIntent) = shadowOf(intent).flags and PendingIntent.FLAG_MUTABLE != 0
        assertTrue(mutable(reply.actionIntent))
        assertFalse(mutable(read.actionIntent) || mutable(notification.contentIntent) || mutable(notification.deleteIntent))
        notifications.markRead("10")
        notifications.settle()
        assertEquals("10", asked.single { it.getString("do") == "markRead" }.getString("channel"))
        assertNull(up("10"))
    }

    /** The same server channel on two accounts is two conversations. */
    @Test
    fun eachAccountHasItsOwn() {
        context.getSharedPreferences("login", 0).edit()
            .putString("token", "x").putString("name", "Robin").putString("token.60", "y").putString("name.60", "Sky").commit()
        message(1_000, "for Robin", channel = "10\", \"account\": \"main")
        message(1_000, "for Sky", channel = "10\", \"account\": \"60")
        assertEquals(listOf("for Robin"), lines("main/10"))
        assertEquals(listOf("for Sky"), lines("60/10"))
        assertEquals("Sky", up("60/10")!!.extras.getString("android.subText"))
        notifications.reply("60/10", "yes")
        notifications.settle()
        val reply = asked.single { it.getString("do") == "reply" }
        assertEquals("60 10", reply.getString("account") + " " + reply.getString("channel"))
        happen("""{"type": "removal", "account": "60", "title": "Ann removed you as a friend", "text": "", "picture": null}""")
        assertEquals(Notifications.REMOVALS, system.activeNotifications.single { it.id == Notifications.REMOVAL_ID }.notification.channelId)
        notifications.clear("60")
        notifications.settle()
        assertNull(up("60/10"))
        assertEquals(listOf("for Robin"), lines("main/10"))
        assertTrue(group() && system.activeNotifications.none { it.id == Notifications.REMOVAL_ID })
    }

    /** A login saved before there could be several is still there. */
    @Test
    fun theOldLoginIsKept() {
        val store = context.getSharedPreferences("login", 0)
        store.edit().putString("token", "sealed").putString("name", "Robin").commit()
        val tokens = TokenStore(context)
        assertEquals(listOf("main"), tokens.accounts)
        assertEquals("main Robin", "${tokens.front} ${tokens.name("main")}")
        store.edit().putString("token.60", "sealed too").putString("name.60", "Sky").commit()
        tokens.front = "60"
        assertEquals("60", TokenStore(context).front)
        tokens.remove("60")
        assertEquals("main", tokens.front)
        assertEquals("sealed", store.getString("token", null))
        tokens.remove("main")
        assertFalse(tokens.saved)
    }

    @Test
    fun loggingOutLeavesNothing() {
        message(1_000, "hi")
        notifications.clear()
        notifications.settle()
        assertEquals(0, system.activeNotifications.size)
        assertTrue(context.getSystemService(ShortcutManager::class.java).dynamicShortcuts.isEmpty())
    }

    @Test
    fun theAlarmFollowsTheNextBeatAndTheWakelockIsShort() {
        ShadowAlarmManager.setCanScheduleExactAlarms(true)
        val connection = Connection(context, bridge)
        fun tell(event: String) = connection.onEvent(json.decodeFromString<Event>(event))
        fun alarms() = shadowOf(context.getSystemService(AlarmManager::class.java)).scheduledAlarms
        fun held() = ShadowPowerManager.getLatestWakeLock()?.isHeld == true

        tell("""{"type": "link", "state": "connecting"}""")
        assertTrue(held())
        tell("""{"type": "due", "inMs": 41250}""")
        tell("""{"type": "due", "inMs": 41250}""")
        assertEquals(SystemClock.elapsedRealtime() + 42_250, alarms().single().triggerAtMs)
        tell("""{"type": "link", "state": "connected"}""")
        tell("""{"type": "quiet"}""")
        assertFalse(held())
        connection.woken()
        assertTrue(held())
        assertEquals("awake", asked.last().getString("do"))
        assertEquals(Connection.State.CONNECTED, connection.state)
        tell("""{"type": "link", "state": "signedOut"}""")
        assertFalse(held())
        assertTrue(alarms().isEmpty())
        assertEquals(Connection.State.STOPPED, connection.state)
    }

    /** There is no Keystore on the PC, as when a phone's does not answer. */
    @Test
    fun aLoginSurvivesAKeystoreThatDoesNotAnswer() {
        context.getSharedPreferences("login", 0).edit().putString("token", "bm90IGEgdG9rZW4gYXQgYWxs").commit()
        assertTrue(TokenStore(context).load().isEmpty())
        assertTrue(TokenStore(context).saved)
    }
}
