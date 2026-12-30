package io.github.kyleraykbs.kubecord

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.text.NumberFormat
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter

private val dayAndTime = DateTimeFormatter.ofLocalizedDate(java.time.format.FormatStyle.MEDIUM)

/** The day, and the time as Settings has it. */
fun dayAndClock(millis: Long): String =
    "${dayAndTime.format(Instant.ofEpochMilli(millis).atZone(ZoneId.systemDefault()))} ${clock(millis)}"

/** What a message's links lead to: other messages, servers, and media that
 * no embed shows. Each is looked up once it is on screen. */
@Composable
fun MessageCards(row: MessageRow, view: (Picture) -> Unit) {
    for (link in row.linked) LinkedCard(link)
    for (code in row.invites) InviteCard(row, code)
    for (media in row.media) LinkedMedia(media, view)
    row.game?.let { GameCard(it) }
}

@Composable
private fun CardBox(open: (() -> Unit)? = null, content: @Composable ColumnScope.() -> Unit) = Column(
    Modifier.widthIn(max = 360.dp).fillMaxWidth().then(if (open != null) Modifier.pressable(onClick = open) else Modifier)
        .clip(RoundedCornerShape(12.dp)).background(MaterialTheme.colorScheme.surfaceContainerHigh).padding(12.dp),
    Arrangement.spacedBy(6.dp), content = content,
)

