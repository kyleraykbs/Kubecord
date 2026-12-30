package io.github.kyleraykbs.kubecord

import android.media.MediaCodec
import android.media.MediaCodecInfo.CodecCapabilities
import android.media.MediaCodecInfo.CodecProfileLevel
import android.media.MediaCodecInfo.EncoderCapabilities
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.Bundle
import android.os.Handler
import android.util.Log
import android.view.Surface

const val H264 = MediaFormat.MIMETYPE_VIDEO_AVC

/** The H.264 level a video needs, by the macroblocks in it (table A-1 of the standard). */
fun h264Level(size: Extent, fps: Int): Int {
    val blocks = ((size.width + 15) / 16) * ((size.height + 15) / 16)
    val each = blocks * fps
    return when {
        blocks <= 1620 && each <= 40500 -> CodecProfileLevel.AVCLevel3
        blocks <= 3600 && each <= 108000 -> CodecProfileLevel.AVCLevel31
        blocks <= 5120 && each <= 216000 -> CodecProfileLevel.AVCLevel32
        blocks <= 8192 && each <= 245760 -> CodecProfileLevel.AVCLevel4
        else -> CodecProfileLevel.AVCLevel42
    }
}

/** Whether an Annex-B frame starts with its SPS (after an access unit delimiter, perhaps). */
fun startsWithHeader(frame: ByteArray): Boolean {
    var zeros = 0
    for (at in 0 until minOf(frame.size - 1, 64)) {
        val byte = frame[at].toInt()
        if (byte == 1 && zeros >= 2) {
            when (frame[at + 1].toInt() and 31) {
                7 -> return true
                9 -> {}
                else -> return false
            }
        }
        zeros = if (byte == 0) zeros + 1 else 0
    }
    return false
}

/**
 * The phone's H.264 encoder: constrained baseline without B-frames, and
 * keyframes only when asked for, as the desktop sends. Draw into [surface].
 */
class VideoEncoder(
    size: Extent,
    fps: Int,
    kbps: Int,
    handler: Handler,
    private val onFrame: (ByteArray) -> Unit,
    private val onFail: (Exception) -> Unit,
) {
    private val codec = MediaCodec.createEncoderByType(H264)
    val surface: Surface
    private var header = ByteArray(0)
    private var closed = false

    init {
        try {
            val abilities = codec.codecInfo.getCapabilitiesForType(H264)
            val events = object : MediaCodec.Callback() {
                override fun onInputBufferAvailable(codec: MediaCodec, index: Int) = Unit
                override fun onOutputFormatChanged(codec: MediaCodec, format: MediaFormat) = Unit
                override fun onError(codec: MediaCodec, error: MediaCodec.CodecException) {
                    if (!closed) onFail(error)
                }

                override fun onOutputBufferAvailable(codec: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
                    if (!closed) take(index, info)
                }
            }
            codec.setCallback(events, handler)
            try {
                configure(abilities, size, fps, kbps, true)
            } catch (_: IllegalArgumentException) {
                // Android's own encoder in software refuses to put the header
                // before every keyframe; `take` does it then.
                codec.reset()
                codec.setCallback(events, handler)
                configure(abilities, size, fps, kbps, false)
            }
            surface = codec.createInputSurface()
            codec.start()
        } catch (error: Exception) {
            codec.release()
            throw error
        }
    }

    private fun configure(abilities: CodecCapabilities, size: Extent, fps: Int, kbps: Int, headers: Boolean) {
        val profiles = abilities.profileLevels.map { it.profile }
        val profile = listOf(CodecProfileLevel.AVCProfileConstrainedBaseline, CodecProfileLevel.AVCProfileBaseline).find { it in profiles }
        val format = MediaFormat.createVideoFormat(H264, size.width, size.height).apply {
            setInteger(MediaFormat.KEY_COLOR_FORMAT, CodecCapabilities.COLOR_FormatSurface)
            setInteger(MediaFormat.KEY_BIT_RATE, kbps * 1000)
            setInteger(MediaFormat.KEY_FRAME_RATE, fps)
            // None after the first but those asked for.
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, -1)
            if (headers) setInteger(MediaFormat.KEY_PREPEND_HEADER_TO_SYNC_FRAMES, 1)
            setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0)
            setInteger(MediaFormat.KEY_LATENCY, 1)
            setInteger(MediaFormat.KEY_PRIORITY, 0)
            setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED)
            setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709)
            setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO)
            if (abilities.encoderCapabilities?.isBitrateModeSupported(EncoderCapabilities.BITRATE_MODE_CBR) == true) {
                setInteger(MediaFormat.KEY_BITRATE_MODE, EncoderCapabilities.BITRATE_MODE_CBR)
            }
            if (profile != null) {
                setInteger(MediaFormat.KEY_PROFILE, profile)
                setInteger(MediaFormat.KEY_LEVEL, h264Level(size, fps))
            }
        }
        codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
    }

    private fun take(index: Int, info: MediaCodec.BufferInfo) {
        val bytes = codec.getOutputBuffer(index)?.let { buffer ->
            buffer.position(info.offset).limit(info.offset + info.size)
            ByteArray(info.size).also(buffer::get)
        }
        codec.releaseOutputBuffer(index, false)
        if (bytes == null || bytes.isEmpty()) return
        when {
            info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0 -> header = bytes
            // A keyframe has to carry its own SPS and PPS; not every encoder
            // does as asked.
            info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0 && !startsWithHeader(bytes) -> onFrame(header + bytes)
            else -> onFrame(bytes)
        }
    }

    fun setBitrate(kbps: Int) = set(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, kbps * 1000)

    fun keyframe() = set(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0)

    private fun set(what: String, value: Int) {
        try {
            if (!closed) codec.setParameters(Bundle().apply { putInt(what, value) })
        } catch (error: IllegalStateException) {
            Log.w("kubecord", "encoder: $what: $error")
        }
    }

    fun close() {
        closed = true
        runCatching { codec.stop() }
        codec.release()
        surface.release()
    }

    companion object {
        /** [size], or the nearest one the phone's encoder takes. */
        fun fit(size: Extent): Extent {
            val video = MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos
                .find { it.isEncoder && it.isHardwareAccelerated && H264 in it.supportedTypes }
                ?.getCapabilitiesForType(H264)?.videoCapabilities ?: return size
            fun align(length: Int, by: Int) = maxOf(length / by * by, by)
            val aligned = Extent(align(size.width, video.widthAlignment), align(size.height, video.heightAlignment))
            return listOf(aligned, Extent(align(size.width, 16), align(size.height, 16)))
                .find { video.isSizeSupported(it.width, it.height) } ?: aligned
        }
    }
}
