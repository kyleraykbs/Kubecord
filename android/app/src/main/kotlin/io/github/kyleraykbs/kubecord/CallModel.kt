package io.github.kyleraykbs.kubecord

import android.os.SystemClock
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.serializer

/** Someone in a call: `crates/kc-android/src/app/calls.rs`, field for field. */
@Immutable @Serializable
data class CallPerson(
    val id: String,
    val name: String,
    val avatar: String? = null,
    val looks: Looks? = null,
    val me: Boolean = false,
    val muted: Boolean = false,
    val deafened: Boolean = false,
    val serverMuted: Boolean = false,
    val serverDeafened: Boolean = false,
    val streaming: Boolean = false,
    val video: Boolean = false,
    /** Their arriving videos, for [LivePictures]; none before the first picture. */
    val camera: Long? = null,
    val stream: Long? = null,
    val volume: Float = 1f,
    val streamVolume: Float = 1f,
)

@Immutable @Serializable
data class Call(
    val channel: String,
    val title: String,
    /** Whose call it is, and their name when another account is shown. */
    val account: String = "",
    val accountName: String? = null,
    val server: String? = null,
    val icon: String? = null,
    val state: String = "none",
    val muted: Boolean = false,
    val deafened: Boolean = false,
    val calling: Boolean = false,
    /** What plays while they are rung; none when switched off. */
    val ringSound: String? = null,
    val canJoin: Boolean = true,
    val refusal: String? = null,
    val since: Long? = null,
    /** Our camera is on. */
    val camera: Boolean = false,
    /** Our own share: `off`, `starting` or `live`. */
    val share: String = "off",
    /** Whose stream is open. */
    val watching: String? = null,
    val canShare: Boolean = true,
    val people: List<CallPerson> = emptyList(),
) {
    /** What a notification or the call screen opens its chat by. */
    val place get() = if (account.isEmpty()) channel else "$account/$channel"
}

/** Someone calling. */
@Immutable @Serializable
data class Ring(
    /** The account rung. */
    val account: String = "",
    val channel: String,
    val name: String,
    val avatar: String? = null,
    val group: Boolean = false,
    val silent: Boolean = false,
)

@Serializable
private data class Speaking(val user: String, val speaking: Boolean)

@Serializable
private data class Trouble(val text: String)

@Serializable
private data class Heard(val file: String)

@Serializable
private data class RingStopped(val channel: String)

/** The microphones and outputs, and what a call uses of them. */
@Immutable
data class SoundState(
    val inputs: List<SoundDevice> = emptyList(),
    val outputs: List<SoundDevice> = emptyList(),
    /** The chosen ones; none is Default. */
    val input: String? = null,
    val output: String? = null,
    /** What Default is now. */
    val defaultInput: String = "",
    val defaultOutput: String = "",
    /** A telephone call, say, has the sound for now. */
    val held: Boolean = false,
    val microphoneAllowed: Boolean = true,
)

/** The calls' half of [AppModel]: what the call screens show and ask for. */
class CallModel(private val scope: CoroutineScope, private val order: CoroutineDispatcher, private val bridge: Bridge) {
    /** The call one of the accounts is in, or is joining. */
    var call by mutableStateOf<Call?>(null)
        private set
    var ring by mutableStateOf<Ring?>(null)
        private set
    /** When [ring] started, on [SystemClock.elapsedRealtime]. */
    var ringSince = 0L
        private set
    val speaking = mutableStateMapOf<String, Unit>()
    /** Who is in the open server's voice channels, by channel. */
    var people by mutableStateOf(emptyMap<String, List<CallPerson>>())
        private set
    /** The DMs with a call going on. */
    var dmCalls by mutableStateOf(emptySet<String>())
        private set
    /** A voice channel looked at before joining. */
    var preview by mutableStateOf<Call?>(null)
        private set
    var sound by mutableStateOf(SoundState())
    /** What just went wrong with our camera or share, for the call screen. */
    var trouble by mutableStateOf<String?>(null)
        private set

    fun trouble(text: String?) {
        trouble = text
    }

    /** The phone's side of calls: told when [call] or [ring] changed. */
    var onChange: () -> Unit = {}

    /** Why the last call ended by itself, for the call screen. */
    var ended by mutableStateOf<String?>(null)
        private set

    /** Told why, as no screen may be up. */
    var onEnded: (String) -> Unit = {}

    /** Plays one of the call's sounds. */
    var onSound: (String) -> Unit = {}

    /** Told when our camera did not start. */
    var onCameraFailed: () -> Unit = {}

    /** Whether the account shown is in a channel's call. */
    fun isIn(channel: String) = call?.let { it.channel == channel && it.accountName == null } == true

    private var server: String? = null
    private var looking: String? = null

