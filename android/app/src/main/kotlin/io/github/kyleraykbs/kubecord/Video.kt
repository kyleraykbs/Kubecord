package io.github.kyleraykbs.kubecord

import android.graphics.SurfaceTexture
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaDataSource
import android.media.MediaPlayer
import android.view.Surface
import android.view.TextureView
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.LifecycleStartEffect
import java.io.IOException
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import kotlinx.coroutines.delay

/**
 * A file on the network, read in parts as a player asks for them. Through the
 * Rust side: a player's own connection would not look like the desktop's.
 */
class RemoteFile(private val url: String) : MediaDataSource() {
    /** One the message log kept. */
    private val local = if (url.startsWith("file://")) LocalFiles.at(url)?.let { RandomAccessFile(it, "r") } ?: throw IOException("not ours") else null
    private val parts = object : LinkedHashMap<Long, ByteArray>(16, 0.75f, true) {
        override fun removeEldestEntry(eldest: Map.Entry<Long, ByteArray>) = size > KEPT
    }
    private var length = -1L
    @Volatile private var closed = false

    @Synchronized
    private fun part(index: Long): ByteArray {
        parts[index]?.let { return it }
        if (closed) throw IOException("closed")
        val start = index * PART
        val answer = source(url, start, start + PART - 1) ?: throw IOException("no answer")
        if (length < 0) length = ByteBuffer.wrap(answer).long
        return answer.copyOfRange(8, answer.size).also { parts[index] = it }
    }

    override fun getSize(): Long {
        local?.let { return it.length() }
        if (length < 0) part(0)
        return if (length > 0) length else -1
    }

    override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int {
        if (size == 0) return 0
        local?.let {
            synchronized(it) {
                it.seek(position)
                return it.read(buffer, offset, size)
            }
        }
        if (position < 0 || (getSize() in 0..position)) return -1
        val part = part(position / PART)
        val from = (position % PART).toInt()
        val count = minOf(size, part.size - from)
        if (count <= 0) return -1
        part.copyInto(buffer, offset, from, from + count)
        return count
    }

    override fun close() {
        closed = true
        local?.close()
    }

    companion object {
        const val PART = 1L shl 20
        private const val KEPT = 12

        /** Where parts come from: the file's length (8 bytes), then the bytes. */
        var source: (String, Long, Long) -> ByteArray? = { _, _, _ -> null }
    }
}

/**
 * A file's right to be heard. It has the audio focus, so it stops for a call
 * and for a telephone. Started during a call it plays beside it, without the
 * focus: taking that would put the call on hold.
 */
class Turn(private val audio: AudioManager, private val calls: CallModel, sound: AudioAttributes, private val stop: () -> Unit) {
    private val focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
        .setAudioAttributes(sound)
        .setOnAudioFocusChangeListener { if (it == AudioManager.AUDIOFOCUS_LOSS || it == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) stop() }
        .build()

    fun take(): Boolean =
        if (calls.call != null) !calls.sound.held else audio.requestAudioFocus(focus) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED

    fun give() {
        audio.abandonAudioFocusRequest(focus)
    }

    /** While it plays: a call began, ended, or was put on hold. */
    fun callChanged() {
        if (calls.call != null || !take()) stop()
    }
}

/** What the screen shows of a playing file. */
private class Playback(url: String, audio: AudioManager, calls: CallModel) : TextureView.SurfaceTextureListener {
    var ready by mutableStateOf(false)
    var failed by mutableStateOf(false)
    var waiting by mutableStateOf(true)
    var playing by mutableStateOf(false)
    var length by mutableIntStateOf(0)
    var shape by mutableFloatStateOf(0f)

    private var file: RemoteFile? = null
    private val player = MediaPlayer()
    private var surface: Surface? = null
    private var released = false
    private val sound = AudioAttributes.Builder()
        .setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_MOVIE).build()
    private val turn = Turn(audio, calls, sound, ::pause)

    init {
        player.setAudioAttributes(sound)
        player.setOnPreparedListener {
            ready = true
            waiting = false
            length = it.duration.coerceAtLeast(0)
            play()
        }
        player.setOnVideoSizeChangedListener { _, width, height ->
            if (width > 0 && height > 0) shape = width.toFloat() / height
        }
        player.setOnInfoListener { _, what, _ ->
            when (what) {
                MediaPlayer.MEDIA_INFO_BUFFERING_START -> waiting = true
                MediaPlayer.MEDIA_INFO_BUFFERING_END -> waiting = false
            }
            false
        }
        player.setOnCompletionListener {
            playing = false
            turn.give()
        }
        player.setOnErrorListener { _, _, _ ->
            fail()
            true
        }
        runCatching {
            player.setDataSource(RemoteFile(url).also { file = it })
            player.prepareAsync()
        }.onFailure { fail() }
    }

    private fun fail() {
        failed = true
        ready = false
        waiting = false
        playing = false
    }

    val position get() = if (ready && !released) player.currentPosition else 0

    fun play() {
        if (!ready || released) return
        if (!turn.take()) return
        player.start()
        playing = true
    }

    fun pause() {
        if (!ready || released) return
        if (player.isPlaying) player.pause()
        playing = false
        turn.give()
    }

    fun callChanged() {
        if (playing) turn.callChanged()
    }

    fun seek(millis: Int) {
        if (ready && !released) player.seekTo(millis.toLong(), MediaPlayer.SEEK_CLOSEST)
    }

    fun close() {
        if (released) return
        pause()
        released = true
        // First, so a read still waiting for the network ends.
        file?.close()
        // Waits for that read: not on the main thread.
        val surface = surface
        Thread {
            player.release()
            surface?.release()
        }.start()
    }

    override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) {
        if (released) return
        surface = Surface(texture).also(player::setSurface)
    }

    override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) = Unit

    override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean {
        if (!released) {
            player.setSurface(null)
            surface?.release()
            surface = null
        }
        return true
    }

    override fun onSurfaceTextureUpdated(texture: SurfaceTexture) = Unit
}

