package io.github.kyleraykbs.kubecord

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

/** A person in the call, or the stream of one. */
data class Tile(val person: CallPerson, val stream: Boolean) {
    val key get() = if (stream) "${person.id} stream" else person.id
    /** The arriving video to show; none: a face, or an offer to watch. */
    val video get() = if (stream) person.stream else person.camera
}

/** What the call screen shows large, kept by its activity. */
class CallStage {
    /** The [Tile.key] filling the screen. */
    var focus by mutableStateOf<String?>(null)
    /** Only a small window over other apps is left of the screen. */
    var small by mutableStateOf(false)

    fun open(tile: Tile, calls: CallModel) {
        if (tile.stream && calls.call?.watching != tile.person.id) calls.watchStream(tile.person.id)
        focus = tile.key
    }

    /** Leaves a stream for good: its sound would go on unseen. */
    fun close(calls: CallModel) {
        if (focus?.endsWith(" stream") == true) calls.stopWatching()
        focus = null
    }

    /** What to go on showing in a small window: what is open, else a stream, else someone's camera. */
    fun forWindow(call: Call?, speaking: Set<String>): Tile? {
        val shown = tiles(call ?: return null).filter { it.video != null }
        return shown.find { it.key == focus } ?: shown.find { it.stream }
            ?: shown.filter { !it.person.me }.let { others -> others.find { it.person.id in speaking } ?: others.firstOrNull() }
    }
}

/** Everyone, each followed by their stream. */
fun tiles(call: Call): List<Tile> = call.people.flatMap { person ->
    listOfNotNull(Tile(person, false), if (person.streaming) Tile(person, true) else null)
}

/** How many columns make [count] tiles largest in this space, neither strips nor pillars counting for more. */
fun columnsFor(count: Int, width: Float, height: Float): Int = (1..maxOf(count, 1)).maxBy { columns ->
    val across = width / columns
    val down = height / ((count + columns - 1) / columns).coerceAtLeast(1)
    minOf(across, down * 1.6f) * minOf(down, across * 1.25f)
}

@Composable
fun TileGrid(calls: CallModel, call: Call, stage: CallStage, mirrorMe: Boolean, modifier: Modifier, about: (CallPerson) -> Unit) {
    val tiles = tiles(call)
    BoxWithConstraints(modifier) {
        val gap = 10.dp
        val columns = columnsFor(tiles.size, maxWidth.value, maxHeight.value)
        val rows = (tiles.size + columns - 1) / columns.coerceAtLeast(1)
        val width = (maxWidth - 24.dp - gap * (columns - 1)) / columns
        val room = (maxHeight - 24.dp - gap * (rows - 1).coerceAtLeast(0)) / rows.coerceAtLeast(1)
        // A crowd scrolls rather than shrinking away; two people do not get
        // pillars.
        val height = minOf(room, width * 1.25f).coerceAtLeast(100.dp)
        LazyVerticalGrid(
            GridCells.Fixed(columns), Modifier.fillMaxSize(), contentPadding = PaddingValues(12.dp),
            verticalArrangement = Arrangement.spacedBy(gap, Alignment.CenterVertically), horizontalArrangement = Arrangement.spacedBy(gap),
        ) {
            items(tiles, { it.key }) { tile ->
                val open = {
                    when {
                        tile.stream && tile.person.me -> Unit
                        tile.stream || LivePictures[tile.video]?.begun == true -> stage.open(tile, calls)
                        !tile.person.me -> about(tile.person)
                    }
                }
                // Asked for until there is one: a stream just started gets
                // its still within seconds (the desktop's ASK_AGAIN).
                if (tile.stream && !tile.person.me && call.watching != tile.person.id) LaunchedEffect(tile.key) {
                    for (wait in listOf(0, 2, 3, 5, 10, 30)) {
                        delay(wait * 1000L)
                        if (tile.person.id in calls.stills) break
                        calls.askStill(tile.person.id)
                    }
                }
                TileCard(
                    tile, calls.stills[tile.person.id], tile.person.id in calls.speaking, calls.effects[tile.person.id], call.watching == tile.person.id, minOf(width, height).value, mirrorMe && tile.person.me,
                    Modifier.animateItem(fadeOutSpec = null).height(height), open, { if (!tile.person.me) about(tile.person) },
                )
            }
        }
    }
}

