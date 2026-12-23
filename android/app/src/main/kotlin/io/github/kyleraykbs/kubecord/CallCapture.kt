package io.github.kyleraykbs.kubecord

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.ImageFormat
import android.graphics.Paint
import android.graphics.Point
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.YuvImage
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.Image
import android.media.MediaCodec
import android.media.MediaCodecInfo.CodecCapabilities
import android.media.MediaFormat
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.Process
import android.os.SystemClock
import android.util.Log
import android.view.Display
import android.view.OrientationEventListener
import android.view.Surface
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.getSystemService
import java.io.ByteArrayOutputStream
import kotlin.concurrent.thread

/** What an encoder is to make. */
private data class Wanted(val bounds: Extent, val fps: Int, val kbps: Int)

/** Where a capture's pictures come from. Used on the capture's thread. */
private interface Source {
    /** The size of its pictures as they arrive, and how to turn them. */
    val picture: Extent
    val turn: Int
    val mirrored: Boolean

    /** The size to encode them at. */
    fun size(bounds: Extent): Extent

    /** Also when already open: [size], what is encoded, or the quality may have changed. */
    fun open(projector: Projector, wanted: Wanted, size: Extent)
    fun close()
}

/**
 * One camera or screen on its way out: its pictures are drawn at a steady
 * framerate, the last one again when nothing moved, and encoded. A steady
 * one because the time a viewer is told of each frame is counted in frames.
 */
private class Capturing(val id: Long, private var wanted: Wanted, private val source: (Handler, () -> Unit, (String) -> Unit) -> Source) {
    private val thread = HandlerThread("call-video-$id", Process.THREAD_PRIORITY_DISPLAY).apply { start() }
    private val handler = Handler(thread.looper)
    private var projector: Projector? = null
    private var encoder: VideoEncoder? = null
    private var from: Source? = null
    private var size = Extent(0, 0)
    private var fresh = false
    /** Of the picture drawn now; the source may be opening another. */
    private var picture = Extent(0, 0)
    private var mirrored = false
    private var begun = false
    private var next = 0L
    private var closed = false

    private val tick = Runnable { draw() }

    fun start() = work {
        val projector = Projector().also { projector = it }
        projector.input.setOnFrameAvailableListener({ fresh = true }, handler)
        from = source(handler, { work { fit() } }, ::fail)
        fit()
        next = System.nanoTime()
        handler.post(tick)
    }

    /** On the capture's thread; an error ends the capture. */
    private fun work(what: () -> Unit) {
        handler.post {
            if (closed) return@post
            try {
                what()
            } catch (error: Exception) {
                Log.w("kubecord", "capture", error)
                fail(error.message ?: error.toString())
            }
        }
    }

    private fun fail(why: String) = CallVideo.failed(id, why)

    /** The picture turned, or changed size, source or quality: the encoder follows. */
    private fun fit(again: Boolean = false) {
        val (projector, source) = (projector ?: return) to (from ?: return)
        val size = VideoEncoder.fit(source.size(wanted.bounds))
        if (encoder == null || size != this.size || again) {
            this.size = size
            projector.aim(null)
            encoder?.close()
            encoder = null
            val made = VideoEncoder(size, wanted.fps, wanted.kbps, handler, { CallVideo.encoded(id, it) }) { fail(it.message ?: "the encoder failed") }
            encoder = made
            projector.aim(made.surface)
        }
        source.open(projector, wanted, size)
    }

    fun change(new: Wanted) = work {
        val old = wanted
        wanted = new
        if (new.bounds == old.bounds && new.fps == old.fps) encoder?.setBitrate(new.kbps) else fit(again = true)
    }

    fun keyframe() = work { encoder?.keyframe() }

    /** Runs [what] with the source, on the capture's thread. */
    fun with(what: (Source) -> Unit) = work { from?.let(what) }

