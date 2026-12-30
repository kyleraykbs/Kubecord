package io.github.kyleraykbs.kubecord

import android.Manifest
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.core.content.getSystemService
import androidx.core.net.toUri
import kotlin.math.roundToInt
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

internal val Green = Color(0xFF3BA55D)
private val Red = Color(0xFFDA373C)

/** Someone calling, else the call. */
@Composable
fun CallScreen(
    calls: CallModel, sound: CallSoundChoice, accept: (String) -> Unit, close: () -> Unit, stage: CallStage = remember { CallStage() },
    openChat: (Call) -> Unit = {},
) {
    val ring = calls.ring
    // Keeps showing the call while its last frame fades.
    if (ring != null) {
        RingScreen(ring, calls.call != null, { accept(ring.channel) }, { calls.decline(ring.channel) })
    } else {
        calls.call?.let { InCall(calls, sound, it, stage, close, openChat) } ?: Box(Modifier.fillMaxSize().systemBarsPadding().padding(24.dp), Alignment.Center) {
            calls.ended?.let { Text(it, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center) }
        }
    }
}

// -- ringing -----------------------------------------------------------------

/** Where Accept is a button with no room of its own to say what it ends. */
fun ringText(ring: Ring, inCall: Boolean): String =
    (if (ring.group) "Incoming Group Call" else "Incoming Call") + if (inCall) "  ·  Ends your current call" else ""