@Composable
private fun TileCard(
    tile: Tile, still: String?, speaking: Boolean, effect: SoundEffect?, watching: Boolean, side: Float, mirrored: Boolean, modifier: Modifier, click: () -> Unit, hold: () -> Unit,
) {
    val person = tile.person
    val ring by animateDpAsState(if ((speaking || effect != null) && !tile.stream) 3.dp else 0.dp, Motion.quick(), label = "speaking")
    val shape = RoundedCornerShape(20.dp)
    val live = LivePictures[tile.video]?.takeIf { it.begun }
    // Words lie on a picture.
    val over = live != null || (tile.stream && still != null)
    Box(
        modifier.fillMaxWidth().pressable(onLongClick = hold, onClick = click).clip(shape)
            .background(if (live != null) Color.Black else MaterialTheme.colorScheme.surfaceContainerHigh),
        Alignment.Center,
    ) {
        when {
            live != null -> LiveView(live, mirrored, Modifier.fillMaxSize())
            tile.stream && person.me -> Text("You're Live", style = MaterialTheme.typography.titleMedium)
            tile.stream && watching -> CircularProgressIndicator()
            tile.stream -> {
                if (still != null) RemotePicture(still, null, Modifier.fillMaxSize(), still = true)
                Column(
                    if (still != null) Modifier.clip(RoundedCornerShape(16.dp)).background(Color.Black.copy(alpha = 0.6f)).padding(14.dp, 8.dp) else Modifier,
                    horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    val ink = if (still != null) Color.White else MaterialTheme.colorScheme.onSurface
                    Icon(painterResource(R.drawable.screen_share), null, Modifier.size(28.dp), ink)
                    Text("Watch Stream", color = ink, style = MaterialTheme.typography.titleSmall)
                }
            }
            else -> WornFace(person.avatar, person.name, person.looks, Modifier.size((side * 0.5f).coerceIn(40f, 112f).dp), 24, moves = speaking)
        }
        Row(
            Modifier.align(Alignment.BottomStart).padding(8.dp)
                .then(if (over) Modifier.clip(CircleShape).background(Color.Black.copy(alpha = 0.55f)) else Modifier)
                .padding(8.dp, 3.dp),
            Arrangement.spacedBy(4.dp), Alignment.CenterVertically,
        ) {
            val ink = if (over) Color.White else MaterialTheme.colorScheme.onSurface
            if (tile.stream) Icon(painterResource(R.drawable.screen_share), "Stream", Modifier.size(16.dp), ink) else Switches(person)
            PersonName(person.name, person.looks.takeIf { live == null }, color = ink, style = MaterialTheme.typography.labelLarge)
        }
        // Over the video too.
        if (ring > 0.2.dp) Box(Modifier.fillMaxSize().border(ring, if (effect != null) SoundBlue else Green, shape))
        effect?.emoji?.takeIf { !tile.stream }?.let { emoji ->
            val pop = remember(effect) { Animatable(0.3f) }
            LaunchedEffect(effect) { pop.animateTo(1f, Motion.bouncy()) }
            Box(Modifier.graphicsLayer { scaleX = pop.value; scaleY = pop.value }) { SmallEmojiPicture(emoji, if (side > 160) 56 else 36) }
        }
    }
}

