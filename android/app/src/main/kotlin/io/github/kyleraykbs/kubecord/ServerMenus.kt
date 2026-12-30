package io.github.kyleraykbs.kubecord

import android.content.ClipData
import android.content.Intent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExposedDropdownMenuAnchorType
import androidx.compose.material3.ExposedDropdownMenuBox
import androidx.compose.material3.ExposedDropdownMenuDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

@Composable
fun ServerMenuView(model: AppModel) {
    val people = model.people
    val server = people.serverMenu ?: return Spinner(Modifier.height(240.dp))
    var leaving by remember { mutableStateOf(false) }
    if (leaving) Confirm(
        "Leave ${server.name}?", "You will need a new invite to come back.", "Leave Server", close = { leaving = false },
    ) {
        people.closeSheet()
        people.leaveServer(server.id)
    }
    Column {
        SheetTitle(server.name)
        if (server.unread) SheetRow("Mark as Read") {
            people.closeSheet()
            people.readServers(listOf(server.id))
        }
        if (server.canInvite) SheetRow("Invite People") { people.show(Sheet.Invite(server.id, null)) }
        MuteRow("Server", server.muted, server.mutedUntil) { people.muteServer(server.id, it) }
        SheetRow("Notification Settings") { people.show(Sheet.ServerNotifications(server.id)) }
        SheetRow("Privacy Settings") { people.show(Sheet.OfPrivacy(server.id)) }
        if (server.settings) SheetRow("Server Settings") { people.open(Page.Admin(place("server", "server" to server.id))) }
        if (server.channels) {
            SheetRow("Create Channel") { people.show(Sheet.Admin(place("newChannel", "server" to server.id))) }
            SheetRow("Create Category") { people.show(Sheet.Admin(place("newCategory", "server" to server.id))) }
            SheetRow("Channel Order") { people.open(Page.Admin(place("order", "server" to server.id))) }
        }
        SheetRow("Your Permissions") {
            people.open(Page.Admin(place("allowed", "server" to server.id, "user" to server.me)))
        }
        SwitchRow("Show Hidden Channels", Prefs.hiddenChannels, "In every server: those you did not pick, and those you may not open.") {
            people.showHidden(it)
        }
        SheetRow("Edit Server Profile") { people.open(Page.EditProfile(server.id)) }
        if (!server.owner) SheetRow("Leave Server", MaterialTheme.colorScheme.error) { leaving = true }
    }
}

@Composable
fun ServerNotificationsView(people: PeopleModel) {
    val server = people.serverMenu ?: return Spinner(Modifier.height(240.dp))
    Column {
        SheetTitle("Notification Settings", server.name)
        val row: @Composable (String, String, Boolean, String?) -> Unit = { text, setting, on, detail ->
            SwitchRow(text, on, detail) { people.setServer(server.id, setting, it) }
        }
        MuteRow("Server", server.muted, server.mutedUntil) { people.muteServer(server.id, it) }
        Heading("What Notifies You", Modifier.padding(start = 8.dp))
        for ((name, level) in LEVELS.drop(1)) RadioRow(name, server.level == level) { people.serverLevel(server.id, level) }
        row("Suppress @everyone and @here", "suppressEveryone", server.suppressEveryone, null)
        row("Suppress All Role @mentions", "suppressRoles", server.suppressRoles, null)
        row("Mute New Events", "muteEvents", server.muteEvents, null)
        row("Mobile Push Notifications", "mobilePush", server.mobilePush, null)
        row("Hide Muted Channels", "hideMuted", server.hideMuted, null)
    }
}

/** From `kc_http::client::MUTE_TIMES`, in seconds. */
private val MUTE_TIMES = listOf(
    "For 15 Minutes" to 900, "For 1 Hour" to 3600, "For 3 Hours" to 3 * 3600, "For 8 Hours" to 8 * 3600, "For 24 Hours" to 24 * 3600,
    "Until I Turn It Back On" to -1,
)

