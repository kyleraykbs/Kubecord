package io.github.kyleraykbs.kubecord

import android.content.ClipData
import android.content.Intent
import android.text.format.Formatter
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.interaction.MutableInteractionSource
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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.net.toUri
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch

private val AVATAR = 40.dp
private val SIDE = 12.dp
private val GAP = 12.dp

@Composable
fun ChatScreen(model: AppModel) {
    var viewing by remember { mutableStateOf<Picture?>(null) }
    var chosen by remember { mutableStateOf<MessageRow?>(null) }
    val chat = model.chat
    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize().imePadding()) {
            Header(model)
            CallBar(model.calls)
            BoxWithConstraints(Modifier.weight(1f).fillMaxWidth()) {
                val width = (maxWidth - SIDE * 2 - AVATAR - GAP).value.toInt()
                val scale = LocalDensity.current.density
                LaunchedEffect(width, scale) { model.setChatSize(width, scale) }
                when {
                    chat == null || !chat.loaded -> Box(Modifier.fillMaxSize(), Alignment.Center) { CircularProgressIndicator() }
                    chat.messages.isEmpty() -> Box(Modifier.fillMaxSize(), Alignment.Center) {
                        Text("No messages yet", color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    // A list of its own for each channel, so it opens at the newest.
                    else -> key(chat.id) { Messages(model, chat, { viewing = it }, { chosen = it }) }
                }
            }
            Composer(model, chat)
        }
        viewing?.let { Viewer(it, model.calls) { viewing = null } }
    }
    chosen?.let { MessageMenu(model, it) { chosen = null } }
}

