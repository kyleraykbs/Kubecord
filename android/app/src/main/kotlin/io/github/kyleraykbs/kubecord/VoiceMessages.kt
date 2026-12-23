package io.github.kyleraykbs.kubecord

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioManager
import android.media.MediaPlayer
import android.media.MediaRecorder
import android.os.Build
import android.os.SystemClock
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleStartEffect
import java.io.File
import java.util.UUID
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** What records: the phone's microphone, or a pretend one. */
interface Recording {
    /** The loudest since the last look, 0 to 1. */
    fun level(): Float
    fun stop()
}

/** The microphone, to Ogg Opus as Discord takes voice messages. */
private class Microphone(context: Context, file: File) : Recording {
    private val recorder = (if (Build.VERSION.SDK_INT >= 31) MediaRecorder(context) else @Suppress("DEPRECATION") MediaRecorder()).apply {
        try {
            setAudioSource(MediaRecorder.AudioSource.MIC)
            setOutputFormat(MediaRecorder.OutputFormat.OGG)
            setAudioEncoder(MediaRecorder.AudioEncoder.OPUS)
            setAudioSamplingRate(48_000)
            setAudioChannels(1)
            setAudioEncodingBitRate(64_000)
            setOutputFile(file)
            prepare()
            start()
        } catch (error: Exception) {
            release()
            throw error
        }
    }

    override fun level() = recorder.maxAmplitude / 32767f

    override fun stop() {
        // Throws when nothing was recorded yet.
        runCatching { recorder.stop() }
        recorder.release()
    }
}

/** What was recorded. */
class VoiceClip(val channel: String, val file: File, val millis: Long, val levels: List<Float>)

/** Records one voice message at a time; only when asked to, and never
 * during a call. */
class VoiceRecorder(private val scope: CoroutineScope, private val calls: CallModel) {
    /** The conversation it is for; none when there is none. */
    var channel by mutableStateOf<String?>(null)
        private set
    /** Whether the microphone is on: off, the recording waits to be sent. */
    var recording by mutableStateOf(false)
        private set
    var millis by mutableIntStateOf(0)
        private set
    var sending by mutableStateOf(false)
    val levels = mutableStateListOf<Float>()
    var replyTo: MessageRow? = null
        private set

    var open: (Context, File) -> Recording = { context, file -> Microphone(context, file) }

    private var file: File? = null
    private var source: Recording? = null
    private var watching: Job? = null

    fun start(context: Context, channel: String, replyTo: MessageRow?): Boolean {
        if (this.channel != null || calls.call != null) return false
        val file = folder(context).apply { mkdirs() }.resolve("${UUID.randomUUID()}.ogg")
        source = runCatching { open(context, file) }.getOrElse {
            file.delete()
            return false
        }
        this.file = file
        this.channel = channel
        this.replyTo = replyTo
        levels.clear()
        millis = 0
        recording = true
        val began = SystemClock.elapsedRealtime()
        watching = scope.launch {
            while (isActive) {
                delay(STEP)
                levels += (source ?: break).level().coerceIn(0f, 1f)
                millis = (SystemClock.elapsedRealtime() - began).toInt()
                // A call needs the microphone; and a message can only be so long.
                if (calls.call != null || millis >= LONGEST) stop()
            }
        }
        return true
    }

    /** The microphone goes off; what was recorded stays. */
    fun stop() {
        watching?.cancel()
        source?.stop()
        source = null
        recording = false
    }

    fun finish(): VoiceClip? {
        stop()
        return VoiceClip(channel ?: return null, file ?: return null, millis.toLong(), levels.toList())
    }

    fun discard() {
        stop()
        file?.delete()
        file = null
        channel = null
        replyTo = null
        sending = false
        levels.clear()
    }

    companion object {
        const val SHORTEST = 500
        private const val LONGEST = 20 * 60 * 1000
        private const val STEP = 100L

        private fun folder(context: Context) = context.cacheDir.resolve("voice")

        fun clear(context: Context) {
            folder(context).deleteRecursively()
        }

        fun allowed(context: Context) =
            context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
    }
}

