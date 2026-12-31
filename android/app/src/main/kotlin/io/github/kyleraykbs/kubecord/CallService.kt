package io.github.kyleraykbs.kubecord

import android.annotation.SuppressLint
import android.app.Notification
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.Bitmap
import android.os.IBinder
import android.os.PowerManager
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.getSystemService
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/**
 * Lives exactly as long as a call: keeps the microphone and the sound going
 * with the screen off or another app in front, and shows the call's
 * notification. The connection to Discord is not its business.
 */
class CallService : Service() {
    private val center get() = CallCenter.instance
    private val scope = MainScope()
    private var audio: CallAudio? = null
    private var picture: Bitmap? = null
    private var pictureOf: String? = null
    /** Whether Android was told of the microphone. */
    private var microphone = false
    private lateinit var awake: PowerManager.WakeLock

    /** Frames recorded and played so far, for the tests. */
    val frames get() = (audio?.recorded?.get() ?: 0) to (audio?.played?.get() ?: 0)

    override fun onBind(intent: Intent?): IBinder? = null

    // Let go of in onDestroy: a call has no length to give.
    @SuppressLint("WakelockTimeout")
    override fun onCreate() {
        super.onCreate()
        running = this
        awake = getSystemService<PowerManager>()!!.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "kubecord:call")
        awake.acquire()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val center = center
        // Android wants the notification even when the call is over by now.
        foreground()
        if (center == null || center.model.calls.call == null) {
            stopSelf()
        } else {
            if (audio == null) {
                // The call has the microphone now.
                CallMicrophone.stopTest()
                audio = CallAudio(this, center.sound).also { it.start() }
            }
            update()
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        running = null
        audio?.stop()
        center?.sounds?.ring(null)
        scope.cancel()
        awake.release()
        super.onDestroy()
        // A call joined as this one ended.
        center?.let { if (it.model.calls.call != null) it.model.calls.onChange() }
    }

    /** What the phone does to the microphone changed. */
    fun applySound() = audio?.apply()

    /** The call changed. */
    fun update() {
        val center = center ?: return
        val call = center.model.calls.call ?: return stopSelf()
        center.sounds.ring(call.ringSound)
        if (pictureOf != call.icon) {
            pictureOf = call.icon
            picture = null
            scope.launch {
                picture = center.picture(call.icon)
                renew()
            }
        }
        // Allowed only now: said again, while the app is on screen.
        if (center.sound.microphoneAllowed && !microphone) foreground() else renew()
    }

    @SuppressLint("MissingPermission")
    private fun renew() {
        if (center?.mayNotify == true) NotificationManagerCompat.from(this).notify(CallCenter.CALL_ID, notification())
    }

    /**
     * Tells Android what the call uses now; before the camera opens or the
     * screen is taken. False when not all of it was allowed.
     */
    fun foreground(): Boolean {
        val capture = center?.capture
        val sound = if (center?.sound?.microphoneAllowed == true) MICROPHONE or PLAYBACK else PLAYBACK
        val video = (if (capture?.cameraOn == true) CAMERA else 0) or (if (capture?.screenOn == true) SCREEN else 0)
        val types = listOf(sound or video, sound, PLAYBACK).distinct()
        for (type in types) {
            try {
                ServiceCompat.startForeground(this, CallCenter.CALL_ID, notification(), type)
                microphone = type and MICROPHONE != 0
                return type == types[0]
            } catch (error: RuntimeException) {
                // The microphone is refused to an app not on screen; hearing
                // the others is not.
                Log.w("kubecord", "foreground type $type refused: $error")
            }
        }
        return false
    }

    private fun notification(): Notification {
        val center = center
        val call = center?.model?.calls?.call
        val builder = NotificationCompat.Builder(this, CallCenter.ONGOING)
            .setSmallIcon(R.drawable.call)
            .setCategory(NotificationCompat.CATEGORY_CALL)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
        if (center == null || call == null) return builder.setContentTitle("Call").build()
        val since = call.since?.takeIf { call.state == "connected" }
        return builder
            .setContentTitle(call.title)
            .setContentText(
                listOfNotNull(call.accountName?.let { "As $it" }, statusText(call, center.model.calls.sound.held).ifEmpty { null }).joinToString("  ·  "),
            )
            .setContentIntent(center.screen(CallActivity.SHOW, call.channel))
            .setStyle(
                NotificationCompat.CallStyle.forOngoingCall(
                    center.person(call.title, picture), center.act(CallCenter.LEAVE, call.channel),
                ),
            )
            .addAction(
                if (call.muted) R.drawable.mic_off else R.drawable.mic, if (call.muted) "Unmute" else "Mute",
                center.act(CallCenter.MUTE, call.channel),
            )
            .apply {
                if (center.capture.screenOn) {
                    addAction(R.drawable.screen_share, "Stop Sharing", center.act(CallCenter.STOP_SHARE, call.channel))
                }
            }
            .setShowWhen(since != null)
            .setUsesChronometer(since != null)
            .apply { since?.let(::setWhen) }
            .build()
    }

    companion object {
        private const val MICROPHONE = ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
        private const val CAMERA = ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA
        private const val SCREEN = ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
        private const val PLAYBACK = ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK

        var running: CallService? = null
            private set
    }
}

/** How a call is doing, in a few words. */
fun statusText(call: Call, held: Boolean): String = when {
    held -> "On Hold"
    call.state == "reconnecting" -> "Reconnecting…"
    call.state == "connecting" -> "Connecting…"
    call.calling -> "Ringing…"
    call.state == "connected" -> call.server ?: "Voice Connected"
    else -> ""
}
