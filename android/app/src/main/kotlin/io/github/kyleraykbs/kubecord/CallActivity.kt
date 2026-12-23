package io.github.kyleraykbs.kubecord

import android.Manifest
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.os.SystemClock
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.Surface
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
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
                LaunchedEffect(over) {
                    if (!over) {
                        seen = true
                        return@LaunchedEffect
                    }
                    // Joining takes a moment to show; hanging up does not.
                    delay(if (seen) 300 else 3000)
                    finish()
                }
                Surface { CallScreen(calls, center.sound, ::accept, ::finish) }
            }
        }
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
