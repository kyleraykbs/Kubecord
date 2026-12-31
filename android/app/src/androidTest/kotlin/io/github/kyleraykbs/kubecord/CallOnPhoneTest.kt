package io.github.kyleraykbs.kubecord

import android.content.pm.ServiceInfo
import android.media.AudioManager
import android.media.MediaRecorder
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.sin
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/**
 * A call's sound and service on a real phone, with no account and no call:
 * run in `io.github.kyleraykbs.kubecord.calltest`. The microphone is on for a
 * few seconds and nothing of it is kept or played.
 */
@RunWith(AndroidJUnit4::class)
class CallOnPhoneTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val app = instrumentation.targetContext.applicationContext as KubecordApp
    private val manager = app.getSystemService(AudioManager::class.java)

    /** What is chosen outlives a test, and the app. */
    @Before
    fun usual() = CallMicrophone.changed {
        Prefs.noise = Prefs.Noise.BOTH
        Prefs.echoCancelling = true
        Prefs.autoGain = true
        Prefs.autoSensitivity = true
        Prefs.threshold = -50f
    }

    private fun onMain(work: () -> Unit) = instrumentation.runOnMainSync(work)

    private fun waitFor(what: String, limit: Long = 8000, done: () -> Boolean) {
        val end = SystemClock.elapsedRealtime() + limit
        while (!done()) {
            assertTrue("no $what within $limit ms", SystemClock.elapsedRealtime() < end)
            SystemClock.sleep(50)
        }
    }

    /** A tone through the gate, Opus, the buffering and the mixer, as a call does it. */
    @Test
    fun soundSurvivesTheRoundTrip() {
        assertTrue(app.packageName.endsWith(".calltest"))
        CallSound.loopback(true, true)
        val out = ShortArray(CallSound.PLAY)
        var loudest = 0
        val began = SystemClock.elapsedRealtimeNanos()
        repeat(100) { frame ->
            CallSound.captured(ShortArray(CallSound.CAPTURE) { index ->
                (sin((frame * CallSound.CAPTURE + index) * 440.0 * 2 * PI / CallSound.RATE) * 9000).toInt().toShort()
            })
            CallSound.play(out)
            loudest = maxOf(loudest, out.maxOf { abs(it.toInt()) })
        }
        val each = (SystemClock.elapsedRealtimeNanos() - began) / 100 / 1000
        CallSound.loopback(false, false)
        CallSound.play(out)
        assertTrue("came back at $loudest", loudest in 5000..15000)
        assertTrue("silent after the call", out.all { it.toInt() == 0 })
        report("a 20 ms frame both ways takes $each us")
    }

    /** The call service with made-up calls: the recorder and the player run, and all of it ends. */
    @Test
    fun theServiceLastsAsLongAsTheCall() {
        var call = "null"
        lateinit var model: AppModel
        onMain {
            model = AppModel(TokenStore(app)) { request ->
                when (JSONObject(request).getString("do")) {
                    "call" -> call
                    else -> "null"
                }
            }
            CallCenter(app, model)
        }
        val center = CallCenter.instance!!
        val changed = """{"type": "callsChanged"}"""
        val before = manager.mode
        CallSound.loopback(true, false)
        call = """{"channel": "14", "title": "Potting Shed", "server": "Garden Club", "state": "connected"}"""
        model.onEvent(changed)
        waitFor("service") { CallService.running != null }
        val service = CallService.running!!
        SystemClock.sleep(3000)
        report("after 3 s: ${service.frames} frames recorded and played")
        waitFor("sound") { service.frames.let { (recorded, played) -> recorded > 100 && played > 100 } }
        val source = manager.activeRecordingConfigurations.map { it.clientAudioSource to it.isClientSilenced }
        report("recording: $source, foreground type ${service.foregroundServiceType}, mode ${manager.mode}")
        assertTrue(source.any { it.first == MediaRecorder.AudioSource.VOICE_COMMUNICATION })
        assertTrue(service.foregroundServiceType and ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE != 0)
        assertEquals(AudioManager.MODE_IN_COMMUNICATION, manager.mode)
        val sound = center.sound
        report("microphones ${sound.inputs.map { it.name }}, outputs ${sound.outputs.map { it.name }}, comm ${manager.communicationDevice?.type}")

        // Another output during the call, and back to Default.
        for (output in listOfNotNull("Earpiece".takeIf { name -> sound.outputs.any { it.name == name } }) + null) {
            val played = service.frames.second
            onMain { sound.choose(false, output) }
            waitFor("sound on $output") { service.frames.second > played + 50 }
            val type = manager.communicationDevice?.type
            report("output ${output ?: "Default"}: comm $type")
            if (output == "Earpiece") assertEquals(android.media.AudioDeviceInfo.TYPE_BUILTIN_EARPIECE, type)
        }

        call = "null"
        model.onEvent(changed)
        waitFor("end") { CallService.running == null }
        CallSound.loopback(false, false)
        waitFor("quiet") { manager.activeRecordingConfigurations.isEmpty() }
        waitFor("mode") { manager.mode == before }
    }

    /** Hiss through each noise suppression on this phone's processor, and how long a frame takes. */
    @Test
    fun theNoiseGoes() {
        val hiss = java.util.Random(4)
        val heard = FloatArray(3)
        CallSound.loopback(true, false)
        for (noise in listOf(Prefs.Noise.OFF, Prefs.Noise.RNNOISE, Prefs.Noise.DEEP_FILTER, Prefs.Noise.BOTH)) {
            CallSound.clean(noise.ordinal, 1f, CallMicrophone.FLOOR)
            // The network is prepared in this time.
            val frame = { ShortArray(CallSound.CAPTURE) { (hiss.nextGaussian() * 500).toInt().toShort() } }
            repeat(150) {
                CallSound.captured(frame())
                SystemClock.sleep(15)
            }
            val began = SystemClock.elapsedRealtimeNanos()
            repeat(50) { CallSound.captured(frame()) }
            val each = (SystemClock.elapsedRealtimeNanos() - began) / 50 / 1000
            assertTrue(CallSound.level(heard))
            report("$noise: hiss at ${heard[0]} dB, a 20 ms frame takes $each us")
            // How much goes is for the tests on the PC: RNNoise takes some
            // seconds to learn a noise, and stands in on a slow phone.
            assertTrue("$noise made ${heard[0]} dB", heard[0] < -36f)
        }
        CallSound.clean(0, 1f, Float.NaN)
        CallSound.loopback(false, false)
    }

    /** The microphone test has a recorder and a player of its own without a call, also with nothing done to the sound. */
    @Test
    fun theMicrophoneTestNeedsNoCall() {
        lateinit var choice: CallSoundChoice
        val before = manager.mode
        onMain { choice = CallSoundChoice(app).apply { watch() } }
        val sources = { manager.activeRecordingConfigurations.map { it.clientAudioSource } }
        onMain { CallMicrophone.startTest(app, choice) }
        waitFor("recorder") { MediaRecorder.AudioSource.VOICE_COMMUNICATION in sources() }
        val heard = FloatArray(3)
        waitFor("level") { CallSound.level(heard) }
        onMain { CallMicrophone.raw() }
        waitFor("raw recorder") { sources() == listOf(MediaRecorder.AudioSource.VOICE_RECOGNITION) }
        waitFor("level") { CallSound.level(heard) && heard[1] == 1f && heard[2] == CallMicrophone.FLOOR }
        onMain { CallMicrophone.stopTest() }
        waitFor("quiet") { sources().isEmpty() }
        waitFor("mode") { manager.mode == before }
        onMain {
            choice.unwatch()
            usual()
        }
    }

    private fun report(text: String) = instrumentation.sendStatus(0, android.os.Bundle().apply { putString("stream", "\n$text\n") })
}