/** "Mute Server", with how long, or "Unmute Server", and until when. */
@Composable
fun MuteRow(what: String, muted: Boolean, until: Long?, mute: (Int?) -> Unit) {
    var open by remember(muted) { mutableStateOf(false) }
    val name = if (what.isEmpty()) "" else " $what"
    if (muted) return SheetRow("Unmute$name", detail = until?.let { "Muted until ${dayAndClock(it)}" } ?: "Muted") { mute(null) }
    SheetRow("Mute$name", detail = "No unread marks or notifications unless you're mentioned") { open = !open }
    AnimatedVisibility(open) {
        Column(Modifier.padding(start = 20.dp)) {
            for ((time, seconds) in MUTE_TIMES) SheetRow(time) {
                open = false
                mute(seconds)
            }
        }
    }
}

/** From `kc_state::settings::level`. */
private val LEVELS = listOf("Use Server Default" to 3, "All Messages" to 0, "Only @mentions" to 1, "Nothing" to 2)

@Composable
fun ChannelMenuView(model: AppModel) {
    val people = model.people
    val channel = people.channelMenu ?: return Spinner(Modifier.height(240.dp))
    Column {
        SheetTitle(
            if (channel.category || channel.thread != null) channel.name else "#${channel.name}",
            channel.thread?.place?.let { "In ${if (channel.thread.post) "" else "#"}$it" },
        )
        for (act in channel.thread?.acts().orEmpty()) SheetRow(act.text) {
            people.closeSheet()
            model.talk.setThread(channel.id, act.act, "list")
        }
        if (channel.threads) SheetRow("Threads") { people.open(Page.Threads(channel.id)) }
        if (channel.unread) SheetRow("Mark as Read") {
            people.closeSheet()
            people.markRead(channel.id)
        }
        if (channel.canInvite && channel.server != null) SheetRow("Invite People") {
            people.show(Sheet.Invite(channel.server, channel.id))
        }
        val kind = if (channel.category) "Category" else if (channel.thread == null) "Channel" else if (channel.thread.post) "Post" else "Thread"
        MuteRow(kind, channel.muted, channel.mutedUntil) { people.muteChannel(channel.id, it) }
        Heading("Notifications", Modifier.padding(start = 8.dp))
        for ((name, level) in LEVELS) {
            RadioRow(name, channel.level == level) { people.channelLevel(channel.id, level) }
        }
        val here = place("channel", "channel" to channel.id)
        if (channel.manage && channel.category) SheetRow("Create Channel") {
            people.show(Sheet.Admin(place("newChannel", "server" to channel.server, "category" to channel.id)))
        }
        if (channel.manage && channel.thread == null) SheetRow("Edit $kind") { people.open(Page.Admin(here)) }
        if (channel.roles && channel.thread == null) SheetRow("Permissions") { people.open(Page.Admin(place("overwrites", "channel" to channel.id))) }
        if (channel.server != null) SheetRow("Your Permissions Here") {
            people.open(Page.Admin(place("allowed", "server" to channel.server, "user" to channel.me, "channel" to channel.id)))
        }
    }
}

/** Makes an invite with what is chosen. */
@Composable
fun InviteView(people: PeopleModel, sheet: Sheet.Invite) {
    val choices by produceState<InviteChoices?>(null) { value = people.inviteChoices(sheet.server, sheet.channel) }
    val from = choices ?: return Spinner(Modifier.height(240.dp))
    var channel by remember { mutableStateOf(from.channels.indexOfFirst { it.id == sheet.channel }.coerceAtLeast(0)) }
    var age by remember { mutableStateOf(from.age) }
    var uses by remember { mutableStateOf(0) }
    val clipboard = LocalClipboard.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    Column(Modifier.padding(horizontal = 24.dp), Arrangement.spacedBy(12.dp)) {
        Text("Invite People", style = MaterialTheme.typography.titleLarge)
        Choose("Channel", from.channels.map { it.name }, channel) {
            channel = it
            people.forgetInvite()
        }
        Choose("Expires After", from.ages, age) {
            age = it
            people.forgetInvite()
        }
        Choose("Uses", from.uses, uses) {
            uses = it
            people.forgetInvite()
        }
        val link = people.invite
        if (link == null) {
            return Button({ from.channels.getOrNull(channel)?.let { people.createInvite(it.id, age, uses) } }) { Text("Create Link") }
        }
        Text(link, style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.primary)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button({
                val text = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, link)
                context.startActivity(Intent.createChooser(text, null))
            }) { Text("Share") }
            FilledTonalButton({
                scope.launch { clipboard.setClipEntry(ClipEntry(ClipData.newPlainText("Invite", link))) }
            }) { Text("Copy") }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Choose(title: String, from: List<String>, at: Int, pick: (Int) -> Unit) {
    var open by remember { mutableStateOf(false) }
    ExposedDropdownMenuBox(open, { open = it }) {
        OutlinedTextField(
            from.getOrElse(at) { "" }, {}, Modifier.fillMaxWidth().menuAnchor(ExposedDropdownMenuAnchorType.PrimaryNotEditable),
            readOnly = true, singleLine = true, label = { Text(title) },
            trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(open) },
        )
        ExposedDropdownMenu(open, { open = false }) {
            from.forEachIndexed { index, name ->
                DropdownMenuItem({ Text(name) }, {
                    open = false
                    pick(index)
                })
            }
        }
    }
}

/** Joining a server by invite, or making one. */
@Composable
fun AddServerView(people: PeopleModel) {
    var link by remember { mutableStateOf("") }
    var name by remember { mutableStateOf("") }
    var community by remember { mutableStateOf(false) }
    var looking by remember { mutableStateOf(false) }
    val invited = people.invited
    LaunchedEffect(invited) { if (invited != null) looking = false }
    Column(Modifier.padding(horizontal = 24.dp).imePadding(), Arrangement.spacedBy(12.dp)) {
        Text("Join a Server", style = MaterialTheme.typography.titleLarge)
        OutlinedTextField(
            link, { link = it.trim() }, Modifier.fillMaxWidth(), placeholder = { Text("https://discord.gg/…") },
            label = { Text("Invite Link") }, singleLine = true,
            isError = invited?.error != null, supportingText = invited?.error?.let { { Text(it) } },
        )
        if (invited != null && invited.error == null) Row(
            Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
        ) {
            Face(invited.icon, invited.name.orEmpty(), Modifier.size(56.dp).clip(RoundedCornerShape(16.dp)), 20)
            Column(Modifier.weight(1f)) {
                Text(invited.name ?: "A group chat", style = MaterialTheme.typography.titleMedium)
                val counts = listOfNotNull(invited.online?.let { "$it online" }, invited.members?.let { "$it members" })
                Dim(counts.joinToString(" · "))
            }
            if (invited.joined && invited.server != null) Button({ people.goToServer(invited.server) }) { Text("Open") }
            else Button(people::joinServer) { Text("Join") }
        } else FilledTonalButton({
            looking = true
            people.lookUpInvite(link)
        }, enabled = link.isNotEmpty() && !looking) { Text("Look Up") }
        Text("Create a Server", Modifier.padding(top = 12.dp), style = MaterialTheme.typography.titleLarge)
        OutlinedTextField(
            name, { name = it.take(100) }, Modifier.fillMaxWidth(), label = { Text("Server Name") }, singleLine = true,
        )
        Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text("Community Server")
                Dim("Adds rules and moderator channels, and Discord's safety settings.")
            }
            Switch(community, { community = it })
        }
        Button({
            people.closeSheet()
            people.createServer(name, community)
        }, enabled = name.isNotBlank()) { Text("Create") }
    }
}
