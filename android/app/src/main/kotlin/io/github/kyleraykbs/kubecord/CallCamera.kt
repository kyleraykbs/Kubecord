package io.github.kyleraykbs.kubecord

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.SurfaceTexture
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CameraMetadata
import android.hardware.camera2.CaptureRequest
import android.hardware.camera2.params.OutputConfiguration
import android.hardware.camera2.params.SessionConfiguration
import android.os.Handler
import android.util.Range
import android.view.Surface
import androidx.core.content.getSystemService

/**
 * How far to turn a camera's picture clockwise so it is the right way up,
 * with the phone held [held] degrees clockwise from upright. The picture is
 * upright for the phone, and not mirrored: the front camera looks the other
 * way, so for it the phone turns the other way.
 */
fun cameraTurn(front: Boolean, held: Int): Int = (if (front) 360 - held else held) % 360

/** The nearest quarter turn, keeping the last one until it is clearly another. */
fun quarter(degrees: Int, last: Int): Int {
    if (degrees < 0) return last
    val away = minOf(Math.floorMod(degrees - last, 360), Math.floorMod(last - degrees, 360))
    return if (away < 55) last else ((degrees + 45) / 90 * 90) % 360
}

/** The smallest size that covers [wanted] in its shape, else any that covers it, else the largest. */
fun cameraSize(sizes: List<Extent>, wanted: Extent): Extent? {
    val covering = sizes.filter { it.width >= wanted.width && it.height >= wanted.height }
    val area = { size: Extent -> size.width.toLong() * size.height }
    return covering.filter { it.width * wanted.height == it.height * wanted.width }.minByOrNull(area)
        ?: covering.minByOrNull(area) ?: sizes.maxByOrNull(area)
}

/** The camera's framerates that fit [fps] best: steady, and no slower than need be. */
fun cameraRates(ranges: List<Range<Int>>, fps: Int): Range<Int>? {
    val enough = ranges.filter { it.upper >= fps }
    return enough.minWithOrNull(compareBy({ it.upper }, { fps - minOf(it.lower, fps) })) ?: ranges.maxWithOrNull(compareBy({ it.upper }, { it.lower }))
}

/** One of the phone's cameras, giving its pictures to a texture. Used on [handler]'s thread. */
class PhoneCamera(context: Context, private val handler: Handler, private val onTrouble: (String) -> Unit) {
    private val manager = context.getSystemService<CameraManager>()!!
    private var device: CameraDevice? = null
    private var surface: Surface? = null
    /** Counts openings: what an earlier one still says is of no interest. */
    private var opening = 0

    /** The size of its pictures as they arrive, upright for the phone. */
    var picture = Extent(1280, 720)
        private set
    /** Android mirrors the front camera's pictures. */
    var front = false
        private set

    @SuppressLint("MissingPermission")
    fun open(wantFront: Boolean, wanted: Extent, fps: Int, texture: SurfaceTexture) {
        close()
        val mine = ++opening
        try {
            val cameras = manager.cameraIdList.associateWith(manager::getCameraCharacteristics)
            val facing = if (wantFront) CameraMetadata.LENS_FACING_FRONT else CameraMetadata.LENS_FACING_BACK
            val (id, about) = cameras.entries.find { it.value[CameraCharacteristics.LENS_FACING] == facing }
                ?: cameras.entries.firstOrNull() ?: return onTrouble("this phone has no camera")
            front = about[CameraCharacteristics.LENS_FACING] == CameraMetadata.LENS_FACING_FRONT
            val sizes = about[CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP]
                ?.getOutputSizes(SurfaceTexture::class.java).orEmpty().map { Extent(it.width, it.height) }
            val size = cameraSize(sizes, wanted) ?: return onTrouble("the camera has no usable size")
            picture = size.turned(about[CameraCharacteristics.SENSOR_ORIENTATION] ?: 0)
            texture.setDefaultBufferSize(size.width, size.height)
            val surface = Surface(texture).also { surface = it }
            manager.openCamera(id, object : CameraDevice.StateCallback() {
                override fun onOpened(camera: CameraDevice) {
                    if (mine != opening) return camera.close()
                    device = camera
                    begin(camera, about, surface, fps, mine)
                }

                override fun onDisconnected(camera: CameraDevice) {
                    camera.close()
                    if (mine == opening) onTrouble("another app took the camera")
                }

                override fun onError(camera: CameraDevice, error: Int) {
                    camera.close()
                    if (mine == opening) onTrouble("the camera failed (error $error)")
                }
            }, handler)
        } catch (error: Exception) {
            // No permission, taken by policy, or in use.
            onTrouble(error.message ?: "the camera could not be opened")
        }
    }

    private fun begin(camera: CameraDevice, about: CameraCharacteristics, surface: Surface, fps: Int, mine: Int) {
        val done = object : CameraCaptureSession.StateCallback() {
            override fun onConfigured(session: CameraCaptureSession) {
                if (mine != opening) return
                try {
                    val request = camera.createCaptureRequest(CameraDevice.TEMPLATE_RECORD).apply {
                        addTarget(surface)
                        cameraRates(about[CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES].orEmpty().toList(), fps)
                            ?.let { set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, it) }
                        val focus = CameraMetadata.CONTROL_AF_MODE_CONTINUOUS_VIDEO
                        if (about[CameraCharacteristics.CONTROL_AF_AVAILABLE_MODES]?.contains(focus) == true) {
                            set(CaptureRequest.CONTROL_AF_MODE, focus)
                        }
                    }
                    session.setRepeatingRequest(request.build(), null, handler)
                } catch (error: Exception) {
                    if (mine == opening) onTrouble(error.message ?: "the camera stopped")
                }
            }

            override fun onConfigureFailed(session: CameraCaptureSession) {
                if (mine == opening) onTrouble("the camera refused this quality")
            }
        }
        try {
            camera.createCaptureSession(
                SessionConfiguration(SessionConfiguration.SESSION_REGULAR, listOf(OutputConfiguration(surface)), { handler.post(it) }, done),
            )
        } catch (error: Exception) {
            if (mine == opening) onTrouble(error.message ?: "the camera could not start")
        }
    }

    fun close() {
        opening++
        device?.close()
        device = null
        surface?.release()
        surface = null
    }
}
