package io.github.kyleraykbs.kubecord

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.graphics.BitmapFactory
import android.graphics.Color
import android.graphics.Paint
import android.graphics.SurfaceTexture
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.view.Surface
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.util.concurrent.CopyOnWriteArrayList
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * A call's video on a real phone, with no account and no call: the encoder,
 * the decoder, and the camera for a few seconds, of which nothing is kept or
 * shown. Sharing the screen asks the person first, so that one runs only with
 * `-e consent true` and someone there to answer.
 */
@RunWith(AndroidJUnit4::class)
class VideoOnPhoneTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val app = instrumentation.targetContext.applicationContext as KubecordApp

    private fun report(text: String) = instrumentation.sendStatus(0, Bundle().apply { putString("stream", "\n$text\n") })

    private fun waitFor(what: String, limit: Long = 8000, done: () -> Boolean) {
        val end = SystemClock.elapsedRealtime() + limit
        while (!done()) {
            assertTrue("no $what within $limit ms", SystemClock.elapsedRealtime() < end)
            SystemClock.sleep(20)
        }
    }

    /** Four colours, turned as a camera's picture would be, encoded and decoded again. */
    @Test
    fun aPictureComesOutTheRightWayUp() {
        val thread = HandlerThread("test").apply { start() }
        val handler = Handler(thread.looper)
        val frames = CopyOnWriteArrayList<ByteArray>()
        var failed: Throwable? = null
        val arriving = Extent(720, 1280)
        for ((turn, mirrored) in listOf(0 to false, 90 to false, 270 to true)) {
            frames.clear()
            val size = arriving.turned(turn)
            var projector: Projector? = null
            var encoder: VideoEncoder? = null
            handler.post {
                runCatching {
                    val p = Projector().also { projector = it }
                    p.input.setDefaultBufferSize(arriving.width, arriving.height)
                    val surface = Surface(p.input)
                    val canvas = surface.lockCanvas(null)
                    for ((index, colour) in listOf(Color.RED, Color.GREEN, Color.BLUE, Color.YELLOW).withIndex()) {
                        val (left, top) = (index % 2) * 360f to (index / 2) * 640f
                        canvas.drawRect(left, top, left + 360, top + 640, Paint().apply { color = colour })
                    }
                    surface.unlockCanvasAndPost(canvas)
                    val e = VideoEncoder(size, 30, 2000, handler, { frames += it }) { failed = it }.also { encoder = it }
                    p.aim(e.surface)
                    p.take()
                    repeat(6) { p.draw(arriving, turn, mirrored, size, 1_000_000_000L + it * 33_333_333L) }
                    surface.release()
                }.onFailure { failed = it }
            }
            waitFor("encoded frame") { frames.isNotEmpty() || failed != null }
            failed?.let { throw it }
            val key = frames[0]
            assertTrue("a keyframe with its header first", startsWithHeader(key))
            val jpeg = stillOf(key, size.width, size.height)!!
            val picture = BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size)
            assertEquals(512 to 288, picture.width to picture.height)
            val across = minOf(512f, 288f * size.width / size.height)
            fun colour(right: Boolean, down: Boolean): String {
                val pixel = picture.getPixel((256 + across / 4 * if (right) 1 else -1).toInt(), if (down) 216 else 72)
                val (r, g, b) = Triple(Color.red(pixel) > 128, Color.green(pixel) > 128, Color.blue(pixel) > 128)
                return if (r && g) "yellow" else if (r) "red" else if (g) "green" else if (b) "blue" else "black"
            }
            val seen = listOf(colour(false, false), colour(true, false), colour(false, true), colour(true, true))
            report("turned $turn, mirrored $mirrored: $seen")
            val wanted = when (turn) {
                0 -> listOf("red", "green", "blue", "yellow")
                90 -> listOf("blue", "red", "yellow", "green")
                // Mirrored: green red / yellow blue; then a quarter left.
                else -> listOf("red", "blue", "green", "yellow")
            }
            assertEquals(wanted, seen)
            handler.post {
                encoder?.close()
                projector?.close()
            }
        }
        thread.quitSafely()
    }

    /** A made-up call whose camera or screen comes back as someone else's video. */
    private inner class Mirror(private val screen: Boolean) {
        var call = CALL
        var video = 0L
        lateinit var model: AppModel
        lateinit var center: CallCenter

        init {
            instrumentation.runOnMainSync {
                model = AppModel(TokenStore(app), bridge = { request ->
                    when (JSONObject(request).getString("do")) {
                        "call" -> call
                        "camera", "share" -> {
                            video = CallVideo.loopback(true, screen, 720, 30)
                            "true"
                        }
                        "cameraOff", "stopShare" -> {
                            CallVideo.loopback(false, false, 0, 0)
                            "null"
                        }
                        else -> "null"
                    }
                })
                center = CallCenter(app, model)
                CallVideo.use(center.capture)
            }
            changed()
            waitFor("service") { CallService.running != null }
        }

        fun changed() = model.onEvent("""{"type": "callsChanged"}""")

        fun show() {
            waitFor("start") { video != 0L }
            call = CALL.replace("\"me\": true", "\"me\": true, \"camera\": $video")
            changed()
            waitFor("decoded picture") { LivePictures[video]?.begun == true }
        }

        fun end() {
            CallVideo.loopback(false, false, 0, 0)
            call = "null"
            changed()
            waitFor("end") { CallService.running == null }
            assertTrue(!center.capture.cameraOn && !center.capture.screenOn)
        }
    }

    /** How many pictures the decoder puts on a surface in [millis]. */
    private fun shown(picture: LivePicture, millis: Long): Int {
        val texture = SurfaceTexture(false)
        val surface = Surface(texture)
        picture.showOn(surface)
        val before = picture.shown
        SystemClock.sleep(millis)
        picture.hide(surface)
        surface.release()
        texture.release()
        return picture.shown - before
    }

    @Test
    fun theCameraRunsAndEndsWithTheCall() {
        assertTrue(app.packageName.endsWith(".calltest"))
        assumeTrue(app.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED)
        val mirror = Mirror(false)
        val capture = mirror.center.capture
        assertTrue("off until asked for", !capture.cameraOn && mirror.video == 0L)
        val began = SystemClock.elapsedRealtime()
        instrumentation.runOnMainSync(capture::startCamera)
        waitFor("camera service type") { CallService.running!!.foregroundServiceType and ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA != 0 }
        mirror.show()
        val picture = LivePictures[mirror.video]!!
        report("first picture after ${SystemClock.elapsedRealtime() - began} ms, shape ${picture.shape}, held ${capture.held}")
        assertEquals(if (capture.held % 180 == 0) 720f / 1280 else 1280f / 720, picture.shape, 0.02f)
        val rate = shown(picture, 2000) / 2
        report("$rate pictures a second")
        assertTrue("only $rate a second", rate in 22..33)
        instrumentation.runOnMainSync(capture::switchCamera)
        SystemClock.sleep(1500)
        assertTrue("the other camera", capture.cameraOn && shown(picture, 1000) > 15)
        instrumentation.runOnMainSync(capture::switchCamera)
        instrumentation.runOnMainSync(capture::stopCamera)
        waitFor("no camera service type") { CallService.running!!.foregroundServiceType and ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA == 0 }
        mirror.end()
    }

    /** Needs someone to agree to Android's question. The screen is encoded and decoded for 3 seconds and never leaves the test. */
    @Test
    fun theScreenIsSharedOnceAgreedTo() {
        assumeTrue(InstrumentationRegistry.getArguments().getString("consent") == "true")
        val mirror = Mirror(true)
        val capture = mirror.center.capture
        val answers = instrumentation.addMonitor(CallActivity::class.java.name, null, false)
        app.startActivity(CallActivity.intent(app, CallActivity.SHOW, "14").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        val activity: Activity = instrumentation.waitForMonitorWithTimeout(answers, 5000)
        report("On the phone: Share Your Screen, then Share Screen, then agree.")
        waitFor("consent", 60_000) { capture.screenOn && mirror.video != 0L }
        assertTrue(CallService.running!!.foregroundServiceType and ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION != 0)
        mirror.show()
        val rate = shown(LivePictures[mirror.video]!!, 3000) / 3
        report("$rate pictures a second")
        assertTrue(rate in 22..33)
        instrumentation.runOnMainSync(capture::stopShare)
        waitFor("no projection") { CallService.running!!.foregroundServiceType and ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION == 0 }
        mirror.end()
        activity.finish()
    }

    private companion object {
        const val CALL = """{"channel": "14", "title": "Potting Shed", "server": "Garden Club", "state": "connected",
            "people": [{"id": "1", "name": "Robin", "me": true}]}"""
    }
}
