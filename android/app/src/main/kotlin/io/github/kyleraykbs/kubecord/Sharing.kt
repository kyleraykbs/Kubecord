package io.github.kyleraykbs.kubecord

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import java.io.File
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import kotlin.math.abs
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import org.json.JSONObject

// "Share Messages": choosing messages of the chat, blocking some out, and
// exporting them as a picture or text (the desktop's share.rs; the rules
// are kc-app's share.rs).

/** What is chosen, as kc-app has it. */
@Serializable
data class Chosen(
    val anchor: String? = null,
    val hover: String? = null,
    val range: List<String>? = null,
    val included: List<String> = emptyList(),
    val excluded: List<String> = emptyList(),
) {
    enum class Mark(val said: String) { Out("Not shared"), In("Shared"), Redacted("Redacted") }

    fun mark(id: String): Mark {
        val (first, last) = range ?: anchor?.let { listOf(it, it) } ?: return Mark.Out
        return when {
            number(id) in number(first)..number(last) -> if (id in excluded) Mark.Redacted else Mark.In
            id in included -> Mark.In
            else -> Mark.Out
        }
    }

    companion object {
        fun number(id: String) = id.toULongOrNull() ?: 0uL
        fun between(a: String, b: String) = if (number(a) <= number(b)) listOf(a, b) else listOf(b, a)
    }
}

/** How to export; the desktop's choices and defaults. */
data class ShareOptions(
    val picture: Boolean = true,
    val times: Boolean = true,
    val highResolution: Boolean = true,
    val markdown: Boolean = false,
    val leaveOutRedacted: Boolean = false,
) {
    fun asked(): JSONObject = JSONObject().put("picture", picture).put("times", times).put("highResolution", highResolution)
        .put("markdown", markdown).put("leaveOutRedacted", leaveOutRedacted)
}

enum class ShareTo { Copy, Save, Send }

@Serializable
private data class Gathered(val count: Int, val name: String)

/** A piece of the text: written already, or a time for the phone to write. */
@Serializable
private data class Piece(val text: String? = null, val millis: Long? = null, val time: Long? = null, val format: String? = null)

private val shortDay = DateTimeFormatter.ofLocalizedDate(FormatStyle.SHORT)

/** When it was, wherever it is read: with the day, unless that is today. */
fun stamp(millis: Long): String {
    val day = Instant.ofEpochMilli(millis).atZone(ZoneId.systemDefault()).toLocalDate()
    val today = LocalDate.now()
    return when (day) {
        today -> clock(millis)
        today.minusDays(1) -> "Yesterday at ${clock(millis)}"
        else -> "${shortDay.format(day)} ${clock(millis)}"
    }
}

/** Choosing messages to share, while that is on. */
class Sharing(private val scope: CoroutineScope, private val talk: ChatModel, private val saver: Saver, private val tell: (String) -> Unit) {
    /** Whose messages are being chosen; none while not. */
    var channel by mutableStateOf<String?>(null)
        private set
    var chosen by mutableStateOf(Chosen())
        private set
    var options by mutableStateOf(ShareOptions())

    /** The end that the next tap moves: the first message, or the last. */
    var moving by mutableStateOf<Boolean?>(null)
    var asking by mutableStateOf(false)

    /** What an export is at. */
    var busy by mutableStateOf<String?>(null)
        private set
    var drawing by mutableStateOf<Drawing?>(null)
        private set

    private val turn = Mutex()
    private var work: Job? = null

    fun start(channel: String, first: MessageRow? = null) {
        stop()
        this.channel = channel
        if (first != null) tap(first)
    }

    fun stop() {
        cancel()
        channel = null
        chosen = Chosen()
        options = ShareOptions()
        moving = null
        asking = false
    }

    /** Stops an export; what was chosen stays. */
    fun cancel() {
        work?.cancel()
        work = null
        busy = null
        drawing = null
    }

    fun tap(row: MessageRow) {
        // One not sent yet has no place in the history.
        if (row.sent != "sent" || busy != null) return
        val ends = chosen.range
        val end = moving
        if (end == null || ends == null) return change(JSONObject().put("tap", row.id))
        moving = null
        range(if (end) ends[1] else ends[0], row.id)
    }