@Composable
private fun Header(model: AppModel) {
    val chat = model.chat
    Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
        Row(
            Modifier.fillMaxWidth().statusBarsPadding().height(56.dp).padding(end = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton({ model.showChat(false) }) { Icon(painterResource(R.drawable.back), "Back") }
            Column(Modifier.weight(1f)) {
                Text(
                    if (chat == null || chat.private) chat?.title.orEmpty() else "#${chat.title}",
                    style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
                chat?.topic?.let {
                    Text(
                        it, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            if (chat?.private == true) CallButton(model.calls, chat.id)
            // Who is here: one person's profile, or the member list.
            val person = model.dms.firstOrNull { it.id == chat?.id }?.user
            if (person != null) IconButton({ model.people.openProfile(person, null) }) {
                Icon(painterResource(R.drawable.person), "Profile")
            } else if (chat != null) IconButton({ model.people.open(Page.MemberList(chat.id)) }) {
                Icon(painterResource(R.drawable.people), "Members")
            }
        }
    }
}

@Composable
private fun Messages(model: AppModel, chat: Chat, view: (Picture) -> Unit, choose: (MessageRow) -> Unit) {
    val list = rememberLazyListState()
    val scope = rememberCoroutineScope()
    // Newest first, from the bottom up.
    val rows = remember(chat.messages) { chat.messages.asReversed().distinctBy { it.key } }
    val atBottom by remember { derivedStateOf { list.firstVisibleItemIndex == 0 && list.firstVisibleItemScrollOffset < 120 } }

    // A new message moves into view if the newest was in view or it is ours.
    var newest by remember { mutableStateOf(rows.firstOrNull()?.key) }
    val first = rows.firstOrNull()
    LaunchedEffect(first?.key) {
        if (first == null || first.key == newest) return@LaunchedEffect
        newest = first.key
        if (list.firstVisibleItemIndex <= 1 || (first.mine && first.sent == "sending")) list.animateScrollToItem(0)
    }
    LaunchedEffect(atBottom, model.chatShown) { model.reading(atBottom) }
    LoadOlder(list, chat, model::loadOlder)

    Box(Modifier.fillMaxSize()) {
        LazyColumn(
            Modifier.fillMaxSize(), list, PaddingValues(vertical = 8.dp), reverseLayout = true,
        ) {
            itemsIndexed(rows, { _, row -> row.key }, { _, row -> if (row.system == null) 0 else 1 }) { index, row ->
                val above = rows.getOrNull(index + 1)
                val day = dayOf(row.millis)
                val newDay = above == null && chat.reachedTop || above != null && dayOf(above.millis) != day
                Column(Modifier.animateItem(fadeInSpec = Motion.quick(), placementSpec = Motion.quick(), fadeOutSpec = Motion.quick())) {
                    if (newDay) DayLine(day)
                    Message(row, row.continued && !newDay, view, { row.user?.let { model.people.openProfile(it, if (chat.private) null else model.server?.id) } }, { if (chat.canReact || it.mine) model.react(row, it.key, !it.mine, inline = true) }) { choose(row) }
                }
            }
            if (chat.loading) item("loading") {
                Box(Modifier.fillMaxWidth().padding(16.dp), Alignment.Center) { CircularProgressIndicator(Modifier.size(28.dp)) }
            }
        }
        AnimatedVisibility(
            !atBottom && list.firstVisibleItemIndex > 3,
            Modifier.align(Alignment.BottomEnd).padding(12.dp),
            scaleIn(Motion.bouncy()) + fadeIn(), scaleOut(Motion.quick()) + fadeOut(),
        ) {
            Surface(
                Modifier.size(44.dp).pressable(sink = 0.88f) {
                    scope.launch {
                        // From far up, only the last stretch is animated.
                        if (list.firstVisibleItemIndex > 20) list.scrollToItem(20)
                        list.animateScrollToItem(0)
                    }
                },
                CircleShape, MaterialTheme.colorScheme.secondaryContainer, shadowElevation = 4.dp,
            ) { Icon(painterResource(R.drawable.down), "Newest Messages", Modifier.padding(11.dp)) }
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
private fun DayLine(day: LocalDate) {
    val today = LocalDate.now()
    Row(
        Modifier.fillMaxWidth().padding(horizontal = SIDE, vertical = 14.dp),
        Arrangement.spacedBy(10.dp), Alignment.CenterVertically,
    ) {
        HorizontalDivider(Modifier.weight(1f))
        Text(
            when (day) {
                today -> "Today"
                today.minusDays(1) -> "Yesterday"
                else -> longDay.format(day)
            },
            style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        HorizontalDivider(Modifier.weight(1f))
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Message(
    row: MessageRow, continued: Boolean, view: (Picture) -> Unit, person: () -> Unit, react: (ReactionChip) -> Unit, choose: () -> Unit,
) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    if (row.system != null) {
        Text(
            "${row.system}  ${clock(row.millis)}",
            Modifier.fillMaxWidth().padding(start = SIDE + AVATAR + GAP, end = SIDE, top = 8.dp, bottom = 4.dp),
            style = MaterialTheme.typography.bodyMedium, color = dim,
        )
        return
    }
    val opacity by animateFloatAsState(if (row.sent == "sending") 0.55f else 1f, label = "sent")
    val mark = if (row.mentionsMe) MaterialTheme.colorScheme.tertiaryContainer.copy(alpha = 0.45f) else Color.Transparent
    Row(
        Modifier.fillMaxWidth().padding(top = if (continued) 0.dp else 10.dp).background(mark)
            .pressable(onLongClick = choose, sink = 0.985f) {}
            .padding(horizontal = SIDE, vertical = 2.dp).alpha(opacity),
        Arrangement.spacedBy(GAP),
    ) {
        if (continued) {
            Spacer(Modifier.width(AVATAR))
        } else {
            Face(
                row.avatar, row.name,
                Modifier.padding(top = if (row.reply != null) 22.dp else 2.dp).size(AVATAR)
                    .pressable(sink = 0.9f, onClick = person).clip(CircleShape),
            )
        }
        Column(Modifier.weight(1f).animateContentSize(Motion.quick()), Arrangement.spacedBy(3.dp)) {
            row.reply?.let {
                Text(
                    if (it.name.isEmpty()) it.text else "↱ ${it.name}  ${it.text}",
                    style = MaterialTheme.typography.bodySmall, color = dim, maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
            }
            if (!continued) Row(Modifier, Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
                Text(
                    row.name, Modifier.weight(1f, fill = false).pressable(onClick = person), color = roleColor(row.color),
                    fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
                if (row.bot) Text(
                    "APP",
                    Modifier.clip(RoundedCornerShape(4.dp)).background(MaterialTheme.colorScheme.primary).padding(horizontal = 4.dp),
                    color = MaterialTheme.colorScheme.onPrimary, fontSize = 10.sp, lineHeight = 14.sp, fontWeight = FontWeight.Bold,
                )
                Text(clock(row.millis), style = MaterialTheme.typography.bodySmall, color = dim)
            }
            if (row.text.isNotEmpty()) RichText(row.text, row.jumbo, row.edited)
            if (row.unsupported) Text("This message has something the phone app cannot show yet.", color = dim)
            if (row.pictures.isNotEmpty()) Mosaic(row.pictures, row.picturesHeight, view)
            for (sticker in row.stickers) {
                if (sticker.url != null) RemotePicture(sticker.url, sticker.name, Modifier.size(150.dp), ContentScale.Fit)
                else Text("Sticker: ${sticker.name}", color = dim)
            }
            for (file in row.files) FileCard(file, view)
            for (card in row.cards) EmbedCard(card, view)
            if (row.reactions.isNotEmpty()) FlowRow(
                Modifier.padding(top = 2.dp), Arrangement.spacedBy(6.dp), Arrangement.spacedBy(6.dp),
            ) { for (reaction in row.reactions) Reaction(reaction) { react(reaction) } }
            if (row.sent == "failed") Text(
                "Not sent. Hold to try again or delete it.",
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error,
            )
        }
    }
}

@Composable
private fun Reaction(reaction: ReactionChip, toggle: () -> Unit) {
    Row(
        Modifier.pressable(sink = 0.9f, onClick = toggle).clip(CircleShape)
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
private fun Mosaic(pictures: List<Picture>, height: Int, view: (Picture) -> Unit) {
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
    Box(
        modifier.clip(RoundedCornerShape(6.dp)).background(MaterialTheme.colorScheme.surfaceContainerHigh).pressable {
            when {
                hidden -> hidden = false
                picture.video && picture.play == null -> context.open(picture.full)
                else -> view(picture)
            }
        },
        Alignment.Center,
    ) {
        if (hidden) {
            Text("Spoiler", fontWeight = FontWeight.SemiBold)
        } else {
            val moves = rememberMotionAllowed()
            val name = picture.alt ?: if (picture.video) "Video" else if (picture.clip != null || picture.moving != null) "GIF" else "Picture"
            RemotePicture(picture.url, name, Modifier.fillMaxSize(), still = !moves || picture.moving != null)
            if (moves) {
                picture.moving?.let { RemotePicture(it, null, Modifier.fillMaxSize()) }
                picture.clip?.let { Clip(it, Modifier.fillMaxSize()) }
            }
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
private fun FileCard(file: FileRow, view: (Picture) -> Unit) {
    val context = LocalContext.current
    Row(
        Modifier.widthIn(max = 360.dp).fillMaxWidth().clip(RoundedCornerShape(12.dp))
            .background(MaterialTheme.colorScheme.surfaceContainerHigh).pressable {
                if (file.plays) view(Picture(0, 0, 16, 9, "", file.url, video = true, play = file.url, alt = file.name))
                else context.open(file.url)
            }.padding(12.dp),
        Arrangement.spacedBy(10.dp), Alignment.CenterVertically,
    ) {
        Icon(painterResource(R.drawable.file), null)
        Column {
            Text(file.name, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
            Text(
                Formatter.formatShortFileSize(context, file.size),
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun EmbedCard(card: Card, view: (Picture) -> Unit) {
    val context = LocalContext.current
    val onlyPicture = card.title == null && card.text.isEmpty() && card.author == null && card.fields.isEmpty()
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
            card.author?.let { Text(it, style = MaterialTheme.typography.labelLarge) }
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
            for (field in card.fields) {
                Text(field.name, style = MaterialTheme.typography.labelLarge)
                RichText(field.text)
            }
            card.picture?.let { PictureTile(it, Modifier.size(it.width.dp, it.height.dp), view) }
            card.footer?.let { Text(it, style = small, color = dim) }
        }
    }
}

@Composable
private fun Composer(model: AppModel, chat: Chat?) {
    val channel = model.channel ?: return
    val editing = model.editing
    val text = if (editing != null) model.editText else model.drafts[channel].orEmpty()
    val uploads = if (editing != null) emptyList() else model.uploads[channel].orEmpty()
    val reply = model.replies[channel]
    val canSend = chat?.canSend != false
    Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 10.dp, vertical = 6.dp)) {
            AnimatedVisibility(model.typing.isNotEmpty(), enter = expandVertically(Motion.quick()) + fadeIn(), exit = shrinkVertically(Motion.quick()) + fadeOut()) {
                Text(
                    model.typing, Modifier.padding(horizontal = 12.dp, vertical = 2.dp),
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
            }
            AnimatedVisibility(editing != null, enter = expandVertically(Motion.quick()) + fadeIn(), exit = shrinkVertically(Motion.quick()) + fadeOut()) {
                Row(Modifier.fillMaxWidth().padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text("Editing Message", Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
                    IconButton({ model.edit(null) }) { Icon(painterResource(R.drawable.close), "Stop Editing", Modifier.size(20.dp)) }
                }
            }
            if (uploads.isNotEmpty()) UploadTray(uploads, model::detach)
            AnimatedVisibility(reply != null && editing == null, enter = expandVertically(Motion.quick()) + fadeIn(), exit = shrinkVertically(Motion.quick()) + fadeOut()) {
                Row(Modifier.fillMaxWidth().padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                    // Keeps the name while it closes.
                    var name by remember { mutableStateOf("") }
                    if (reply != null) name = reply.name
                    Text("Replying to $name", Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    IconButton({ model.reply(null) }) { Icon(painterResource(R.drawable.close), "Stop Replying", Modifier.size(20.dp)) }
                }
            }
            Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp), Alignment.Bottom) {
                if (chat?.canAttach == true && editing == null) AttachButton(model)
                BasicTextField(
                    text, model::edited,
                    Modifier.weight(1f).clip(RoundedCornerShape(24.dp)).background(MaterialTheme.colorScheme.surfaceContainerHighest)
                        .animateContentSize(Motion.quick()).padding(horizontal = 16.dp, vertical = 13.dp),
                    enabled = canSend,
                    textStyle = LocalTextStyle.current.copy(color = MaterialTheme.colorScheme.onSurface, fontSize = 16.sp),
                    cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                    keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences),
                    maxLines = 6,
                    decorationBox = { field ->
                        if (text.isEmpty()) Text(
                            if (canSend) "Message ${if (chat?.private == false) "#" else ""}${chat?.title.orEmpty()}" else "You cannot send messages here",
                            color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis,
                        )
                        field()
                    },
                )
                AnimatedVisibility((text.isNotBlank() || uploads.isNotEmpty()) && canSend, enter = scaleIn(Motion.bouncy()) + fadeIn(), exit = scaleOut(Motion.quick()) + fadeOut()) {
                    Box(
                        Modifier.size(48.dp).pressable(sink = 0.85f, onClick = model::send).clip(CircleShape)
                            .background(MaterialTheme.colorScheme.primary),
                        Alignment.Center,
                    ) { Icon(painterResource(R.drawable.send), "Send", Modifier.size(22.dp), MaterialTheme.colorScheme.onPrimary) }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun MessageMenu(model: AppModel, row: MessageRow, close: () -> Unit) {
    var choosing by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf(false) }
    val react = { emoji: String ->
        // A second time takes it off, as tapping it under the message does.
        val mine = row.reactions.any { it.mine && it.key == emoji }
        model.react(row, emoji, !mine, inline = false)
    }
    if (choosing) return EmojiSheet(model, react, close)
    if (deleting) return AlertDialog(
        close,
        confirmButton = {
            TextButton({
                model.delete(row)
                close()
            }) { Text("Delete", color = MaterialTheme.colorScheme.error) }
        },
        dismissButton = { TextButton(close) { Text("Cancel") } },
        title = { Text("Delete Message?") },
        text = { Text("This cannot be undone.") },
    )
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    @Composable
    fun Choice(text: String, color: Color = LocalContentColor.current, act: () -> Unit) {
        Text(
            text,
            Modifier.fillMaxWidth().pressable {
                act()
                close()
            }.padding(horizontal = 24.dp, vertical = 15.dp),
            color = color,
        )
    }
    ModalBottomSheet(close) {
        Column(Modifier.padding(bottom = 16.dp)) {
            if (row.sent == "failed") {
                Choice("Try Again") { model.retry(row) }
                Choice("Delete", MaterialTheme.colorScheme.error) { model.discard(row) }
            }
            val chat = model.chat
            val here = row.sent == "sent"
            if (here && chat?.canReact == true) QuickReactions({
                react(it)
                close()
            }) { choosing = true }
            if (here && chat?.canSend == true) Choice("Reply") { model.reply(row) }
            if (here && !row.raw.isNullOrEmpty()) Choice("Edit") { model.edit(row) }
            val text = plainText(row.text)
            if (text.isNotBlank()) Choice("Copy Text") {
                scope.launch { clipboard.setClipEntry(ClipEntry(ClipData.newPlainText("Message", text))) }
            }
            if (here && (row.mine || chat?.canManage == true)) Text(
                "Delete", Modifier.fillMaxWidth().pressable { deleting = true }.padding(horizontal = 24.dp, vertical = 15.dp),
                color = MaterialTheme.colorScheme.error,
            )
        }
    }
}

/** One picture over everything: pinch to zoom, tap to close. */
@Composable
fun Viewer(picture: Picture, calls: CallModel, close: () -> Unit) {
    if (picture.play != null) return VideoScreen(picture, picture.play, calls, close)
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
        // The tile's copy until the whole picture is in.
        RemotePicture(picture.url, picture.alt, shape, ContentScale.Fit)
        // A GIF opened on purpose plays even when animations are off.
        if (picture.clip != null) Box(shape, Alignment.Center) {
            Clip(picture.clip, Modifier.aspectRatio(picture.width.toFloat() / picture.height))
        } else RemotePicture(picture.moving ?: picture.full, picture.alt, shape, ContentScale.Fit, still = false)
    }
}

private val shortTime = DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT)

fun clock(millis: Long): String = shortTime.format(Instant.ofEpochMilli(millis).atZone(ZoneId.systemDefault()))
