package io.github.kyleraykbs.kubecord

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioFocusRequest
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaRecorder
import android.media.audiofx.AcousticEchoCanceler
import android.media.audiofx.AudioEffect
import android.media.audiofx.AutomaticGainControl
import android.media.audiofx.NoiseSuppressor
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.Process
import android.util.Log
import androidx.core.content.edit
import androidx.core.content.getSystemService
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

/** The devices and which are chosen, kept between calls. */
class CallSoundChoice(private val context: Context) {
    private val manager = context.getSystemService<AudioManager>()!!
    private val kept = context.getSharedPreferences("calls", Context.MODE_PRIVATE)
    private var watchers = 0

    /** Told of every change, on the main thread. */
    var onChange: (SoundState) -> Unit = {}
    var listener: (() -> Unit)? = null
    var held = false
        set(value) {
            field = value
            tell()
        }

    var inputs = emptyList<SoundDevice>()
        private set
    var outputs = emptyList<SoundDevice>()
        private set
    val input: String? get() = kept.getString("input", null)
    val output: String? get() = kept.getString("output", null)

    val microphoneAllowed
        get() = context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    private val devices = object : AudioDeviceCallback() {
        override fun onAudioDevicesAdded(added: Array<out AudioDeviceInfo>) = read()
        override fun onAudioDevicesRemoved(removed: Array<out AudioDeviceInfo>) = read()
    }

    /** Follows the devices while a call or a picker needs them. */
    fun watch() {
        if (watchers++ == 0) manager.registerAudioDeviceCallback(devices, Handler(Looper.getMainLooper()))
        read()
    }

    fun unwatch() {
        if (--watchers == 0) manager.unregisterAudioDeviceCallback(devices)
    }

    fun choose(input: Boolean, key: String?) {
        kept.edit { putString(if (input) "input" else "output", key) }
        read()
    }

    fun route() = CallDevices.route(CallDevices.input(inputs, input), CallDevices.output(outputs, output))

    @SuppressLint("WrongConstant") // GET_DEVICES_ALL is both of those lint knows.
    fun find(port: Port?): AudioDeviceInfo? =
        port?.let { manager.getDevices(AudioManager.GET_DEVICES_ALL).find { device -> device.id == it.id } }

    @SuppressLint("WrongConstant")
    private fun read() {
        val ports = manager.getDevices(AudioManager.GET_DEVICES_ALL)
            .flatMap { device ->
                val name = device.productName?.toString().orEmpty()
                buildList {
                    if (device.isSource) add(Port(device.id, device.type, name, true))
                    if (device.isSink) add(Port(device.id, device.type, name, false))
                }
            }
        inputs = CallDevices.inputs(ports)
        outputs = CallDevices.outputs(ports)
        tell()
    }

    private fun tell() {
        onChange(
            SoundState(
                inputs, outputs, input, output,
                CallDevices.input(inputs, null)?.name.orEmpty(), CallDevices.output(outputs, null)?.name.orEmpty(),
                held, microphoneAllowed,
            ),
        )
        listener?.invoke()
    }
}

/**
 * A call's recorder and player. Runs on the main thread but for the two
 * threads that move the sound.
 */
class CallAudio(private val context: Context, private val choice: CallSoundChoice) {
    private val manager = context.getSystemService<AudioManager>()!!
    private var route: SoundRoute? = null
    private var recorder: Recorder? = null
    private var phone: PhoneCleaning? = null
    private var player: Player? = null
    private var running = false

    /** Frames recorded and played so far, for the tests. */
    val recorded = AtomicInteger()
    val played = AtomicInteger()

    /** Something more important has the sound: a telephone call. */
    private var focusLost = false
    private var telephone = false

    private val near = context.getSystemService<PowerManager>()!!.run {
        if (isWakeLockLevelSupported(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK)) {
            newWakeLock(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK, "kubecord:ear").apply { setReferenceCounted(false) }
        } else {
            null
        }
    }

