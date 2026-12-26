package io.github.kyleraykbs.kubecord

import android.content.ClipData
import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import kotlinx.coroutines.launch

private val day = DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM)
private fun date(millis: Long): String = day.format(Instant.ofEpochMilli(millis).atZone(ZoneId.systemDefault()))

fun statusName(status: String) = when (status) {
    "online" -> "Online"
    "online-mobile" -> "Online on Mobile"
    "idle" -> "Idle"
    "dnd" -> "Do Not Disturb"
    "invisible" -> "Invisible"
    else -> "Offline"
}

/** Someone's profile, as far as it is known; the rest comes in place. */
@Composable
fun ProfileView(model: AppModel) {
    val people = model.people
    val profile = people.profile ?: return Spinner(Modifier.height(280.dp))
    // Theirs in the server it was opened in, or everywhere.
    var everywhere by remember(profile.id) { mutableStateOf(false) }
    val look = if (everywhere) profile.global else profile.server ?: profile.global
    var picture by remember { mutableStateOf<Picture?>(null) }
    EachMinute(profile.lastSeen != null) { people.changed("profile") }
    Column(Modifier.animateContentSize(Motion.quick())) {
        Top(profile, look) { picture = Picture(0, 0, 1, 1, look.avatar, look.full, alt = look.name) }
        Column(Modifier.padding(horizontal = 20.dp), Arrangement.spacedBy(12.dp)) {
            Names(profile, look)
            if (!profile.line.empty) StatusLine(profile.line, lines = 4)
            Actions(model, profile)
            if (profile.server != null) Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(!everywhere, { everywhere = false }, { Text("Server Profile") })
                FilterChip(everywhere, { everywhere = true }, { Text("Main Profile") })
            }
            profile.ask?.let {
                Panel {
                    Text(it.text)
                    TextButton(people::loadProfile) { Text("Load It Anyway") }
                }
            }
            profile.error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            About(profile, look)
            for (doing in profile.activities) Panel {
                Text(doing.title, fontWeight = FontWeight.Medium)
                if (doing.details.isNotEmpty()) Dim(doing.details, lines = 5)
            }
            if (!profile.me) Note(people, profile)
            if (profile.loading) Spinner()
        }
        Links(profile)
        Shared(people, profile)
    }
    picture?.let {
        Dialog({ picture = null }, DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
            Viewer(it, model.calls) { picture = null }
        }
    }
}

@Composable
private fun Top(profile: Profile, look: ProfileLook, open: () -> Unit) {
    Box(Modifier.fillMaxWidth().height(if (look.banner != null) 184.dp else 128.dp)) {
        val height = if (look.banner != null) 144.dp else 88.dp
        Box(Modifier.fillMaxWidth().height(height).background(Color(0xFF000000 or look.color.toLong()))) {
            if (look.banner != null) RemotePicture(look.banner, null, Modifier.fillMaxWidth().height(height))
        }
        Box(Modifier.align(Alignment.BottomStart).offset(x = 16.dp)) {
            Face(
                look.avatar, look.name,
                Modifier.size(84.dp).pressable(onClick = open).clip(CircleShape)
                    .border(5.dp, MaterialTheme.colorScheme.surfaceContainerLow, CircleShape),
                26,
            )
            StatusDot(profile.status, Modifier.align(Alignment.BottomEnd).offset((-4).dp, (-4).dp))
        }
    }
}

@Composable
private fun Names(profile: Profile, look: ProfileLook) {
    Column {
        Row(Modifier, Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
            Text(
                look.name, Modifier.weight(1f, fill = false), style = MaterialTheme.typography.headlineSmall,
                fontWeight = FontWeight.SemiBold, maxLines = 2, overflow = TextOverflow.Ellipsis,
            )
            if (profile.bot) AppTag()
        }
        val names = listOf(profile.username, look.pronouns).filter { it.isNotBlank() }.joinToString(" · ")
        Text(names, color = MaterialTheme.colorScheme.onSurfaceVariant)
        // A nickname hides who they are elsewhere.
        if (look.name != profile.globalName) Dim("Also known as ${profile.globalName}")
        val where = if (profile.devices.isEmpty()) "" else " on ${profile.devices.joinToString(", ")}"
        Dim(statusName(profile.status) + where + profile.lastSeen?.let { " · $it" }.orEmpty())
        if (profile.lastSeen != null) Dim("As seen by this phone: Discord doesn't tell when people were last online.")
    }
}

