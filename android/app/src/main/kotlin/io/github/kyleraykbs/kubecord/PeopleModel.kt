package io.github.kyleraykbs.kubecord

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.serializer
import org.json.JSONArray

/** A screen over the lists and the chat. */
sealed interface Page {
    data object FriendList : Page
    data object Requests : Page
    data object Inbox : Page
    data object Removals : Page
    data class MemberList(val channel: String) : Page
    /** Friends to start a DM or group with, or to add to [group]. */
    data class Pick(val group: String? = null, val with: String? = null) : Page
    /** The account's profile, its own or in a server. */
    data class EditProfile(val server: String? = null) : Page
}

/** What slides up from the bottom. */
sealed interface Sheet {
    data object Person : Sheet
    data object You : Sheet
    data object AddServer : Sheet
    data class OfServer(val id: String) : Sheet
    data class ServerNotifications(val id: String) : Sheet
    data class OfChannel(val id: String) : Sheet
    data class OfDm(val dm: DmRow) : Sheet
    data class Invite(val server: String, val channel: String?) : Sheet
}

/** The safety limits asked: [again] does it anyway. */
class Asked(val title: String, val text: String, val again: () -> Unit)

@Serializable
private data class Told(val ask: Question? = null, val refused: String? = null, val channel: String? = null)

@Serializable
private data class PeopleEvent(
    val channel: String = "",
    val server: String = "",
    val text: String = "",
    val link: String = "",
)