    private val focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
        .setAudioAttributes(attributes(false))
        .setOnAudioFocusChangeListener({ change ->
            when (change) {
                AudioManager.AUDIOFOCUS_GAIN -> focusLost = false
                // It comes back: a telephone ringing, an alarm.
                AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> focusLost = true
                // Music was started, say: the call goes on beside it. (A
                // telephone call is seen by the mode.)
                AudioManager.AUDIOFOCUS_LOSS -> focusLost = false
            }
            apply()
        }, Handler(Looper.getMainLooper()))
        .build()

    private val mode = if (Build.VERSION.SDK_INT >= 31) {
        AudioManager.OnModeChangedListener { mode ->
            val now = mode == AudioManager.MODE_IN_CALL
            if (now != telephone) {
                telephone = now
                if (!now) {
                    focusLost = false
                    manager.requestAudioFocus(focus)
                }
                apply()
            }
        }
    } else {
        null
    }

    fun start() {
        running = true
        telephone = manager.mode == AudioManager.MODE_IN_CALL
        manager.requestAudioFocus(focus)
        if (Build.VERSION.SDK_INT >= 31) manager.addOnModeChangedListener(context.mainExecutor, mode!!)
        CallMicrophone.apply()
        choice.listener = ::apply
        choice.watch()
    }

    fun stop() {
        running = false
        choice.listener = null
        choice.unwatch()
        if (Build.VERSION.SDK_INT >= 31) manager.removeOnModeChangedListener(mode!!)
        silence()
        manager.abandonAudioFocusRequest(focus)
        choice.held = false
    }

    /** Puts the sound where it belongs now; nothing when it is there. */
    fun apply() {
        if (!running) return
        val held = telephone || focusLost
        if (held) {
            if (route != null) silence()
            if (!choice.held) choice.held = true
            return
        }
        val wanted = choice.route()
        val recording = recorder != null
        val cleaning = PhoneCleaning.wanted()
        if (wanted == route && recording == choice.microphoneAllowed && cleaning == phone) {
            if (choice.held) choice.held = false
            return
        }
        silence()
        route = wanted
        phone = cleaning
        manager.mode = if (wanted.media) AudioManager.MODE_NORMAL else AudioManager.MODE_IN_COMMUNICATION
        useForCall(wanted.call)
        player = Player(wanted.media, choice.find(wanted.play), played)
        if (choice.microphoneAllowed) recorder = Recorder(choice.find(wanted.record), cleaning, recorded)
        if (wanted.play?.type == AudioDeviceInfo.TYPE_BUILTIN_EARPIECE) near?.acquire(12 * 60 * 60 * 1000L)
        if (choice.held) choice.held = false
    }

    /** Tells Android which device is the call's (none: its own choice). */
    @Suppress("DEPRECATION")
    private fun useForCall(port: Port?) {
        if (Build.VERSION.SDK_INT >= 31) {
            val device = port?.let { manager.availableCommunicationDevices.find { device -> device.type == it.type && (device.id == it.id || it.input) } }
                ?: port?.let { manager.availableCommunicationDevices.find { device -> device.type == it.type } }
            if (device == null) manager.clearCommunicationDevice() else manager.setCommunicationDevice(device)
            return
        }
        val headset = port?.type == AudioDeviceInfo.TYPE_BLUETOOTH_SCO
        if (headset != manager.isBluetoothScoOn) {
            if (headset) manager.startBluetoothSco() else manager.stopBluetoothSco()
        }
        manager.isSpeakerphoneOn = port?.type == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER
    }

    private fun silence() {
        if (recorder != null) {
            recorder?.stop()
            CallSound.stopped()
        }
        recorder = null
        player?.stop()
        player = null
        if (near?.isHeld == true) near.release()
        if (route != null) {
            useForCall(null)
            manager.mode = AudioManager.MODE_NORMAL
        }
        route = null
    }
}

fun attributes(media: Boolean) = AudioAttributes.Builder()
    .setUsage(if (media) AudioAttributes.USAGE_MEDIA else AudioAttributes.USAGE_VOICE_COMMUNICATION)
    .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
    .build()

