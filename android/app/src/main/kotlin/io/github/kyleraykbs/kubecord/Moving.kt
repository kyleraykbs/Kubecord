package io.github.kyleraykbs.kubecord

import android.animation.ValueAnimator
import android.graphics.SurfaceTexture
import android.graphics.drawable.AnimatedImageDrawable
import android.graphics.drawable.Drawable
import android.media.MediaPlayer
import android.os.Handler
import android.os.Looper
import android.view.Surface
import android.view.TextureView
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.painter.BitmapPainter
import androidx.compose.ui.graphics.painter.Painter
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.LifecycleStartEffect
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

/** False when GIFs are off, here or for the whole phone. */
@Composable
fun rememberMotionAllowed(): Boolean = LocalExport.current == null && remember { ValueAnimator.areAnimatorsEnabled() } && Prefs.playGifs

/** Draws a moving picture; Android's own decoder keeps the time. */
private class MovingPainter(val drawable: AnimatedImageDrawable) : Painter(), Drawable.Callback {
    private val main = Handler(Looper.getMainLooper())
    private var frame by mutableIntStateOf(0)

    override val intrinsicSize = Size(drawable.intrinsicWidth.toFloat(), drawable.intrinsicHeight.toFloat())

    override fun DrawScope.onDraw() {
        frame
        drawIntoCanvas {
            drawable.setBounds(0, 0, size.width.toInt(), size.height.toInt())
            drawable.draw(it.nativeCanvas)
        }
    }

    override fun invalidateDrawable(who: Drawable) {
        frame++
    }

    override fun scheduleDrawable(who: Drawable, what: Runnable, `when`: Long) {
        main.postAtTime(what, who, `when`)
    }

    override fun unscheduleDrawable(who: Drawable, what: Runnable) = main.removeCallbacks(what, who)
}

/** Plays a moving picture from its start, as often as it is asked to. */
class Mover private constructor(private val drawable: AnimatedImageDrawable?, private val png: Apng?, private val still: ImageBitmap?) {
    constructor(drawable: AnimatedImageDrawable) : this(drawable, null, null)
    constructor(png: Apng) : this(null, png, null)
    constructor(still: ImageBitmap) : this(null, null, still)

    private val painter = drawable?.let(::MovingPainter)
    private val frames by lazy { png?.Player() }

    /** For so long, or as long as it goes on; [show] gets what to draw. */
    suspend fun play(millis: Long?, show: (Painter) -> Unit) {
        if (millis == null) run(show) else withTimeoutOrNull(millis) { run(show) }
    }

    private suspend fun run(show: (Painter) -> Unit) {
        if (drawable != null && painter != null) {
            drawable.callback = painter
            drawable.start()
            show(painter)
            try {
                awaitCancellation()
            } finally {
                drawable.stop()
                drawable.callback = null
            }
        }
        if (still != null) {
            show(BitmapPainter(still))
            awaitCancellation()
        }
        val png = png ?: return
        val player = frames ?: return
        var round = 0
        while (png.plays == 0 || round++ < png.plays) for (index in png.frames.indices) {
            val began = System.nanoTime()
            show(BitmapPainter(withContext(Dispatchers.Default) { player.draw(index) } ?: return))
            delay((png.frames[index].millis - (System.nanoTime() - began) / 1_000_000).coerceAtLeast(1))
        }
        // Its last picture stays for as long as it is wanted.
        awaitCancellation()
    }
}

/** Plays the picture at [url] while it is on screen; null until it can, and
 * for stills. */
@Composable
fun rememberPlayer(url: String): Painter? {
    val painter by produceState<MovingPainter?>(null, url) {
        value = null
        value = Media.player(url)?.let(::MovingPainter)
    }
    val moving = painter ?: return null
    LifecycleStartEffect(moving) {
        moving.drawable.callback = moving
        moving.drawable.start()
        onStopOrDispose {
            moving.drawable.stop()
            moving.drawable.callback = null
        }
    }
    return moving
}

/** A GIF that is a video: silent and looping, over whatever is behind it until
 * its first frame. Fills its bounds, so they need the video's shape. */
@Composable
fun Clip(url: String, modifier: Modifier = Modifier) {
    val file by produceState<File?>(null, url) { value = Media.clip(url) }
    val source = file ?: return
    val player = remember(source) { ClipPlayer(source) }
    AndroidView(
        { context ->
            TextureView(context).apply {
                isOpaque = false
                alpha = 0f
            }
        },
        modifier,
        update = { player.show(it) },
    )
    // Out of sight behind the lists, it would go on decoding.
    val seen = LocalModel.current?.chatShown != false
    LifecycleStartEffect(player, seen) {
        player.play(seen)
        onStopOrDispose { player.play(false) }
    }
    DisposableEffect(player) { onDispose(player::close) }
}

/** Has a decoder only while its view does: a phone has few. */
private class ClipPlayer(private val file: File) : TextureView.SurfaceTextureListener {
    private var player: MediaPlayer? = null
    private var surface: Surface? = null
    private var view: TextureView? = null
    private var ready = false
    private var wanted = false

    fun show(view: TextureView) {
        if (this.view === view) return
        this.view = view
        view.surfaceTextureListener = this
        view.surfaceTexture?.let { open(it) }
    }

    fun play(play: Boolean) {
        wanted = play
        val player = player?.takeIf { ready } ?: return
        if (play) player.start() else player.pause()
    }

    private fun open(texture: SurfaceTexture) {
        close()
        val surface = Surface(texture).also { surface = it }
        val player = MediaPlayer().also { player = it }
        player.setOnPreparedListener {
            ready = true
            if (wanted) it.start()
        }
        player.setOnInfoListener { _, what, _ ->
            if (what == MediaPlayer.MEDIA_INFO_VIDEO_RENDERING_START) view?.alpha = 1f
            false
        }
        // The still stays when the phone cannot play it.
        player.setOnErrorListener { _, _, _ ->
            close()
            true
        }
        runCatching {
            player.setDataSource(file.path)
            player.setSurface(surface)
            player.isLooping = true
            player.setVolume(0f, 0f)
            player.prepareAsync()
        }.onFailure { close() }
    }

    fun close() {
        ready = false
        view?.alpha = 0f
        player?.release()
        player = null
        surface?.release()
        surface = null
    }

    override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) = open(texture)

    override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) = Unit

    override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean {
        close()
        return true
    }

    override fun onSurfaceTextureUpdated(texture: SurfaceTexture) = Unit
}
