package io.github.kyleraykbs.kubecord

import android.Manifest
import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.PowerManager
import android.util.Log
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.core.app.NotificationChannelCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.Person
import androidx.core.app.RemoteInput
import androidx.core.content.ContextCompat
import androidx.core.content.LocusIdCompat
import androidx.core.content.getSystemService
import androidx.core.content.pm.ShortcutInfoCompat
import androidx.core.content.pm.ShortcutManagerCompat
import androidx.core.graphics.drawable.IconCompat
import java.util.concurrent.Executors
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONArray

/**
 * One notification per conversation, showing what the Rust side tells of
 * (which messages notify is decided there, by the desktop's rules).
 */
class Notifications(private val context: Context, private val bridge: Bridge, private val tokens: TokenStore) {
    /** One line of a conversation; no [sender]: you wrote it. */
    private class Line(val id: String?, val text: String, val millis: Long, val sender: Person?)

    private class Conversation(val kind: String, val title: String, val group: Boolean, val icon: Bitmap?) {
        val lines = mutableListOf<Line>()
    }

    private val manager = NotificationManagerCompat.from(context)
    private val shown = HashMap<String, Conversation>()

    /** One at a time, in the order things happened. */
    private val work = Executors.newSingleThreadExecutor()
    private val awake = context.getSystemService<PowerManager>()!!
        .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "kubecord:notification")

    init {
        val high = NotificationManagerCompat.IMPORTANCE_HIGH
        manager.createNotificationChannelsCompat(
            listOf(
                channel(DMS, high, "Direct messages", "Messages in DMs and groups"),
                channel(MENTIONS, high, "Mentions", "When someone mentions you in a server"),
                channel(
                    SERVERS, NotificationManagerCompat.IMPORTANCE_DEFAULT, "Server messages",
                    "Channels set to notify for every message",
                ),
                channel(
                    REMOVALS, NotificationManagerCompat.IMPORTANCE_DEFAULT, "Removals",
                    "When a friend, group or server removes you",
                ),
                channel(
                    CONNECTED, NotificationManagerCompat.IMPORTANCE_MIN, "Connection",
                    "Shown while Kubecord listens for messages",
                ),
            ),
        )
    }

    private fun channel(id: String, importance: Int, name: String, about: String) =
        NotificationChannelCompat.Builder(id, importance).setName(name).setDescription(about).setShowBadge(id != CONNECTED)
            .setVibrationEnabled(importance == NotificationManagerCompat.IMPORTANCE_HIGH).build()

    fun onEvent(event: Event) = later {
        when (event.type) {
            "message" -> event.sender?.let { sender ->
                val person = Person.Builder().setKey(sender.id).setName(sender.name)
                    .setIcon(picture(sender.avatar)?.let(IconCompat::createWithBitmap)).build()
                add(event, Line(event.message, event.text, event.millis, person))
            }
            "missed" -> add(event, Line(null, event.text, event.millis, Person.Builder().setName(event.title).build()))
            "read" -> drop(event.place) { it.sender == null || it.millis <= sentAt(event.upTo) }
            "deleted" -> drop(event.place) { it.id == event.message }
            "unsent" -> unsent(event.place, event.text)
            // A fresh session: what is still up may have been read elsewhere.
            "synced" -> bridge.ask(
                "notified", "account" to event.account,
                "channels" to JSONArray(up().map { it.tag }.filter { accountOf(it) == event.account || accountOf(it).isEmpty() }.map(::channelOf)),
            )
            "removal" -> removal(event)
            "tokenRefused" -> loggedOut(event.account)
        }
    }

    /** In turn, and before the phone goes back to sleep. */
    private fun later(what: () -> Unit) {
        synchronized(awake) { awake.acquire(HOLD_MS) }
        work.execute {
            try {
                what()
            } catch (failed: RuntimeException) {
                // Never its text: it may quote a message.
                Log.w(Connection.TAG, "a notification failed: ${failed.javaClass.simpleName}")
            } finally {
                synchronized(awake) { if (awake.isHeld) runCatching { awake.release() } }
            }
        }
    }

    /** For tests: everything asked for so far has been done. */
    fun settle() {
        work.submit {}.get()
    }

    private val system get() = context.getSystemService<NotificationManager>()!!

    private fun up() = system.activeNotifications.filter { it.id == MESSAGES_ID }

    /** What is up in a channel; read back from its notification if the app was restarted since. */
    private fun conversation(channel: String): Conversation? {
        shown[channel]?.let { return it }
        val old = up().firstOrNull { it.tag == channel }?.notification ?: return null
        val style = NotificationCompat.MessagingStyle.extractMessagingStyleFromNotification(old) ?: return null
        val kind = when (old.channelId) {
            DMS -> "dm"
            MENTIONS -> "mention"
            else -> "server"
        }
        val read = Conversation(kind, old.extras.getString(TITLE).orEmpty(), style.isGroupConversation, null)
        style.messages.mapTo(read.lines) { Line(it.extras.getString(ID), it.text.toString(), it.timestamp, it.person) }
        shown[channel] = read
        return read
    }

    private fun add(event: Event, line: Line) {
        val old = conversation(event.place)
        // A mention among a server's messages keeps the notification loud.
        val kind = if (old?.kind == "mention") "mention" else event.kind
        val conversation = Conversation(kind, event.title, event.group, event.picture?.let(::picture))
        old?.lines?.filterTo(conversation.lines) { line.id == null || it.id != line.id }
        conversation.lines += line
        while (conversation.lines.size > MOST_LINES) conversation.lines.removeAt(0)
        shown[event.place] = conversation
        post(event.place, conversation, alert = true)
    }

    private fun drop(channel: String, gone: (Line) -> Boolean) {
        // One from before the app was updated has no account in its name.
        val conversation = conversation(channel) ?: return manager.cancel(channelOf(channel), MESSAGES_ID)
        if (!conversation.lines.removeAll(gone)) return
        if (conversation.lines.none { it.sender != null }) cancel(channel) else post(channel, conversation, alert = false)
    }

    private fun cancel(channel: String) {
        shown.remove(channel)
        manager.cancel(channel, MESSAGES_ID)
        tidy(channel)
    }

    /** The group's own notification goes with its last conversation. */
    private fun tidy(gone: String) {
        if (up().none { it.tag != gone }) manager.cancel(GROUP_ID)
    }

    /**
     * Your reply shows at once, which also ends the reply box's spinner; the
     * conversation goes when Discord has the message.
     */
    fun reply(channel: String, text: String) = later {
        conversation(channel)?.let {
            it.lines += Line(null, text, System.currentTimeMillis(), null)
            post(channel, it, alert = false)
        }
        bridge.ask("reply", "account" to accountOf(channel), "channel" to channelOf(channel), "text" to text)
    }

    fun markRead(channel: String) = later {
        bridge.ask("markRead", "account" to accountOf(channel), "channel" to channelOf(channel))
        cancel(channel)
    }

    fun dismissed(channel: String) = later {
        shown.remove(channel)
        tidy(channel)
    }

    private fun unsent(channel: String, text: String) {
        val conversation = conversation(channel) ?: Conversation("dm", "Message not sent", false, null)
        conversation.lines.removeAll { it.sender == null && it.text == text }
        conversation.lines += Line(null, text, System.currentTimeMillis(), Person.Builder().setName("Not sent").build())
        shown[channel] = conversation
        post(channel, conversation, alert = true)
    }

    private fun post(channel: String, conversation: Conversation, alert: Boolean) {
        val last = conversation.lines.last()
        val style = NotificationCompat.MessagingStyle(Person.Builder().setName("You").build())
            .setGroupConversation(conversation.group)
        if (conversation.group) style.conversationTitle = conversation.title
        for (line in conversation.lines) {
            val message = NotificationCompat.MessagingStyle.Message(line.text, line.millis, line.sender)
            line.id?.let { message.extras.putString(ID, it) }
            style.addMessage(message)
        }
        shortcut(channel, conversation)
        val replying = NotificationCompat.Action.Builder(R.drawable.send, "Reply", act(ACTION_REPLY, channel, writes = true))
            .addRemoteInput(RemoteInput.Builder(REPLY).setLabel("Reply").build())
            .setSemanticAction(NotificationCompat.Action.SEMANTIC_ACTION_REPLY)
            .setShowsUserInterface(false).setAllowGeneratedReplies(true).build()
        val reading = NotificationCompat.Action.Builder(R.drawable.notification, "Mark as Read", act(ACTION_READ, channel))
            .setSemanticAction(NotificationCompat.Action.SEMANTIC_ACTION_MARK_AS_READ).setShowsUserInterface(false).build()
        val kind = when (conversation.kind) {
            "dm" -> DMS
            "mention" -> MENTIONS
            else -> SERVERS
        }
        notify(
            channel, MESSAGES_ID,
            NotificationCompat.Builder(context, kind).setSmallIcon(R.drawable.notification)
                .setStyle(style).setLargeIcon(conversation.icon).setSubText(whose(accountOf(channel)))
                .setCategory(NotificationCompat.CATEGORY_MESSAGE)
                .setWhen(last.millis).setShowWhen(true)
                .setShortcutId(channel).setLocusId(LocusIdCompat(channel))
                .setContentIntent(open(channel)).setAutoCancel(true)
                .setDeleteIntent(act(ACTION_DISMISSED, channel))
                .setGroup(GROUP).setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_CHILDREN)
                .setOnlyAlertOnce(!alert).setSilent(!alert)
                .addExtras(Bundle().apply { putString(TITLE, conversation.title) })
                .addAction(replying).addAction(reading).build(),
        )
        notify(
            null, GROUP_ID,
            NotificationCompat.Builder(context, kind).setSmallIcon(R.drawable.notification)
                .setGroup(GROUP).setGroupSummary(true).setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_CHILDREN)
                .setContentIntent(open(null)).setAutoCancel(true).build(),
        )
    }

    /** What makes Android list it among the conversations. */
    private fun shortcut(channel: String, conversation: Conversation) {
        val person = conversation.lines.lastOrNull { it.sender != null }?.sender
        val shortcut = ShortcutInfoCompat.Builder(context, channel)
            .setShortLabel(conversation.title.ifEmpty { "Conversation" }).setLongLived(true)
            .setLocusId(LocusIdCompat(channel)).setIntent(openIntent(channel))
        if (conversation.icon != null) shortcut.setIcon(IconCompat.createWithBitmap(conversation.icon))
        if (!conversation.group && person != null) shortcut.setPerson(person)
        runCatching { ShortcutManagerCompat.pushDynamicShortcut(context, shortcut.build()) }
    }

    /** The quiet one the connection's service needs. */
    fun connected(state: Connection.State): Notification =
        NotificationCompat.Builder(context, CONNECTED).setSmallIcon(R.drawable.notification)
            .setContentTitle(
                when (state) {
                    Connection.State.CONNECTED -> "Listening for messages"
                    Connection.State.CONNECTING -> "Connecting…"
                    Connection.State.OFFLINE -> "Waiting for a network"
                    Connection.State.STOPPED -> "Not connected"
                },
            )
            .setContentIntent(open(null)).setOngoing(true).setSilent(true).setShowWhen(false)
            .setPriority(NotificationCompat.PRIORITY_MIN)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_DEFERRED).build()

    /** Only while the service has it up. */
    fun showConnected(state: Connection.State) {
        if (system.activeNotifications.any { it.id == CONNECTED_ID }) notify(null, CONNECTED_ID, connected(state))
    }

    /** Whose it is, where that is not plain. */
    private fun whose(account: String) = if (tokens.accounts.size > 1) tokens.name(account) else null

    /** Discord no longer takes the login: otherwise it would just go quiet. */
    private fun loggedOut(account: String) {
        val name = whose(account)
        notify(
            account, LOGGED_OUT_ID,
            NotificationCompat.Builder(context, DMS).setSmallIcon(R.drawable.notification)
                .setContentTitle(if (name == null) "You were logged out" else "$name was logged out")
                .setContentText("Log in again to get your messages on this phone.")
                .setContentIntent(open(null)).setAutoCancel(true).build(),
        )
    }

    /** Someone ended a friendship, or a server or group dropped the account. */
    private fun removal(event: Event) = notify(
        "${event.account}/${event.title}", REMOVAL_ID,
        NotificationCompat.Builder(context, REMOVALS).setSmallIcon(R.drawable.notification)
            .setContentTitle(event.title).setContentText(event.text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(event.text))
            .setLargeIcon(event.picture?.let(::picture)).setSubText(whose(event.account))
            .setContentIntent(open(null)).setAutoCancel(true).build(),
    )

    /** Logging out leaves nothing behind: of one account, or of all. */
    fun clear(account: String? = null) = later {
        val gone = (shown.keys + up().map { it.tag }).filter { account == null || accountOf(it) == account }
        for (place in gone) {
            manager.cancel(place, MESSAGES_ID)
            shown.remove(place)
        }
        ShortcutManagerCompat.removeDynamicShortcuts(context, gone)
        for (other in system.activeNotifications) {
            val of = other.tag ?: continue
            if (other.id != LOGGED_OUT_ID && other.id != REMOVAL_ID) continue
            if (account == null || of.substringBefore('/') == account) manager.cancel(other.tag, other.id)
        }
        if (account == null) ShortcutManagerCompat.removeAllDynamicShortcuts(context)
        if (account == null || up().none { it.tag !in gone }) manager.cancel(GROUP_ID)
    }

    @SuppressLint("MissingPermission") // Asked here.
    private fun notify(tag: String?, id: Int, notification: Notification) {
        val allowed = Build.VERSION.SDK_INT < 33 || PackageManager.PERMISSION_GRANTED ==
            ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS)
        if (allowed) manager.notify(tag, id, notification)
    }

    /** The picture if it comes soon, as on the desktop; a message does not wait for it. */
    private fun picture(url: String): Bitmap? = runBlocking {
        withTimeoutOrNull(PICTURE_WAIT_MS) { Media.load(url) }
    }?.asAndroidBitmap()?.copy(Bitmap.Config.ARGB_8888, false)

    private fun address(channel: String) = Uri.fromParts("kubecord", channel, null)

    private fun openIntent(channel: String?) = Intent(context, MainActivity::class.java).setAction(Intent.ACTION_VIEW)
        .setFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        // The address also tells one conversation's intent from another's.
        .setData(channel?.let(::address))

    private fun open(channel: String?) =
        PendingIntent.getActivity(context, 0, openIntent(channel), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)

    private fun act(action: String, channel: String, writes: Boolean = false): PendingIntent {
        // The system writes the reply's text into it.
        val mutable = when {
            !writes -> PendingIntent.FLAG_IMMUTABLE
            Build.VERSION.SDK_INT >= 31 -> PendingIntent.FLAG_MUTABLE
            else -> 0
        }
        val intent = Intent(context, NotificationReceiver::class.java).setAction(action).setData(address(channel))
        return PendingIntent.getBroadcast(context, 0, intent, mutable or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    companion object {
        const val DMS = "dms"
        const val MENTIONS = "mentions"
        const val SERVERS = "servers"
        const val REMOVALS = "removals"
        const val CONNECTED = "connected"
        const val CONNECTED_ID = 1
        const val MESSAGES_ID = 2
        const val GROUP_ID = 3
        const val LOGGED_OUT_ID = 4
        const val REMOVAL_ID = 5
        const val ACTION_REPLY = "reply"
        const val ACTION_READ = "read"
        const val ACTION_DISMISSED = "dismissed"
        const val REPLY = "text"
        private const val GROUP = "messages"
        private const val ID = "message"
        private const val TITLE = "kubecord.title"
        private const val MOST_LINES = 12
        private const val PICTURE_WAIT_MS = 1_500L
        private const val HOLD_MS = 30_000L
        private const val DISCORD_EPOCH = 1_420_070_400_000L

        /** The two halves of [Event.place]. */
        fun accountOf(place: String) = place.substringBefore('/', "")
        fun channelOf(place: String) = place.substringAfter('/')

        /** When a message was sent is part of its id. */
        fun sentAt(id: String) = (id.toULongOrNull() ?: 0uL).shr(22).toLong() + DISCORD_EPOCH
    }
}

class NotificationReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val channel = intent.data?.schemeSpecificPart ?: return
        val notifications = context.kubecord.notifications
        // The tap may be what started the process: it has to last.
        ConnectionService.start(context)
        when (intent.action) {
            Notifications.ACTION_REPLY -> {
                val text = RemoteInput.getResultsFromIntent(intent)?.getCharSequence(Notifications.REPLY)?.toString()
                if (!text.isNullOrBlank()) notifications.reply(channel, text)
            }
            Notifications.ACTION_READ -> notifications.markRead(channel)
            Notifications.ACTION_DISMISSED -> notifications.dismissed(channel)
        }
    }
}