/** A video (or a sound) over everything: tap for the controls. */
@Composable
fun VideoScreen(picture: Picture, url: String, calls: CallModel, savable: Savable? = null, close: () -> Unit) {
    BackHandler(onBack = close)
    val context = LocalContext.current
    val playback = remember(url) { Playback(url, context.getSystemService(AudioManager::class.java), calls) }
    DisposableEffect(playback) { onDispose(playback::close) }
    LifecycleStartEffect(playback) { onStopOrDispose { playback.pause() } }
    LaunchedEffect(calls.call != null, calls.sound.held) { playback.callChanged() }

    var controls by remember { mutableStateOf(true) }
    var at by remember { mutableFloatStateOf(0f) }
    var dragging by remember { mutableStateOf(false) }
    LaunchedEffect(playback.playing, dragging) {
        while (!dragging) {
            at = playback.position.toFloat()
            if (!playback.playing) break
            delay(200)
        }
    }
    LaunchedEffect(controls, playback.playing, dragging) {
        if (controls && playback.playing && !dragging) {
            delay(3000)
            // A sound has nothing to look at but its controls.
            if (playback.shape > 0f) controls = false
        }
    }

    HideBars(!controls)
    Box(
        Modifier.fillMaxSize().background(Color.Black).pointerInput(Unit) { detectTapGestures { controls = !controls } },
        Alignment.Center,
    ) {
        if (!playback.ready && picture.url.isNotEmpty()) {
            RemotePicture(picture.url, picture.alt, Modifier.fillMaxSize(), ContentScale.Fit)
        }
        val shape = playback.shape.takeIf { it > 0f } ?: (picture.width.toFloat() / picture.height)
        AndroidView(
            { TextureView(it).apply { isOpaque = false; surfaceTextureListener = playback } },
            Modifier.aspectRatio(shape),
            update = { it.keepScreenOn = playback.playing },
        )
        if (playback.waiting) CircularProgressIndicator(color = Color.White)
        if (playback.failed) Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text("This cannot be played here.", color = Color.White)
            TextButton({ context.open(url) }) { Text("Open in Browser") }
        }
        AnimatedVisibility(controls, Modifier.fillMaxSize(), fadeIn(), fadeOut()) {
            Box(Modifier.fillMaxSize()) {
                Row(
                    Modifier.fillMaxWidth().background(Color.Black.copy(alpha = 0.5f)).statusBarsPadding().padding(4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconButton(close) { Icon(painterResource(R.drawable.close), "Close", tint = Color.White) }
                    Text(picture.alt.orEmpty(), Modifier.weight(1f), color = Color.White, maxLines = 1)
                    savable?.let { SaveButtons(it) }
                }
                if (playback.ready) {
                    if (!playback.waiting) IconButton(
                        { if (playback.playing) playback.pause() else playback.play() },
                        Modifier.align(Alignment.Center).size(72.dp).clip(CircleShape).background(Color.Black.copy(alpha = 0.6f)),
                    ) {
                        Icon(
                            painterResource(if (playback.playing) R.drawable.pause else R.drawable.play),
                            if (playback.playing) "Pause" else "Play", Modifier.size(40.dp), Color.White,
                        )
                    }
                    Row(
                        Modifier.align(Alignment.BottomCenter).fillMaxWidth().background(Color.Black.copy(alpha = 0.5f))
                            .navigationBarsPadding().padding(horizontal = 16.dp),
                        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
                    ) {
                        Text(playTime(at.toInt()), color = Color.White)
                        Slider(
                            at.coerceIn(0f, playback.length.toFloat()),
                            {
                                dragging = true
                                at = it
                            },
                            Modifier.weight(1f),
                            valueRange = 0f..playback.length.coerceAtLeast(1).toFloat(),
                            onValueChangeFinished = {
                                playback.seek(at.toInt())
                                dragging = false
                            },
                        )
                        Text(playTime(playback.length), color = Color.White)
                    }
                }
            }
        }
    }
}

/** 1:05, or 1:02:05 from an hour on. */
fun playTime(millis: Int): String {
    val seconds = millis / 1000
    val (hours, minutes) = seconds / 3600 to seconds / 60 % 60
    return if (hours > 0) "%d:%02d:%02d".format(hours, minutes, seconds % 60) else "%d:%02d".format(minutes, seconds % 60)
}