/** A thread that runs until stopped, making its device again if it fails. */
private abstract class SoundThread(private val name: String) {
    @Volatile private var going = true
    private val thread = thread(start = false, name = name) {
        Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
        while (going) {
            try {
                run { going }
            } catch (error: RuntimeException) {
                Log.w("kubecord", "$name failed: $error")
            }
            // Taken away (a device that went, a telephone call): soon again.
            if (going) runCatching { Thread.sleep(300) }
        }
    }

    protected fun begin() = thread.start()

    /** Moves sound until [going] is false or the device fails. */
    protected abstract fun run(going: () -> Boolean)

    fun stop() {
        going = false
        thread.join(1000)
    }
}

/** What the phone itself does to the microphone. The rest is done by the Rust side. */
data class PhoneCleaning(val echo: Boolean, val noise: Boolean, val gain: Boolean) {
    /** Its own way for calls does some of it unasked; a raw microphone goes another way. */
    val source
        get() = if (echo || noise || gain) MediaRecorder.AudioSource.VOICE_COMMUNICATION else MediaRecorder.AudioSource.VOICE_RECOGNITION

    fun effects(session: Int): List<AudioEffect> = listOfNotNull(
        if (AcousticEchoCanceler.isAvailable()) AcousticEchoCanceler.create(session)?.also { it.enabled = echo } else null,
        if (NoiseSuppressor.isAvailable()) NoiseSuppressor.create(session)?.also { it.enabled = noise } else null,
        if (AutomaticGainControl.isAvailable()) AutomaticGainControl.create(session)?.also { it.enabled = gain } else null,
    )

    companion object {
        fun wanted() = PhoneCleaning(Prefs.echoCancelling, Prefs.noise == Prefs.Noise.PHONE, Prefs.autoGain)
    }
}

/** The microphone. */
private class Recorder(private val device: AudioDeviceInfo?, private val cleaning: PhoneCleaning, private val frames: AtomicInteger) : SoundThread("call recorder") {
    init {
        begin()
    }

    // Only made once the permission is there (CallAudio.apply).
    @SuppressLint("MissingPermission")
    override fun run(going: () -> Boolean) {
        val least = AudioRecord.getMinBufferSize(CallSound.RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        val record = AudioRecord.Builder()
            .setAudioSource(cleaning.source)
            .setAudioFormat(
                AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(CallSound.RATE)
                    .setChannelMask(AudioFormat.CHANNEL_IN_MONO).build(),
            )
            .setBufferSizeInBytes(maxOf(least, CallSound.CAPTURE * 2 * 4))
            .build()
        val effects = cleaning.effects(record.audioSessionId)
        try {
            record.preferredDevice = device
            record.startRecording()
            val frame = ShortArray(CallSound.CAPTURE)
            var filled = 0
            while (going()) {
                val read = record.read(frame, filled, frame.size - filled)
                if (read < 0) return
                filled += read
                if (filled == frame.size) {
                    CallSound.captured(frame)
                    filled = 0
                    frames.incrementAndGet()
                }
            }
        } finally {
            for (effect in effects) effect.release()
            record.release()
        }
    }
}

/** Everyone else. The player's own clock asks for each next frame. */
private class Player(private val media: Boolean, private val device: AudioDeviceInfo?, private val frames: AtomicInteger) : SoundThread("call player") {
    init {
        begin()
    }

    override fun run(going: () -> Boolean) {
        val least = AudioTrack.getMinBufferSize(CallSound.RATE, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_16BIT)
        val track = AudioTrack.Builder()
            .setAudioAttributes(attributes(media))
            .setAudioFormat(
                AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(CallSound.RATE)
                    .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO).build(),
            )
            .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
            .setBufferSizeInBytes(maxOf(least, CallSound.PLAY * 2 * 2))
            .build()
        try {
            track.preferredDevice = device
            track.play()
            val frame = ShortArray(CallSound.PLAY)
            while (going()) {
                CallSound.play(frame)
                frames.incrementAndGet()
                var written = 0
                while (written < frame.size && going()) {
                    val wrote = track.write(frame, written, frame.size - written)
                    if (wrote < 0) return
                    written += wrote
                }
            }
        } finally {
            track.release()
        }
    }
}
