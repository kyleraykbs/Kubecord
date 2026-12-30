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
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.painter.Painter
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.LifecycleStartEffect
import java.io.File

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
