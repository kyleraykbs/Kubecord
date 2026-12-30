package io.github.kyleraykbs.kubecord

import android.app.Application
import android.media.AudioAttributes
import android.media.AudioManager
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** A video's sound beside calls. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], application = Application::class)
class TurnTest {
    private val audio = RuntimeEnvironment.getApplication().getSystemService(AudioManager::class.java)
    private var call = "null"
    private val calls = CallModel(CoroutineScope(Dispatchers.Unconfined), Dispatchers.Unconfined) { if ("dmCalls" in it) "[]" else call }
    private var stopped = 0
    private val turn = Turn(audio, calls, AudioAttributes.Builder().build()) { stopped++ }

    private fun inCall(now: Boolean) {
        call = if (now) """{"channel": "14", "title": "Shed"}""" else "null"
        calls.onEvent("callsChanged", """{"type": "callsChanged"}""")
        turn.callChanged()
    }

    @Test
    fun aCallStopsIt() {
        assertTrue(turn.take())
        val request = shadowOf(audio).lastAudioFocusRequest
        assertNotNull(request)
        request.listener.onAudioFocusChange(AudioManager.AUDIOFOCUS_LOSS_TRANSIENT)
        assertEquals(1, stopped)
        inCall(true)
        assertEquals(2, stopped)
    }

    @Test
    fun startedInACallItLeavesTheFocusAlone() {
        inCall(true)
        assertTrue(turn.take())
        assertNull(shadowOf(audio).lastAudioFocusRequest)
        // A telephone call holds both.
        calls.sound = calls.sound.copy(held = true)
        assertFalse(turn.take())
        // The call ends and it plays on, now with the focus.
        stopped = 0
        inCall(false)
        assertEquals(0, stopped)
        assertNotNull(shadowOf(audio).lastAudioFocusRequest)
    }
}