@Composable
private fun Actions(model: AppModel, profile: Profile) {
    val people = model.people
    if (profile.me) {
        return Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilledTonalButton({ people.open(Page.EditProfile()) }) { Text("Edit Profile") }
            if (profile.serverId != null) FilledTonalButton({ people.open(Page.EditProfile(profile.serverId)) }) {
                Text("Edit Server Profile")
            }
        }
    }
    var more by remember { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        if (profile.relation != "blocked") Button({ people.message(profile.id) }) { Text("Message") }
        val dm = model.dms.firstOrNull { it.user == profile.id }
        // The desktop also calls only where there is a conversation.
        if (dm != null && profile.relation != "blocked") CallButton(model.calls, dm.id)
        when (profile.relation) {
            null -> if (!profile.bot) FilledTonalButton({ people.befriend(profile.id, "profile") }) { Text("Add Friend") }
            "incoming" -> FilledTonalButton({ people.befriend(profile.id, "profile") }) { Text("Accept") }
            "outgoing" -> FilledTonalButton({ people.unfriend(profile.id, "profile") }) { Text("Cancel Request") }
            "blocked" -> FilledTonalButton({ people.unfriend(profile.id, "profile") }) { Text("Unblock") }
            else -> {}
        }
        val browser = LocalUriHandler.current
        if (profile.app) FilledTonalButton(people::addApp) { Text("Add App") }
        else if (profile.appPage != null) FilledTonalButton({ browser.openUri(profile.appPage) }) { Text("Add App") }
        TextButton({ more = true }) { Icon(painterResource(R.drawable.more), "More") }
    }
    if (more) PersonMenu(model, profile) { more = false }
}

/** Where a bot's app goes: a server, or the account's own apps. */
@Composable
fun AddAppView(people: PeopleModel, app: AddingApp) {
    var at by remember { mutableStateOf(app.at) }
    Column(Modifier.padding(horizontal = 24.dp), Arrangement.spacedBy(12.dp)) {
        Text("Add ${app.name}", style = MaterialTheme.typography.titleLarge)
        Dim(app.text)
        if (app.servers.isNotEmpty()) {
            Choose("Server", app.servers.map { it.name }, at) { at = it }
            Button({ people.installApp(app.servers[at].id) }, Modifier.fillMaxWidth()) { Text("Add to Server") }
        }
        if (app.toAccount) FilledTonalButton({ people.installApp(null) }, Modifier.fillMaxWidth()) { Text("Add to My Apps") }
    }
}

/** What else there is to do with someone. */
@Composable
private fun PersonMenu(model: AppModel, profile: Profile, close: () -> Unit) {
    val people = model.people
    val scope = rememberCoroutineScope()
    val clipboard = LocalClipboard.current
    var asking by remember { mutableStateOf("") }
    val name = profile.server?.name ?: profile.global.name
    when (asking) {
        "block" -> return Confirm(
            "Block $name?", "They can no longer message you, and their messages are hidden.", "Block", close = close,
        ) { people.block(profile.id, "profile") }

        "remove" -> return Confirm("Remove $name?", "You will no longer be friends.", "Remove Friend", close = close) {
            people.unfriend(profile.id, "profile")
        }

        "friendNick" -> return AskText(
            "Friend Nickname", profile.friendNick.orEmpty(), profile.globalName, "Save", 32,
            "Only you see it.", close = close,
        ) { people.friendNickname(profile.id, it) }

        "nick" -> return AskText(
            "Server Nickname", profile.nick.orEmpty(), profile.globalName, "Save", 32,
            "Everyone in ${profile.serverName} sees it.", close = close,
        ) { nick -> profile.serverId?.let { people.nickname(it, profile.id, nick) } }
    }
    BottomSheet(close) {
        SheetTitle(name)
        if (profile.relation == "friend") SheetRow("Friend Nickname") { asking = "friendNick" }
        if (profile.canNick) SheetRow("Server Nickname") { asking = "nick" }
        if (profile.serverId != null) SheetRow("Member Options") {
            people.show(Sheet.Admin(place("member", "server" to profile.serverId, "user" to profile.id)))
        }
        if (!profile.bot && profile.relation != "blocked") SheetRow("New Group with $name") {
            close()
            people.open(Page.Pick(with = profile.id))
        }
        SheetRow("Copy Username") {
            scope.launch { clipboard.setClipEntry(ClipEntry(ClipData.newPlainText("Username", profile.username))) }
            close()
        }
        val red = MaterialTheme.colorScheme.error
        if (profile.relation == "friend") SheetRow("Remove Friend", red) { asking = "remove" }
        if (profile.relation != "blocked") SheetRow("Block", red) { asking = "block" }
    }
}