    private fun draw() {
        if (closed) return
        val projector = projector ?: return
        try {
            if (fresh) {
                fresh = false
                projector.take()
                from?.let {
                    picture = it.picture
                    mirrored = it.mirrored
                }
                begun = true
            }
            if (begun) projector.draw(picture, from?.turn ?: 0, mirrored, size, next)
        } catch (error: RuntimeException) {
            Log.w("kubecord", "capture", error)
            return fail(error.message ?: error.toString())
        }
        val each = 1_000_000_000L / wanted.fps
        next += each
        val now = System.nanoTime()
        // Held up: carries on from here, without catching up.
        if (now > next + each) next = now
        handler.postAtTime(tick, SystemClock.uptimeMillis() + ((next - now) / 1_000_000).coerceAtLeast(0))
    }

    fun close() {
        handler.post {
            closed = true
            runCatching { from?.close() }
            runCatching { projector?.aim(null) }
            encoder?.close()
            runCatching { projector?.close() }
            thread.quitSafely()
        }
    }
}

private class CameraSource(
    private val capture: CallCapture,
    handler: Handler,
    private val changed: () -> Unit,
    trouble: (String) -> Unit,
) : Source {
    private val camera = PhoneCamera(capture.context, handler, trouble)
    private var held = capture.held
    private var front = capture.choices.front
    private var opened: Pair<Boolean, Extent>? = null

    override val picture get() = camera.picture
    override val turn get() = cameraTurn(camera.front, held)
    /** Others see us as we are; only we see a mirror. */
    override val mirrored get() = camera.front

    // Upright pictures are for a phone held upright. A tablet is upright
    // when it is wide, and its camera's pictures are too.
    override fun size(bounds: Extent): Extent = bounds.turned(if (capture.wide) held else held + 90)

    override fun open(projector: Projector, wanted: Wanted, size: Extent) {
        val now = front to wanted.bounds
        if (opened == now) return
        opened = now
        camera.open(front, wanted.bounds, wanted.fps, projector.input)
    }

    fun turned(held: Int) {
        if (this.held == held) return
        this.held = held
        changed()
    }

    fun look(front: Boolean) {
        this.front = front
        changed()
    }

    override fun close() = camera.close()
}

private class ScreenSource(
    private val capture: CallCapture,
    private val projection: MediaProjection,
    private val handler: Handler,
    private val changed: () -> Unit,
) : Source {
    private var display: VirtualDisplay? = null
    private var surface: Surface? = null
    /** What is shared: the screen, or one app of it. */
    private var content = capture.screenSize()
    private var shown = Extent(0, 0)

    override val picture get() = shown
    override val turn = 0
    override val mirrored = false

    override fun size(bounds: Extent) = content.within(bounds)

    fun resized(size: Extent) {
        if (size == content || size.width <= 0 || size.height <= 0) return
        content = size
        changed()
    }

    override fun open(projector: Projector, wanted: Wanted, size: Extent) {
        if (size == shown) return
        shown = size
        projector.input.setDefaultBufferSize(size.width, size.height)
        val density = capture.context.resources.configuration.densityDpi
        val display = display
        if (display != null) {
            display.resize(size.width, size.height, density)
            // Again, so what is drawn next has the new size.
            display.surface = null
            display.surface = surface
            return
        }
        // Once only: Android gives one display for one consent.
        surface = Surface(projector.input)
        this.display = projection.createVirtualDisplay(
            "Kubecord", size.width, size.height, density, DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, surface, null, handler,
        )
    }

    override fun close() {
        display?.release()
        surface?.release()
    }
}

/** The apps' own sound while the screen is shared; never the call's, nor the microphone. */
private class SharedSound(projection: MediaProjection) {
    @Volatile private var on = true

