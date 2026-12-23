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
import androidx.compose.animation.core.animateDpAsState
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
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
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

private val Green = Color(0xFF3BA55D)
private val Red = Color(0xFFDA373C)

/** Someone calling, else the call. */
@Composable
fun CallScreen(calls: CallModel, sound: CallSoundChoice, accept: (String) -> Unit, close: () -> Unit) {
    val ring = calls.ring
    // Keeps showing the call while its last frame fades.
    if (ring != null) {
        RingScreen(ring, { accept(ring.channel) }, { calls.decline(ring.channel) })
    } else {
        calls.call?.let { InCall(calls, sound, it, close) } ?: Box(Modifier.fillMaxSize())
    }
}

// -- ringing -----------------------------------------------------------------

@Composable
private fun RingScreen(ring: Ring, accept: () -> Unit, decline: () -> Unit) {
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
            SlideToAccept(accept)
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
fun SlideToAccept(accept: () -> Unit) {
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
        Text("Slide to Accept", Modifier.fillMaxWidth(), color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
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
private fun InCall(calls: CallModel, sound: CallSoundChoice, call: Call, close: () -> Unit) {
    var picking by remember { mutableStateOf(false) }
    var chosen by remember { mutableStateOf<String?>(null) }
    Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding()) {
        Row(Modifier.fillMaxWidth().padding(end = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton(close) { Icon(painterResource(R.drawable.down), "Minimise") }
            Column(Modifier.weight(1f)) {
                Text(call.title, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Status(calls, call)
            }
        }
        // Few are shown large, many small.
        val columns = if (call.people.size <= 2) 1 else if (call.people.size <= 8) 2 else 3
        LazyVerticalGrid(
            GridCells.Fixed(columns), Modifier.weight(1f).fillMaxWidth(), contentPadding = PaddingValues(12.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp), horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            items(call.people, { it.id }) { person ->
                PersonCard(person, person.id in calls.speaking, columns, Modifier.animateItem()) { if (!person.me) chosen = person.id }
            }
        }
        Row(
            Modifier.fillMaxWidth().padding(20.dp), Arrangement.SpaceEvenly, Alignment.CenterVertically,
        ) {
            RoundButton(if (call.muted) R.drawable.mic_off else R.drawable.mic, if (call.muted) "Unmute" else "Mute", call.muted) {
                // While deafened the microphone is off anyway.
                if (call.deafened) calls.deafen(false) else calls.mute(!call.muted)
            }
            RoundButton(
                if (call.deafened) R.drawable.headphones_off else R.drawable.headphones, if (call.deafened) "Undeafen" else "Deafen", call.deafened,
            ) { calls.deafen(!call.deafened) }
            RoundButton(R.drawable.voice_channel, "Microphone and Output", false) { picking = true }
            RoundButton(R.drawable.call_end, "Leave Call", true, Red, Color.White) { calls.leave() }
        }
    }
    if (picking) SoundSheet(calls, sound) { picking = false }
    call.people.find { it.id == chosen }?.let { person -> PersonSheet(calls, person) { chosen = null } }
}

/** The state, or how long the call has been going. */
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
        listOfNotNull(text.ifEmpty { null }, if (timed) lasting((now - since!!) / 1000) else null).joinToString("  ·  "),
        style = MaterialTheme.typography.bodySmall, color = LocalContentColor.current.copy(alpha = 0.75f),
        maxLines = 1, overflow = TextOverflow.Ellipsis,
    )
}

fun lasting(seconds: Long): String {
    val left = seconds.coerceAtLeast(0)
    val rest = "%02d".format(left % 60)
    return if (left < 3600) "${left / 60}:$rest" else "${left / 3600}:${"%02d".format(left / 60 % 60)}:$rest"
}

@Composable
private fun PersonCard(person: CallPerson, speaking: Boolean, columns: Int, modifier: Modifier, click: () -> Unit) {
    val ring by animateDpAsState(if (speaking) 3.dp else 0.dp, Motion.quick(), label = "speaking")
    val shape = RoundedCornerShape(20.dp)
    Box(
        modifier.fillMaxWidth().aspectRatio(if (columns == 1) 1.5f else 1.1f).pressable(!person.me, onClick = click)
            .clip(shape).background(MaterialTheme.colorScheme.surfaceContainerHigh)
            .then(if (ring > 0.2.dp) Modifier.border(ring, Green, shape) else Modifier),
        Alignment.Center,
    ) {
        Face(person.avatar, person.name, Modifier.size(if (columns == 1) 96.dp else if (columns == 2) 72.dp else 48.dp).clip(CircleShape), 24)
        Row(
            Modifier.align(Alignment.BottomStart).padding(10.dp), Arrangement.spacedBy(4.dp), Alignment.CenterVertically,
        ) {
            Switches(person)
            Text(person.name, style = MaterialTheme.typography.labelLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

/** Muted and deafened, red when a moderator did it. */
@Composable
private fun Switches(person: CallPerson) {
    val quiet = MaterialTheme.colorScheme.onSurfaceVariant
    if (person.muted) Icon(painterResource(R.drawable.mic_off), "Muted", Modifier.size(16.dp), if (person.serverMuted) Red else quiet)
    if (person.deafened) {
        Icon(painterResource(R.drawable.headphones_off), "Deafened", Modifier.size(16.dp), if (person.serverDeafened) Red else quiet)
    }
}

@Composable
private fun RoundButton(
    icon: Int,
    label: String,
    on: Boolean,
    fill: Color = MaterialTheme.colorScheme.inverseSurface,
    ink: Color = MaterialTheme.colorScheme.inverseOnSurface,
    click: () -> Unit,
) {
    Box(
        Modifier.size(60.dp).pressable(sink = 0.88f, onClick = click).clip(CircleShape)
            .background(if (on) fill else MaterialTheme.colorScheme.surfaceContainerHighest),
        Alignment.Center,
    ) { Icon(painterResource(icon), label, tint = if (on) ink else MaterialTheme.colorScheme.onSurface) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun PersonSheet(calls: CallModel, person: CallPerson, close: () -> Unit) {
    ModalBottomSheet(close) {
        Column(Modifier.fillMaxWidth().padding(start = 24.dp, end = 24.dp, bottom = 24.dp), Arrangement.spacedBy(12.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Face(person.avatar, person.name, Modifier.size(44.dp).clip(CircleShape))
                Text(person.name, style = MaterialTheme.typography.titleLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            VolumeSlider(person.volume) { calls.setVolume(person.id, it) }
        }
    }
}

/** 0 to 200 %, in steps of 5. */
@Composable
private fun VolumeSlider(volume: Float, set: (Float) -> Unit) {
    var shown by remember { mutableFloatStateOf(volume) }
    Row(Modifier.fillMaxWidth()) {
        Text("Volume", Modifier.weight(1f), style = MaterialTheme.typography.labelLarge)
        Text("${(shown * 100).roundToInt()} %", style = MaterialTheme.typography.labelLarge)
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
        valueRange = 0f..2f,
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

/** Joining, after asking for the microphone the first time. */
@Composable
private fun rememberJoin(calls: CallModel): (String) -> Unit {
    val context = LocalContext.current
    var waiting by remember { mutableStateOf<String?>(null) }
    val join = { channel: String ->
        calls.join(channel)
        context.startActivity(CallActivity.intent(context, CallActivity.SHOW, channel))
    }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        // Refused: they can still listen.
        waiting?.let(join)
        waiting = null
    }
    return { channel ->
        if (CallCenter.instance?.sound?.microphoneAllowed != false) {
            join(channel)
        } else {
            waiting = channel
            ask.launch(Manifest.permission.RECORD_AUDIO)
        }
    }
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
fun CallButton(calls: CallModel, channel: String) {
    if (calls.call?.channel == channel) return
    val join = rememberJoin(calls)
    val going = channel in calls.dmCalls
    if (going) {
        Button({ join(channel) }, contentPadding = PaddingValues(horizontal = 14.dp)) { Text("Join Call") }
        return
    }
    // Ringing someone by a stray tap is asked about first.
    var asking by remember(channel) { mutableStateOf(false) }
    IconButton({ asking = true }) { Icon(painterResource(R.drawable.call), "Call") }
    if (asking) androidx.compose.material3.AlertDialog(
        onDismissRequest = { asking = false },
        title = { Text("Start a call?") },
        confirmButton = {
            TextButton({
                asking = false
                join(channel)
            }) { Text("Call") }
        },
        dismissButton = { TextButton({ asking = false }) { Text("Cancel") } },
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
            val speaking = person.id in calls.speaking && calls.call?.channel == channel
            Face(
                person.avatar, person.name,
                Modifier.size(24.dp).clip(CircleShape).border(2.dp, if (speaking) Green else MaterialTheme.colorScheme.surface, CircleShape), 9,
            )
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
    calls.preview?.let { call ->
        val join = rememberJoin(calls)
        ModalBottomSheet({ calls.look(null) }) {
            VoicePreview(call, calls.call?.channel == call.channel, model.calls.call != null) {
                calls.look(null)
                join(call.channel)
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
        if (call.people.isEmpty()) Text("Nobody is here yet", color = MaterialTheme.colorScheme.onSurfaceVariant)
        Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()), Arrangement.spacedBy(10.dp)) {
            for (person in call.people) {
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                    Face(person.avatar, person.name, Modifier.size(36.dp).clip(CircleShape))
                    Text(person.name, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Switches(person)
                }
            }
        }
        call.refusal?.let { Text(it, color = MaterialTheme.colorScheme.onSurfaceVariant) }
        Button(join, Modifier.fillMaxWidth().height(48.dp), enabled = call.canJoin && !joined) {
            Text(if (joined) "Joined" else if (elsewhere) "Switch to This Channel" else "Join Voice", fontWeight = FontWeight.SemiBold)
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
                Text(if (ring.group) "Incoming Group Call" else "Incoming Call", style = MaterialTheme.typography.bodySmall)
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