@Composable
private fun RingScreen(ring: Ring, inCall: Boolean, accept: () -> Unit, decline: () -> Unit) {
    Column(
        Modifier.fillMaxSize().systemBarsPadding().padding(24.dp), Arrangement.SpaceBetween, Alignment.CenterHorizontally,
    ) {
        Column(
            Modifier.fillMaxWidth().padding(top = 72.dp), Arrangement.spacedBy(12.dp), Alignment.CenterHorizontally,
        ) {
            Face(ring.avatar, ring.name, Modifier.size(128.dp).clip(CircleShape), 40)
            Text(ring.name, style = MaterialTheme.typography.headlineMedium, textAlign = TextAlign.Center, maxLines = 2, overflow = TextOverflow.Ellipsis)
            Text(if (ring.group) "Incoming Group Call" else "Incoming Call", color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(28.dp), Alignment.CenterHorizontally) {
            if (inCall) Text("Accepting ends your current call", color = MaterialTheme.colorScheme.onSurfaceVariant)
            SlideToAccept(accept, if (inCall) "Slide to End and Accept" else "Slide to Accept")
            TextButton(decline) {
                Icon(painterResource(R.drawable.call_end), null, tint = Red)
                Text("Decline", Modifier.padding(start = 8.dp), color = Red)
            }
        }
    }
}

/**
 * Answers only when slid to its end: a pocket, or a finger that was already
 * there, does not get that far. A screen reader has a plain action instead.
 */
@Composable
fun SlideToAccept(accept: () -> Unit, text: String = "Slide to Accept") {
    BoxWithConstraints(
        Modifier.fillMaxWidth().height(72.dp).clip(CircleShape).background(MaterialTheme.colorScheme.surfaceContainerHigh)
            .semantics(mergeDescendants = true) {
                contentDescription = "Accept"
                onClick("Accept") {
                    accept()
                    true
                }
            },
        Alignment.CenterStart,
    ) {
        val room = with(LocalDensity.current) { (maxWidth - 72.dp).toPx() }
        val slid = remember { Animatable(0f) }
        val scope = rememberCoroutineScope()
        Text(text, Modifier.fillMaxWidth(), color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
        Box(
            Modifier.offset { IntOffset(slid.value.roundToInt(), 0) }.padding(6.dp).size(60.dp).clip(CircleShape).background(Green)
                .draggable(
                    rememberDraggableState { moved -> scope.launch { slid.snapTo((slid.value + moved).coerceIn(0f, room)) } },
                    Orientation.Horizontal,
                    onDragStopped = {
                        if (slid.value >= room * 0.85f) accept()
                        scope.launch { slid.animateTo(0f, Motion.quick()) }
                    },
                ),
            Alignment.Center,
        ) { Icon(painterResource(R.drawable.call), null, tint = Color.White) }
    }
}

// -- in a call ---------------------------------------------------------------

@Composable
private fun InCall(calls: CallModel, sound: CallSoundChoice, call: Call, stage: CallStage, close: () -> Unit, openChat: (Call) -> Unit) {
    val capture = CallCenter.instance?.capture
    var picking by remember { mutableStateOf(false) }
    var sounding by remember { mutableStateOf(false) }
    var ringing by remember { mutableStateOf(false) }
    var chosen by remember { mutableStateOf<String?>(null) }
    val mirrorMe = capture?.choices?.front == true
    val full = tiles(call).find { it.key == stage.focus && (it.video != null || (it.stream && call.watching != null)) }
    // A stream asked for takes a moment to be ours; one that ended is closed.
    LaunchedEffect(stage.focus, full == null) {
        if (stage.focus != null && full == null) {
            delay(1500)
            stage.close(calls)
        }
    }
    if (stage.small) return SmallTile(call, stage.forWindow(call, calls.speaking.keys), false)

    val controls: @Composable () -> Unit = {
        if (!call.listening) RoundButton(if (call.muted) R.drawable.mic_off else R.drawable.mic, if (call.muted) "Unmute" else "Mute", call.muted) {
            // While deafened the microphone is off anyway.
            if (call.deafened) calls.deafen(false) else calls.mute(!call.muted)
        }
        RoundButton(
            if (call.deafened) R.drawable.headphones_off else R.drawable.headphones, if (call.deafened) "Undeafen" else "Deafen", call.deafened,
        ) { calls.deafen(!call.deafened) }
        if (capture != null && !call.listening) {
            CameraButton(capture, call, calls::trouble)
            ShareButton(capture, call, calls::trouble)
        }
        RoundButton(R.drawable.voice_channel, "Microphone and Output", false) { picking = true }
        RoundButton(R.drawable.call_end, "Leave Call", true, Red, Color.White) { calls.leave() }
    }
    val row: @Composable () -> Unit = {
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 16.dp), Arrangement.SpaceEvenly, Alignment.CenterVertically) { controls() }
    }
    BoxWithConstraints(Modifier.fillMaxSize()) {
        if (full != null) {
            FullTile(calls, full, mirrorMe && full.person.me, { stage.close(calls) }, { chosen = full.person.id }, row)
        } else {
            val header: @Composable () -> Unit = {
                Row(Modifier.fillMaxWidth().padding(end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    IconButton(close) { Icon(painterResource(R.drawable.down), "Minimise") }
                    Column(Modifier.weight(1f)) {
                        Text(call.title, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Status(calls, call)
                    }
                    if (call.state == "connected" && call.server == null) IconButton({ ringing = true }) { Icon(painterResource(R.drawable.bell), "Ring") }
                    if (call.state == "connected") IconButton({ sounding = true }) { Icon(painterResource(R.drawable.music), "Soundboard") }
                    IconButton({ openChat(call) }) { Icon(painterResource(R.drawable.messages), "Open Chat") }
                    if (capture?.cameraOn == true) IconButton(capture::switchCamera) {
                        Icon(painterResource(R.drawable.camera_switch), if (mirrorMe) "Use Back Camera" else "Use Front Camera")
                    }
                }
            }
            val grid: @Composable (Modifier) -> Unit = {
                // A stage with a video or a stream on it shows as a call.
                val faces = call.stage != null && tiles(call).none { it.stream || it.video != null }
                if (faces) StageGrid(calls, call, it) { person -> chosen = person.id }
                else TileGrid(calls, call, stage, mirrorMe, it) { person -> chosen = person.id }
            }
            if (maxWidth > maxHeight && maxHeight < 500.dp) {
                // On its side a phone has no height to spare.
                Row(Modifier.fillMaxSize().systemBarsPadding().displayCutoutPadding()) {
                    Column(Modifier.weight(1f)) {
                        header()
                        grid(Modifier.weight(1f).fillMaxWidth())
                        StageActions(calls, call)
                    }
                    Column(Modifier.fillMaxHeight().padding(horizontal = 12.dp), Arrangement.SpaceEvenly, Alignment.CenterHorizontally) { controls() }
                }
            } else {
                Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding()) {
                    header()
                    grid(Modifier.weight(1f).fillMaxWidth())
                    StageActions(calls, call)
                    row()
                }
            }
        }
        Trouble(calls, Modifier.align(Alignment.TopCenter))
    }
    if (picking) SoundSheet(calls, sound) { picking = false }
    if (sounding) SoundboardSheet(calls) { sounding = false }
    if (ringing) BottomSheet({ ringing = false }) { RingView(calls, call) }
    call.people.find { it.id == chosen }?.let { person -> PersonSheet(calls, call, person) { chosen = null } }
}

/** Who is not in the call, to ring one or all of them. */
@Composable
fun RingView(calls: CallModel, call: Call) {
    DisposableEffect(call.channel) {
        calls.openRinging(call.channel)
        onDispose { calls.openRinging(null) }
    }
    SheetTitle("Ring", call.title)
    val others = calls.ringable ?: return Spinner(Modifier.height(160.dp))
    if (others.isEmpty()) return Dim("Everyone is here.", Modifier.padding(24.dp, 8.dp))
    if (others.size > 1) SheetRow("Ring Everyone") { calls.ringPerson(call.channel, null) }
    for (person in others) Row(
        Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 6.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        Face(person.avatar, person.name, Modifier.size(40.dp).clip(CircleShape))
        Column(Modifier.weight(1f)) {
            Text(person.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (!person.can) Dim("Only friends can be rung one by one")
        }
        if (person.can) TextButton({ calls.ringPerson(call.channel, person.id) }) { Text(if (person.ringing) "Stop Ringing" else "Ring") }
    }
}

/** Something about the call did not work: said here for a moment. */
@Composable
private fun Trouble(calls: CallModel, modifier: Modifier) {
    val text = calls.trouble ?: return
    LaunchedEffect(text) {
        delay(6000)
        calls.trouble(null)
    }
    Surface(
        modifier.statusBarsPadding().padding(top = 64.dp, start = 16.dp, end = 16.dp).pressable { calls.trouble(null) }, RoundedCornerShape(16.dp),
        MaterialTheme.colorScheme.inverseSurface, shadowElevation = 6.dp,
    ) { Text(text, Modifier.padding(16.dp, 12.dp)) }
}

/** Whose call it is when not the shown account's, then the state, or how long it has been going. */
@Composable
private fun Status(calls: CallModel, call: Call) {
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    val since = call.since
    LaunchedEffect(since) {
        while (since != null) {
            now = System.currentTimeMillis()
            delay(1000 - (now - since).mod(1000L))
        }
    }
    val text = statusText(call, calls.sound.held)
    val timed = since != null && call.state == "connected" && !call.calling && !calls.sound.held
    Text(
        listOfNotNull(call.accountName?.let { "As $it" }, text.ifEmpty { null }, if (timed) lasting((now - since!!) / 1000) else null).joinToString("  ·  "),
        style = MaterialTheme.typography.bodySmall, color = LocalContentColor.current.copy(alpha = 0.75f),
        maxLines = 1, overflow = TextOverflow.Ellipsis,
    )
}

fun lasting(seconds: Long): String {
    val left = seconds.coerceAtLeast(0)
    val rest = "%02d".format(left % 60)
    return if (left < 3600) "${left / 60}:$rest" else "${left / 3600}:${"%02d".format(left / 60 % 60)}:$rest"
}

/** Muted and deafened, red when a moderator did it. */
@Composable
internal fun Switches(person: CallPerson) {
    val quiet = MaterialTheme.colorScheme.onSurfaceVariant
    if (person.muted) Icon(painterResource(R.drawable.mic_off), "Muted", Modifier.size(16.dp), if (person.serverMuted) Red else quiet)
    if (person.deafened) {
        Icon(painterResource(R.drawable.headphones_off), "Deafened", Modifier.size(16.dp), if (person.serverDeafened) Red else quiet)
    }
}

@Composable
internal fun RoundButton(
    icon: Int,
    label: String,
    on: Boolean,
    fill: Color = MaterialTheme.colorScheme.inverseSurface,
    ink: Color = MaterialTheme.colorScheme.inverseOnSurface,
    enabled: Boolean = true,
    click: () -> Unit,
) {
    Box(
        Modifier.size(52.dp).alpha(if (enabled) 1f else 0.5f).pressable(enabled, sink = 0.88f, onClick = click).clip(CircleShape)
            .background(if (on) fill else MaterialTheme.colorScheme.surfaceContainerHighest),
        Alignment.Center,
    ) { Icon(painterResource(icon), label, tint = if (on) ink else MaterialTheme.colorScheme.onSurface) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun PersonSheet(calls: CallModel, call: Call, person: CallPerson, close: () -> Unit) {
    ModalBottomSheet(close) {
        Column(Modifier.fillMaxWidth().padding(start = 24.dp, end = 24.dp, bottom = 24.dp), Arrangement.spacedBy(12.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                WornFace(person.avatar, person.name, person.looks, Modifier.size(44.dp))
                PersonName(person.name, person.looks, style = MaterialTheme.typography.titleLarge)
            }
            if (call.stage?.moderator == true) FilledTonalButton({
                calls.stageSpeaker(call.channel, person.id, !person.listening)
                close()
            }) { Text(if (person.listening) "Invite to Speak" else "Move to Audience") }
            VolumeSlider("Volume", person.volume) { calls.setVolume(person.id, it) }
            if (person.streaming) VolumeSlider("Stream Volume", person.streamVolume) { calls.setStreamVolume(person.id, it) }
            VolumeSlider("Soundboard Volume", person.soundboardVolume) { calls.setSoundboardVolume(person.id, it) }
        }
    }
}

/** 0 to 200 %, or to [most], in steps of 5. */
@Composable
internal fun VolumeSlider(title: String, volume: Float, ink: Color = Color.Unspecified, most: Float = 2f, set: (Float) -> Unit) {
    var shown by remember { mutableFloatStateOf(volume) }
    Row(Modifier.fillMaxWidth()) {
        Text(title, Modifier.weight(1f), ink, style = MaterialTheme.typography.labelLarge)
        Text("${(shown * 100).roundToInt()} %", color = ink, style = MaterialTheme.typography.labelLarge)
    }
    Slider(
        shown,
        {
            val step = (it * 20).roundToInt() / 20f
            if (step != shown) {
                shown = step
                set(step)
            }
        },
        valueRange = 0f..most,
    )
}

// -- microphone and output ---------------------------------------------------

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SoundSheet(calls: CallModel, choice: CallSoundChoice, close: () -> Unit) {
    DisposableEffect(Unit) {
        choice.watch()
        onDispose { choice.unwatch() }
    }
    val allow = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        choice.choose(true, choice.input)
        CallService.running?.update()
    }
    ModalBottomSheet(close) {
        SoundChoices(calls.sound, { choice.choose(true, it) }, { choice.choose(false, it) }) {
            allow.launch(Manifest.permission.RECORD_AUDIO)
        }
        val context = LocalContext.current
        lockScreenSettings(context)?.let { settings ->
            TextButton({ context.startActivity(settings) }, Modifier.padding(start = 12.dp, bottom = 16.dp)) {
                Text("Show Calls over the Lock Screen")
            }
        }
    }
}

@Composable
fun SoundChoices(sound: SoundState, setInput: (String?) -> Unit, setOutput: (String?) -> Unit, allow: () -> Unit) {
    Column(Modifier.verticalScroll(rememberScrollState())) { DeviceChoices(sound, setInput, setOutput, allow) }
}

/** The lists alone, for a page that scrolls by itself. */
@Composable
fun DeviceChoices(sound: SoundState, setInput: (String?) -> Unit, setOutput: (String?) -> Unit, allow: () -> Unit) {
    Column(Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, bottom = 24.dp)) {
        ChoiceList("Microphone", sound.inputs, sound.input, sound.defaultInput, setInput)
        if (!sound.microphoneAllowed) TextButton(allow) { Text("Allow the Microphone") }
        Spacer(Modifier.height(12.dp))
        ChoiceList("Output", sound.outputs, sound.output, sound.defaultOutput, setOutput)
    }
}

@Composable
private fun ChoiceList(title: String, devices: List<SoundDevice>, chosen: String?, default: String, choose: (String?) -> Unit) {
    Text(title, Modifier.padding(12.dp, 8.dp), style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary)
    // A chosen one that is not there now: Default stands in for it.
    val present = devices.any { it.key == chosen }
    Choice("Default", default, !present) { choose(null) }
    for (device in devices) Choice(device.name, null, device.key == chosen) { choose(device.key) }
}

@Composable
private fun Choice(name: String, detail: String?, chosen: Boolean, click: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().height(48.dp).pressable(sink = 0.98f, onClick = click).clip(RoundedCornerShape(12.dp))
            .background(if (chosen) MaterialTheme.colorScheme.secondaryContainer else Color.Transparent).padding(horizontal = 12.dp),
        Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
    ) {
        val ink = if (chosen) MaterialTheme.colorScheme.onSecondaryContainer else MaterialTheme.colorScheme.onSurface
        Text(name, color = ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(
            detail.orEmpty(), Modifier.weight(1f), color = ink.copy(alpha = 0.7f),
            style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis,
        )
        if (chosen) Icon(painterResource(R.drawable.check), "Chosen", Modifier.size(20.dp), ink)
    }
}

// -- in the rest of the app --------------------------------------------------

/** What joining on this account does to a call on another one; none without one. */
private fun leaves(calls: CallModel): String? = calls.call?.let { call ->
    call.accountName?.let { "You are in ${call.title} as $it. That call will end." }
}

/**
 * Joining, after asking for the microphone the first time, and before
 * leaving a call on another account unless that was asked (`true`).
 */
@Composable
private fun rememberJoin(calls: CallModel): (channel: String, asked: Boolean, ring: Boolean) -> Unit {
    val context = LocalContext.current
    var waiting by remember { mutableStateOf<Pair<String, Boolean>?>(null) }
    val join = { channel: String, ring: Boolean ->
        calls.join(channel, ring)
        context.startActivity(CallActivity.intent(context, CallActivity.SHOW, channel))
    }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        // Refused: they can still listen.
        waiting?.let { (channel, ring) -> join(channel, ring) }
        waiting = null
    }
    val enter = { channel: String, ring: Boolean ->
        if (CallCenter.instance?.sound?.microphoneAllowed != false) {
            join(channel, ring)
        } else {
            waiting = channel to ring
            ask.launch(Manifest.permission.RECORD_AUDIO)
        }
    }
    var leaving by remember { mutableStateOf<String?>(null) }
    leaving?.let { channel ->
        AlertDialog(
            onDismissRequest = { leaving = null },
            title = { Text("Leave your current call?") },
            text = { leaves(calls)?.let { Text(it) } },
            confirmButton = {
                TextButton({
                    leaving = null
                    enter(channel, true)
                }) { Text("Leave and Join") }
            },
            dismissButton = { TextButton({ leaving = null }) { Text("Cancel") } },
        )
    }
    return { channel, asked, ring -> if (asked || leaves(calls) == null) enter(channel, ring) else leaving = channel }
}

/** The call going on, wherever one is in the app: a tap opens it. */
@Composable
fun CallBar(calls: CallModel) {
    val context = LocalContext.current
    var last by remember { mutableStateOf<Call?>(null) }
    calls.call?.let { last = it }
    AnimatedVisibility(calls.call != null, enter = expandVertically(Motion.quick()) + fadeIn(), exit = shrinkVertically(Motion.quick()) + fadeOut()) {
        val call = last ?: return@AnimatedVisibility
        Surface(color = MaterialTheme.colorScheme.secondaryContainer) {
            Row(
                Modifier.fillMaxWidth()
                    .pressable(sink = 0.98f) { context.startActivity(CallActivity.intent(context, CallActivity.SHOW, call.channel)) }
                    .padding(start = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(call.title, style = MaterialTheme.typography.labelLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Status(calls, call)
                }
                IconButton({ if (call.deafened) calls.deafen(false) else calls.mute(!call.muted) }) {
                    Icon(painterResource(if (call.muted) R.drawable.mic_off else R.drawable.mic), if (call.muted) "Unmute" else "Mute")
                }
                IconButton(calls::leave) { Icon(painterResource(R.drawable.call_end), "Leave Call", tint = Red) }
            }
        }
    }
}

/** In a DM's header: call, or join the call going on. */
@Composable
fun CallButton(calls: CallModel, channel: String, group: Boolean = false) {
    if (calls.isIn(channel)) return
    val join = rememberJoin(calls)
    val going = channel in calls.dmCalls
    if (going) {
        Button({ join(channel, false, true) }, contentPadding = PaddingValues(horizontal = 14.dp)) { Text("Join Call") }
        return
    }
    // Ringing someone by a stray tap is asked about first.
    var asking by remember(channel) { mutableStateOf(false) }
    IconButton({ asking = true }) { Icon(painterResource(R.drawable.call), "Call") }
    if (asking) AlertDialog(
        onDismissRequest = { asking = false },
        title = { Text("Start a call?") },
        text = leaves(calls)?.let { { Text(it) } },
        confirmButton = {
            val start = { ring: Boolean ->
                asking = false
                join(channel, true, ring)
            }
            if (group) Column(horizontalAlignment = Alignment.End) {
                TextButton({ start(true) }) { Text("Call and Ring Everyone") }
                TextButton({ start(false) }) { Text("Join Silently") }
                TextButton({ asking = false }) { Text("Cancel") }
            } else TextButton({ start(true) }) { Text("Call") }
        },
        dismissButton = if (group) null else ({ TextButton({ asking = false }) { Text("Cancel") } }),
    )
}

/** Marks a DM with a call going on. */
@Composable
fun CallMark() = Icon(painterResource(R.drawable.call), "Call Going On", Modifier.size(18.dp), Green)

/** Who is in a voice channel, in its row. */
@Composable
fun VoiceFaces(calls: CallModel, channel: String) {
    val people = calls.people[channel].orEmpty()
    if (people.isEmpty()) return
    Row(horizontalArrangement = Arrangement.spacedBy((-6).dp), verticalAlignment = Alignment.CenterVertically) {
        for (person in people.take(4)) {
            val here = calls.call?.channel == channel
            val effect = calls.effects[person.id].takeIf { here }
            val rim = when {
                effect != null -> SoundBlue
                here && person.id in calls.speaking -> Green
                else -> MaterialTheme.colorScheme.surface
            }
            Box {
                Face(person.avatar, person.name, Modifier.size(24.dp).clip(CircleShape).border(2.dp, rim, CircleShape), 9)
                effect?.emoji?.let { Box(Modifier.align(Alignment.Center)) { SmallEmojiPicture(it, 16) } }
            }
        }
        if (people.size > 4) {
            Text("+${people.size - 4}", Modifier.padding(start = 10.dp), style = MaterialTheme.typography.labelMedium)
        }
    }
}

/** Over the whole app: a voice channel's people before joining, and, where notifications are off, someone calling. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun CallOverlay(model: AppModel) {
    val calls = model.calls
    // Outlives the sheet, as its questions come after it.
    val join = rememberJoin(calls)
    calls.preview?.let { call ->
        ModalBottomSheet({ calls.look(null) }) {
            VoicePreview(call, calls.isIn(call.channel), model.calls.call != null) {
                calls.look(null)
                join(call.channel, false, true)
            }
        }
    }
    val ring = calls.ring
    if (ring != null && CallCenter.instance?.mayNotify == false) RingCard(calls, ring)
}

@Composable
fun VoicePreview(call: Call, joined: Boolean, elsewhere: Boolean, join: () -> Unit) {
    Column(Modifier.fillMaxWidth().padding(start = 24.dp, end = 24.dp, bottom = 24.dp), Arrangement.spacedBy(14.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource(R.drawable.voice_channel), null)
            Text(call.title, style = MaterialTheme.typography.titleLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        call.stage?.let { Text(it.topic ?: "Nothing is live on this stage", fontWeight = FontWeight.Medium) }
        if (call.people.isEmpty()) Text("Nobody is here yet", color = MaterialTheme.colorScheme.onSurfaceVariant)
        Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()), Arrangement.spacedBy(10.dp)) {
            for (person in call.people) {
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                    WornFace(person.avatar, person.name, person.looks, Modifier.size(36.dp))
                    PersonName(person.name, person.looks, Modifier.weight(1f))
                    if (person.listening) Dim("Listening") else Switches(person)
                }
            }
        }
        call.refusal?.let { Text(it, color = MaterialTheme.colorScheme.onSurfaceVariant) }
        Button(join, Modifier.fillMaxWidth().height(48.dp), enabled = call.canJoin && !joined) {
            Text(if (joined) "Joined" else if (elsewhere) "Switch to This Channel" else if (call.stage != null) "Join Stage" else "Join Voice", fontWeight = FontWeight.SemiBold)
        }
    }
}

/** Someone calling, at the top of the app: only where the phone may not show its own card. */
@Composable
private fun RingCard(calls: CallModel, ring: Ring) {
    val context = LocalContext.current
    Surface(
        Modifier.fillMaxWidth().statusBarsPadding().padding(10.dp), RoundedCornerShape(24.dp),
        MaterialTheme.colorScheme.surfaceContainerHighest, shadowElevation = 8.dp,
    ) {
        Row(
            Modifier.pressable(sink = 0.98f) { context.startActivity(CallActivity.intent(context, CallActivity.SHOW, ring.channel)) }.padding(12.dp),
            Arrangement.spacedBy(10.dp), Alignment.CenterVertically,
        ) {
            Face(ring.avatar, ring.name, Modifier.size(44.dp).clip(CircleShape))
            Column(Modifier.weight(1f)) {
                Text(ring.name, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(ringText(ring, calls.call != null), style = MaterialTheme.typography.bodySmall)
            }
            IconButton({ calls.decline(ring.channel) }) { Icon(painterResource(R.drawable.call_end), "Decline", tint = Red) }
            // Goes through the call screen, which refuses a tap that comes
            // too soon to be meant.
            IconButton({ context.startActivity(CallActivity.intent(context, CallActivity.ACCEPT, ring.channel)) }) {
                Icon(painterResource(R.drawable.call), "Accept", tint = Green)
            }
        }
    }
}

/** Whether calls may show over the lock screen (Android 14 lets one say no), and where to allow it. */
fun lockScreenSettings(context: Context): Intent? {
    if (Build.VERSION.SDK_INT < 34 || context.getSystemService<NotificationManager>()!!.canUseFullScreenIntent()) return null
    return Intent(Settings.ACTION_MANAGE_APP_USE_FULL_SCREEN_INTENT, "package:${context.packageName}".toUri())
}