    @SuppressLint("MissingPermission")
    private val worker = thread(name = "call-shared-sound") {
        Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
        val record = try {
            val apps = AudioPlaybackCaptureConfiguration.Builder(projection)
                .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
                .addMatchingUsage(AudioAttributes.USAGE_GAME)
                .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
                // The call may play as media, to Bluetooth: the others would
                // hear themselves.
                .excludeUid(Process.myUid())
                .build()
            AudioRecord.Builder().setAudioPlaybackCaptureConfig(apps).setAudioFormat(
                AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(CallSound.RATE)
                    .setChannelMask(AudioFormat.CHANNEL_IN_STEREO).build(),
            ).setBufferSizeInBytes(CallSound.PLAY * 2 * 6).build().apply { startRecording() }
        } catch (error: Exception) {
            // The stream goes on without sound.
            Log.w("kubecord", "shared sound", error)
            return@thread
        }
        val frame = ShortArray(CallSound.PLAY)
        while (on) {
            var filled = 0
            while (on && filled < frame.size) {
                val read = record.read(frame, filled, frame.size - filled)
                if (read <= 0) {
                    on = false
                    break
                }
                filled += read
            }
            if (on) CallVideo.heard(frame)
        }
        runCatching { record.stop() }
        record.release()
    }

    fun stop() {
        on = false
    }
}

/**
 * The call's camera and shared screen: what the person turned on, and the
 * phone's side of it. Nothing here starts by itself; both end with the call.
 */
class CallCapture(val context: Context, private val calls: CallModel) : CallVideo.Phone {
    val choices = VideoChoices(context)

    private val main = Handler(Looper.getMainLooper())
    private val running = HashMap<Long, Capturing>()
    @Volatile private var cameraId: Long? = null
    @Volatile private var screenId: Long? = null
    @Volatile private var projection: MediaProjection? = null
    private var sound: SharedSound? = null

    /** Android's question is on screen: the call screen is not being left. */
    var asking = false

    /** What the service has to tell Android: set before the camera opens or the screen is taken. */
    var cameraOn by mutableStateOf(false)
        private set
    var screenOn by mutableStateOf(false)
        private set

    /** Whether the phone's own upright is the wide way: a tablet. */
    val wide: Boolean = screenSize().run { (display().rotation % 2 == 0) == (width > height) }

    /** How the phone is held: quarter turns clockwise from upright, in degrees. */
    @Volatile var held = 0
        private set

    private val turning = object : OrientationEventListener(context) {
        override fun onOrientationChanged(degrees: Int) {
            val now = quarter(degrees, held)
            if (now == held) return
            held = now
            camera { it.turned(now) }
        }
    }

    private val screens = object : DisplayManager.DisplayListener {
        override fun onDisplayAdded(id: Int) = Unit
        override fun onDisplayRemoved(id: Int) = Unit
        override fun onDisplayChanged(id: Int) {
            // From Android 14 on the projection says so itself, also when
            // only one app is shared.
            if (Build.VERSION.SDK_INT < 34 && id == Display.DEFAULT_DISPLAY) resized(screenSize())
        }
    }

    private fun display() = context.getSystemService<DisplayManager>()!!.getDisplay(Display.DEFAULT_DISPLAY)

    fun screenSize(): Extent {
        val size = Point().also { @Suppress("DEPRECATION") display().getRealSize(it) }
        return Extent(size.x, size.y)
    }

    private fun capture(id: Long?): Capturing? = synchronized(running) { running[id] }

    private fun camera(what: (CameraSource) -> Unit) {
        capture(cameraId)?.with { (it as? CameraSource)?.let(what) }
    }

    private fun resized(size: Extent) {
        capture(screenId)?.with { (it as? ScreenSource)?.resized(size) }
    }

    // -- asked by the person -------------------------------------------------

    /** The camera permission is there. */
    fun startCamera() {
        if (cameraOn || calls.call?.state != "connected") return
        cameraOn = true
        // Android has to know before the app is left with it running.
        CallService.running?.foreground()
        calls.camera(choices.camera) { accepted -> if (!accepted) endCamera() }
    }

    fun stopCamera() {
        calls.cameraOff()
        endCamera()
    }

    /** Also when it never started. */
    fun endCamera() {
        if (!cameraOn) return
        cameraOn = false
        CallService.running?.foreground()
    }

    fun switchCamera() {
        choices.front = !choices.front
        val front = choices.front
        camera { it.look(front) }
    }

    /** Android asks the person each time, before anything of the screen is touched. */
    fun askForScreen(): Intent = context.getSystemService<MediaProjectionManager>()!!.createScreenCaptureIntent()

