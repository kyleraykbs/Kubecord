package io.github.kyleraykbs.kubecord

import android.Manifest
import android.app.KeyguardManager
import android.app.PictureInPictureParams
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.util.Rational
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.core.content.getSystemService
import androidx.lifecycle.Lifecycle
import kotlinx.coroutines.delay

/**
 * The call screen: someone calling, or the call. It may show over the lock
 * screen, so nothing else of the app is on it.
 */
class CallActivity : ComponentActivity() {
    private val model get() = (application as KubecordApp).model
    private val center get() = (application as KubecordApp).calls
    private var shownAt = 0L
    private var accepting: String? = null
    private val stage = CallStage()

    private val microphone = registerForActivityResult(ActivityResultContracts.RequestPermission()) {
        // Without the microphone the call can still be heard.
        accepting?.let(center::accept)
        accepting = null
        CallService.running?.update()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        if (savedInstanceState == null) handle(intent)
        setContent {
            KubecordTheme {
                val calls = model.calls
                val over = calls.call == null && calls.ring == null
                var seen by remember { mutableStateOf(false) }
                LaunchedEffect(over, calls.ended) {
                    if (!over) {
                        seen = true
                        return@LaunchedEffect
                    }
                    // Joining takes a moment to show; hanging up does not.
                    delay(if (calls.ended != null) 4000 else if (seen) 300 else 3000)
                    finish()
                }
                WindowShape(calls)
                Surface { CallScreen(calls, center.sound, ::accept, ::minimise, stage, ::openChat) }
                if (!stage.small && calls.ring == null) FirstCallQuestion(calls, calls.sound.microphoneAllowed)
            }
        }
    }

    /** Back to the app: with something to watch, in a small window over it. */
    private fun minimise() {
        if (!shrink()) finish()
    }

    /** The call's chat, in the app and on the call's account; a locked phone asks to be unlocked first. */
    private fun openChat(call: Call) {
        val open = {
            startActivity(
                Intent(this, MainActivity::class.java).setAction(Intent.ACTION_VIEW)
                    .setData(Uri.fromParts("kubecord", call.place, null)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            )
            minimise()
        }
        val guard = getSystemService<KeyguardManager>()!!
        if (!guard.isKeyguardLocked) return open()
        guard.requestDismissKeyguard(this, object : KeyguardManager.KeyguardDismissCallback() {
            override fun onDismissSucceeded() = open()
        })
    }

    private fun shrink(): Boolean =
        model.calls.ring == null && !center.capture.asking && stage.forWindow(model.calls.call, model.calls.speaking.keys) != null &&
            packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE) &&
            runCatching { enterPictureInPictureMode(PictureInPictureParams.Builder().build()) }.getOrDefault(false)

    /** Keeps Android told of the small window's shape, and whether leaving the app makes one. */
    @Composable
    private fun WindowShape(calls: CallModel) {
        val tile = stage.forWindow(calls.call, calls.speaking.keys)
        val shape = LivePictures[tile?.video]?.shape?.takeIf { it > 0f }
        val leave = tile != null && calls.ring == null && !center.capture.asking
        LaunchedEffect(shape, leave) {
            if (!packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE)) return@LaunchedEffect
            val params = PictureInPictureParams.Builder()
            // Android takes no window narrower or wider than this.
            shape?.let { params.setAspectRatio(Rational((it.coerceIn(0.42f, 2.38f) * 1000).toInt(), 1000)) }
            if (Build.VERSION.SDK_INT >= 31) params.setAutoEnterEnabled(leave).setSeamlessResizeEnabled(true)
            runCatching { setPictureInPictureParams(params.build()) }
        }
    }

    override fun onStart() {
        super.onStart()
        center.screenUp = true
    }

    override fun onStop() {
        super.onStop()
        center.screenUp = false
    }

    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        if (Build.VERSION.SDK_INT < 31) shrink()
    }

    override fun onPictureInPictureModeChanged(isInPictureInPictureMode: Boolean, newConfig: Configuration) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig)
        stage.small = isInPictureInPictureMode
        // Closed, not opened again: the call goes on, the stream does not.
        if (!isInPictureInPictureMode && lifecycle.currentState == Lifecycle.State.CREATED) {
            model.calls.stopWatching()
            finish()
        }
    }

    override fun onDestroy() {
        if (isFinishing) model.calls.stopWatching()
        super.onDestroy()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handle(intent)
    }

    private fun handle(intent: Intent) {
        shownAt = SystemClock.elapsedRealtime()
        // Only a call that rings lights the screen.
        setTurnScreenOn(intent.action == RING)
        val channel = intent.getStringExtra(CallCenter.CHANNEL) ?: return
        // Accept on the notification. Tapped as it appeared, it is taken for
        // an accident: the call goes on ringing here.
        if (intent.action == ACCEPT && model.calls.mayAccept(channel)) answer(channel)
    }

    /** Accept on this screen. */
    private fun accept(channel: String) {
        if (model.calls.mayAccept(channel, shownAt)) answer(channel)
    }

    private fun answer(channel: String) {
        if (center.sound.microphoneAllowed) return center.accept(channel)
        accepting = channel
        microphone.launch(Manifest.permission.RECORD_AUDIO)
    }

    companion object {
        const val RING = "ring"
        const val ACCEPT = "accept"
        const val SHOW = "show"

        fun intent(context: Context, action: String, channel: String): Intent =
            Intent(context, CallActivity::class.java).setAction(action).putExtra(CallCenter.CHANNEL, channel)
    }
}
