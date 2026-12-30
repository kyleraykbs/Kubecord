package io.github.kyleraykbs.kubecord

import android.Manifest
import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.media.AudioAttributes
import android.media.RingtoneManager
import android.os.Build
import android.os.PowerManager
import android.util.Log
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.Person
import androidx.core.content.ContextCompat
import androidx.core.content.getSystemService
import androidx.core.graphics.drawable.IconCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch

/**
 * Calls as the phone sees them: the ringing notification, and [CallService]
 * for as long as there is a call. It keeps no connection of its own; a call
 * can only ring while the app is connected.
 */
class CallCenter(private val app: Application, val model: AppModel) {
    private val calls = model.calls
    private val scope: CoroutineScope = MainScope()
    val sound = CallSoundChoice(app).apply { onChange = { calls.sound = it } }
    val sounds = CallSounds(sound)
    val capture = CallCapture(app, calls)

    private var rung: Ring? = null
    private var picture: Job? = null
    private var face: Bitmap? = null
    /** Whether the ring says that answering ends a call. */
    private var ends = false
    private val awake = app.getSystemService<PowerManager>()!!
        .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "kubecord:ringing").apply { setReferenceCounted(false) }

    init {
        app.getSystemService<NotificationManager>()!!.createNotificationChannels(
            listOf(
                NotificationChannel(RINGING, "Incoming Calls", NotificationManager.IMPORTANCE_HIGH).apply {
                    setSound(
                        RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE),
                        AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_NOTIFICATION_RINGTONE)
                            .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build(),
                    )
                    enableVibration(true)
                    vibrationPattern = longArrayOf(0, 800, 800, 800, 800)
                },
                NotificationChannel(ONGOING, "Current Call", NotificationManager.IMPORTANCE_LOW),
            ),
        )
        calls.onChange = ::changed
        calls.onEnded = ::ended
        calls.onSound = { sounds.play(it) }
        calls.onSoundboard = { url, volume, done ->
            scope.launch { Media.clip(url)?.let { sounds.play(it.path, volume, done) } ?: done() }
        }
        calls.onCameraFailed = capture::endCamera
        instance = this
    }

    /** A call came while the phone may be asleep: until it rings. */
    fun stayAwake() = awake.acquire(10_000)

    private fun changed() {
        val ring = calls.ring
        val inCall = calls.call != null
        if (ring != null && ring == rung && ends != inCall) show(ring, face)
        if (ring != rung) {
            face = null
            picture?.cancel()
            rung?.let { NotificationManagerCompat.from(app).cancel(it.channel, RING_ID) }
            rung = ring
            if (ring != null) {
                show(ring, null)
                picture = scope.launch { picture(ring.avatar)?.let {
                    face = it
                    show(ring, it)
                } }
            }
        }
        if (inCall) NotificationManagerCompat.from(app).cancel(ENDED_ID)
        capture.callChanged()
        val service = CallService.running
        if (service != null) service.update() else if (calls.call != null) startService()
    }

    /** The call screen is on, and says itself why a call ended. */
    var screenUp = false

    /** A call ended by itself, taken over by another device say. */
    private fun ended(why: String) {
        if (screenUp) return
        if (model.inFront) return model.tellUser(why)
        if (!mayNotify) return
        val open = Intent(app, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        @Suppress("MissingPermission")
        NotificationManagerCompat.from(app).notify(
            ENDED_ID,
            NotificationCompat.Builder(app, ONGOING)
                .setSmallIcon(R.drawable.call_end)
                .setContentTitle("Call Ended")
                .setContentText(why)
                .setStyle(NotificationCompat.BigTextStyle().bigText(why))
                .setContentIntent(PendingIntent.getActivity(app, ENDED_ID, open, PendingIntent.FLAG_IMMUTABLE))
                .setAutoCancel(true)
                .build(),
        )
    }

    private fun startService() {
        try {
            ContextCompat.startForegroundService(app, Intent(app, CallService::class.java))
        } catch (error: IllegalStateException) {
            // Android 12 refuses this from the background; joining is always
            // a tap in the app, so it should not happen.
            Log.w("kubecord", "the call service could not start: $error")
        }
    }

    /** A caller's or a call's picture, for a notification. */
    suspend fun picture(url: String?): Bitmap? =
        url?.let { Media.load(it) }?.asAndroidBitmap()?.copy(Bitmap.Config.ARGB_8888, false)

    fun person(name: String, picture: Bitmap?): Person =
        Person.Builder().setName(name.ifBlank { "Call" }).setImportant(true)
            .apply { picture?.let { setIcon(IconCompat.createWithBitmap(it)) } }.build()

    /** Opens the call screen. */
    fun screen(action: String, channel: String): PendingIntent = PendingIntent.getActivity(
        app, "$action$channel".hashCode(),
        CallActivity.intent(app, action, channel).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

    fun act(action: String, channel: String): PendingIntent = PendingIntent.getBroadcast(
        app, "$action$channel".hashCode(),
        Intent(app, CallReceiver::class.java).setAction(action).putExtra(CHANNEL, channel),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

    val mayNotify
        get() = NotificationManagerCompat.from(app).areNotificationsEnabled() &&
            (Build.VERSION.SDK_INT < 33 || app.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED)

    private fun show(ring: Ring, picture: Bitmap?) {
        if (!mayNotify || calls.ring?.channel != ring.channel) return
        ends = calls.call != null
        val screen = screen(CallActivity.RING, ring.channel)
        val notification = NotificationCompat.Builder(app, RINGING)
            .setSmallIcon(R.drawable.call)
            .setCategory(NotificationCompat.CATEGORY_CALL)
            .setPriority(NotificationCompat.PRIORITY_MAX)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setContentTitle(ring.name)
            .setContentText(ringText(ring, ends))
            .setContentIntent(screen)
            // Over the lock screen; a card at the top while the phone is in
            // use, which takes neither the keyboard nor a key press.
            .setFullScreenIntent(screen, true)
            .setStyle(
                NotificationCompat.CallStyle.forIncomingCall(
                    person(ring.name, picture), act(DECLINE, ring.channel), screen(CallActivity.ACCEPT, ring.channel),
                ),
            )
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(ring.silent)
            .setTimeoutAfter(60_000)
            .build()
        // Rings until it is answered, not once.
        if (!ring.silent) notification.flags = notification.flags or android.app.Notification.FLAG_INSISTENT
        @Suppress("MissingPermission")
        NotificationManagerCompat.from(app).notify(ring.channel, RING_ID, notification)
    }

    /** Opens the DM behind the call screen, and joins. */
    fun accept(channel: String) {
        // On another account, that one is shown first, and then its DM.
        val ring = calls.ring?.takeIf { it.channel == channel }
        if (ring != null && ring.account in listOf("", model.session.account)) model.openChannel(channel)
        calls.accept(channel)
    }

    companion object {
        const val RINGING = "ringing"
        const val ONGOING = "call"
        const val RING_ID = 0x4341
        const val CALL_ID = 0x4342
        const val ENDED_ID = 0x4343
        const val CHANNEL = "channel"
        const val DECLINE = "decline"
        const val LEAVE = "leave"
        const val MUTE = "mute"
        const val STOP_SHARE = "stopShare"

        /** The process's own; made with the application. */
        var instance: CallCenter? = null
            private set
    }
}

/** The notifications' buttons that open nothing. */
class CallReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val calls = CallCenter.instance?.model?.calls ?: return
        val channel = intent.getStringExtra(CallCenter.CHANNEL) ?: return
        when (intent.action) {
            CallCenter.DECLINE -> calls.decline(channel)
            CallCenter.LEAVE -> calls.leave()
            CallCenter.STOP_SHARE -> CallCenter.instance?.capture?.stopShare()
            CallCenter.MUTE -> calls.mute(calls.call?.muted != true)
        }
    }
}
