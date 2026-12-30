package io.github.kyleraykbs.kubecord

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable

/** The account's own settings: `crates/kc-android/src/app/privacy.rs`. */
@Serializable
data class PrivacyDefaults(
    val messages: Boolean = true,
    val filterRequests: Boolean = true,
    val activity: String = "unset",
    val friendsJoin: Boolean = true,
    val voiceChannelJoins: Boolean = true,
    val fromAnyone: Boolean = true,
    val fromFriendsOfFriends: Boolean = true,
    val fromServerMembers: Boolean = true,
)

@Serializable
data class ServerPrivacy(
    val name: String,
    /** Discord has sent them. */
    val known: Boolean = false,
    val messages: Boolean = true,
    val filterRequests: Boolean = true,
    val activity: Boolean = true,
    val joining: Boolean = true,
)

class PrivacyModel(private val scope: CoroutineScope, private val order: CoroutineDispatcher, private val bridge: Bridge) {
    var defaults by mutableStateOf<PrivacyDefaults?>(null)
        private set
    var server by mutableStateOf<ServerPrivacy?>(null)
        private set
    private var shown: String? = null

    fun onEvent(type: String): Boolean {
        if (type != "privacyChanged") return false
        scope.launch { read() }
        return true
    }

    fun open(id: String? = null) {
        if (id != shown) server = null
        shown = id
        scope.launch { read() }
    }

    private suspend fun read() {
        defaults = withContext(order) { json.decodeFromString<PrivacyDefaults?>(bridge.ask("privacy")) }
        val id = shown ?: return
        val read = withContext(order) { json.decodeFromString<ServerPrivacy?>(bridge.ask("serverPrivacy", "server" to id)) }
        if (shown == id) server = read
    }

    private fun tell(what: String, vararg fields: Pair<String, Any?>) {
        scope.launch(order) { bridge.ask(what, *fields) }
    }

    fun set(what: String, on: Boolean) = tell("setPrivacy", "what" to what, "on" to on)
    fun shareActivity(with: String) = tell("shareActivity", "with" to with)
    fun everywhere(what: String) = tell("privacyEverywhere", "what" to what)
    fun setServer(id: String, what: String, on: Boolean) = tell("setServerPrivacy", "server" to id, "what" to what, "on" to on)
}

private val SHARING = listOf("everywhere" to "In Every Server", "smallServers" to "In Servers up to 200", "nowhere" to "In None")

@Composable
fun PrivacyPage(model: AppModel) {
    val privacy = model.privacy
    LaunchedEffect(Unit) { privacy.open() }
    Dim(
        "These are your account's settings: Discord's own apps show and use the same. The first two groups are for servers you join from now on; each server has its own in its menu.",
        Modifier.padding(horizontal = 20.dp, vertical = 8.dp), 6,
    )
    val now = privacy.defaults ?: return Dim("Discord has not sent your privacy settings yet. Try again in a moment.", Modifier.padding(20.dp))
    // A new default may be meant for the servers there are too.
    var asking by remember { mutableStateOf<Pair<String, String>?>(null) }
    Heading("Messages")
    SwitchRow("Direct Messages From Server Members", "Members of servers you join may send you direct messages", now.messages) {
        privacy.set("messages", it)
        asking = "messages" to
            if (it) "Members of every server you are in could send you direct messages."
            else "Members of the servers you are in could no longer send you direct messages. Friends still can."
    }
    // Without direct messages there are no requests either.
    if (now.messages) SwitchRow("Message Requests From Server Members", "Messages from members you may not know wait in Message Requests first", now.filterRequests) {
        privacy.set("filterRequests", it)
        asking = "filterRequests" to
            if (it) "Messages from people you may not know would wait in Message Requests, for every server you are in."
            else "Messages from members of the servers you are in would come straight to you."
    }
    Heading("Share My Activity")
    Dim("Whether members of servers you join see what you play. Friends always do.", Modifier.padding(horizontal = 20.dp))
    val choices = if (now.activity == "unset") SHARING + ("unset" to "Discord Decides") else SHARING
    for ((key, name) in choices) RadioRow(name, now.activity == key) {
        if (key == "unset" || key == now.activity) return@RadioRow
        privacy.shareActivity(key)
        asking = "activity" to when (key) {
            "everywhere" -> "Every server you are in would see what you play."
            "smallServers" -> "Of the servers you are in, those of up to 200 would see what you play."
            else -> "None of the servers you are in would see what you play."
        }
    }
    SwitchRow("Friends May Join", "Friends may join what you play without asking", now.friendsJoin) { privacy.set("friendsJoin", it) }
    SwitchRow("Voice Channel May Join", "People in the same voice channel may join what you play", now.voiceChannelJoins) { privacy.set("voiceChannelJoins", it) }
    Heading("Who May Send Friend Requests")
    SwitchRow("Everyone", null, now.fromAnyone) { privacy.set("fromAnyone", it) }
    SwitchRow("Friends of Friends", null, now.fromFriendsOfFriends) { privacy.set("fromFriendsOfFriends", it) }
    SwitchRow("Server Members", null, now.fromServerMembers) { privacy.set("fromServerMembers", it) }
    asking?.let { (what, text) ->
        AlertDialog(
            { asking = null },
            title = { Text("Change It in Your Servers Too?") },
            text = { Text("$text\n\nThis replaces what you set in each of them.") },
            confirmButton = {
                TextButton({
                    asking = null
                    privacy.everywhere(what)
                }) { Text("All My Servers") }
            },
            dismissButton = { TextButton({ asking = null }) { Text("Only New Servers") } },
        )
    }
}

/** Who may do what in one server. */
@Composable
fun ServerPrivacyView(model: AppModel, id: String) {
    val privacy = model.privacy
    LaunchedEffect(id) { privacy.open(id) }
    val now = privacy.server ?: return Spinner(Modifier.height(240.dp))
    Column {
        SheetTitle("Privacy Settings", now.name)
        if (!now.known) return@Column Dim("Discord has not sent your privacy settings yet. Try again in a moment.", Modifier.padding(24.dp, 8.dp))
        val row: @Composable (String, String, String, Boolean, Boolean) -> Unit = { title, about, what, on, enabled ->
            SwitchRow(title, on, about, enabled) { privacy.setServer(id, what, it) }
        }
        row("Direct Messages", "Other members of this server may send you direct messages.", "messages", now.messages, true)
        row(
            "Message Requests", "Messages from members you may not know wait in Message Requests first.", "filterRequests",
            now.messages && now.filterRequests, now.messages,
        )
        row("Share My Activity", "Members of this server see what you play.", "activity", now.activity, true)
        row("Activity Joining", "Members of this server may join what you play.", "joining", now.joining, true)
    }
}