    fun range(from: String, to: String) = change(JSONObject().put("range", org.json.JSONArray(listOf(from, to))))

    /** Shows a range while an end of it is dragged. */
    fun preview(from: String, to: String) {
        chosen = chosen.copy(range = Chosen.between(from, to))
    }

    private fun change(act: JSONObject) {
        val here = channel
        scope.launch { turn.withLock { if (channel == here) next(act) } }
    }

    private suspend fun next(act: JSONObject) {
        talk.read<Chosen>("choose", "selection" to JSONObject(json.encodeToString(Chosen.serializer(), chosen)), "act" to act)?.let { chosen = it }
    }

    fun export(context: Context, to: ShareTo) {
        val here = channel ?: return
        cancel()
        asking = false
        busy = "Getting the messages to share…"
        work = scope.launch {
            try {
                // Only one was chosen: it is the last as well.
                turn.withLock { chosen.anchor?.let { next(JSONObject().put("range", org.json.JSONArray(listOf(it, it)))) } }
                val options = options
                val found = talk.find<Gathered>(
                    "gatherShare", "channel" to here, "selection" to JSONObject(json.encodeToString(Chosen.serializer(), chosen)),
                    "leaveOutRedacted" to options.leaveOutRedacted, "date" to LocalDate.now().toString(),
                ).getOrThrow()
                val said = if (options.picture) picture(context, found, options, to) else text(context, found, options, to)
                if (said != null) tell(said)
                // What was asked for is done: back to the chat.
                if (said != TOO_LONG && said != TOO_MUCH) {
                    work = null
                    stop()
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Refused) {
                tell(error.message.orEmpty())
            } catch (error: Throwable) {
                tell("Could not share the messages: ${error.message ?: error.javaClass.simpleName}")
            } finally {
                talk.shareDone()
                busy = null
                drawing = null
            }
        }
    }

    private suspend fun text(context: Context, found: Gathered, options: ShareOptions, to: ShareTo): String? {
        val pieces = talk.read<List<Piece>>("shareText", "options" to options.asked()).orEmpty()
        val text = withContext(Dispatchers.Default) {
            pieces.joinToString("") { it.text ?: it.millis?.let(::stamp) ?: moment(it.time ?: 0, it.format) }
        }
        if (to == ShareTo.Copy) {
            // More than this does not fit through Android's clipboard.
            if (text.length > 200_000) return TOO_MUCH
            context.clipboard().setPrimaryClip(ClipData.newPlainText("Messages", text))
            return "Copied the messages"
        }
        val file = withContext(Dispatchers.IO) {
            Saver.fresh(context).resolve("${found.name}.${if (options.markdown) "md" else "txt"}").apply { writeText(text) }
        }
        return hand(context, listOf(file), to)
    }

    private suspend fun picture(context: Context, found: Gathered, options: ShareOptions, to: ShareTo): String? {
        busy = "Drawing the picture…"
        val drawing = Drawing(found.count, options) { index ->
            // Each in a folder of its own, where only the finished ones get their name.
            Saver.fresh(context).resolve("part-$index")
        }
        this.drawing = drawing
        val drawn = try {
            drawing.done.await()
        } finally {
            this.drawing = null
        }
        if (to == ShareTo.Copy && drawn.size > 1) {
            drawn.forEach { it.parentFile?.deleteRecursively() }
            return TOO_LONG
        }
        val files = drawn.mapIndexed { index, file ->
            file.resolveSibling(if (drawn.size == 1) "${found.name}.png" else "${found.name}-${index + 1}.png").also(file::renameTo)
        }
        if (to == ShareTo.Copy) {
            context.clipboard().setPrimaryClip(ClipData.newUri(context.contentResolver, "Messages", Saver.address(context, files[0])))
            return "Copied the picture"
        }
        return hand(context, files, to)
    }

    private suspend fun hand(context: Context, files: List<File>, to: ShareTo): String? {
        if (to == ShareTo.Send) {
            saver.send(context, files)
            return null
        }
        val place = saver.keep(context, files)
        return if (files.size == 1) "Saved to $place" else "Saved the messages in ${files.size} pictures"
    }

    private fun Context.clipboard() = getSystemService(ClipboardManager::class.java)

    private companion object {
        const val TOO_LONG = "Too long to copy as one picture: save it as a file instead"
        const val TOO_MUCH = "Too long to copy: save it as a file instead"
    }
}

/** What a message looks like while choosing; it does nothing else then. */
@Composable
fun ShareRow(sharing: Sharing?, row: MessageRow, content: @Composable () -> Unit) {
    val mark = sharing?.chosen?.mark(row.id)
    Box {
        // Read out as one thing: what is under the cover cannot be used.
        Box((if (mark == Chosen.Mark.Redacted) Modifier.alpha(0.22f) else Modifier).then(if (mark != null) Modifier.clearAndSetSemantics { } else Modifier)) { content() }
        if (sharing == null || mark == null) return@Box
        val color = MaterialTheme.colorScheme
        Box(
            Modifier.matchParentSize()
                .background(
                    when (mark) {
                        Chosen.Mark.In -> color.primary.copy(alpha = 0.2f)
                        Chosen.Mark.Redacted -> color.error.copy(alpha = 0.12f)
                        Chosen.Mark.Out -> color.surface.copy(alpha = 0f)
                    },
                )
                .clickable { sharing.tap(row) }
                .semantics {
                    contentDescription = row.system ?: "${row.name}: ${plainText(row.text).take(200)}"
                    stateDescription = mark.said
                },
            Alignment.Center,
        ) {
            if (mark == Chosen.Mark.Redacted) Text(
                "Redacted", Modifier.clip(CircleShape).background(color.errorContainer).padding(horizontal = 10.dp, vertical = 2.dp),
                color = color.onErrorContainer, style = MaterialTheme.typography.labelMedium,
            )
        }
    }
}

/** Where the range's ends are in the list, and dragging them. */
class ShareEnds(private val list: LazyListState) {
    internal var rows = emptyList<MessageRow>()

