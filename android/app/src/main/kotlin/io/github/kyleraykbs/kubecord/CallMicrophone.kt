package io.github.kyleraykbs.kubecord

import android.Manifest
import android.content.Context
import android.media.AudioDeviceInfo
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

/** The Rust side's part in the microphone; the tests have another. */
interface MicrophoneEngine {
    fun clean(noise: Int, strength: Float, threshold: Float)
    fun test(how: Int)
    fun level(into: FloatArray): Boolean

    object Core : MicrophoneEngine {
        override fun clean(noise: Int, strength: Float, threshold: Float) = CallSound.clean(noise, strength, threshold)
        override fun test(how: Int) = CallSound.test(how)
        override fun level(into: FloatArray) = CallSound.level(into)
    }
}

/** How the microphone sounds, in a call and in its test. */
object CallMicrophone {
    /** The lowest level there is: from here on everything is sent. */
    const val FLOOR = -100f
    /** Raw audio leaves out only near silence, or they would seem to talk all the time. */
    private const val RAW = -90f

    var engine: MicrophoneEngine = MicrophoneEngine.Core
    var testing by mutableStateOf(false)
        private set
    /** The test's own sound, when there is no call that has one. */
    private var audio: CallAudio? = null

    /** Tells what is chosen to all that follow it. */
    fun apply() = engine.clean(Prefs.noise.ordinal, Prefs.noiseStrength, if (Prefs.autoSensitivity) Float.NaN else Prefs.threshold)

    fun changed(change: () -> Unit) {
        change()
        apply()
        audio?.apply()
        CallService.running?.applySound()
    }

    /** The microphone as it is: nothing is done to what is heard. */
    fun raw() = changed {
        Prefs.noise = Prefs.Noise.OFF
        Prefs.echoCancelling = false
        Prefs.autoGain = false
        Prefs.autoSensitivity = false
        Prefs.threshold = RAW
    }

    fun suppressed() = changed { if (Prefs.noise == Prefs.Noise.OFF) Prefs.noise = Prefs.Noise.BOTH }

    fun startTest(context: Context, choice: CallSoundChoice) {
        stopTest()
        apply()
        if (CallService.running == null) audio = CallAudio(context.applicationContext, choice).also { it.start() }
        // The microphone would hear a loudspeaker, and that again, louder.
        engine.test(if (choice.route().play?.type == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER) 2 else 1)
        testing = true
    }

    fun stopTest() {
        if (!testing) return
        testing = false
        audio?.stop()
        audio = null
        engine.test(0)
    }
}

/** What takes the noise out, how much of it, and from which level on the microphone is sent. */
@Composable
fun MicrophoneSettings(side: Int = 20) {
    val choice = CallCenter.instance?.sound
    Column(Modifier.fillMaxWidth().padding(horizontal = side.dp), Arrangement.spacedBy(8.dp)) {
        if (choice != null) TestButton(choice)
        NoiseMenu()
        AnimatedVisibility(Prefs.noise != Prefs.Noise.OFF && Prefs.noise != Prefs.Noise.PHONE) {
            Column {
                Labelled("Suppression Strength", "${(Prefs.noiseStrength * 100).roundToInt()} %")
                Slider(Prefs.noiseStrength, { CallMicrophone.changed { Prefs.noiseStrength = (it * 100).roundToInt() / 100f } })
                Dim("Lower leaves some of the noise, and more of your voice as it is.")
            }
        }
        Sensitivity()
    }
}

