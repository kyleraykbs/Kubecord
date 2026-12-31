package io.github.kyleraykbs.kubecord

import android.content.Context
import android.content.SharedPreferences
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit
import kotlin.properties.ReadWriteProperty
import kotlin.reflect.KProperty

/** What is chosen in Settings. Screens that read one are drawn again when it
 * changes. Set from the main thread. */
object Prefs {
    enum class Look(val label: String) { SYSTEM("Same as Phone"), LIGHT("Light"), DARK("Dark") }
    /** Sounds of a call; `key` is the Rust side's name. */
    enum class Pack(val label: String, val key: String) { DEFAULT("Discord Default", "classic"), HALLOWEEN("Halloween", "halloween"), WINTER("Winter", "winter") }
    /** What takes the noise out of the microphone, in the Rust side's order. */
    enum class Noise(val label: String) {
        OFF("Off"), PHONE("The Phone's Own"), RNNOISE("RNNoise"), DEEP_FILTER("DeepFilterNet"), BOTH("DeepFilterNet + RNNoise")
    }
    enum class Clock(val label: String) { SYSTEM("Same as Phone"), HOURS_12("12-Hour"), HOURS_24("24-Hour") }

    private var store: SharedPreferences? = null
    private val all = mutableListOf<Kept<*>>()

    var look by choice("look", Look.SYSTEM)
    /** The phone's own colours (Android 12 and later), not Kubecord's. */
    var phoneColors by switch("phone-colors", true)
    var textSize by Kept("text-size", 1f, { key, default -> getFloat(key, default) }, { key, value -> putFloat(key, value) })
    var clock by choice("clock", Clock.SYSTEM)
    var playGifs by switch("play-gifs", true)
    /** Whether the writing in favourite GIFs is left unread. */
    var captionsPaused by switch("gif-captions-paused", false)
    /** Whether others see that you are typing. */
    var showTyping by switch("show-typing", true)
    /** Channels not picked in Browse Channels are listed too, and, locked,
     * those the account may not view. */
    var hiddenChannels by switch("hidden-channels", false)
    /** Whether trackers are taken off the links you send. */
    var cleanLinks by switch("clean-links", true)

    // What Nitro does to people, as in the desktop's settings.
    var profileColors by switch("profile-colors", true)
    var profileEffects by switch("profile-effects", true)
    var profileFrames by switch("profile-frames", true)
    var profileBanners by switch("profile-banners", true)
    var movingBanners by switch("moving-banners", true)
    var profileBackdrop by switch("profile-backdrop", true)
    var movingAvatars by switch("moving-avatars", true)
    var avatarDecorations by switch("avatar-decorations", true)
    var nameFonts by switch("name-fonts", true)
    var nameEffects by switch("name-effects", true)
    var serverTags by switch("server-tags", true)
    var roleIcons by switch("role-icons", true)

    /** Whether newer versions are looked for. */
    var checkUpdates by switch("check-updates", true)

    var callSounds by switch("call-sounds", true)
    var joinSounds by switch("join-sounds", true)
    var muteSounds by switch("mute-sounds", true)
    var ringSounds by switch("ring-sounds", true)
    var streamSounds by switch("stream-sounds", true)
    /** Halloween's and winter's own, while they last. */
    var seasonalSounds by switch("seasonal-sounds", true)
    /** How loud soundboard sounds are: a slider's position. */
    var soundboardVolume by number("soundboard-volume", 1f)
    var soundPack by choice("sound-pack", Pack.DEFAULT)

    // The microphone, as in the desktop's settings.
    var noise by choice("noise-suppression", Noise.BOTH)
    /** How much of the noise goes, 0 to 1. */
    var noiseStrength by number("noise-strength", 1f)
    var echoCancelling by switch("echo-cancelling", true)
    var autoGain by switch("auto-gain", true)
    var autoSensitivity by switch("auto-sensitivity", true)
    /** Quieter than this (dB) is not sent, unless that is automatic. */
    var threshold by number("sensitivity-threshold", -50f)
    /** The first call asked how the microphone should sound. */
    var microphoneAsked by switch("microphone-asked", false)

    fun load(context: Context) {
        val opened = context.getSharedPreferences("settings", Context.MODE_PRIVATE)
        store = opened
        for (kept in all) kept.read(opened)
    }

    private fun switch(key: String, default: Boolean) =
        Kept(key, default, { name, value -> getBoolean(name, value) }, { name, value -> putBoolean(name, value) })

    private fun number(key: String, default: Float) =
        Kept(key, default, { name, value -> getFloat(name, value) }, { name, value -> putFloat(name, value) })

    private inline fun <reified T : Enum<T>> choice(key: String, default: T) = Kept(
        key, default,
        { name, value -> enumValues<T>().firstOrNull { it.name == getString(name, null) } ?: value },
        { name, value -> putString(name, value.name) },
    )

    private class Kept<T>(
        private val key: String,
        private val default: T,
        private val get: SharedPreferences.(String, T) -> T,
        private val put: SharedPreferences.Editor.(String, T) -> Unit,
    ) : ReadWriteProperty<Prefs, T> {
        private var value by mutableStateOf(default)

        init {
            all += this
        }

        fun read(from: SharedPreferences) {
            value = from.get(key, default)
        }

        override fun getValue(thisRef: Prefs, property: KProperty<*>) = value

        override fun setValue(thisRef: Prefs, property: KProperty<*>, value: T) {
            this.value = value
            store?.edit { put(key, value) }
        }
    }
}