    /** The end in hand, the message at the other one, and the finger. */
    internal var held by mutableStateOf<Boolean?>(null)
    internal var fixed = ""
    internal var finger by mutableFloatStateOf(0f)
    internal var moved by mutableStateOf(false)

    /** Where a line of the list is, from the top of it: it lies upside down. */
    private fun span(index: Int): ClosedFloatingPointRange<Float>? = list.layoutInfo.run {
        val item = visibleItemsInfo.firstOrNull { it.index == index } ?: return null
        val bottom = viewportSize.height - (item.offset - viewportStartOffset).toFloat()
        (bottom - item.size)..bottom
    }

    /** The height of the handle of an end that is in view. */
    internal fun at(chosen: Chosen, first: Boolean): Float? {
        if (held == first && moved) return finger
        val id = chosen.range?.get(if (first) 0 else 1) ?: return null
        val span = span(rows.indexOfFirst { it.id == id }.takeIf { it >= 0 } ?: return null) ?: return null
        val edge = if (first) span.start else span.endInclusive
        val room = list.layoutInfo.viewportSize.height
        return edge.coerceIn(0f, room.toFloat())
    }

    internal fun under(y: Float): MessageRow? = list.layoutInfo.visibleItemsInfo.mapNotNull { rows.getOrNull(it.index)?.let { row -> it.index to row } }
        .minByOrNull { (index, _) ->
            val span = span(index)!!
            if (y in span) 0f else minOf(abs(y - span.start), abs(y - span.endInclusive))
        }?.second?.takeIf { it.sent == "sent" }

