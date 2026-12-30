package io.github.kyleraykbs.kubecord

import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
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
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.launch

/** Servers and channels, with the chat sliding over them. */
@Composable
fun HomeScreen(model: AppModel) = CompositionLocalProvider(LocalModel provides model) { Home(model) }

@Composable
private fun Home(model: AppModel) {
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val width = constraints.maxWidth.toFloat()
        // How far the chat is out of view: 0 open, 1 closed.
        val away = remember { Animatable(if (model.chatShown) 0f else 1f) }
        val scope = rememberCoroutineScope()
        val focus = LocalFocusManager.current
        LaunchedEffect(model.chatShown) {
            if (!model.chatShown) focus.clearFocus()
            away.animateTo(if (model.chatShown) 0f else 1f, Motion.quick())
        }
        val settle = { velocity: Float ->
            val open = if (kotlin.math.abs(velocity) > 900f) velocity < 0 else away.value < 0.5f
            model.showChat(open)
            scope.launch { away.animateTo(if (model.chatShown) 0f else 1f, Motion.quick(), velocity / width) }
            Unit
        }
        val drag = rememberDraggableState { moved ->
            scope.launch { away.snapTo((away.value + moved / width).coerceIn(0f, 1f)) }
        }
        val sideways = Modifier.draggable(
            drag, Orientation.Horizontal,
            // Not with a picture or video over it: it would go on out of sight.
            enabled = model.channel != null && model.viewing == null, onDragStopped = { settle(it) },
        )

        Row(
            Modifier.fillMaxSize().then(sideways).sides().graphicsLayer {
                // The list follows a little behind the chat.
                translationX = -(1f - away.value) * width * 0.18f
                alpha = 0.35f + 0.65f * away.value
            },
        ) {
            Rail(model)
            Column(Modifier.weight(1f).fillMaxHeight()) {
                Box(Modifier.weight(1f)) {
                    AnimatedContent(
                        model.server?.id to model.forum,
                        transitionSpec = {
                            (fadeIn() + slideInVertically(Motion.quick()) { it / 24 }) togetherWith fadeOut()
                        },
                        label = "list",
                    ) { (server, forum) ->
                        when {
                            server == null -> DmList(model)
                            forum != null -> ForumList(model, forum) { title, end -> ListTitle(model, title, end = end) }
                            else -> ChannelList(model)
                        }
                    }
                }
                CallBar(model.calls)
                Me(model)
            }
        }

        if (model.channel != null) {
            PredictiveBackHandler(model.chatShown) { progress ->
                try {
                    progress.collect { away.snapTo(it.progress * 0.3f) }
                    model.showChat(false)
                } catch (cancelled: CancellationException) {
                    scope.launch { away.animateTo(0f, Motion.quick()) }
                    throw cancelled
                }
            }
            Surface(
                Modifier.fillMaxSize().graphicsLayer {
                    translationX = away.value * width
                    shadowElevation = 12.dp.toPx() * (1f - away.value).coerceIn(0f, 1f)
                }.then(sideways),
            ) { ChatScreen(model) }
        }
        PeopleOverlays(model)
        // Files are also picked in a sheet: it is asked over that.
        model.tooLarge.firstOrNull()?.let { TooLargeDialog(model, it) }
        model.received?.let { ReceivedSheet(model, it) { model.receive(null) } }
    }
}

private val bars @Composable get() = WindowInsets.systemBars.asPaddingValues()

