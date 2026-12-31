package io.github.kyleraykbs.kubecord

/** A call's sound in the Rust side (`crates/kc-android/src/sound.rs`). */
object CallSound {
    /** Samples in 20 ms at 48 kHz: the microphone's (mono) and the player's (stereo). */
    const val RATE = 48_000
    const val CAPTURE = 960
    const val PLAY = 1920

    /** Loads the library. */
    private val core = Core

    @JvmStatic external fun captured(samples: ShortArray)

    @JvmStatic external fun play(samples: ShortArray)

    /** The recorder stopped for a while: speech ends. */
    @JvmStatic external fun stopped()

    /** How the microphone is cleaned: [Prefs.Noise]'s place, how much of it, and the level it is sent from (NaN: by itself). */
    @JvmStatic external fun clean(noise: Int, strength: Float, threshold: Float)

    /** The microphone test: 0 off, 1 played back at once, 2 after a while. */
    @JvmStatic external fun test(how: Int)

    /** Level (dB), whether it was sent (1), and the level needed; false without a new one. */
    @JvmStatic external fun level(into: FloatArray): Boolean

    /** A call with oneself, for the tests; it plays only if [heard]. */
    @JvmStatic external fun loopback(on: Boolean, heard: Boolean)
}