    /** How far the list goes in a frame: up is onward. */
    internal fun step(edge: Float): Float {
        if (held == null || !moved) return 0f
        val room = list.layoutInfo.viewportSize.height
        return when {
            finger < edge && list.canScrollForward -> (edge - finger).coerceAtMost(edge * 1.5f) / 5f
            finger > room - edge && list.canScrollBackward -> -(finger - room + edge).coerceAtMost(edge * 1.5f) / 5f
            else -> 0f
        }
    }
}

/** Dragging the ends of the range: for what the list is in. */
@Composable
fun rememberShareEnds(list: LazyListState, rows: List<MessageRow>, sharing: Sharing): Pair<ShareEnds, Modifier> {
    val ends = remember(list) { ShareEnds(list) }
    ends.rows = rows
    val touch = LocalHapticFeedback.current
    val edge = with(androidx.compose.ui.platform.LocalDensity.current) { 64.dp.toPx() }
    val follow by rememberUpdatedState {
        ends.under(ends.finger)?.let {
            val range = Chosen.between(ends.fixed, it.id)
            if (range != sharing.chosen.range) {
                sharing.preview(ends.fixed, it.id)
                touch.performHapticFeedback(HapticFeedbackType.SegmentFrequentTick)
            }
        }
    }
    val atEdge by remember(ends) { derivedStateOf { ends.step(edge) != 0f } }
    if (atEdge) LaunchedEffect(ends) {
        while (true) {
            withFrameNanos { }
            list.scrollBy(ends.step(edge))
            follow()
        }
    }
    return ends to Modifier.pointerInput(ends) {
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
            val range = sharing.chosen.range
            if (range == null || sharing.busy != null || down.position.x < size.width - 72.dp.toPx()) return@awaitEachGesture
            val near = listOf(true, false).mapNotNull { first -> ends.at(sharing.chosen, first)?.let { first to abs(it - down.position.y) } }
                .minByOrNull { it.second }?.takeIf { it.second < 26.dp.toPx() } ?: return@awaitEachGesture
            down.consume()
            val first = near.first
            ends.fixed = range[if (first) 1 else 0]
            ends.moved = false
            ends.finger = down.position.y
            ends.held = first
            try {
                while (true) {
                    val event = awaitPointerEvent(PointerEventPass.Initial)
                    event.changes.forEach { it.consume() }
                    val change = event.changes.firstOrNull { it.id == down.id } ?: break
                    ends.finger = change.position.y
                    if ((change.position - down.position).getDistance() > viewConfiguration.touchSlop) ends.moved = true
                    if (ends.moved) follow()
                    if (!change.pressed) break
                }
            } finally {
                val now = sharing.chosen.range
                if (ends.moved && now != null) {
                    sharing.moving = null
                    sharing.range(now[0], now[1])
                } else sharing.moving = first.takeIf { sharing.moving != first }
                ends.held = null
                ends.moved = false
            }
        }
    }
}

/** The two handles, over the list. */
@Composable
fun BoxScope.ShareHandles(ends: ShareEnds, sharing: Sharing) {
    if (sharing.chosen.range == null) return
    for (first in listOf(true, false)) {
        val color = MaterialTheme.colorScheme
        val lit = sharing.moving == first || ends.held == first
        Box(
            Modifier.align(Alignment.TopStart).fillMaxWidth().height(32.dp).offset {
                // Out of sight with its message.
                IntOffset(0, ends.at(sharing.chosen, first)?.let { (it - 16.dp.toPx()).toInt() } ?: -10_000)
            },
        ) {
            Box(Modifier.align(Alignment.Center).fillMaxWidth().height(2.dp).background(color.primary))
            Box(
                Modifier.align(Alignment.CenterEnd).padding(end = 14.dp).size(44.dp, 28.dp).clip(CircleShape)
                    .background(if (lit) color.tertiary else color.primary)
                    // For those who do not see where to touch.
                    .semantics { contentDescription = if (first) "First Message" else "Last Message" },
                Alignment.Center,
            ) {
                Column(Modifier, Arrangement.spacedBy(3.dp)) {
                    repeat(3) { Box(Modifier.size(16.dp, 2.dp).background(if (lit) color.onTertiary else color.onPrimary)) }
                }
            }
        }
    }
}