/** One video filling the screen: pinch to zoom, tap for the controls. */
@Composable
fun FullTile(calls: CallModel, tile: Tile, mirrored: Boolean, close: () -> Unit, about: () -> Unit, controls: @Composable () -> Unit) {
    BackHandler(onBack = close)
    var shown by remember { mutableStateOf(true) }
    var zoom by remember { mutableFloatStateOf(1f) }
    var moved by remember { mutableStateOf(Offset.Zero) }
    var volumeTouched by remember { mutableFloatStateOf(0f) }
    val live = LivePictures[tile.video]?.takeIf { it.begun }
    LaunchedEffect(shown, live != null, volumeTouched) {
        if (shown && live != null) {
            delay(4000)
            shown = false
        }
    }
    val view = LocalView.current
    DisposableEffect(view) {
        view.keepScreenOn = true
        onDispose { view.keepScreenOn = false }
    }
    val pinch = rememberTransformableState { by, pan, _ ->
        zoom = (zoom * by).coerceIn(1f, 6f)
        // No further than its edges.
        val room = Offset(view.width * (zoom - 1) / 2, view.height * (zoom - 1) / 2)
        moved = (moved + pan).let { Offset(it.x.coerceIn(-room.x, room.x), it.y.coerceIn(-room.y, room.y)) }
    }
    Box(
        Modifier.fillMaxSize().background(Color.Black).pointerInput(Unit) {
            detectTapGestures(
                onDoubleTap = {
                    zoom = if (zoom > 1f) 1f else 2.5f
                    moved = Offset.Zero
                },
                onTap = { shown = !shown },
            )
        }.transformable(pinch),
        Alignment.Center,
    ) {
        if (live != null) {
            LiveView(
                live, mirrored,
                Modifier.fillMaxSize().graphicsLayer {
                    scaleX = zoom
                    scaleY = zoom
                    translationX = moved.x
                    translationY = moved.y
                },
            )
        } else {
            CircularProgressIndicator(color = Color.White)
        }
        // Over black, whatever the app's own colours.
        MaterialTheme(darkColorScheme()) { AnimatedVisibility(shown, Modifier.fillMaxSize(), fadeIn(), fadeOut()) {
            Box(Modifier.fillMaxSize()) {
                Row(
                    Modifier.fillMaxWidth().background(Color.Black.copy(alpha = 0.5f)).statusBarsPadding().padding(4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconButton(close) { Icon(painterResource(R.drawable.close), if (tile.stream) "Stop Watching" else "Close", tint = Color.White) }
                    Text(
                        if (tile.stream) "${tile.person.name}'s Stream" else tile.person.name, Modifier.weight(1f), color = Color.White,
                        maxLines = 1, overflow = TextOverflow.Ellipsis,
                    )
                    if (!tile.person.me) IconButton(about) { Icon(painterResource(R.drawable.volume), "Volume", tint = Color.White) }
                }
                Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth().background(Color.Black.copy(alpha = 0.5f)).navigationBarsPadding()) {
                    if (tile.stream) Column(Modifier.padding(start = 24.dp, end = 24.dp, top = 12.dp)) {
                        VolumeSlider("Stream Volume", tile.person.streamVolume, Color.White) {
                            volumeTouched = it
                            calls.setStreamVolume(tile.person.id, it)
                        }
                    }
                    controls()
                }
            }
        } }
    }
}

/** What is left of the call screen in a small window over other apps. */
@Composable
fun SmallTile(call: Call, tile: Tile?, mirrored: Boolean) {
    val live = LivePictures[tile?.video]?.takeIf { it.begun }
    Box(Modifier.fillMaxSize().background(Color.Black), Alignment.Center) {
        if (live != null) LiveView(live, mirrored, Modifier.fillMaxSize())
        else Text(call.title, color = Color.White, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** Turning the camera on and off, asking for the permission the first time. */
@Composable
fun CameraButton(capture: CallCapture, call: Call, notice: (String) -> Unit) {
    val context = LocalContext.current
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { allowed ->
        if (allowed) capture.startCamera() else notice("Allow the camera for Kubecord in Android's settings to use it")
    }
    val on = capture.cameraOn
    RoundButton(if (on) R.drawable.camera else R.drawable.camera_off, if (on) "Turn Camera Off" else "Turn Camera On", on, enabled = call.state == "connected") {
        when {
            on -> capture.stopCamera()
            !call.canShare -> notice("You do not have permission to share video here")
            context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED -> capture.startCamera()
            else -> ask.launch(Manifest.permission.CAMERA)
        }
    }
}

@Composable
fun ShareButton(capture: CallCapture, call: Call, notice: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    val on = capture.screenOn
    RoundButton(R.drawable.screen_share, if (on) "Screen Share" else "Share Your Screen", on, enabled = call.state == "connected") {
        if (on || call.canShare) open = true else notice("You do not have permission to share video here")
    }
    if (open) ShareSheet(capture) { open = false }
}

/** Before sharing the screen, and while it is shared. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ShareSheet(capture: CallCapture, close: () -> Unit) {
    val context = LocalContext.current
    // Each share is agreed to anew: Android's rule, and a good one.
    val consent = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        capture.asking = false
        capture.startShare(it.resultCode, it.data)
        close()
    }
    val go = {
        capture.asking = true
        consent.launch(capture.askForScreen())
    }
    // Android counts the other apps' sound as recording.
    val sound = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { go() }
    ModalBottomSheet(close) {
        Column(Modifier.fillMaxWidth().padding(start = 24.dp, end = 24.dp, bottom = 24.dp), Arrangement.spacedBy(16.dp)) {
            ShareChoice(capture)
            if (capture.screenOn) {
                Button({
                    capture.stopShare()
                    close()
                }, Modifier.fillMaxWidth().height(48.dp)) { Text("Stop Sharing") }
            } else {
                Button({
                    val heard = context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
                    if (capture.choices.shareSound && !heard) sound.launch(Manifest.permission.RECORD_AUDIO) else go()
                }, Modifier.fillMaxWidth().height(48.dp)) { Text("Share Screen") }
            }
        }
    }
}
