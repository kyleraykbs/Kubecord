package io.github.kyleraykbs.kubecord

import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.BottomSheetDefaults
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.SheetState
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.contentColorFor
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

// What the screens about people and servers are put together from.

/** A screen over the others: it slides in, and the back gesture drags it away. */
@Composable
fun PageFrame(title: String, close: () -> Unit, actions: @Composable RowScope.() -> Unit = {}, content: @Composable ColumnScope.() -> Unit) {
    val away = remember { Animatable(1f) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(Unit) { away.animateTo(0f, Motion.quick()) }
    val leave = {
        scope.launch {
            away.animateTo(1f, Motion.quick())
            close()
        }
        Unit
    }
    PredictiveBackHandler { progress ->
        try {
            progress.collect { away.snapTo(it.progress * 0.3f) }
            leave()
        } catch (cancelled: CancellationException) {
            scope.launch { away.animateTo(0f, Motion.quick()) }
            throw cancelled
        }
    }
    Surface(Modifier.fillMaxSize().graphicsLayer { translationX = away.value.coerceAtLeast(0f) * size.width }) {
        Column(Modifier.sides()) {
            Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
                Row(
                    Modifier.fillMaxWidth().statusBarsPadding().height(56.dp).padding(end = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconButton(leave) { Icon(painterResource(R.drawable.back), "Back") }
                    Text(
                        title, Modifier.weight(1f), style = MaterialTheme.typography.titleMedium,
                        maxLines = 1, overflow = TextOverflow.Ellipsis,
                    )
                    actions()
                }
            }
            content()
        }
    }
}

/** A sheet from the bottom, as Material's, that stays where it is when what is
 * on it is flung up and has nowhere to go. Material's takes what is left of
 * the fling itself: one lower than the screen flew up and bounced. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun RestingSheet(
    close: () -> Unit,
    sheetState: SheetState = rememberModalBottomSheetState(),
    containerColor: Color = BottomSheetDefaults.ContainerColor,
    contentColor: Color = contentColorFor(containerColor),
    dragHandle: @Composable (() -> Unit)? = { BottomSheetDefaults.DragHandle() },
    contentWindowInsets: @Composable () -> WindowInsets = { BottomSheetDefaults.windowInsets },
    content: @Composable ColumnScope.() -> Unit,
) {
    // Below the status bar, whatever its height. Material's goes on under the
    // bar and keeps as much of itself free as the bar covers: its height then
    // follows from where it is and the other way round, and one about as high
    // as the screen trembles when it is moved.
    ModalBottomSheet(
        close, Modifier.windowInsetsPadding(WindowInsets.statusBars), sheetState = sheetState, containerColor = containerColor, contentColor = contentColor,
        dragHandle = dragHandle, contentWindowInsets = contentWindowInsets,
    ) { Column(Modifier.nestedScroll(Rests), content = content) }
}

private object Rests : NestedScrollConnection {
    override suspend fun onPostFling(consumed: Velocity, available: Velocity) = if (available.y < 0) available else Velocity.Zero
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BottomSheet(close: () -> Unit, content: @Composable ColumnScope.() -> Unit) {
    RestingSheet(close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 16.dp), content = content)
    }
}

/** A line of a sheet to tap. */
@Composable
fun SheetRow(text: String, color: Color = Color.Unspecified, detail: String? = null, icon: Int? = null, click: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 52.dp).pressable(onClick = click).padding(horizontal = 24.dp, vertical = 8.dp),
        Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
    ) {
        val tint = if (color == Color.Unspecified) LocalContentColor.current else color
        if (icon != null) Icon(painterResource(icon), null, Modifier.size(22.dp), tint)
        Column(Modifier.weight(1f)) {
            Text(text, color = tint)
            if (detail != null) Dim(detail)
        }
    }
}

@Composable
fun SwitchRow(text: String, on: Boolean, detail: String? = null, enabled: Boolean = true, change: (Boolean) -> Unit) {
    // Moves at once; what Discord answers follows.
    var shown by remember(on) { mutableStateOf(on) }
    val turn = {
        if (enabled) {
            shown = !shown
            change(shown)
        }
    }
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).toggleable(shown, enabled = enabled, role = Role.Switch) { turn() }.padding(horizontal = 24.dp, vertical = 6.dp),
        Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(text)
            if (detail != null) Dim(detail)
        }
        Switch(shown, null, enabled = enabled)
    }
}

@Composable
fun RadioRow(text: String, on: Boolean, pick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).selectable(on, role = Role.RadioButton, onClick = pick).padding(start = 24.dp, end = 24.dp),
        Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RadioButton(on, null)
        Text(text)
    }
}

@Composable
fun SheetTitle(text: String, detail: String? = null) {
    Column(Modifier.padding(start = 24.dp, end = 24.dp, bottom = 10.dp)) {
        Text(text, style = MaterialTheme.typography.titleLarge, maxLines = 2, overflow = TextOverflow.Ellipsis)
        if (detail != null) Dim(detail)
    }
}