/** People, servers and the inbox: the part of [AppModel] their screens use. */
class PeopleModel(
    private val scope: CoroutineScope,
    private val order: CoroutineDispatcher,
    private val bridge: Bridge,
    private val notice: suspend (String) -> Unit,
    private val openChannel: (String) -> Unit,
    /** A server just joined or made: shown once it is known. */
    private val openServer: (String) -> Unit,
) {
    /** The screens open, the last in front. */
    var pages by mutableStateOf(emptyList<Page>())
        private set
    var sheet by mutableStateOf<Sheet?>(null)
        private set
    var asked by mutableStateOf<Asked?>(null)

    var accounts by mutableStateOf(emptyList<AccountRow>())
        private set
    var members by mutableStateOf<Members?>(null)
        private set
    var profile by mutableStateOf<Profile?>(null)
        private set
    var friends by mutableStateOf<Friends?>(null)
        private set
    var requests by mutableStateOf<List<MessageRequest>?>(null)
        private set
    var mine by mutableStateOf<MyProfile?>(null)
        private set
    var serverMenu by mutableStateOf<ServerMenu?>(null)
        private set
    var channelMenu by mutableStateOf<ChannelMenu?>(null)
        private set
    /** The invite made for the sheet that is open. */
    var invite by mutableStateOf<String?>(null)
        private set
    var invited by mutableStateOf<Invited?>(null)
        private set
    var unreads by mutableStateOf<List<UnreadCard>?>(null)
        private set
    var mentions by mutableStateOf(Mentions())
        private set
    /** Which tab the inbox shows; none until it is known. */
    var onMentions by mutableStateOf<Boolean?>(null)
        private set

    private val due = mutableSetOf<String>()

    // -- moving around

    fun open(page: Page) {
        sheet = null
        if (page in pages) return
        when (page) {
            is Page.MemberList -> members = null
            is Page.EditProfile -> {
                mine = null
                scope.launch { read<MyProfile>("myProfile", "server" to page.server)?.let { mine = it } }
            }
            Page.Inbox -> {
                unreads = null
                onMentions = null
                scope.launch { onMentions = read<Boolean>("inboxTab") == true }
            }
            else -> {}
        }
        pages = pages + page
        scope.launch { load(page) }
    }

    fun back() {
        val closed = pages.lastOrNull() ?: return
        pages = pages.dropLast(1)
        if (closed is Page.MemberList) tell("membersClosed")
    }

    fun closeAll() {
        pages = emptyList()
        sheet = null
        asked = null
        friends = null
        profile = null
        members = null
    }

    fun show(open: Sheet) {
        when (open) {
            is Sheet.OfServer, is Sheet.ServerNotifications -> {
                val id = (open as? Sheet.OfServer)?.id ?: (open as Sheet.ServerNotifications).id
                if (serverMenu?.id != id) serverMenu = null
                scope.launch { readMenus(open) }
            }
            is Sheet.OfChannel -> {
                channelMenu = null
                scope.launch { readMenus(open) }
            }
            is Sheet.Invite -> invite = null
            Sheet.AddServer -> invited = null
            else -> {}
        }
        sheet = open
    }

    fun closeSheet() {
        if (sheet == Sheet.Person) tell("closeProfile")
        sheet = null
    }

    fun openProfile(user: String, server: String?, own: Boolean = false) {
        if (profile?.id != user) profile = null
        sheet = Sheet.Person
        tell("openProfile", "user" to user, "server" to server, "own" to own)
        scope.launch { profile = read<Profile>("profile") }
    }

    /** Into a conversation, out of whatever is open. */
    fun go(channel: String) {
        closeSheet()
        while (pages.isNotEmpty()) back()
        openChannel(channel)
    }

    fun goToServer(server: String) {
        closeSheet()
        openServer(server)
    }

    // -- what the Rust side says

    /** An event of the Rust side; false when it is not about people. */
    fun onEvent(type: String, event: String): Boolean {
        if (type !in EVENTS) return false
        scope.launch {
            val told = json.decodeFromString<PeopleEvent>(event)
            when (type) {
                "openChannel" -> go(told.channel)
                "openServer" -> goToServer(told.server)
                "myBio" -> mine = mine?.copy(bio = told.text)
                "invite" -> invite = told.link
                "invited" -> invited = json.decodeFromString<Invited>(event)
            }
        }
        return true
    }

    /** Something changed: read again if it shows, a few times a second at most. */
    fun changed(what: String) {
        val wanted = when (what) {
            "members" -> pages.any { it is Page.MemberList }
            "profile" -> sheet == Sheet.Person
            "people", "session" -> true
            "inbox" -> Page.Inbox in pages
            "channels", "dms", "servers" -> sheet != null || Page.Inbox in pages
            else -> false
        }
        if (!wanted || !due.add(what)) return
        scope.launch {
            // What the user just did shows at once.
            if (what in SLOWER) delay(GATHER)
            due -= what
            when (what) {
                "members" -> pages.lastOrNull { it is Page.MemberList }?.let { load(it) }
                "profile" -> if (sheet == Sheet.Person) read<Profile>("profile")?.let { profile = it }
                "people" -> {
                    load(Page.FriendList)
                    if (Page.Requests in pages) load(Page.Requests)
                }
                "session" -> accounts = read<List<AccountRow>>("accounts").orEmpty()
                "inbox" -> load(Page.Inbox)
                else -> {
                    sheet?.let { readMenus(it) }
                    if (Page.Inbox in pages) unreads = read("unreads")
                }
            }
        }
    }

    private suspend fun load(page: Page) {
        when (page) {
            is Page.MemberList -> members = read("members", "channel" to page.channel)
            Page.FriendList -> friends = read("friends")
            Page.Requests -> requests = read("messageRequests")
            Page.Inbox -> {
                unreads = read("unreads")
                if (onMentions == true) read<Mentions>("mentions")?.let { mentions = it }
            }
            else -> {}
        }
    }

    private suspend fun readMenus(open: Sheet) {
        when (open) {
            is Sheet.OfServer -> serverMenu = read("serverMenu", "server" to open.id)
            is Sheet.ServerNotifications -> serverMenu = read("serverMenu", "server" to open.id)
            is Sheet.OfChannel -> channelMenu = read("channelMenu", "channel" to open.id)
            else -> {}
        }
    }

    private suspend inline fun <reified T : Any> read(what: String, vararg fields: Pair<String, Any?>): T? =
        withContext(order) { json.decodeFromString(serializer<T?>(), bridge.ask(what, *fields)) }

    private fun tell(what: String, vararg fields: Pair<String, Any?>) {
        scope.launch(order) { bridge.ask(what, *fields) }
    }

    /** What the safety limits may stop, or ask about first. */
    private fun attempt(what: String, vararg fields: Pair<String, Any?>) {
        scope.launch {
            val told = read<Told>(what, *fields) ?: return@launch
            told.refused?.let { notice(it) }
            told.channel?.let(::go)
            told.ask?.let { asked = Asked(it.title, it.text) { attempt(what, *fields, "anyway" to true) } }
        }
    }

    // -- people

    fun loadProfile() = tell("loadProfile")
    fun setNote(user: String, text: String) = tell("setNote", "user" to user, "text" to text)
    fun friendNickname(user: String, name: String) = tell("friendNickname", "user" to user, "name" to name)
    fun nickname(server: String, user: String, name: String) =
        tell("nickname", "server" to server, "user" to user, "name" to name)

    /** From an invite in a message. */
    fun joinFrom(channel: String?, message: String, code: String) =
        attempt("joinFrom", "channel" to channel, "message" to message, "code" to code)

    fun message(user: String) = attempt("message", "user" to user)
    fun addFriend(name: String) = attempt("addFriend", "name" to name)

    /** [place]: `friends`, `menu`, `dmMenu` or `profile`. */
    fun befriend(user: String, place: String) = attempt("befriend", "user" to user, "place" to place)
    fun unfriend(user: String, place: String) = tell("unfriend", "user" to user, "place" to place)
    fun block(user: String, place: String) = tell("block", "user" to user, "place" to place)

    fun answerRequest(channel: String, accept: Boolean) = tell("answerRequest", "channel" to channel, "accept" to accept)

    suspend fun picking(page: Page.Pick): Picking =
        read<Picking>("pickFriends", "group" to page.group, "with" to page.with) ?: Picking()

    fun gather(group: String?, people: List<String>) =
        attempt("gather", "group" to group, "people" to JSONArray(people))

    fun renameGroup(channel: String, name: String) = tell("renameGroup", "channel" to channel, "name" to name)
    fun removeFromGroup(channel: String, user: String) = tell("removeFromGroup", "channel" to channel, "user" to user)
    fun closeDm(channel: String) = tell("closeDm", "channel" to channel)
    fun pinDm(channel: String) = tell("pinDm", "channel" to channel)
    fun markRead(channel: String) = tell("markRead", "channel" to channel)

    fun setStatus(status: String) = tell("setStatus", "status" to status)
    fun setCustomStatus(text: String, emoji: String?) = tell("setCustomStatus", "text" to text, "emoji" to emoji)

    /** Only what changed is given. */
    fun saveProfile(server: String?, name: String?, bio: String?, pronouns: String?, avatar: String?) =
        tell("saveProfile", "server" to server, "name" to name, "bio" to bio, "pronouns" to pronouns, "avatar" to avatar)

    suspend fun removals(): List<Gone> = read<List<Gone>>("removals").orEmpty()
    fun clearRemovals() = tell("clearRemovals")

    // -- servers

    fun setServer(server: String, setting: String, on: Boolean) {
        tell("setServer", "server" to server, "setting" to setting, "on" to on)
    }

    fun readServers(servers: List<String>) = tell("readServers", "servers" to JSONArray(servers))
    fun leaveServer(server: String) = tell("leaveServer", "server" to server)
    fun muteChannel(channel: String, muted: Boolean) = tell("muteChannel", "channel" to channel, "muted" to muted)
    fun channelLevel(channel: String, level: Int) = tell("channelLevel", "channel" to channel, "level" to level)

    suspend fun inviteChoices(server: String, channel: String?): InviteChoices =
        read<InviteChoices>("inviteChoices", "server" to server, "channel" to channel) ?: InviteChoices()

    fun createInvite(channel: String, age: Int, uses: Int) {
        invite = null
        tell("createInvite", "channel" to channel, "age" to age, "uses" to uses)
    }

    /** Another one is wanted: the link made is not it. */
    fun forgetInvite() {
        invite = null
    }

    fun lookUpInvite(text: String) {
        invited = null
        tell("lookUpInvite", "text" to text)
    }

    fun joinServer() = attempt("joinServer")
    fun createServer(name: String) = tell("createServer", "name" to name)

    // -- the inbox

    fun showMentions(mentions: Boolean) {
        if (onMentions == mentions) return
        onMentions = mentions
        tell("inboxTab", "mentions" to mentions)
        scope.launch { load(Page.Inbox) }
    }

    fun showUnread(channel: String) = tell("showUnread", "channel" to channel)
    fun moreMentions() = tell("moreMentions")
    fun removeMention(message: String) = tell("removeMention", "message" to message)

    fun filterMentions(to: Mentions) = tell(
        "filterMentions", "server" to to.server, "notified" to to.notified, "roles" to to.roles, "everyone" to to.everyone,
    )

    private companion object {
        val EVENTS = setOf("openChannel", "openServer", "myBio", "invite", "invited")

        val SLOWER = setOf("members", "people", "session")

        /** Presences come in bursts. */
        const val GATHER = 300L
    }
}