/** In place of the message box while choosing. */
@Composable
fun ShareBar(model: AppModel, sharing: Sharing) {
    BackHandler { if (sharing.busy != null) sharing.cancel() else sharing.stop() }
    val chosen = sharing.chosen
    val rows = model.chat?.messages.orEmpty()
    val marks = remember(rows, chosen) { rows.map { chosen.mark(it.id) } }
    val shared = marks.count { it == Chosen.Mark.In }
    val redacted = marks.count { it == Chosen.Mark.Redacted }
    // The rest of a range too long to have here is counted when it is shared.
    val more = remember(rows, chosen) {
        val ids = rows.map { Chosen.number(it.id) }
        val ends = (chosen.range.orEmpty() + chosen.included).map(Chosen::number)
        ends.isNotEmpty() && (ids.isEmpty() || ends.min() < ids.min() || ends.max() > ids.max())
    }
    BottomBar {
        Column(Modifier.weight(1f)) {
            val busy = sharing.busy
            val count = "$shared${if (more) "+" else ""} message${if (shared == 1 && !more) "" else "s"}" + if (redacted > 0) ", $redacted redacted" else ""
            Text(
                when {
                    busy != null -> busy
                    chosen.range == null && chosen.anchor == null -> "Tap the first message"
                    chosen.range == null -> "Tap the last message"
                    sharing.moving == true -> "Tap the new first message"
                    sharing.moving == false -> "Tap the new last message"
                    else -> count
                },
                fontWeight = FontWeight.Medium,
            )
            val drawing = sharing.drawing
            when {
                drawing != null -> LinearProgressIndicator({ drawing.at.toFloat() / drawing.count }, Modifier.fillMaxWidth().padding(top = 8.dp, bottom = 4.dp))
                busy != null -> LinearProgressIndicator(Modifier.fillMaxWidth().padding(top = 8.dp, bottom = 4.dp))
                chosen.range == null -> if (chosen.anchor != null) Dim("Or share only this one")
                else -> Dim("Tap one to redact it, or to add one")
            }
        }
        TextButton({ if (sharing.busy != null) sharing.cancel() else sharing.stop() }) { Text("Cancel") }
        if (sharing.busy == null) Button({ sharing.asking = true }, enabled = shared > 0 || redacted > 0) { Text("Share") }
    }
}

@Composable
private fun Two(first: String, second: String, onSecond: Boolean, pick: (Boolean) -> Unit) {
    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 4.dp)) {
        SegmentedButton(!onSecond, { pick(false) }, SegmentedButtonDefaults.itemShape(0, 2)) { Text(first) }
        SegmentedButton(onSecond, { pick(true) }, SegmentedButtonDefaults.itemShape(1, 2)) { Text(second) }
    }
}

/** How to share what was chosen, and where to. */
@Composable
fun ShareSheet(sharing: Sharing) = BottomSheet({ sharing.asking = false }) { ShareChoices(sharing) }

@Composable
fun ShareChoices(sharing: Sharing) {
    val context = LocalContext.current
    val options = sharing.options
    SheetTitle("Share Messages")
    Two("Picture", "Text", !options.picture) { sharing.options = options.copy(picture = !it) }
    SwitchRow("Show times", options.times) { sharing.options = sharing.options.copy(times = it) }
    if (options.picture) SwitchRow("High resolution (2×)", options.highResolution) { sharing.options = sharing.options.copy(highResolution = it) }
    else {
        Heading("Style", Modifier.padding(horizontal = 8.dp))
        Two("Plain text", "Markdown", options.markdown) { sharing.options = options.copy(markdown = it) }
    }
    Heading("Redacted", Modifier.padding(horizontal = 8.dp))
    Two("Blocked out", "Left out", options.leaveOutRedacted) { sharing.options = options.copy(leaveOutRedacted = it) }
    Row(Modifier.fillMaxWidth().padding(24.dp, 16.dp, 24.dp, 0.dp), Arrangement.spacedBy(8.dp)) {
        OutlinedButton({ sharing.export(context, ShareTo.Copy) }, Modifier.weight(1f)) { Text("Copy") }
        OutlinedButton({ sharing.export(context, ShareTo.Save) }, Modifier.weight(1f)) { Text("Save") }
        Button({ sharing.export(context, ShareTo.Send) }, Modifier.weight(1f)) { Text("Share") }
    }
}