    /** Their answer to [askForScreen]. */
    fun startShare(answer: Int, consent: Intent?) {
        if (answer != Activity.RESULT_OK || consent == null || projection != null || calls.call?.state != "connected") return
        screenOn = true
        // The service first: without its type Android refuses the screen.
        if (CallService.running?.foreground() != true) {
            endShare()
            return calls.trouble("Android did not allow sharing the screen now")
        }
        try {
            val given = context.getSystemService<MediaProjectionManager>()!!.getMediaProjection(answer, consent)!!
            given.registerCallback(object : MediaProjection.Callback() {
                override fun onStop() {
                    // The person, with Android's own button; or the lock screen.
                    if (projection === given) calls.stopShare()
                    endShare(given)
                }

                override fun onCapturedContentResize(width: Int, height: Int) = resized(Extent(width, height))
            }, main)
            projection = given
        } catch (error: RuntimeException) {
            Log.w("kubecord", "screen", error)
            endShare()
            return calls.trouble("The screen could not be shared: ${error.message}")
        }
        // Refused (no permission in this channel, say): the consent is void.
        calls.share(choices.share, choices.shareSound) { accepted -> if (!accepted) endShare() }
    }

    /** The choices changed: a share going on follows. */
    fun tuneShare() {
        if ((calls.call?.share ?: "off") != "off") calls.tuneShare(choices.share, choices.shareSound)
    }

    fun stopShare() {
        calls.stopShare()
        endShare()
    }

    private fun endShare(which: MediaProjection? = projection) {
        if (which != null && which !== projection) return
        val had = projection
        projection = null
        synchronized(this) {
            sound?.stop()
            sound = null
        }
        had?.stop()
        if (!screenOn) return
        screenOn = false
        CallService.running?.foreground()
    }

    /** The call changed: nothing of ours outlives it. */
    fun callChanged() {
        if (calls.call != null) return
        val all = synchronized(running) { running.values.toList().also { running.clear() } }
        all.forEach(Capturing::close)
        endCamera()
        endShare()
        turning.disable()
    }

    // -- asked by the Rust side ----------------------------------------------

    override fun start(capture: Long, screen: Boolean, width: Int, height: Int, fps: Int, kbps: Int) {
        val given = projection
        if (screen && given == null) return CallVideo.failed(capture, "the screen was not given")
        // Asked for before, and turned off or hung up since.
        if (!screen && !cameraOn) return CallVideo.failed(capture, "the camera was turned off")
        val made = Capturing(capture, Wanted(Extent(width, height), fps, kbps)) { handler, changed, fail ->
            if (screen) ScreenSource(this, given!!, handler, changed) else CameraSource(this, handler, changed) { cameraTrouble(capture, it, fail) }
        }
        synchronized(running) { running[capture] = made }
        if (screen) {
            screenId = capture
            context.getSystemService<DisplayManager>()!!.registerDisplayListener(screens, main)
        } else {
            cameraId = capture
            main.post { if (cameraId == capture && turning.canDetectOrientation()) turning.enable() }
        }
        made.start()
    }

    /** Before its first picture the start fails; after it, nobody else notices. */
    private fun cameraTrouble(capture: Long, why: String, fail: (String) -> Unit) {
        fail(why)
        main.post {
            if (cameraId != capture || calls.call?.camera != true) return@post
            stopCamera()
            calls.trouble("The camera stopped: $why")
        }
    }

    override fun change(capture: Long, screen: Boolean, width: Int, height: Int, fps: Int, kbps: Int) {
        capture(capture)?.change(Wanted(Extent(width, height), fps, kbps))
    }

    override fun keyframe(capture: Long) {
        capture(capture)?.keyframe()
    }

    override fun stop(capture: Long) {
        synchronized(running) { running.remove(capture) }?.close()
        main.post {
            if (capture == screenId) {
                screenId = null
                context.getSystemService<DisplayManager>()!!.unregisterDisplayListener(screens)
                // Whoever ended it: nobody still thinks it is starting.
                calls.stopShare()
                endShare()
            }
            if (capture == cameraId) turning.disable()
        }
        // Moved to another channel, say, which ends the camera: then it is
        // off. Not at once: it may be on its way back on.
        main.postDelayed({ if (capture == cameraId && cameraOn) stopCamera() }, 1500)
    }

