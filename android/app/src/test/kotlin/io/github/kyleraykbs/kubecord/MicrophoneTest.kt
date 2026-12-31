package io.github.kyleraykbs.kubecord

import android.os.Looper
import androidx.compose.material3.Surface
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.robolectric.Shadows.shadowOf

/** How the microphone sounds: asked at the first call, then in the settings. */
class MicrophoneTest : ChatBench() {
    private val told = mutableListOf<Triple<Int, Float, Float>>()

    @Before fun listen() {
        usual()
        CallMicrophone.engine = object : MicrophoneEngine {
            override fun clean(noise: Int, strength: Float, threshold: Float) { told += Triple(noise, strength, threshold) }
            override fun test(how: Int) {}
            override fun level(into: FloatArray): Boolean {
                floatArrayOf(-30f, 1f, -48f).copyInto(into)
                return true
            }
        }
    }

    @After fun usual() {
        Prefs.noise = Prefs.Noise.BOTH
        Prefs.noiseStrength = 1f
        Prefs.echoCancelling = true
        Prefs.autoGain = true
        Prefs.autoSensitivity = true
        Prefs.threshold = -50f
        Prefs.microphoneAsked = false
        CallMicrophone.engine = MicrophoneEngine.Core
    }

    private fun call() {
        answers["call"] = { JSONObject("""{"channel": "14", "title": "Potting Shed", "server": "Garden Club", "state": "connected"}""") }
        make()
        CallCenter(androidx.test.core.app.ApplicationProvider.getApplicationContext(), model)
        compose.setContent { KubecordTheme { Surface { FirstCallQuestion(model.calls, true) } } }
        compose.onNodeWithText("How Should Your Microphone Sound?").assertDoesNotExist()
        model.onEvent("""{"type": "callsChanged"}""")
        val until = System.currentTimeMillis() + 10_000
        while (model.calls.call == null && System.currentTimeMillis() < until) {
            shadowOf(Looper.getMainLooper()).idle()
            Thread.sleep(10)
        }
        compose.onNodeWithText("How Should Your Microphone Sound?").assertIsDisplayed()
    }

    @Test
    fun theFirstCallAsksOnceAndShowsWhatWasChosen() {
        call()
        picture("microphone-question")
        compose.onNodeWithText("Noise Suppression").performClick()
        compose.onNodeWithText("Mic Test").assertIsDisplayed()
        compose.onNodeWithText("DeepFilterNet + RNNoise").assertIsDisplayed()
        compose.onNodeWithText("Suppression Strength").assertExists()
        picture("microphone-setup")
        compose.onNodeWithText("Confirm").performClick()
        compose.onNodeWithText("Mic Test").assertDoesNotExist()
        compose.onNodeWithText("How Should Your Microphone Sound?").assertDoesNotExist()
        assertTrue(Prefs.microphoneAsked)
        assertEquals(4, told.last().first)
        assertTrue(told.last().third.isNaN())
    }

    @Test
    fun rawAudioTurnsEverythingOff() {
        call()
        compose.onNodeWithText("Raw Audio").performClick()
        compose.onNodeWithText("Off").assertIsDisplayed()
        compose.onNodeWithText("Suppression Strength").assertDoesNotExist()
        picture("microphone-raw")
        assertEquals(Triple(0, 1f, -100f), told.last())
        assertEquals(PhoneCleaning(echo = false, noise = false, gain = false), PhoneCleaning.wanted())
        assertEquals(android.media.MediaRecorder.AudioSource.VOICE_RECOGNITION, PhoneCleaning.wanted().source)
    }

    @Test
    fun theSettingsHaveItToo() {
        make()
        CallCenter(androidx.test.core.app.ApplicationProvider.getApplicationContext(), model)
        compose.setContent { KubecordTheme { Surface { SettingsScreen(model) {} } } }
        compose.onNodeWithText("Voice and Video").performScrollTo().performClick()
        compose.onNodeWithText("DeepFilterNet + RNNoise").performScrollTo()
        picture("microphone-settings")
        compose.onNodeWithText("DeepFilterNet + RNNoise").performClick()
        compose.onAllNodesWithText("RNNoise").onLast().performClick()
        compose.waitForIdle()
        assertEquals(2, told.last().first)
        compose.onNodeWithText("Set by Hand").performScrollTo().performClick()
        assertEquals(-50f, told.last().third)
        compose.onNodeWithText("Echo Cancellation").performScrollTo().performClick()
        assertFalse(PhoneCleaning.wanted().echo)
    }
}