@Composable
private fun Labelled(title: String, value: String) = Row(Modifier.fillMaxWidth().padding(top = 8.dp)) {
    Text(title, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
    Text(value, style = MaterialTheme.typography.labelLarge)
}

@Composable
private fun TestButton(choice: CallSoundChoice) {
    val context = LocalContext.current
    val allow = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { allowed ->
        CallService.running?.update()
        if (allowed) CallMicrophone.startTest(context, choice)
    }
    // Not while it is out of sight.
    LifecycleResumeEffect(Unit) { onPauseOrDispose { CallMicrophone.stopTest() } }
    FilledTonalButton({
        when {
            CallMicrophone.testing -> CallMicrophone.stopTest()
            choice.microphoneAllowed -> CallMicrophone.startTest(context, choice)
            else -> allow.launch(Manifest.permission.RECORD_AUDIO)
        }
    }) {
        Icon(painterResource(R.drawable.mic), null)
        Text(if (CallMicrophone.testing) "Stop Testing" else "Mic Test", Modifier.padding(start = 8.dp))
    }
    AnimatedVisibility(CallMicrophone.testing) {
        Dim("Say something, and hear yourself as others do. On the loudspeaker it comes back every three seconds.")
    }
}

@Composable
private fun NoiseMenu() {
    var open by remember { mutableStateOf(false) }
    Labelled("Noise Suppression", "")
    Box {
        FilledTonalButton({ open = true }, Modifier.fillMaxWidth()) {
            Text(Prefs.noise.label, Modifier.weight(1f))
            Icon(painterResource(R.drawable.chevron), "Choose")
        }
        DropdownMenu(open, { open = false }) {
            for (noise in Prefs.Noise.entries) DropdownMenuItem(
                { Text(noise.label) },
                {
                    open = false
                    CallMicrophone.changed { Prefs.noise = noise }
                },
                trailingIcon = { if (noise == Prefs.noise) Icon(painterResource(R.drawable.check), "Chosen") },
            )
        }
    }
    Dim(
        when (Prefs.noise) {
            Prefs.Noise.OFF -> "Your microphone is sent with everything it hears."
            Prefs.Noise.PHONE -> "What this phone brings along. Light, and different on every phone."
            Prefs.Noise.RNNOISE -> "Also silences keyboards and clicks between your words. Music is cut."
            Prefs.Noise.DEEP_FILTER -> "Takes out almost any noise and keeps your voice. Needs more battery."
            Prefs.Noise.BOTH -> "DeepFilterNet first, then RNNoise on what is left. Does the most, and needs more battery."
        },
    )
}

@Composable
private fun Sensitivity() {
    val heard = remember { FloatArray(3) }
    var level by remember { mutableFloatStateOf(CallMicrophone.FLOOR) }
    var needed by remember { mutableFloatStateOf(Float.NaN) }
    LaunchedEffect(Unit) {
        while (true) {
            if (CallMicrophone.engine.level(heard)) {
                // Up at once, down gently.
                level = maxOf(heard[0], level - 3f)
                needed = heard[2]
            } else if (level > CallMicrophone.FLOOR) {
                level = maxOf(CallMicrophone.FLOOR, level - 3f)
            }
            delay(50)
        }
    }
    Labelled("Input Sensitivity", if (Prefs.autoSensitivity) "Automatic" else "${Prefs.threshold.roundToInt()} dB")
    val quiet = MaterialTheme.colorScheme.surfaceContainerHighest
    val waiting = MaterialTheme.colorScheme.outline
    val mark = MaterialTheme.colorScheme.onSurface
    Canvas(Modifier.fillMaxWidth().padding(vertical = 6.dp).height(10.dp)) {
        val round = CornerRadius(size.height / 2)
        val at = { db: Float -> size.width * ((db - CallMicrophone.FLOOR) / -CallMicrophone.FLOOR).coerceIn(0f, 1f) }
        val threshold = if (Prefs.autoSensitivity) needed else Prefs.threshold
        drawRoundRect(quiet, cornerRadius = round)
        if (level > CallMicrophone.FLOOR) {
            drawRoundRect(if (level >= threshold) Green else waiting, size = Size(at(level), size.height), cornerRadius = round)
        }
        if (!threshold.isNaN()) drawRect(mark, Offset(at(threshold) - 1.dp.toPx(), 0f), Size(2.dp.toPx(), size.height))
    }
    AnimatedVisibility(!Prefs.autoSensitivity) {
        Slider(Prefs.threshold, { CallMicrophone.changed { Prefs.threshold = it.roundToInt().toFloat() } }, valueRange = CallMicrophone.FLOOR..0f)
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Dim("Quieter than the mark is not sent. Start Mic Test, or join a call, to see your level.", Modifier.weight(1f))
        TextButton({ CallMicrophone.changed { Prefs.autoSensitivity = !Prefs.autoSensitivity } }) {
            Text(if (Prefs.autoSensitivity) "Set by Hand" else "Automatic")
        }
    }
}

/**
 * The first call asks, once ever, how the microphone should sound. What was
 * chosen is then shown, to be tried and changed.
 */
@Composable
fun FirstCallQuestion(calls: CallModel, allowed: Boolean) {
    var setup by rememberSaveable { mutableStateOf(false) }
    val inCall = calls.call?.let { !it.listening } == true
    if (setup) return AlertDialog(
        { setup = false },
        title = { Text("Microphone") },
        text = { Column(Modifier.verticalScroll(rememberScrollState())) { MicrophoneSettings(0) } },
        confirmButton = { Button({ setup = false }) { Text("Confirm") } },
    )
    if (Prefs.microphoneAsked || !inCall || !allowed) return
    val answer = { change: () -> Unit ->
        change()
        Prefs.microphoneAsked = true
        setup = true
    }
    AlertDialog(
        // Back changes nothing.
        { Prefs.microphoneAsked = true },
        title = { Text("How Should Your Microphone Sound?") },
        text = {
            Text(
                "Noise Suppression takes out background noise, keyboards and mouse clicks. " +
                    "Raw Audio sends your microphone just as it is, for music or if you clean it elsewhere.",
            )
        },
        confirmButton = { Button({ answer(CallMicrophone::suppressed) }) { Text("Noise Suppression") } },
        dismissButton = { TextButton({ answer(CallMicrophone::raw) }) { Text("Raw Audio") } },
    )
}