@Composable
private fun LinkedCard(link: Link) {
    val model = LocalModel.current ?: return
    val density = LocalDensity.current.density
    val export = LocalExport.current != null
    var looked by remember(link) { mutableStateOf(false) }
    Awaited(looked)
    val found by produceState<LinkedMessage?>(null, link) {
        value = model.talk.linked(link, 320, density, known = export)
        looked = true
    }
    // Gone, or not ours to read: the link alone, as on the desktop.
    val shown = found ?: return
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    CardBox({ model.goTo(shown.channel, shown.message) }) {
        Row(Modifier, Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
            Face(shown.avatar, shown.name, Modifier.size(22.dp).clip(CircleShape), 9)
            Text(
                shown.name, Modifier.weight(1f, fill = false), color = roleColor(shown.color),
                fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            Text(dayAndClock(shown.millis), style = MaterialTheme.typography.bodySmall, color = dim, maxLines = 1)
        }
        Row(Modifier, Arrangement.spacedBy(10.dp)) {
            Box(Modifier.weight(1f)) {
                if (shown.text.isNotEmpty()) RichText(shown.text) else shown.instead?.let { Text(it, color = dim) }
            }
            shown.picture?.let {
                RemotePicture(it.url, it.alt, Modifier.size(minOf(it.width, 88).dp, minOf(it.height, 88).dp).clip(RoundedCornerShape(8.dp)))
            }
        }
        Text(shown.place, style = MaterialTheme.typography.bodySmall, color = dim, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

private val monthAndYear = DateTimeFormatter.ofPattern("MMM yyyy")

@Composable
private fun InviteCard(row: MessageRow, code: String) {
    val model = LocalModel.current ?: return
    val export = LocalExport.current != null
    val found by produceState<Result<Invitation?>?>(null, code, model.servers) { value = model.talk.invitation(code, known = export) }
    Awaited(found != null)
    val answer = found ?: return
    if (export && answer.isFailure) return
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val invite = answer.getOrNull() ?: return CardBox { Text("Invalid or expired invite", color = dim) }
    CardBox {
        Row(Modifier, Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            Face(invite.icon.orEmpty(), invite.name, Modifier.size(48.dp).clip(RoundedCornerShape(14.dp)), 16)
            Column(Modifier.weight(1f)) {
                Text(invite.name, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                val number = NumberFormat.getIntegerInstance()
                Row(Modifier, Arrangement.spacedBy(5.dp), Alignment.CenterVertically) {
                    Dot(Color(0xFF23A55A))
                    Text("${number.format(invite.online)} Online", style = MaterialTheme.typography.bodySmall, color = dim)
                    Dot(MaterialTheme.colorScheme.outline)
                    Text("${number.format(invite.members)} Members", style = MaterialTheme.typography.bodySmall, color = dim)
                }
                if (invite.since > 0) Text(
                    "Est. ${monthAndYear.format(Instant.ofEpochMilli(invite.since).atZone(ZoneId.systemDefault()))}",
                    style = MaterialTheme.typography.bodySmall, color = dim,
                )
            }
        }
        val joined = invite.joined || model.servers.any { folder -> folder.servers.any { it.id == invite.server } }
        if (joined) OutlinedButton({ model.goToServer(invite.server) }, Modifier.fillMaxWidth()) { Text("Go to Server") }
        else Button({ model.people.joinFrom(model.channel, row.id, code) }, Modifier.fillMaxWidth()) { Text("Join") }
    }
}

@Composable
private fun Dot(color: Color) = Box(Modifier.size(8.dp).clip(CircleShape).background(color))

/** Its size is known once it is here. */
@Composable
private fun LinkedMedia(media: MediaLink, view: (Picture) -> Unit) {
    if (media.video) return FileCard(FileRow(media.name, url = media.url, plays = true), view)
    var picture by remember(media.url) { mutableStateOf<ImageBitmap?>(Media.ready(media.url)) }
    var gone by remember(media.url) { mutableStateOf(false) }
    Awaited(picture != null || gone)
    LaunchedEffect(media.url) {
        if (picture == null) picture = Media.load(media.url)
        gone = picture == null
    }
    val size = picture ?: return
    val scale = minOf(1f, 300f / size.width, 300f / size.height)
    val (width, height) = (size.width * scale).toInt().coerceAtLeast(1) to (size.height * scale).toInt().coerceAtLeast(1)
    RemotePicture(
        media.url, media.name,
        Modifier.size(width.dp, height.dp).pressable { view(Picture(0, 0, width, height, media.url, media.url, alt = media.name)) }
            .clip(RoundedCornerShape(12.dp)),
    )
}

@Composable
private fun GameCard(game: Game) = CardBox {
    Text("Game Invitation", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    Row(Modifier, Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Face(game.icon.orEmpty(), game.name, Modifier.size(40.dp).clip(RoundedCornerShape(10.dp)), 14)
        Column {
            Text(game.name, fontWeight = FontWeight.SemiBold)
            Text("Activities cannot run on the phone.", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** Under the line that says someone joined. */
@Composable
fun WaveButton(row: MessageRow, sticker: Sticker, modifier: Modifier) {
    val model = LocalModel.current ?: return
    var waved by remember(row.id) { mutableStateOf(false) }
    Row(
        modifier.pressable(!waved) {
            waved = true
            model.talk.wave(row)
        }.clip(CircleShape).background(MaterialTheme.colorScheme.surfaceContainerHigh).padding(horizontal = 14.dp, vertical = 8.dp),
        Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
    ) {
        StickerPicture(sticker, Modifier.size(28.dp))
        Text("Wave to say hi!", style = MaterialTheme.typography.labelLarge)
    }
}

/** Who reacted with one emoji. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ReactorsSheet(talk: ChatModel, row: MessageRow, reaction: ReactionChip, close: () -> Unit) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val found by produceState<Reactors?>(null, reaction.key, reaction.count) { value = talk.reactors(row, reaction) }
    ModalBottomSheet(close) {
        LazyColumn(Modifier.fillMaxWidth().navigationBarsPadding().heightIn(min = 160.dp)) {
            item("emoji") {
                Row(Modifier.padding(24.dp, 4.dp, 24.dp, 12.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                    if (reaction.emoji != null) RemotePicture(reaction.emoji, null, Modifier.size(32.dp), ContentScale.Fit)
                    else Text(reaction.text, fontSize = 28.sp)
                    Text(
                        if (reaction.emoji != null) ":${reaction.text.trim(':')}:" else "${reaction.count}",
                        style = MaterialTheme.typography.titleMedium,
                    )
                    if (reaction.burst) Text("Super Reaction", style = MaterialTheme.typography.bodySmall, color = dim)
                }
            }
            val known = found
            if (known == null || known.people.isEmpty()) item("note") {
                Text(if (known == null) "Loading…" else "Nobody you can see", Modifier.padding(24.dp, 10.dp), color = dim)
            } else {
                items(known.people, { it.username }) {
                    Row(
                        Modifier.fillMaxWidth().padding(24.dp, 8.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
                    ) {
                        Face(it.avatar, it.name, Modifier.size(38.dp).clip(CircleShape))
                        Column {
                            Text(it.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(it.username, style = MaterialTheme.typography.bodySmall, color = dim, maxLines = 1)
                        }
                    }
                }
                if (known.more > 0) item("more") { Text("and ${known.more} more", Modifier.padding(24.dp, 10.dp), color = dim) }
            }
        }
    }
}

/** What the message said before it was edited, oldest first. */
@Composable
fun EarlierVersions(versions: List<Version>) {
    for (version in versions) Column(Modifier.padding(bottom = 2.dp)) {
        Text(
            if (LocalExport.current?.times == false) "Before an edit" else "Before an edit (written ${dayAndClock(version.millis)})",
            style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        androidx.compose.runtime.CompositionLocalProvider(
            androidx.compose.material3.LocalContentColor provides MaterialTheme.colorScheme.onSurfaceVariant,
        ) { RichText(version.text) }
    }
}