@Composable
private fun Panel(content: @Composable () -> Unit) {
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(MaterialTheme.colorScheme.surfaceContainerHigh).padding(14.dp, 12.dp),
    ) { content() }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun About(profile: Profile, look: ProfileLook) = Panel {
    if (look.bio.isNotEmpty()) {
        Small("About Me")
        RichText(look.bio)
    }
    Small("Member Since")
    Text("Discord ${date(profile.created)}")
    if (profile.joined != null && profile.serverName != null) Text("${profile.serverName} ${date(profile.joined)}")
    if (profile.friendsSince != null) {
        Small("Friends Since")
        Text(date(profile.friendsSince))
    }
    if (profile.roles.isNotEmpty()) {
        Small("Roles")
        FlowRow(Modifier.padding(top = 4.dp), Arrangement.spacedBy(6.dp), Arrangement.spacedBy(6.dp)) {
            for (role in profile.roles) Row(
                Modifier.clip(RoundedCornerShape(8.dp)).background(MaterialTheme.colorScheme.surfaceContainerHighest).padding(8.dp, 4.dp),
                Arrangement.spacedBy(6.dp), Alignment.CenterVertically,
            ) {
                val dot = if (role.color == 0) MaterialTheme.colorScheme.onSurfaceVariant else Color(0xFF000000 or role.color.toLong())
                Box(Modifier.size(10.dp).clip(CircleShape).background(dot))
                Text(role.name, style = MaterialTheme.typography.labelLarge)
            }
        }
    }
}

@Composable
private fun Small(text: String) {
    Text(
        text, Modifier.padding(top = 6.dp), style = MaterialTheme.typography.labelMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

/** Saved when it is left, as the desktop's. */
@Composable
private fun Note(people: PeopleModel, profile: Profile) {
    val saved = profile.note ?: return
    var text by remember(profile.id) { mutableStateOf(saved) }
    val now by rememberUpdatedState(text)
    val before by rememberUpdatedState(saved)
    DisposableEffect(profile.id) {
        onDispose { if (now != before) people.setNote(profile.id, now) }
    }
    OutlinedTextField(
        text, { text = it.take(256) }, Modifier.fillMaxWidth(), label = { Text("Note") },
        placeholder = { Text("Only you see this") }, maxLines = 5,
    )
}

@Composable
private fun Links(profile: Profile) {
    if (profile.connections.isEmpty()) return
    val browser = LocalUriHandler.current
    Heading("Connections", Modifier.padding(start = 4.dp))
    for (link in profile.connections) {
        SheetRow(link.name, detail = link.service + if (link.verified) " · Verified" else "") {
            link.url?.let { runCatching { browser.openUri(it) } }
        }
    }
}

/** What they have in common with the account; each list opens on a tap. */
@Composable
private fun Shared(people: PeopleModel, profile: Profile) {
    val lists = listOf(
        "Mutual Friends" to profile.friends, "Mutual Servers" to profile.servers, "Mutual Groups" to profile.groups,
    )
    for ((title, list) in lists) {
        if (list.isNullOrEmpty()) continue
        var open by remember(profile.id, title) { mutableStateOf(false) }
        SheetRow("$title · ${list.size}") { open = !open }
        if (open) Column(Modifier.padding(horizontal = 12.dp)) {
            for (each in list) {
                PersonRow(each.name, each.icon, status = each.status, detail = each.detail, click = {
                    when (title) {
                        "Mutual Friends" -> people.openProfile(each.id, null)
                        "Mutual Groups" -> people.go(each.id)
                        else -> people.goToServer(each.id)
                    }
                })
            }
        }
    }
}