@Composable
fun Heading(text: String, modifier: Modifier = Modifier) {
    Text(
        text, modifier.padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 6.dp),
        style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant,
        maxLines = 1, overflow = TextOverflow.Ellipsis,
    )
}

@Composable
fun Dim(text: String, modifier: Modifier = Modifier, lines: Int = 3) {
    Text(
        text, modifier, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
        maxLines = lines, overflow = TextOverflow.Ellipsis,
    )
}

@Composable
fun StatusLine(line: StatusText, modifier: Modifier = Modifier, lines: Int = 1) {
    Row(modifier, Arrangement.spacedBy(4.dp), Alignment.CenterVertically) {
        if (line.picture != null) RemotePicture(line.picture, null, Modifier.size(16.dp))
        Dim(listOfNotNull(line.emoji, line.text.ifEmpty { null }).joinToString(" "), lines = lines)
    }
}

/** A face with its status, a name, what they are up to, and room for buttons. */
@Composable
fun PersonRow(
    name: String,
    avatar: String?,
    modifier: Modifier = Modifier,
    status: String? = null,
    line: StatusText? = null,
    detail: String? = null,
    color: Int? = null,
    bot: Boolean = false,
    looks: Looks? = null,
    hold: (() -> Unit)? = null,
    click: () -> Unit,
    end: @Composable RowScope.() -> Unit = {},
) {
    Row(
        modifier.fillMaxWidth().height(56.dp).pressable(sink = 0.97f, onLongClick = hold, onClick = click)
            .clip(RoundedCornerShape(12.dp)).padding(horizontal = 8.dp),
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        // Offline people stand back, as on the desktop.
        val back = Modifier.alpha(if (status == "offline") 0.6f else 1f)
        Box(back) {
            WornFace(avatar, name, looks, Modifier.size(40.dp))
            if (status != null) StatusDot(status, Modifier.align(Alignment.BottomEnd))
        }
        Column(back.weight(1f)) {
            Row(Modifier, Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
                PersonName(name, looks, Modifier.weight(1f, fill = false), roleColor(color))
                if (bot) AppTag()
                ServerTag(looks)
            }
            if (line != null && !line.empty) StatusLine(line) else if (detail != null) Dim(detail, lines = 1)
        }
        end()
    }
}

/** Does [act] once a minute while it is [on] and on screen: for words that
 * say how long ago something was. */
@Composable
fun EachMinute(on: Boolean, act: () -> Unit) {
    val now by rememberUpdatedState(act)
    val life = LocalLifecycleOwner.current
    if (on) LaunchedEffect(life) {
        life.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                delay(60_000)
                now()
            }
        }
    }
}

@Composable
fun AppTag() {
    Text(
        "APP",
        Modifier.clip(RoundedCornerShape(4.dp)).background(MaterialTheme.colorScheme.primary).padding(horizontal = 4.dp),
        color = MaterialTheme.colorScheme.onPrimary, style = MaterialTheme.typography.labelSmall,
    )
}

@Composable
fun Spinner(modifier: Modifier = Modifier) {
    Box(modifier.fillMaxWidth().padding(24.dp), Alignment.Center) { CircularProgressIndicator(Modifier.size(32.dp)) }
}

@Composable
fun Nothing(text: String) {
    Box(Modifier.fillMaxSize().padding(32.dp), Alignment.Center) {
        Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** Asks before something that cannot be taken back. */
@Composable
fun Confirm(title: String, text: String?, yes: String, danger: Boolean = true, close: () -> Unit, act: () -> Unit) {
    AlertDialog(
        onDismissRequest = close,
        title = { Text(title) },
        text = text?.let { { Text(it) } },
        confirmButton = {
            TextButton({
                close()
                act()
            }) { Text(yes, color = if (danger) MaterialTheme.colorScheme.error else Color.Unspecified) }
        },
        dismissButton = { TextButton(close) { Text("Cancel") } },
    )
}

/** Asks for a line of text. */
@Composable
fun AskText(
    title: String,
    start: String,
    hint: String,
    yes: String,
    most: Int = 100,
    detail: String? = null,
    empty: Boolean = true,
    close: () -> Unit,
    done: (String) -> Unit,
) {
    var text by remember { mutableStateOf(start) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    BottomSheet(close) {
        SheetTitle(title, detail)
        Column(Modifier.imePadding().padding(horizontal = 24.dp), Arrangement.spacedBy(12.dp)) {
            OutlinedTextField(
                text, { text = it.take(most) }, Modifier.fillMaxWidth().focusRequester(focus),
                placeholder = { Text(hint) }, singleLine = true,
            )
            Button(
                {
                    close()
                    done(text.trim())
                },
                Modifier.align(Alignment.End), enabled = empty || text.isNotBlank(),
            ) { Text(yes) }
        }
    }
}

/** The bar at the bottom of a page with its one action. */
@Composable
fun BottomBar(content: @Composable RowScope.() -> Unit) {
    Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
        Row(
            Modifier.fillMaxWidth().padding(16.dp, 10.dp).navigationBarsPadding(),
            Arrangement.spacedBy(12.dp), Alignment.CenterVertically, content,
        )
    }
}