/** In place of the message box while a voice message is recorded. */
@Composable
fun VoiceBar(model: AppModel) {
    val voice = model.voice
    // Out of sight, the microphone is off.
    LifecycleStartEffect(voice) { onStopOrDispose { voice.stop() } }
    LaunchedEffect(model.chatShown) { if (!model.chatShown) voice.stop() }
    Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
        Row(
            Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 10.dp, vertical = 6.dp),
            Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
        ) {
            IconButton(model::discardVoice, Modifier.size(48.dp), !voice.sending) {
                Icon(painterResource(R.drawable.trash), "Discard Recording", tint = MaterialTheme.colorScheme.error)
            }
            Row(
                Modifier.weight(1f).height(48.dp).clip(CircleShape).background(MaterialTheme.colorScheme.surfaceContainerHighest)
                    .padding(horizontal = 16.dp),
                Arrangement.spacedBy(10.dp), Alignment.CenterVertically,
            ) {
                if (voice.recording) Box(Modifier.size(10.dp).clip(CircleShape).background(MaterialTheme.colorScheme.error))
                Text(playTime(voice.millis))
                val color = MaterialTheme.colorScheme.primary
                Canvas(Modifier.weight(1f).height(28.dp)) {
                    // The latest, from the right.
                    val step = BAR.toPx() * 2
                    val count = minOf(voice.levels.size, (size.width / step).toInt())
                    for (index in 0 until count) {
                        val level = voice.levels[voice.levels.size - 1 - index]
                        bar(size.width - (index + 1) * step, level, color)
                    }
                }
            }
            Box(
                Modifier.size(48.dp).pressable(!voice.sending, sink = 0.85f, onClick = model::sendVoice).clip(CircleShape)
                    .background(MaterialTheme.colorScheme.primary),
                Alignment.Center,
            ) {
                if (voice.sending) CircularProgressIndicator(Modifier.size(22.dp), MaterialTheme.colorScheme.onPrimary, 2.dp)
                else Icon(painterResource(R.drawable.send), "Send Voice Message", Modifier.size(22.dp), MaterialTheme.colorScheme.onPrimary)
            }
        }
    }
}

private val BAR: Dp = 2.5.dp

private fun androidx.compose.ui.graphics.drawscope.DrawScope.bar(x: Float, level: Float, color: Color) {
    val width = BAR.toPx()
    val height = (size.height * level).coerceAtLeast(width)
    drawRoundRect(color, Offset(x, (size.height - height) / 2), Size(width, height), CornerRadius(width / 2))
}

/** Plays one voice message at a time. */
class VoicePlayer(private val calls: CallModel) {
    /** The one playing, or paused. */
    var url by mutableStateOf<String?>(null)
        private set
    var playing by mutableStateOf(false)
        private set
    var waiting by mutableStateOf(false)
        private set

    private var player: MediaPlayer? = null
    private var file: RemoteFile? = null
    private var turn: Turn? = null
    private var ready = false
    private var startAt = 0

    val position get() = player?.takeIf { ready }?.currentPosition ?: startAt

    /** Plays or pauses; [from] millis when given. */
    fun toggle(context: Context, url: String, from: Int? = null, failed: () -> Unit) {
        if (this.url == url && player != null) {
            when {
                from != null && !ready -> startAt = from
                from != null -> player?.seekTo(from.toLong(), MediaPlayer.SEEK_CLOSEST)
                playing -> pause()
                ready -> play()
            }
            return
        }
        close()
        this.url = url
        startAt = from ?: 0
        waiting = true
        val sound = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build()
        turn = Turn(context.getSystemService(AudioManager::class.java), calls, sound, ::pause)
        val fail = {
            close()
            failed()
        }
        player = MediaPlayer().apply {
            setAudioAttributes(sound)
            setOnPreparedListener {
                // Told late, about one that was closed.
                if (it !== player) return@setOnPreparedListener
                ready = true
                waiting = false
                if (startAt > 0) it.seekTo(startAt.toLong(), MediaPlayer.SEEK_CLOSEST)
                play()
            }
            // From the start the next time.
            setOnCompletionListener {
                if (it !== player) return@setOnCompletionListener
                it.seekTo(0)
                this@VoicePlayer.playing = false
                turn?.give()
            }
            setOnErrorListener { it, _, _ ->
                if (it === player) fail()
                true
            }
        }
        runCatching {
            player?.setDataSource(RemoteFile(url).also { file = it })
            player?.prepareAsync()
        }.onFailure { fail() }
    }