    override fun sound(on: Boolean) = synchronized(this) {
        sound?.stop()
        sound = projection?.takeIf { on }?.let(::SharedSound)
    }

    override fun still(keyframe: ByteArray, width: Int, height: Int): ByteArray? = runCatching { stillOf(keyframe, width, height) }
        .onFailure { Log.w("kubecord", "stream picture", it) }.getOrNull()
}

/** A keyframe as a JPEG picture of 512 by 288, whole, on black. */
fun stillOf(keyframe: ByteArray, width: Int, height: Int): ByteArray? {
    val codec = MediaCodec.createDecoderByType(H264)
    try {
        val format = MediaFormat.createVideoFormat(H264, width, height)
        format.setInteger(MediaFormat.KEY_COLOR_FORMAT, CodecCapabilities.COLOR_FormatYUV420Flexible)
        codec.configure(format, null, null, 0)
        codec.start()
        val end = SystemClock.elapsedRealtime() + 2000
        val inputs = ArrayDeque(listOf(keyframe to 0, ByteArray(0) to MediaCodec.BUFFER_FLAG_END_OF_STREAM))
        val info = MediaCodec.BufferInfo()
        while (SystemClock.elapsedRealtime() < end) {
            if (inputs.isNotEmpty()) {
                val index = codec.dequeueInputBuffer(5000)
                if (index >= 0) {
                    val (bytes, flags) = inputs.removeFirst()
                    codec.getInputBuffer(index)!!.put(bytes)
                    codec.queueInputBuffer(index, 0, bytes.size, 0, flags)
                }
            }
            val index = codec.dequeueOutputBuffer(info, 10_000)
            if (index < 0) continue
            val picture = codec.getOutputImage(index)?.takeIf { info.size > 0 }?.use(::bitmapOf)
            codec.releaseOutputBuffer(index, false)
            if (picture != null) return smallJpeg(picture)
            if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) return null
        }
        return null
    } finally {
        codec.release()
    }
}

private fun bitmapOf(image: Image): Bitmap {
    val area = image.cropRect
    val (width, height) = area.width() / 2 * 2 to area.height() / 2 * 2
    // NV21: the brightness, then the two colours in turn, V first.
    val bytes = ByteArray(width * height * 3 / 2)
    fun copy(plane: Image.Plane, left: Int, top: Int, columns: Int, rows: Int, start: Int, step: Int) {
        val from = plane.buffer
        for (row in 0 until rows) for (column in 0 until columns) {
            bytes[start + (row * columns + column) * step] = from.get((top + row) * plane.rowStride + (left + column) * plane.pixelStride)
        }
    }
    copy(image.planes[0], area.left, area.top, width, height, 0, 1)
    copy(image.planes[2], area.left / 2, area.top / 2, width / 2, height / 2, width * height, 2)
    copy(image.planes[1], area.left / 2, area.top / 2, width / 2, height / 2, width * height + 1, 2)
    val jpeg = ByteArrayOutputStream()
    YuvImage(bytes, ImageFormat.NV21, width, height, null).compressToJpeg(Rect(0, 0, width, height), 95, jpeg)
    return jpeg.toByteArray().let { BitmapFactory.decodeByteArray(it, 0, it.size) }
}

private fun smallJpeg(picture: Bitmap): ByteArray {
    val small = Bitmap.createBitmap(512, 288, Bitmap.Config.ARGB_8888)
    val scale = minOf(512f / picture.width, 288f / picture.height)
    val (width, height) = picture.width * scale to picture.height * scale
    val place = RectF((512 - width) / 2, (288 - height) / 2, (512 + width) / 2, (288 + height) / 2)
    Canvas(small).run {
        drawColor(android.graphics.Color.BLACK)
        drawBitmap(picture, null, place, Paint(Paint.FILTER_BITMAP_FLAG))
    }
    return ByteArrayOutputStream().also { small.compress(Bitmap.CompressFormat.JPEG, 80, it) }.toByteArray()
}
