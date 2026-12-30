package io.github.kyleraykbs.kubecord

import android.graphics.SurfaceTexture
import android.media.MediaCodec
import android.media.MediaFormat
import android.os.Build
import android.os.Process
import android.util.Log
import android.view.Surface
import android.view.TextureView
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.viewinterop.AndroidView
import kotlin.concurrent.thread

/** The arriving videos of a call, each with a decoder while it lasts. */
object LivePictures {
    /** Where their frames come from ([CallVideo.next]); none in the tests on the PC. */
    var source: ((Long, Int, IntArray) -> ByteArray?)? = null

    private val running = mutableStateMapOf<Long, LivePicture>()

    operator fun get(video: Long?): LivePicture? = running[video]

    /** The call's videos now. */
    fun keep(videos: Set<Long>) {
        for (gone in running.keys - videos) running.remove(gone)?.stop()
        val source = source ?: return
        for (new in videos - running.keys) running[new] = LivePicture(new, source)
    }
}

/**
 * Someone's video, decoded as it arrives, on screen or not: a decoder that
 * stopped could only start again at a keyframe, and there may be none for
 * long.
 */
class LivePicture(private val id: Long, private val source: (Long, Int, IntArray) -> ByteArray?) {
    /** Its width by its height; 0 before the first picture. */
    var shape by mutableFloatStateOf(0f)
        private set
    /** Something is on screen. */
    var begun by mutableStateOf(false)
        private set

    @Volatile private var stopped = false
    /** Pictures shown, for the tests. */
    @Volatile var shown = 0
        private set

    /** Where a decoder draws while nobody looks. Decoders need somewhere. */
    private val nowhere = SurfaceTexture(false)
    private val nowhereSurface = Surface(nowhere)
    private var surface: Surface? = null
    private var codec: MediaCodec? = null
    private val lock = Any()

    init {
        thread(name = "call-picture-$id") { run() }
    }

    private fun run() {
        Process.setThreadPriority(Process.THREAD_PRIORITY_DISPLAY)
        val about = IntArray(4)
        val info = MediaCodec.BufferInfo()
        var size = Extent(0, 0)
        var waiting = 0
        while (!stopped) {
            val frame = source(id, if (waiting > 0) 5 else 200, about)
            if (about[0] == 1) break
            try {
                if (frame != null) {
                    val now = Extent(about[2], about[3])
                    if (about[1] == 1 && now.width > 0 && (codec == null || now != size)) {
                        size = now
                        waiting = 0
                        open(now)
                        shape = now.width.toFloat() / now.height
                    }
                    if (codec != null && feed(frame, info)) waiting++
                }
                waiting = (waiting - drain(info)).coerceAtLeast(0)
            } catch (error: Exception) {
                // Starts again at the next keyframe.
                Log.w("kubecord", "decoder", error)
                close()
            }
        }
        close()
        nowhereSurface.release()
        nowhere.release()
    }

    private fun open(size: Extent) {
        close()
        val new = MediaCodec.createDecoderByType(H264)
        try {
            val format = MediaFormat.createVideoFormat(H264, size.width, size.height).apply {
                setInteger(MediaFormat.KEY_PRIORITY, 0)
                if (Build.VERSION.SDK_INT >= 30) setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
            }
            synchronized(lock) {
                new.configure(format, surface ?: nowhereSurface, null, 0)
                new.start()
                codec = new
            }
        } catch (error: Exception) {
            new.release()
            throw error
        }
    }

    private fun feed(frame: ByteArray, info: MediaCodec.BufferInfo): Boolean {
        val codec = codec!!
        repeat(20) {
            val index = codec.dequeueInputBuffer(10_000)
            if (index >= 0) {
                codec.getInputBuffer(index)!!.put(frame)
                codec.queueInputBuffer(index, 0, frame.size, System.nanoTime() / 1000, 0)
                return true
            }
            drain(info)
        }
        throw IllegalStateException("the decoder stalled")
    }

    /** Shows what is ready; how many there were. */
    private fun drain(info: MediaCodec.BufferInfo): Int {
        val codec = codec ?: return 0
        var count = 0
        while (true) {
            val index = codec.dequeueOutputBuffer(info, 0)
            if (index == MediaCodec.INFO_TRY_AGAIN_LATER) return count
            if (index < 0) continue
            count++
            synchronized(lock) {
                val seen = surface != null
                codec.releaseOutputBuffer(index, seen)
                if (seen) shown++
            }
            if (!begun) begun = true
        }
    }

    private fun close() {
        synchronized(lock) {
            codec?.release()
            codec = null
        }
    }

    fun stop() {
        stopped = true
    }

    fun showOn(new: Surface) = synchronized(lock) {
        surface = new
        aim(new)
    }

    /** [old] is about to go; true when it was the one drawn on. */
    fun hide(old: Surface) = synchronized(lock) {
        if (surface === old) {
            surface = null
            aim(nowhereSurface)
        }
    }

    private fun aim(at: Surface) {
        // Stopped or broken meanwhile: the thread sees to that.
        runCatching { codec?.setOutputSurface(at) }.onFailure { Log.w("kubecord", "decoder surface: $it") }
    }
}

/** [picture], as large as fits whole: filling the space would cut off a phone held upright, or its sides. */
@Composable
fun LiveView(picture: LivePicture, mirrored: Boolean, modifier: Modifier = Modifier) {
    BoxWithConstraints(modifier.clipToBounds(), Alignment.Center) {
        val shape = picture.shape.takeIf { it > 0f } ?: (16f / 9)
        val across: Dp = if (maxWidth / maxHeight > shape) maxHeight * shape else maxWidth
        AndroidView(
            { context -> TextureView(context).apply { surfaceTextureListener = Shower() } },
            Modifier.requiredSize(across, across / shape).graphicsLayer { if (mirrored) scaleX = -1f },
            update = { (it.surfaceTextureListener as Shower).show(picture) },
            onRelease = { (it.surfaceTextureListener as Shower).show(null) },
        )
    }
}

/** Lends a view's surface to whatever picture it shows. */
private class Shower : TextureView.SurfaceTextureListener {
    private var picture: LivePicture? = null
    private var surface: Surface? = null

    fun show(new: LivePicture?) {
        if (new === picture) return
        surface?.let { picture?.hide(it) }
        picture = new
        surface?.let { new?.showOn(it) }
    }

    override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) {
        surface = Surface(texture).also { picture?.showOn(it) }
    }

    override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean {
        surface?.let {
            picture?.hide(it)
            it.release()
        }
        surface = null
        return true
    }

    override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) = Unit
    override fun onSurfaceTextureUpdated(texture: SurfaceTexture) = Unit
}
