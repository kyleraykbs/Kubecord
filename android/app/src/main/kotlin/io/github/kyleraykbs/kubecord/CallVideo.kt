package io.github.kyleraykbs.kubecord

/** A call's video in the Rust side (`crates/kc-android/src/picture.rs`). Frames are H.264, as Annex-B. */
object CallVideo {
    /** What the Rust side has the phone do. Called from its threads; only [still] may take its time. */
    interface Phone {
        /** At most [width] by [height], turned when the picture is upright. */
        fun start(capture: Long, screen: Boolean, width: Int, height: Int, fps: Int, kbps: Int)
        fun change(capture: Long, screen: Boolean, width: Int, height: Int, fps: Int, kbps: Int)
        fun keyframe(capture: Long)
        fun stop(capture: Long)
        /** A keyframe as a JPEG picture of 512 by 288. */
        fun still(keyframe: ByteArray, width: Int, height: Int): ByteArray?
        /** Whether the shared apps' sound is wanted. */
        fun sound(on: Boolean)
    }

    /** Loads the library. */
    private val core = Core

    /** Whose camera and screen it is: the call's, or a test's. */
    @Volatile private var phone: Phone? = null

    fun use(phone: Phone) {
        this.phone = phone
        attach(Forward)
    }

    private object Forward : Phone {
        override fun start(capture: Long, screen: Boolean, width: Int, height: Int, fps: Int, kbps: Int) {
            phone?.start(capture, screen, width, height, fps, kbps)
        }

        override fun change(capture: Long, screen: Boolean, width: Int, height: Int, fps: Int, kbps: Int) {
            phone?.change(capture, screen, width, height, fps, kbps)
        }

        override fun keyframe(capture: Long) {
            phone?.keyframe(capture)
        }

        override fun stop(capture: Long) {
            phone?.stop(capture)
        }

        override fun still(keyframe: ByteArray, width: Int, height: Int) = phone?.still(keyframe, width, height)

        override fun sound(on: Boolean) {
            phone?.sound(on)
        }
    }

    @JvmStatic private external fun attach(phone: Phone)

    @JvmStatic external fun encoded(capture: Long, frame: ByteArray)

    @JvmStatic external fun failed(capture: Long, why: String)

    /** 20 ms of the shared apps' sound: [CallSound.PLAY] samples. */
    @JvmStatic external fun heard(samples: ShortArray)

    /**
     * The next frame of an arriving video, or null after [millis]. [about]
     * gets: 1 when the video is over; 1 for a keyframe; its width; its height.
     */
    @JvmStatic external fun next(video: Long, millis: Int, about: IntArray): ByteArray?

    /** A capture that comes back as an arriving video, for the tests. */
    @JvmStatic external fun loopback(on: Boolean, screen: Boolean, height: Int, fps: Int): Long
}