    private fun play() {
        if (turn?.take() != true) return
        player?.start()
        playing = true
    }

    fun pause() {
        if (!ready) return close()
        if (playing) player?.pause()
        playing = false
        turn?.give()
    }

    fun callChanged() {
        if (playing) turn?.callChanged()
    }

    fun close() {
        turn?.give()
        turn = null
        // First, so a read still waiting for the network ends; letting go
        // waits for it, so not on the main thread.
        file?.close()
        file = null
        player?.let { Thread(it::release).start() }
        player = null
        ready = false
        playing = false
        waiting = false
        url = null
    }
}

/** A voice message: tap its sound to go there. */
@Composable
fun VoiceCard(file: FileRow, voice: Voice) {
    val model = LocalModel.current
    val player = model?.player
    val context = androidx.compose.ui.platform.LocalContext.current
    val mine = player?.url == file.url
    val length = (voice.seconds * 1000).toInt().coerceAtLeast(1)
    var at by remember(file.url) { mutableIntStateOf(0) }
    if (mine) {
        LaunchedEffect(player.playing) {
            at = player.position
            while (player.playing) {
                delay(50)
                at = player.position
            }
        }
        DisposableEffect(Unit) { onDispose { at = 0 } }
    }
    val failed = { model?.say("Could not play this voice message") ?: Unit }
    val go by rememberUpdatedState { from: Int? -> player?.toggle(context, file.url, from, failed) ?: Unit }
    Row(
        Modifier.widthIn(max = 360.dp).fillMaxWidth().clip(RoundedCornerShape(28.dp))
            .background(MaterialTheme.colorScheme.surfaceContainerHigh).padding(6.dp),
        Arrangement.spacedBy(10.dp), Alignment.CenterVertically,
    ) {
        val playing = mine && player.playing
        Box(
            Modifier.size(44.dp).pressable(sink = 0.88f) { go(null) }.clip(CircleShape).background(MaterialTheme.colorScheme.primary),
            Alignment.Center,
        ) {
            if (mine && player.waiting) CircularProgressIndicator(Modifier.size(20.dp), MaterialTheme.colorScheme.onPrimary, 2.dp)
            else Icon(
                painterResource(if (playing) R.drawable.pause else R.drawable.play),
                if (playing) "Pause Voice Message" else "Play Voice Message", Modifier.size(24.dp), MaterialTheme.colorScheme.onPrimary,
            )
        }
        val heard = MaterialTheme.colorScheme.primary
        val rest = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.5f)
        Canvas(
            Modifier.weight(1f).height(36.dp).semantics { contentDescription = "Voice message, ${playTime(length)}" }
                .pointerInput(file.url, length) { detectTapGestures { go((it.x / size.width * length).toInt().coerceIn(0, length)) } },
        ) {
            val step = BAR.toPx() * 2
            val count = (size.width / step).toInt().coerceAtLeast(1)
            for (index in 0 until count) {
                val level = voice.levels.getOrNull(index * voice.levels.size / count) ?: 0
                bar(index * step, level / 255f, if ((index + 1f) / count <= at.toFloat() / length) heard else rest)
            }
        }
        Text(playTime(if (at > 0) at else length), Modifier.padding(end = 12.dp), style = MaterialTheme.typography.labelMedium)
    }
}
