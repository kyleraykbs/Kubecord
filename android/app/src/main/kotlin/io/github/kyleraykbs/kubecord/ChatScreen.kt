package io.github.kyleraykbs.kubecord

import android.content.Intent
import android.text.format.Formatter
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitHorizontalTouchSlopOrCancellation
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DividerDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.net.toUri
import androidx.lifecycle.compose.LifecycleStartEffect
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch

private val AVATAR = 40.dp
private val SIDE = 12.dp
private val GAP = 12.dp

@Composable
fun ChatScreen(model: AppModel) {
    var chosen by remember { mutableStateOf<MessageRow?>(null) }
    var overlay by remember(model.channel) { mutableStateOf<Overlay?>(null) }
    val chat = model.chat
    val sharing = model.sharing.takeIf { chat != null && it.channel == chat.id }
    // Nothing that is out of sight takes the back gesture.
    LaunchedEffect(model.chatShown) { if (!model.chatShown) overlay = null }
    Box(Modifier.fillMaxSize()) {
        sharing?.drawing?.let { key(it) { SharePainter(it, model.talk) } }
        Column(Modifier.fillMaxSize().sides().imePadding()) {
            Header(model) { overlay = it }
            CallBar(model.calls)
            BoxWithConstraints(Modifier.weight(1f).fillMaxWidth()) {
                val width = (maxWidth - SIDE * 2 - AVATAR - GAP).value.toInt()
                val scale = LocalDensity.current.density
                LaunchedEffect(width, scale) { model.setChatSize(width, scale) }
                when {
                    chat?.failed == true && chat.refused ->
                        Nothing("You Can't Read This Channel", "Discord did not allow its messages to be read.")
                    chat?.failed == true -> Nothing("Messages Did Not Load", "Discord did not answer.") { model.openChannel(chat.id) }
                    chat == null || !chat.loaded -> Box(Modifier.fillMaxSize(), Alignment.Center) { CircularProgressIndicator() }
                    chat.messages.isEmpty() && chat.noHistory ->
                        Nothing("No Message History", "You are not allowed to see what was written here before.")
                    chat.messages.isEmpty() -> Box(Modifier.fillMaxSize(), Alignment.Center) {
                        Text("No messages yet", color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    // A list of its own for each channel, so it opens at the newest.
                    else -> key(chat.id) { Messages(model, chat, sharing, { model.viewing = it }, { chosen = it }) }
                }
            }
            if (sharing != null) ShareBar(model, sharing) else Composer(model, chat)
        }
        if (overlay == Overlay.Search) SearchScreen(model) { overlay = null }
        model.viewing?.let { Viewer(it, model.calls) { model.viewing = null } }
    }
    if (overlay == Overlay.Pins) PinsSheet(model) { overlay = null }
    chosen?.let { MessageMenu(model, it) { chosen = null } }
    if (sharing?.asking == true) ShareSheet(sharing)
    model.talk.form?.let { FormSheet(model, it) }
    model.tooLong?.let { TooLongDialog(model, it) }
    val player = model.player
    LaunchedEffect(model.calls.call != null, model.calls.sound.held) { player.callChanged() }
    LaunchedEffect(model.channel, model.chatShown) { if (!model.chatShown) player.pause() }
    LifecycleStartEffect(player) { onStopOrDispose { player.close() } }
}

private enum class Overlay { Search, Pins }

/** Asks how a text too long for one message goes; put away, it stays in the box. */
@Composable
private fun TooLongDialog(model: AppModel, long: TooLong) {
    val context = LocalContext.current
    AlertDialog(
        model::keepWriting,
        title = { Text("This Message Is Too Long") },
        text = { Text("It has ${long.length} characters and one message holds ${long.limit}. ${long.reason}".trim()) },
        confirmButton = {
            Column(horizontalAlignment = Alignment.End) {
                TextButton({ model.sendAsFile(context) }, enabled = long.asFile) { Text("Send as a File") }
                TextButton(model::sendInParts, enabled = !long.slowmode) { Text("Send as ${long.parts} Messages") }
                TextButton(model::keepWriting) { Text("Cancel") }
            }
        },
    )
}

/** Why no messages are here. */
@Composable
private fun Nothing(title: String, text: String, again: (() -> Unit)? = null) {
    Column(
        Modifier.fillMaxSize().padding(32.dp),
        Arrangement.spacedBy(6.dp, Alignment.CenterVertically), Alignment.CenterHorizontally,
    ) {
        Text(title, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
        Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
        if (again != null) Button(again, Modifier.padding(top = 10.dp)) { Text("Try Again") }
    }
}

/** The chat's name, with the other person's status in a one-to-one DM. Under
 * it what they are up to, the channel's topic, or that we are not connected
 * (then the status is only the last one known). */
@Composable
private fun Title(model: AppModel, chat: Chat?, modifier: Modifier) {
    val partner = model.partner?.takeIf { chat?.private == true }
    val away = model.session.connection.takeIf { model.session.signedIn && !model.session.ready && it.isNotEmpty() }
    EachMinute(partner?.lastSeen != null && model.chatShown, model::readPartnerAgain)
    // Read out as one: "Ann, Online, in the garden".
    Column(modifier.semantics(mergeDescendants = true) { heading() }) {
        Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(
                if (chat == null || chat.private || chat.thread != null) chat?.title.orEmpty() else "#${chat.title}",
                // A long name gives way to the status, not the other way around.
                Modifier.weight(1f, fill = false),
                style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            if (partner != null) StatusDot(
                partner.status, Modifier.alpha(if (away == null) 1f else 0.4f), MaterialTheme.colorScheme.surfaceContainer, offline = true,
            )
        }
        val line = partner?.line?.takeUnless { it.empty }
        when {
            away != null -> Dim(away, lines = 1)
            line != null -> StatusLine(line)
            partner?.lastSeen != null -> Dim(partner.lastSeen, lines = 1)
            // The dot has said it already.
            partner != null -> Dim(statusName(partner.status), Modifier.clearAndSetSemantics {}, lines = 1)
            chat?.thread?.place != null -> Dim("In ${if (chat.thread.post) "" else "#"}${chat.thread.place}", lines = 1)
            else -> chat?.topic?.let { Dim(it, lines = 1) }
        }
    }
}

@Composable
private fun Header(model: AppModel, show: (Overlay) -> Unit) {
    val chat = model.chat
    Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
        Row(
            Modifier.fillMaxWidth().statusBarsPadding().height(56.dp).padding(end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton({ model.showChat(false) }) { Icon(painterResource(R.drawable.back), "Back") }
            Title(model, chat, Modifier.weight(1f))
            if (chat != null) {
                IconButton({ show(Overlay.Search) }) { Icon(painterResource(R.drawable.search), "Search Messages") }
            }
            // Who is here: one person's profile, or the member list.
            val person = model.partner?.user ?: model.dms.firstOrNull { it.id == chat?.id }?.user
            if (chat?.private == true) CallButton(model.calls, chat.id, group = person == null)
            if (person != null) IconButton({ model.people.openProfile(person, null) }) {
                Icon(painterResource(R.drawable.person), "Profile")
            } else if (chat != null) IconButton({ model.people.open(Page.MemberList(chat.id)) }) {
                Icon(painterResource(R.drawable.people), "Members")
            }
            if (chat != null) Box {
                var open by remember { mutableStateOf(false) }
                IconButton({ open = true }) { Icon(painterResource(R.drawable.more), "More") }
                DropdownMenu(open, { open = false }) {
                    if (chat.threads) DropdownMenuItem({ Text("Threads") }, {
                        open = false
                        model.people.open(Page.Threads(chat.id))
                    }, leadingIcon = { Icon(painterResource(R.drawable.thread_channel), null, Modifier.size(22.dp)) })
                    for (act in chat.thread?.acts().orEmpty()) DropdownMenuItem({ Text(act.text) }, {
                        open = false
                        model.talk.setThread(chat.id, act.act, "header")
                    }, leadingIcon = { Icon(painterResource(act.icon), null, Modifier.size(22.dp)) })
                    DropdownMenuItem({ Text("Pinned Messages") }, {
                        open = false
                        show(Overlay.Pins)
                    }, leadingIcon = { Icon(painterResource(R.drawable.pin), null, Modifier.size(22.dp)) })
                    DropdownMenuItem({ Text("Share Messages") }, {
                        open = false
                        model.sharing.start(chat.id)
                    }, enabled = chat.messages.isNotEmpty(), leadingIcon = { Icon(painterResource(R.drawable.share), null, Modifier.size(22.dp)) })
                }
            }
        }
    }
}

@Composable
private fun Messages(model: AppModel, chat: Chat, sharing: Sharing?, view: (Picture) -> Unit, choose: (MessageRow) -> Unit) {
    val list = rememberLazyListState()
    val scope = rememberCoroutineScope()
    // Newest first, from the bottom up.
    val rows = remember(chat.messages) { chat.messages.asReversed().distinctBy { it.key } }
    val atBottom by remember { derivedStateOf { list.firstVisibleItemIndex == 0 && list.firstVisibleItemScrollOffset < 120 } }

    // A new message moves into view if the newest was in view or it is ours.
    // Otherwise the way down says there is one.
    var unseen by remember { mutableStateOf(false) }
    var newest by remember { mutableStateOf(rows.firstOrNull()?.key) }
    val first = rows.firstOrNull()
    LaunchedEffect(first?.key) {
        if (first == null || first.key == newest) return@LaunchedEffect
        // Else the newest one was deleted.
        val came = rows.any { it.key == newest }
        newest = first.key
        // Newer messages of an older stretch, not new ones.
        if (chat.detached) return@LaunchedEffect
        if (list.firstVisibleItemIndex <= 1 || (first.mine && first.sent == "sending")) list.animateScrollToItem(0)
        else if (came) unseen = true
    }
    LaunchedEffect(atBottom) { if (atBottom) unseen = false }
    val led = remember { model.toNewest }
    LaunchedEffect(model.toNewest) {
        if (model.toNewest == led) return@LaunchedEffect
        if (chat.detached) model.talk.toPresent()
        list.scrollToItem(0)
    }
    LaunchedEffect(atBottom, chat.detached, model.chatShown) { model.reading(atBottom && !chat.detached) }
    LoadOlder(list, chat, model::loadOlder)
    if (chat.detached && !chat.loading) LaunchedEffect(chat.messages.size) {
        snapshotFlow { list.firstVisibleItemIndex < 8 }.distinctUntilChanged().collectLatest { if (it) model.talk.loadNewer() }
    }

    // A message looked for: put in the middle, and lit for a moment.
    var lit by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(model.talk.jumpTo, rows) {
        val index = rows.indexOfFirst { it.id == model.talk.jumpTo }
        if (index < 0) return@LaunchedEffect
        val target = rows[index].id
        model.talk.jumpTo = null
        scope.launch {
            list.scrollToItem(index, -list.layoutInfo.viewportSize.height / 3)
            lit = target
            delay(1600)
            if (lit == target) lit = null
        }
    }

    // Where reading stopped: the first message after it that is not ours.
    val firstNew = remember(chat.unreadAfter, rows) {
        val read = chat.unreadAfter?.toULongOrNull() ?: return@remember null
        rows.lastOrNull { (it.id.toULongOrNull() ?: 0uL) > read && !it.mine }
            // Nothing older is loaded: the line may belong further up.
            ?.takeIf { it !== rows.last() || chat.reachedTop }?.key
    }
    // How many are new, and since when; not known in full before all are loaded.
    val news = remember(chat.unreadAfter, rows) {
        val read = chat.unreadAfter?.toULongOrNull() ?: return@remember null
        val new = rows.filter { (it.id.toULongOrNull() ?: 0uL) > read && !it.mine }
        val first = new.lastOrNull() ?: return@remember null
        if (firstNew == null) return@remember "${new.size}+ new messages"
        val since = clock(first.millis).let { if (dayOf(first.millis) == LocalDate.now()) it else "${longDay.format(dayOf(first.millis))}, $it" }
        "${new.size} new ${if (new.size == 1) "message" else "messages"} since $since"
    }

    val ends = if (sharing != null) rememberShareEnds(list, rows, sharing) else null
    Box(Modifier.fillMaxSize().then(ends?.second ?: Modifier)) {
        LazyColumn(
            Modifier.fillMaxSize(), list, PaddingValues(vertical = 8.dp), reverseLayout = true,
        ) {
            itemsIndexed(rows, { _, row -> row.key }, { _, row -> if (row.system == null) 0 else 1 }) { index, row ->
                val above = rows.getOrNull(index + 1)
                val day = dayOf(row.millis)
                val newDay = above == null && chat.reachedTop || above != null && dayOf(above.millis) != day
                Column(Modifier.animateItem(fadeInSpec = Motion.quick(), placementSpec = Motion.quick(), fadeOutSpec = Motion.quick())) {
                    if (newDay) DayLine(day, row.key == firstNew) else if (row.key == firstNew) NewLine()
                    ShareRow(sharing, row) { Message(
                        row, row.continued && !newDay && row.key != firstNew, model.talk, chat.busy, view,
                        { if (!row.deleted && (chat.canReact || it.mine)) model.react(row, it.key, !it.mine, inline = true) },
                        if (sharing == null && chat.canSend && row.system == null && row.sent == "sent" && !row.deleted) Modifier.swipeToReply { model.reply(row) } else Modifier,
                        lit == row.id, { row.reply?.id?.let { model.goTo(chat.id, it) } },
                        person = { row.user?.let { model.people.openProfile(it, if (chat.private) null else model.server?.id) } },
                        thread = row.thread?.let { { model.openChannel(it) } },
                    ) { choose(row) } }
                }
            }
            if (chat.loading) item("loading") {
                Box(Modifier.fillMaxWidth().padding(16.dp), Alignment.Center) { CircularProgressIndicator(Modifier.size(28.dp)) }
            }
        }
        if (ends != null && sharing != null) ShareHandles(ends.first, sharing)
        AnimatedVisibility(
            chat.detached || !atBottom && list.firstVisibleItemIndex > 3,
            Modifier.align(Alignment.BottomEnd).padding(12.dp),
            scaleIn(Motion.bouncy()) + fadeIn(), scaleOut(Motion.quick()) + fadeOut(),
        ) {
            Surface(
                Modifier.size(44.dp).pressable(sink = 0.88f) {
                    if (chat.detached) model.talk.toPresent()
                    scope.launch {
                        // From far up, only the last stretch is animated.
                        if (list.firstVisibleItemIndex > 20) list.scrollToItem(20)
                        list.animateScrollToItem(0)
                    }
                },
                CircleShape,
                if (unseen) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.secondaryContainer, shadowElevation = 4.dp,
            ) { Icon(painterResource(R.drawable.down), if (unseen) "New Messages Below" else "Newest Messages", Modifier.padding(11.dp)) }
        }
        AnimatedVisibility(
            news != null, Modifier.align(Alignment.TopCenter),
            enter = fadeIn(), exit = fadeOut(),
        ) {
            // As it was, while it goes.
            val said = remember { mutableStateOf("") }
            if (news != null) said.value = news
            Surface(
                Modifier.fillMaxWidth().padding(horizontal = 8.dp),
                RoundedCornerShape(bottomStart = 10.dp, bottomEnd = 10.dp),
                Color(0xFF5865F2), Color.White, shadowElevation = 3.dp,
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        said.value,
                        Modifier.weight(1f).pressable(sink = 1f) {
                            // Where reading stopped, when that is not loaded yet.
                            val first = rows.firstOrNull { it.key == firstNew }?.id
                            if (first != null) model.talk.jumpTo = first else chat.unreadAfter?.let { model.goTo(chat.id, it) }
                        }.padding(start = 14.dp, top = 12.dp, bottom = 12.dp),
                        maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelLarge,
                    )
                    Text(
                        "Mark As Read",
                        Modifier.pressable { model.talk.readNew(chat.id) }.padding(14.dp, 12.dp),
                        style = MaterialTheme.typography.labelLarge,
                    )
                }
            }
        }
    }
}

/** Asks for older messages well before the top is reached. */
@Composable
private fun LoadOlder(list: LazyListState, chat: Chat, load: () -> Unit) {
    if (chat.reachedTop || chat.loading) return
    LaunchedEffect(chat.messages.size) {
        snapshotFlow { list.layoutInfo.run { totalItemsCount > 0 && (visibleItemsInfo.lastOrNull()?.index ?: 0) >= totalItemsCount - 8 } }
            .distinctUntilChanged().collectLatest { if (it) load() }
    }
}

private fun dayOf(millis: Long): LocalDate = Instant.ofEpochMilli(millis).atZone(ZoneId.systemDefault()).toLocalDate()
private val longDay = DateTimeFormatter.ofLocalizedDate(FormatStyle.LONG)

@Composable
private fun DayLine(day: LocalDate, new: Boolean = false) {
    val red = MaterialTheme.colorScheme.error
    val line = if (new) red else DividerDefaults.color
    val today = LocalDate.now()
    Row(
        Modifier.fillMaxWidth().padding(horizontal = SIDE, vertical = 14.dp),
        Arrangement.spacedBy(10.dp), Alignment.CenterVertically,
    ) {
        HorizontalDivider(Modifier.weight(1f), color = line)
        Text(
            when (day) {
                today -> "Today"
                today.minusDays(1) -> "Yesterday"
                else -> longDay.format(day)
            },
            style = MaterialTheme.typography.labelMedium, color = if (new) red else MaterialTheme.colorScheme.onSurfaceVariant,
        )
        HorizontalDivider(Modifier.weight(1f), color = line)
        if (new) NewTag()
    }
}

@Composable
private fun NewLine() {
    val color = MaterialTheme.colorScheme.error
    Row(Modifier.fillMaxWidth().padding(horizontal = SIDE, vertical = 6.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        HorizontalDivider(Modifier.weight(1f), color = color)
        NewTag()
    }
}

@Composable
private fun NewTag() = Text(
    "NEW",
    Modifier.background(MaterialTheme.colorScheme.error, RoundedCornerShape(4.dp)).padding(6.dp, 1.dp),
    style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onError, fontWeight = FontWeight.Bold,
)

/** Dragging the message left answers it. */
@Composable
private fun Modifier.swipeToReply(reply: () -> Unit): Modifier {
    val scope = rememberCoroutineScope()
    val moved = remember { Animatable(0f) }
    val feel = LocalHapticFeedback.current
    val latest by rememberUpdatedState(reply)
    val arrow = painterResource(R.drawable.reply)
    val tint = MaterialTheme.colorScheme.primary
    return pointerInput(Unit) {
        val far = 72.dp.toPx()
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false)
            // To the right is the chat's own way out.
            val start = awaitHorizontalTouchSlopOrCancellation(down.id) { change, over -> if (over < 0) change.consume() }
                ?: return@awaitEachGesture
            var at = 0f
            val done = horizontalDrag(start.id) {
                val before = at
                at = (at + it.positionChange().x).coerceIn(-far * 1.3f, 0f)
                it.consume()
                if (before > -far && at <= -far) feel.performHapticFeedback(HapticFeedbackType.GestureThresholdActivate)
                scope.launch { moved.snapTo(at) }
            }
            if (done && at <= -far) latest()
            scope.launch { moved.animateTo(0f, Motion.bouncy()) }
        }
    }.drawBehind {
        val shown = (-moved.value / 72.dp.toPx()).coerceIn(0f, 1f)
        if (shown > 0f) translate(size.width - 40.dp.toPx(), (size.height - 24.dp.toPx()) / 2) {
            with(arrow) { draw(Size(24.dp.toPx(), 24.dp.toPx()), shown, ColorFilter.tint(tint)) }
        }
    }.graphicsLayer { translationX = moved.value }
}

/** Under what a thread was started from. */
@Composable
private fun ThreadLink(modifier: Modifier, open: () -> Unit) {
    Row(
        modifier.pressable(onClick = open).padding(vertical = 8.dp), Arrangement.spacedBy(6.dp), Alignment.CenterVertically,
    ) {
        Icon(painterResource(R.drawable.thread_channel), null, Modifier.size(18.dp), MaterialTheme.colorScheme.primary)
        Text("Open Thread", color = MaterialTheme.colorScheme.primary, style = MaterialTheme.typography.labelLarge)
    }
}

/** One message. [talk]: none where its polls and buttons cannot be used. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun Message(
    row: MessageRow, continued: Boolean, talk: ChatModel?, busy: List<String>, view: (Picture) -> Unit, react: (ReactionChip) -> Unit,
    modifier: Modifier = Modifier, lit: Boolean = false, toReply: () -> Unit = {}, tap: () -> Unit = {}, person: () -> Unit = {},
    thread: (() -> Unit)? = null,
    choose: () -> Unit,
) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val export = LocalExport.current
    if (row.system != null) {
        Column {
            Text(
                if (export == null) "${row.system}  ${clock(row.millis)}" else if (export.times) "${row.system}  ${stamp(row.millis)}" else row.system,
                Modifier.fillMaxWidth().padding(start = SIDE + AVATAR + GAP, end = SIDE, top = 8.dp, bottom = 4.dp),
                style = MaterialTheme.typography.bodyMedium, color = dim,
            )
            if (row.wave != null && talk != null) WaveButton(row, row.wave, Modifier.padding(start = SIDE + AVATAR + GAP, top = 4.dp, bottom = 4.dp))
            if (thread != null && export == null) ThreadLink(Modifier.padding(start = SIDE + AVATAR + GAP), thread)
        }
        return
    }
    val opacity by animateFloatAsState(if (row.sent == "sending") 0.55f else 1f, label = "sent")
    val mark by animateColorAsState(
        when {
            lit -> MaterialTheme.colorScheme.primaryContainer
            row.deleted -> MaterialTheme.colorScheme.errorContainer.copy(alpha = 0.4f)
            row.mentionsMe -> MaterialTheme.colorScheme.tertiaryContainer.copy(alpha = 0.45f)
            else -> MaterialTheme.colorScheme.surface.copy(alpha = 0f)
        },
        label = "mark",
    )
    Row(
        Modifier.fillMaxWidth().padding(top = if (continued) 0.dp else 10.dp).background(mark).then(modifier)
            .pressable(onLongClick = choose, sink = 0.985f, onClick = tap)
            .padding(horizontal = SIDE, vertical = 2.dp).alpha(opacity),
        Arrangement.spacedBy(GAP),
    ) {
        if (continued) {
            Spacer(Modifier.width(AVATAR))
        } else {
            WornFace(
                row.avatar, row.name, row.looks,
                Modifier.padding(top = if (row.reply != null) 22.dp else 2.dp).size(AVATAR).pressable(sink = 0.9f, onClick = person),
            )
        }
        Column(Modifier.weight(1f).then(if (export == null) Modifier.animateContentSize(Motion.quick()) else Modifier), Arrangement.spacedBy(3.dp)) {
            row.reply?.let {
                Text(
                    if (it.name.isEmpty()) it.text else "↱ ${it.name}  ${it.text}",
                    Modifier.pressable(it.id != null, onClick = toReply),
                    style = MaterialTheme.typography.bodySmall, color = dim, maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
            }
            if (!continued) Row(Modifier, Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
                PersonName(
                    row.name, row.looks, Modifier.weight(1f, fill = false).pressable(onClick = person), roleColor(row.color), FontWeight.SemiBold,
                )
                ServerTag(row.looks, opens = export == null)
                RoleMark(row.looks)
                if (row.bot) Text(
                    "APP",
                    Modifier.clip(RoundedCornerShape(4.dp)).background(MaterialTheme.colorScheme.primary).padding(horizontal = 4.dp),
                    color = MaterialTheme.colorScheme.onPrimary, fontSize = 10.sp, lineHeight = 14.sp, fontWeight = FontWeight.Bold,
                )
                if (export?.times != false) Text(if (export == null) clock(row.millis) else stamp(row.millis), style = MaterialTheme.typography.bodySmall, color = dim)
            }
            if (row.forwarded) Text("↱ Forwarded", style = MaterialTheme.typography.bodySmall, color = dim)
            if (row.thinking) Row(Modifier, Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
                Text("${row.name} is thinking…", color = dim)
            }
            EarlierVersions(row.versions)
            if (row.text.isNotEmpty()) RichText(row.text, row.jumbo, row.edited)
            if (row.unsupported) Text("This message has something the phone app cannot show yet.", color = dim)
            CompositionLocalProvider(LocalHold provides choose) {
                if (row.pictures.isNotEmpty()) Mosaic(row.pictures, row.picturesHeight, view)
                for (sticker in row.stickers) {
                    StickerPicture(sticker, Modifier.size(150.dp), plays = true)
                }
                for (file in row.files) if (file.voice != null) VoiceCard(file, file.voice) else FileCard(file, view)
                for (card in row.cards) EmbedCard(card, view)
                MessageCards(row, view)
            }
            Parts(row, row.parts, busy, talk, view)
            row.poll?.let { PollCard(row, it, talk) }
            if (row.reactions.isNotEmpty()) FlowRow(
                Modifier.padding(top = 2.dp), Arrangement.spacedBy(6.dp), Arrangement.spacedBy(6.dp),
            ) { for (reaction in row.reactions) Reaction(row, reaction, talk) { react(reaction) } }
            if (thread != null && export == null) ThreadLink(Modifier, thread)
            if (row.ephemeral) Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Only you can see this", style = MaterialTheme.typography.bodySmall, color = dim)
                if (talk != null) Text(
                    "Dismiss", Modifier.pressable { talk.dismiss(row) }.padding(horizontal = 10.dp, vertical = 6.dp),
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.primary,
                )
            }
            if (row.deleted) Text("Deleted", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
            if (row.sent == "failed") Text(
                "Not sent. Hold to try again or delete it.",
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error,
            )
        }
    }
}

@Composable
private fun Reaction(row: MessageRow, reaction: ReactionChip, talk: ChatModel?, toggle: () -> Unit) {
    var asking by remember { mutableStateOf(false) }
    if (asking && talk != null) ReactorsSheet(talk, row, reaction) { asking = false }
    Row(
        Modifier.pressable(onLongClick = { asking = true }, sink = 0.9f, onClick = toggle).semantics { selected = reaction.mine }.clip(CircleShape)
            .background(if (reaction.mine) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainerHigh)
            .padding(horizontal = 9.dp, vertical = 4.dp),
        Arrangement.spacedBy(5.dp), Alignment.CenterVertically,
    ) {
        if (reaction.emoji != null) RemotePicture(reaction.emoji, reaction.text, Modifier.size(18.dp), ContentScale.Fit)
        else Text(reaction.text, fontSize = 15.sp)
        Text(
            "${reaction.count}", style = MaterialTheme.typography.labelMedium,
            color = if (reaction.mine) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onSurface,
        )
    }
}

/** Pictures where kc-state's mosaic put them. */
@Composable
fun Mosaic(pictures: List<Picture>, height: Int, view: (Picture) -> Unit) {
    Box(Modifier.fillMaxWidth().height(height.dp).clip(RoundedCornerShape(12.dp))) {
        for (picture in pictures) PictureTile(
            picture, Modifier.offset(picture.x.dp, picture.y.dp).size(picture.width.dp, picture.height.dp), view,
        )
    }
}

@Composable
private fun PictureTile(picture: Picture, modifier: Modifier, view: (Picture) -> Unit) {
    var hidden by remember(picture.url) { mutableStateOf(picture.spoiler) }
    val context = LocalContext.current
    val name = picture.alt ?: if (picture.video) "Video" else if (picture.clip != null || picture.moving != null) "GIF" else "Picture"
    Box(
        // Named here: it can be opened before its picture is in.
        modifier.semantics { if (!hidden) contentDescription = name }
            .clip(RoundedCornerShape(6.dp)).background(MaterialTheme.colorScheme.surfaceContainerHigh).pressable {
            when {
                hidden -> hidden = false
                picture.video && picture.play == null && picture.web == null -> context.open(picture.full)
                else -> view(picture)
            }
        },
        Alignment.Center,
    ) {
        if (hidden) {
            Text("Spoiler", fontWeight = FontWeight.SemiBold)
        } else {
            val moves = rememberMotionAllowed()
            if (moves && picture.moving != null) RemotePicture(picture.url, picture.moving, null, Modifier.fillMaxSize(), loading = 28.dp)
            else RemotePicture(picture.url, null, Modifier.fillMaxSize(), still = !moves, loading = 28.dp)
            if (moves) picture.clip?.let { Clip(it, Modifier.fillMaxSize()) }
            if (picture.video) Icon(
                painterResource(R.drawable.play), null,
                Modifier.size(48.dp).clip(CircleShape).background(Color.Black.copy(alpha = 0.6f)).padding(10.dp), Color.White,
            )
        }
    }
}

/** Opens a link in the browser; only web addresses. */
fun android.content.Context.open(url: String) {
    val address = url.toUri()
    if (address.scheme != "https" && address.scheme != "http") return
    runCatching { startActivity(Intent(Intent.ACTION_VIEW, address)) }
}

@Composable
fun FileCard(file: FileRow, view: (Picture) -> Unit) {
    val model = LocalModel.current
    val context = LocalContext.current
    var reading by remember { mutableStateOf(false) }
    val reads = file.reads && file.size <= MOST_TEXT
    val save = { model?.saver?.save(context, listOf(Savable(file.url, file.name))) ?: context.open(file.url) }
    if (reading) TextFile(file) { reading = false }
    Row(
        Modifier.widthIn(max = 360.dp).fillMaxWidth().clip(RoundedCornerShape(12.dp))
            .background(MaterialTheme.colorScheme.surfaceContainerHigh).pressable {
                if (file.plays) view(Picture(0, 0, 16, 9, "", file.url, video = true, play = file.url, alt = file.name))
                else if (reads) reading = true
                else save()
            }.padding(12.dp),
        Arrangement.spacedBy(10.dp), Alignment.CenterVertically,
    ) {
        Icon(painterResource(R.drawable.file), null)
        Column(Modifier.weight(1f)) {
            Text(file.name, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
            if (file.size > 0) Text(
                Formatter.formatShortFileSize(context, file.size),
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        val icon: @Composable () -> Unit = { Icon(painterResource(R.drawable.download), "Save", Modifier.size(20.dp), MaterialTheme.colorScheme.onSurfaceVariant) }
        if (reads) IconButton({ save() }, Modifier.size(32.dp)) { icon() } else if (!file.plays) icon()
    }
}

@Composable
private fun EmbedCard(card: Card, view: (Picture) -> Unit) {
    val context = LocalContext.current
    val onlyPicture = card.title == null && card.text.isEmpty() && card.author == null && card.fields.isEmpty() && card.footer == null && card.thumbnail == null
    if (onlyPicture) {
        card.picture?.let { PictureTile(it, Modifier.size(it.width.dp, it.height.dp), view) }
        return
    }
    val edge = card.color?.let { Color(0xFF000000 or it.toLong()) } ?: MaterialTheme.colorScheme.outlineVariant
    Row(
        Modifier.height(IntrinsicSize.Min).clip(RoundedCornerShape(10.dp)).background(MaterialTheme.colorScheme.surfaceContainerHigh),
    ) {
        Box(Modifier.width(4.dp).fillMaxHeight().background(edge))
        Column(Modifier.padding(12.dp), Arrangement.spacedBy(4.dp)) {
            val small = MaterialTheme.typography.bodySmall
            val dim = MaterialTheme.colorScheme.onSurfaceVariant
            card.site?.let { Text(it, style = small, color = dim) }
            Row(Modifier, Arrangement.spacedBy(12.dp)) {
                Column(Modifier.weight(1f, fill = card.thumbnail != null), Arrangement.spacedBy(4.dp)) {
                    card.author?.let {
                        Row(Modifier, Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                            card.authorIcon?.let { icon -> RemotePicture(icon, null, Modifier.size(22.dp).clip(CircleShape)) }
                            Text(it, style = MaterialTheme.typography.labelLarge)
                        }
                    }
                    card.title?.let { title ->
                        val link = card.url
                        Text(
                            title,
                            if (link != null) Modifier.clickable { context.open(link) } else Modifier,
                            color = if (link != null) MaterialTheme.colorScheme.primary else LocalContentColor.current,
                            fontWeight = FontWeight.SemiBold,
                        )
                    }
                    if (card.text.isNotEmpty()) RichText(card.text)
                }
                card.thumbnail?.let { PictureTile(it, Modifier.size(it.width.dp, it.height.dp), view) }
            }
            for (field in card.fields) {
                Text(field.name, style = MaterialTheme.typography.labelLarge)
                RichText(field.text)
            }
            card.picture?.let { PictureTile(it, Modifier.size(it.width.dp, it.height.dp), view) }
            listOfNotNull(card.footer, card.millis?.let(::dayAndClock)).takeIf { it.isNotEmpty() }?.let { Text(it.joinToString(" • "), style = small, color = dim) }
        }
    }
}

/** One picture over everything: pinch to zoom, tap to close. */
@Composable
fun Viewer(picture: Picture, calls: CallModel, close: () -> Unit) {
    if (picture.web != null) return WebVideoScreen(picture, picture.web, calls, close)
    if (picture.play != null) return VideoScreen(picture, picture.play, calls, picture.savable(), close)
    BackHandler(onBack = close)
    val arrive = remember { Animatable(0f) }
    LaunchedEffect(Unit) { arrive.animateTo(1f, Motion.quick()) }
    var zoom by remember { mutableFloatStateOf(1f) }
    var moved by remember { mutableStateOf(Offset.Zero) }
    val pinch = rememberTransformableState { by, pan, _ ->
        zoom = (zoom * by).coerceIn(1f, 6f)
        moved = if (zoom == 1f) Offset.Zero else moved + pan
    }
    Box(
        Modifier.fillMaxSize().graphicsLayer { alpha = arrive.value.coerceIn(0f, 1f) }.background(Color.Black.copy(alpha = 0.94f))
            .pointerInput(Unit) {
                detectTapGestures(
                    onDoubleTap = {
                        zoom = if (zoom > 1f) 1f else 2.5f
                        moved = Offset.Zero
                    },
                    onTap = { close() },
                )
            }
            .transformable(pinch),
        Alignment.Center,
    ) {
        val shape = Modifier.fillMaxSize().graphicsLayer {
            val size = zoom * (0.9f + 0.1f * arrive.value)
            scaleX = size
            scaleY = size
            translationX = moved.x
            translationY = moved.y
        }
        // A GIF opened on purpose plays even when animations are off.
        if (picture.clip != null) {
            RemotePicture(picture.url, picture.alt, shape, ContentScale.Fit)
            Box(shape, Alignment.Center) { Clip(picture.clip, Modifier.aspectRatio(picture.width.toFloat() / picture.height)) }
        } else RemotePicture(picture.url, picture.moving ?: picture.full, picture.alt, shape, ContentScale.Fit, still = false, loading = 40.dp)
        Row(Modifier.align(Alignment.TopEnd).statusBarsPadding().padding(4.dp)) { SaveButtons(picture.savable()) }
    }
}

private val shortTime = DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT)

private val hours12 = DateTimeFormatter.ofPattern("h:mm a")
private val hours24 = DateTimeFormatter.ofPattern("HH:mm")

fun clock(millis: Long): String = when (Prefs.clock) {
    Prefs.Clock.SYSTEM -> shortTime
    Prefs.Clock.HOURS_12 -> hours12
    Prefs.Clock.HOURS_24 -> hours24
}.format(Instant.ofEpochMilli(millis).atZone(ZoneId.systemDefault()))