    /** An event of the Rust side; false when it is not about calls. */
    fun onEvent(type: String, event: String): Boolean {
        when (type) {
            "callTrouble" -> json.decodeFromString<Trouble>(event).let { scope.launch { trouble = it.text } }
            "callEnded" -> json.decodeFromString<Trouble>(event).let {
                scope.launch {
                    ended = it.text
                    onEnded(it.text)
                }
            }
            "cameraFailed" -> scope.launch { onCameraFailed() }
            "sound" -> json.decodeFromString<Heard>(event).let { scope.launch { onSound(it.file) } }
            "callsChanged" -> scope.launch { refresh() }
            "ring" -> json.decodeFromString<Ring>(event).let { scope.launch { ringing(it) } }
            "ringStopped" -> json.decodeFromString<RingStopped>(event).let { scope.launch { stopped(it.channel) } }
            "speaking" -> json.decodeFromString<Speaking>(event).let {
                scope.launch { if (it.speaking) speaking[it.user] = Unit else speaking.remove(it.user) }
            }
            else -> {
                // What was looked at is the other account's.
                if (type == "switched") scope.launch { look(null) }
                return false
            }
        }
        return true
    }

    private fun ringing(new: Ring) {
        ring = new
        ringSince = SystemClock.elapsedRealtime()
        onChange()
    }

    private fun stopped(channel: String) {
        if (ring?.channel != channel) return
        ring = null
        onChange()
    }

    private suspend fun refresh() {
        val now = read<Call>("call")
        if (now == null) {
            speaking.clear()
            trouble = null
        }
        LivePictures.keep(now?.people.orEmpty().flatMap { listOfNotNull(it.camera, it.stream) }.toSet())
        val changed = now != call
        if (call == null && now != null) ended = null
        call = now
        server?.let { readPeople(it) }
        dmCalls = read<Set<String>>("dmCalls").orEmpty()
        looking?.let { readPreview(it) }
        if (changed) onChange()
    }

    /** The server whose voice channels are on screen. */
    fun watch(id: String?) {
        if (server == id) return
        server = id
        people = emptyMap()
        if (id != null) scope.launch { readPeople(id) }
    }

    private suspend fun readPeople(id: String) {
        val read = read<Map<String, List<CallPerson>>>("voicePeople", "server" to id).orEmpty()
        if (server == id) people = read
    }

    fun look(channel: String?) {
        looking = channel
        if (channel == null) preview = null else scope.launch { readPreview(channel) }
    }

    private suspend fun readPreview(channel: String) {
        val read = read<Call>("callIn", "channel" to channel)
        if (looking == channel) preview = read
    }

    /** Starting a call rings the others in it unless not [ring]. */
    fun join(channel: String, ring: Boolean = true) = tell("joinCall", "channel" to channel, "ring" to ring)
    /** Joins the call that rings, and never rings anyone back. */
    fun accept(channel: String) = tell("acceptCall", "channel" to channel)
    fun leave() = tell("leaveCall")
    fun mute(muted: Boolean) = tell("mute", "muted" to muted)
    fun deafen(deafened: Boolean) = tell("deafen", "deafened" to deafened)
    fun setVolume(person: String, volume: Float) = tell("userVolume", "user" to person, "volume" to volume.toDouble())

    /** Each [then] hears, on the main thread, whether it will be tried. */
    fun camera(quality: VideoQuality, then: (Boolean) -> Unit) = tell("camera", "quality" to quality.asked(), then = then)
    fun cameraOff() = tell("cameraOff")
    fun share(quality: VideoQuality, sound: Boolean, then: (Boolean) -> Unit) =
        tell("share", "quality" to quality.asked(), "sound" to sound, then = then)
    fun tuneShare(quality: VideoQuality, sound: Boolean) = tell("tuneShare", "quality" to quality.asked(), "sound" to sound)
    fun stopShare() = tell("stopShare")

    /** Opens someone's stream; it is joined only now. */
    fun watchStream(person: String) = tell("watch", "user" to person)
    fun stopWatching() {
        if (call?.watching != null) tell("stopWatching")
    }
    fun setStreamVolume(person: String, volume: Float) = tell("streamVolume", "user" to person, "volume" to volume.toDouble())

    fun decline(channel: String) {
        stopped(channel)
        tell("declineCall", "channel" to channel)
    }

    /**
     * Whether a tap on Accept can be meant: not in the first moments, when a
     * call that has just appeared under a finger would be answered by it.
     */
    fun mayAccept(channel: String, shownAt: Long = ringSince): Boolean =
        ring?.channel == channel && SystemClock.elapsedRealtime() - maxOf(shownAt, ringSince) >= ACCEPT_AFTER

    private suspend inline fun <reified T : Any> read(what: String, vararg fields: Pair<String, Any?>): T? =
        withContext(order) { json.decodeFromString(serializer<T?>(), bridge.ask(what, *fields)) }

    private fun tell(what: String, vararg fields: Pair<String, Any?>, then: ((Boolean) -> Unit)? = null) {
        scope.launch {
            val answer = withContext(order) { bridge.ask(what, *fields) }
            then?.invoke(answer == "true")
        }
    }

    companion object {
        const val ACCEPT_AFTER = 800L
    }
}