@Composable
private fun Rail(model: AppModel) {
    val open = remember { mutableStateMapOf<String, Boolean>() }
    val scope = rememberCoroutineScope()
    val list = rememberLazyListState()
    val moves = { key: String -> key != "dms" && key != "add" }
    val (dragging, drag) = rememberDragging(
        list, moves, takes = { _, on -> moves(on) },
        hold = { key ->
            if (key.startsWith("folder-")) model.people.show(Sheet.Admin(place("folder", "folder" to key.removePrefix("folder-"))))
            else if (moves(key)) model.people.show(Sheet.OfServer(key))
        },
    ) { held, on, fraction ->
        scope.launch {
            // Two servers made a folder: it opens.
            model.people.moveServer(held, on, fraction, open[on.removePrefix("folder-")] == true)?.let { open[it] = true }
        }
    }
    val mark = MaterialTheme.colorScheme.primary
    // Beside those in a folder, not into them.
    val line: LazyItemScope.(String, Boolean) -> Modifier = { key, inside ->
        dragged(dragging, key, mark) { !inside && it in INTO && dragging.held?.startsWith("folder-") == false }
    }
    LazyColumn(
        drag.width(72.dp).fillMaxHeight().background(MaterialTheme.colorScheme.surfaceContainerLowest),
        state = list,
        contentPadding = PaddingValues(top = bars.calculateTopPadding() + 8.dp, bottom = bars.calculateBottomPadding() + 8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        item("dms") {
            RailSlot(
                "Direct Messages",
                selected = model.server == null,
                unread = model.dms.any { it.unread },
                mentions = model.dms.sumOf { it.mentions },
                click = model::showDms,
            ) { Icon(painterResource(R.drawable.messages), null) }
        }
        for (entry in model.servers) {
            val folder = entry.folder
            if (folder == null) {
                items(entry.servers, { it.id }) { ServerSlot(model, it, line(it.id, false)) }
                continue
            }
            item("folder-$folder") {
                RailSlot(
                    "${entry.name ?: "Folder"}, folder, ${if (open[folder] == true) "open" else "closed"}",
                    selected = open[folder] != true && entry.servers.any { it.id == model.server?.id },
                    unread = entry.servers.any { it.unread },
                    mentions = entry.servers.sumOf { it.mentions },
                    click = { open[folder] = open[folder] != true },
                    modifier = line("folder-$folder", false)
                        .held { model.people.show(Sheet.Admin(place("folder", "folder" to folder))) },
                ) { FolderFace(entry, open[folder] == true) }
            }
            if (open[folder] == true) {
                items(entry.servers, { it.id }) { ServerSlot(model, it, line(it.id, true)) }
            }
        }
        item("add") {
            RailSlot("Add a Server", false, false, 0, { model.people.show(Sheet.AddServer) }, Modifier.animateItem()) {
                Icon(painterResource(R.drawable.add), null)
            }
        }
    }
}

@Composable
private fun ServerSlot(model: AppModel, server: Server, modifier: Modifier) {
    RailSlot(
        server.name, model.server?.id == server.id, server.unread, server.mentions, { model.showServer(server) },
        modifier.held { model.people.show(Sheet.OfServer(server.id)) },
    ) { Face(server.icon, server.name, Modifier.fillMaxSize()) }
}

/** Where on a server another one joins it in a folder: as in `server_order.rs`. */
private val INTO = 0.25f..0.75f

/** The list notices the hold itself; this tells TalkBack of it. */
private fun Modifier.held(open: () -> Unit) = semantics {
    onLongClick {
        open()
        true
    }
}

/** Four small icons, or the folder's colour while it is open. */
@Composable
private fun FolderFace(folder: RailItem, open: Boolean) {
    val tint = folder.color?.let { Color(0xFF000000 or it.toLong()) } ?: MaterialTheme.colorScheme.primary
    Box(Modifier.fillMaxSize().background(tint.copy(alpha = 0.28f)), Alignment.Center) {
        if (open) {
            Icon(painterResource(R.drawable.chevron), folder.name ?: "Folder", Modifier.size(28.dp).rotate(180f), tint)
        } else {
            val name = folder.name ?: "Folder"
            Column(Modifier.semantics { contentDescription = name }.padding(7.dp), Arrangement.spacedBy(3.dp)) {
                for (row in folder.servers.take(4).chunked(2)) {
                    Row(horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                        for (server in row) Face(server.icon, server.name, Modifier.size(15.dp).clip(CircleShape), 8)
                    }
                }
            }
        }
    }
}

/** An icon in the rail: rounder when idle, with a bar growing from its dot. */
@Composable
private fun RailSlot(
    /** Read out: the icon alone says nothing. */
    name: String,
    selected: Boolean,
    unread: Boolean,
    mentions: Int,
    click: () -> Unit,
    modifier: Modifier = Modifier,
    face: @Composable () -> Unit,
) {
    val corner by animateDpAsState(if (selected) 15.dp else 24.dp, Motion.bouncy(), label = "corner")
    val bar by animateDpAsState(if (selected) 36.dp else if (unread) 8.dp else 0.dp, Motion.bouncy(), label = "bar")
    val told = when {
        mentions > 0 -> "$name, $mentions ${if (mentions == 1) "mention" else "mentions"}"
        unread -> "$name, unread"
        else -> name
    }
    Box(modifier.fillMaxWidth().height(48.dp)) {
        Box(
            Modifier.align(Alignment.CenterStart).width(4.dp).height(bar.coerceAtLeast(0.dp))
                .clip(RoundedCornerShape(topEnd = 4.dp, bottomEnd = 4.dp))
                .background(MaterialTheme.colorScheme.onSurface),
        )
        Box(
            Modifier.align(Alignment.Center).size(48.dp).semantics {
                contentDescription = told
                this.selected = selected
            }.pressable(sink = 0.88f, onClick = click)
                .clip(RoundedCornerShape(corner.coerceAtLeast(0.dp)))
                .background(MaterialTheme.colorScheme.surfaceContainerHigh),
            Alignment.Center,
        ) { Box(Modifier.fillMaxSize().clearAndSetSemantics {}, Alignment.Center) { face() } }
        Badge(mentions, Modifier.align(Alignment.BottomEnd).padding(end = 8.dp).clearAndSetSemantics {})
    }
}

@Composable
fun Badge(count: Int, modifier: Modifier = Modifier) {
    AnimatedVisibility(count > 0, modifier, scaleIn(Motion.bouncy()), scaleOut(Motion.quick())) {
        // Keeps its number while it shrinks away.
        var shown by remember { mutableStateOf(count) }
        if (count > 0) shown = count
        Box(
            Modifier.clip(CircleShape).background(MaterialTheme.colorScheme.error).padding(horizontal = 6.dp, vertical = 1.dp),
            Alignment.Center,
        ) {
            Text(
                if (shown > 99) "99+" else "$shown",
                color = MaterialTheme.colorScheme.onError, fontSize = 11.sp, lineHeight = 15.sp, fontWeight = FontWeight.Bold,
            )
        }
    }
}

/** An icon, or the name's first letters until (or unless) there is one. */
@Composable
fun Face(url: String?, name: String, modifier: Modifier = Modifier, letters: Int = 14) {
    // Not under it: they would show through where it is transparent.
    var arrived by remember(url) { mutableStateOf(url != null && Media.ready(url) != null) }
    Box(modifier.background(MaterialTheme.colorScheme.secondaryContainer), Alignment.Center) {
        // Its name is beside it, or said for it.
        if (!arrived) Text(
            name.split(' ').filter { it.isNotEmpty() }.take(2).joinToString("") { it.take(1) },
            Modifier.clearAndSetSemantics {},
            color = MaterialTheme.colorScheme.onSecondaryContainer, fontSize = letters.sp, lineHeight = letters.sp, maxLines = 1,
        )
        if (url != null) RemotePicture(url, null, Modifier.fillMaxSize()) { arrived = true }
    }
}

@Composable
private fun ListTitle(model: AppModel, text: String, click: (() -> Unit)? = null, end: @Composable () -> Unit = {}) {
    Row(
        Modifier.fillMaxWidth().padding(start = 8.dp, end = 4.dp, top = bars.calculateTopPadding() + 6.dp, bottom = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.weight(1f).then(if (click == null) Modifier else Modifier.pressable(sink = 0.97f, onClick = click))
                .clip(RoundedCornerShape(12.dp)).padding(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text, Modifier.weight(1f, fill = false), style = MaterialTheme.typography.titleLarge,
                maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            if (click != null) Icon(painterResource(R.drawable.chevron), "Server Menu", Modifier.size(20.dp))
        }
        IconButton({ model.people.open(Page.Inbox) }) { Icon(painterResource(R.drawable.inbox), "Inbox") }
        end()
    }
}

/** A list keeps the row it shows first in its place, so that what comes above
 * it is out of sight. One that is at its top stays there instead, whatever
 * is [first] now; one scrolled down is left alone. */
@Composable
private fun StayAtTop(list: LazyListState, first: String) {
    val before = remember { arrayOf(first) }
    // Before the rows are laid out, so that it never shows the other place.
    SideEffect {
        if (first == before[0]) return@SideEffect
        before[0] = first
        if (list.firstVisibleItemIndex == 0) list.requestScrollToItem(0)
    }
}

@Composable
private fun DmList(model: AppModel) {
    Column {
        ListTitle(model, "Messages") {
            IconButton({ model.people.open(Page.Pick()) }) { Icon(painterResource(R.drawable.add), "New Message") }
        }
        SetupCard()
        val friends = model.people.friends
        Shortcut(R.drawable.people, "Friends", friends?.incoming?.size ?: 0) { model.people.open(Page.FriendList) }
        if ((friends?.requests ?: 0) > 0) {
            Shortcut(R.drawable.mail, "Message Requests", friends!!.requests) { model.people.open(Page.Requests) }
        }
        if (model.dms.isEmpty()) return@Column Waiting(model, "No conversations yet")
        val list = rememberLazyListState()
        StayAtTop(list, model.dms.first().id)
        val pinned = { id: String -> model.dms.any { it.id == id && it.pinned } }
        val (dragging, drag) = rememberDragging(
            list, pinned, takes = { _, on -> pinned(on) },
            hold = { id -> model.dms.firstOrNull { it.id == id }?.let { model.people.show(Sheet.OfDm(it)) } },
        ) { held, on, fraction -> model.people.movePin(held, on, after = fraction >= 0.5f) }
        val mark = MaterialTheme.colorScheme.primary
        LazyColumn(drag, list, PaddingValues(horizontal = 8.dp)) {
            items(model.dms, { it.id }) { dm ->
                ListRow(
                    dm.id == model.channel, { model.openChannel(dm.id) }, 
                    dragged(dragging, dm.id, mark).held { model.people.show(Sheet.OfDm(dm)) }
                        .alpha(if (dm.muted) 0.5f else 1f),
                    56,
                ) {
                    Box {
                        WornFace(dm.avatar, dm.name, dm.looks, Modifier.size(40.dp))
                        dm.status?.let { StatusDot(it, Modifier.align(Alignment.BottomEnd)) }
                    }
                    Column(Modifier.weight(1f)) {
                        Row(Modifier, Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
                            PersonName(
                                dm.name, dm.looks, Modifier.weight(1f, fill = false),
                                if (dm.unread) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant,
                                if (dm.unread) FontWeight.SemiBold else FontWeight.Normal,
                            )
                            ServerTag(dm.looks)
                        }
                        dm.line?.takeUnless { it.empty }?.let { StatusLine(it) }
                        dm.people?.let {
                            Text(
                                "$it members", style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                    if (dm.pinned) Icon(
                        painterResource(R.drawable.pin), "Pinned", Modifier.size(16.dp), MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    if (dm.id in model.calls.dmCalls) CallMark()
                    Badge(dm.mentions)
                }
            }
        }
    }
}

@Composable
private fun Shortcut(icon: Int, text: String, count: Int, click: () -> Unit) {
    ListRow(false, click, Modifier.padding(horizontal = 8.dp), 48) {
        Icon(painterResource(icon), null, Modifier.padding(horizontal = 8.dp).size(24.dp), MaterialTheme.colorScheme.onSurfaceVariant)
        RowName(text, count > 0, Modifier.weight(1f))
        Badge(count)
    }
}

@Composable
private fun ChannelList(model: AppModel) {
    val closed = remember { mutableStateMapOf<String, Boolean>() }
    Column {
        ListTitle(model, model.server?.name.orEmpty(), { model.server?.let { model.people.show(Sheet.OfServer(it.id)) } })
        if (model.channels.isEmpty()) return@Column Waiting(model, "No channels to show")
        LazyColumn(contentPadding = PaddingValues(start = 8.dp, end = 8.dp, bottom = 12.dp)) {
            for (section in model.channels) {
                val shut = section.id != null && closed[section.id] == true
                if (section.name != null) item("section-${section.id}") {
                    val turn by animateFloatAsState(if (shut) -90f else 0f, Motion.bouncy(), label = "chevron")
                    Row(
                        Modifier.animateItem().fillMaxWidth().padding(top = 12.dp).clip(RoundedCornerShape(8.dp))
                            .pressable(onLongClick = { section.id?.let { model.people.show(Sheet.OfChannel(it)) } }) {
                                section.id?.let { closed[it] = !shut }
                            }.padding(8.dp, 6.dp),
                        Arrangement.spacedBy(4.dp), Alignment.CenterVertically,
                    ) {
                        Icon(
                            painterResource(R.drawable.chevron), null, Modifier.size(16.dp).rotate(turn),
                            MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Text(
                            section.name, style = MaterialTheme.typography.labelLarge,
                            color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                // A closed category still shows what is unread or open.
                items(section.channels.filter { !shut || it.unread || it.id == model.channel }, { it.id }) { channel ->
                    val voice = channel.kind == "voice"
                    ListRow(
                        channel.id == model.channel,
                        {
                            when {
                                channel.hidden -> model.people.open(Page.Admin(place("hidden", "channel" to channel.id)))
                                voice -> model.calls.look(channel.id)
                                channel.kind == "forum" -> model.showForum(channel.id)
                                else -> model.openChannel(channel.id)
                            }
                        },
                        Modifier.animateItem().alpha(if (!(channel.opens || voice) || channel.muted || channel.hidden) 0.5f else 1f),
                        44, channel.opens || voice || channel.hidden,
                        hold = { model.people.show(Sheet.OfChannel(channel.id)) },
                    ) {
                        if (channel.kind == "thread") Spacer(Modifier.width(12.dp))
                        Icon(
                            painterResource(
                                when (channel.kind) {
                                    "voice", "stage" -> R.drawable.voice_channel
                                    "forum" -> R.drawable.forum_channel
                                    "thread" -> R.drawable.thread_channel
                                    "announcement" -> R.drawable.announcement_channel
                                    else -> R.drawable.text_channel
                                },
                            ),
                            null, Modifier.size(20.dp), MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        RowName(channel.name, channel.unread, Modifier.weight(1f))
                        if (channel.hidden) Icon(
                            painterResource(R.drawable.lock), "Hidden", Modifier.size(16.dp), MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        if (voice) VoiceFaces(model.calls, channel.id)
                        Badge(channel.mentions)
                    }
                }
            }
        }
    }
}

@Composable
private fun ListRow(
    selected: Boolean,
    click: () -> Unit,
    modifier: Modifier,
    height: Int,
    enabled: Boolean = true,
    hold: (() -> Unit)? = null,
    content: @Composable androidx.compose.foundation.layout.RowScope.() -> Unit,
) {
    val fill by animateColorAsState(
        if (selected) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.secondaryContainer.copy(alpha = 0f),
        label = "row",
    )
    Row(
        modifier.fillMaxWidth().height(height.dp).pressable(enabled, hold, 0.97f, click)
            .clip(RoundedCornerShape(12.dp)).background(fill).padding(horizontal = 8.dp),
        Arrangement.spacedBy(10.dp), Alignment.CenterVertically, content,
    )
}

@Composable
private fun RowName(name: String, unread: Boolean, modifier: Modifier = Modifier) {
    Text(
        name, modifier,
        color = if (unread) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant,
        fontWeight = if (unread) FontWeight.SemiBold else FontWeight.Normal,
        maxLines = 1, overflow = TextOverflow.Ellipsis,
    )
}

private val PRESENT = listOf("online", "online-mobile", "idle", "dnd")

/** Someone's status as a dot with a rim of what is [behind] it, on a face or
 * beside a name. Those [offline] have none, unless asked for. */
@Composable
fun StatusDot(status: String, modifier: Modifier, behind: Color = MaterialTheme.colorScheme.surface, offline: Boolean = false) {
    val color = when (status) {
        "online", "online-mobile" -> Color(0xFF3BA55D)
        "idle" -> Color(0xFFF0B232)
        "dnd" -> Color(0xFFED4245)
        else -> if (offline) MaterialTheme.colorScheme.outline else return
    }
    val said = modifier.semantics { contentDescription = statusName(status) }
    // Only on their phone: a small phone, as in Discord.
    if (status == "online-mobile") {
        val edge = RoundedCornerShape(4.dp)
        Box(said.size(13.dp, 18.dp).clip(edge).background(behind).padding(2.dp)) {
            Box(Modifier.fillMaxSize().clip(RoundedCornerShape(2.5.dp)).background(color).padding(1.5.dp, 2.dp, 1.5.dp, 3.5.dp)) {
                Box(Modifier.fillMaxSize().background(behind))
            }
        }
        return
    }
    Box(said.size(14.dp).clip(CircleShape).background(behind).padding(2.5.dp)) {
        // A ring, not a dot, for someone who is not there.
        val away = status !in PRESENT
        Box(Modifier.fillMaxSize().clip(CircleShape).background(color).padding(if (away) 2.dp else 0.dp)) {
            if (away) Box(Modifier.fillMaxSize().clip(CircleShape).background(behind))
        }
    }
}

@Composable
private fun Waiting(model: AppModel, empty: String) {
    Box(Modifier.fillMaxSize(), Alignment.Center) {
        if (model.session.ready) {
            Text(empty, color = MaterialTheme.colorScheme.onSurfaceVariant)
        } else {
            CircularProgressIndicator()
        }
    }
}

/** The account, how its connection is doing, and the way out. */
@Composable
private fun Me(model: AppModel) {
    val session = model.session
    Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
        Row(
            Modifier.fillMaxWidth().padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 6.dp + bars.calculateBottomPadding()),
            Arrangement.spacedBy(10.dp), Alignment.CenterVertically,
        ) {
            val you = { model.people.show(Sheet.You) }
            Box(Modifier.pressable(sink = 0.9f, onClick = you)) {
                Face(session.avatar, session.name.orEmpty(), Modifier.size(36.dp).clip(CircleShape))
                StatusDot(session.status, Modifier.align(Alignment.BottomEnd))
            }
            Column(Modifier.weight(1f).pressable(sink = 0.97f, onClick = you)) {
                Text(session.name.orEmpty(), maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = FontWeight.Medium)
                if (session.ready) session.line?.takeUnless { it.empty }?.let { StatusLine(it) }
                AnimatedVisibility(!session.ready, enter = expandVertically() + fadeIn(), exit = shrinkVertically() + fadeOut()) {
                    Text(
                        session.connection, style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            IconButton({ model.showSettings(true) }) { Icon(painterResource(R.drawable.settings), "Settings") }
        }
    }
}
