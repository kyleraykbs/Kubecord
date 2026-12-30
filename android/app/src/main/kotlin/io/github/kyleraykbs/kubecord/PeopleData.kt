package io.github.kyleraykbs.kubecord

import androidx.compose.runtime.Immutable
import kotlinx.serialization.Serializable

// `crates/kc-android/src/people.rs` and `src/app/servers.rs`, field for field.

/** A status: an emoji (a character, or a picture) and text. */
@Immutable @Serializable
data class StatusText(val text: String = "", val emoji: String? = null, val picture: String? = null) {
    val empty get() = text.isEmpty() && emoji == null && picture == null
}

/** The other person of an open one-to-one DM. */
@Immutable @Serializable
data class Partner(
    val user: String,
    val status: String = "offline",
    val line: StatusText? = null,
    /** "Last seen 5 minutes ago", of someone offline this phone saw online. */
    val lastSeen: String? = null,
)

/** Someone signed in on this phone. */
@Immutable @Serializable
data class AccountRow(
    val key: String = "",
    /** The one shown. */
    val front: Boolean = false,
    val name: String? = null,
    val username: String? = null,
    val avatar: String? = null,
    /** Discord no longer takes its login. */
    val signedOut: Boolean = false,
    val unread: Boolean = false,
    val mentions: Int = 0,
)

/** A heading ([header] alone) or a member. */
@Immutable @Serializable
data class MemberRow(
    val header: String? = null,
    val id: String? = null,
    val name: String = "",
    val avatar: String? = null,
    val color: Int? = null,
    val status: String = "offline",
    val line: StatusText? = null,
    val bot: Boolean = false,
    val looks: Looks? = null,
)

@Immutable @Serializable
data class Members(
    val title: String,
    val server: String? = null,
    val group: Boolean = false,
    val owner: Boolean = false,
    val total: Int? = null,
    val online: Int? = null,
    val rows: List<MemberRow> = emptyList(),
)

@Immutable @Serializable
data class Friend(
    val id: String,
    val name: String,
    val username: String,
    val avatar: String,
    val status: String = "offline",
    val line: StatusText? = null,
    val lastSeen: String? = null,
    val looks: Looks? = null,
)

@Immutable @Serializable
data class Friends(
    val friends: List<Friend> = emptyList(),
    val incoming: List<Friend> = emptyList(),
    val outgoing: List<Friend> = emptyList(),
    val blocked: List<Friend> = emptyList(),
    val requests: Int = 0,
)

@Immutable @Serializable
data class MessageRequest(
    val channel: String,
    val name: String,
    val avatar: String? = null,
    val spam: Boolean = false,
    val text: String? = null,
)

@Immutable @Serializable
data class Picking(
    val title: String? = null,
    val members: Int = 1,
    val most: Int = 10,
    val friends: List<Friend> = emptyList(),
)

@Immutable @Serializable
data class ProfileLook(
    val name: String,
    val avatar: String,
    val full: String,
    val banner: String? = null,
    val color: Int = 0,
    val bio: List<Span> = emptyList(),
    val pronouns: String = "",
    val theme: ProfileTheme? = null,
    /** What is around the avatar. */
    val around: String? = null,
    /** Their numbers in Discord's shop. */
    val effect: String? = null,
    val frame: String? = null,
    val fancy: Fancy? = null,
)

@Immutable @Serializable
data class Role(val name: String, val color: Int = 0)

@Immutable @Serializable
data class Linked(val service: String, val name: String, val url: String? = null, val verified: Boolean = false)

/** Something in common: a friend, a server or a group. */
@Immutable @Serializable
data class Common(
    val id: String,
    val name: String,
    val detail: String? = null,
    val icon: String? = null,
    val status: String? = null,
)

@Immutable @Serializable
data class Doing(
    val title: String,
    val subtitle: String? = null,
    val picture: String? = null,
    val badges: List<DoingBadge> = emptyList(),
    /** For what goes on now: since when. */
    val since: Long? = null,
)

/** [sign] names the small picture before it. */
@Immutable @Serializable
data class DoingBadge(val sign: String, val text: String)

/** A part of someone's Board; each game has a line of its own or only its cover. */
@Immutable @Serializable
data class BoardPart(val title: String, val lines: Boolean = false, val games: List<BoardGame> = emptyList())

@Immutable @Serializable
data class BoardGame(
    val name: String,
    val cover: String? = null,
    /** Only an icon: shown whole, not stretched over the tile. */
    val small: Boolean = false,
    val made: String? = null,
    val about: String? = null,
    val themes: String? = null,
    val comment: String? = null,
    val tags: List<String> = emptyList(),
)

/** The safety limits want a yes first. */
@Immutable @Serializable
data class Question(val title: String, val text: String)

@Immutable @Serializable
data class Profile(
    val id: String,
    val me: Boolean = false,
    val bot: Boolean = false,
    val username: String,
    val globalName: String = "",
    val server: ProfileLook? = null,
    val serverId: String? = null,
    val serverName: String? = null,
    val global: ProfileLook,
    val tag: Tag? = null,
    val status: String = "offline",
    val lastSeen: String? = null,
    val line: StatusText = StatusText(),
    val devices: List<String> = emptyList(),
    val relation: String? = null,
    val created: Long = 0,
    val joined: Long? = null,
    val friendsSince: Long? = null,
    val roles: List<Role> = emptyList(),
    val canNick: Boolean = false,
    val nick: String? = null,
    val friendNick: String? = null,
    val note: String? = null,
    val doing: List<Doing> = emptyList(),
    /** What they did lately; none until it is in. */
    val recent: List<Doing>? = null,
    val recentFailed: Boolean = false,
    val board: List<BoardPart> = emptyList(),
    val connections: List<Linked> = emptyList(),
    val friends: List<Common>? = null,
    val servers: List<Common>? = null,
    val groups: List<Common> = emptyList(),
    /** A bot's app can be added, here or on [appPage]. */
    val app: Boolean = false,
    val appPage: String? = null,
    val loading: Boolean = false,
    val ask: Question? = null,
    val error: String? = null,
)

/** The account's own profile, to edit. */
@Immutable @Serializable
data class MyProfile(
    val username: String,
    val globalName: String,
    val name: String = "",
    val avatar: String,
    val pronouns: String = "",
    /** None while it is being asked for. */
    val bio: String? = null,
    val status: String = "",
    val emoji: String? = null,
)

/** Someone or something that removed the account. */
@Immutable @Serializable
data class Gone(
    val name: String,
    val icon: String? = null,
    val what: String,
    val at: Long = 0,
    val whileClosed: Boolean = false,
)

@Immutable @Serializable
data class ServerMenu(
    val id: String,
    val name: String,
    val icon: String? = null,
    val owner: Boolean = false,
    val canInvite: Boolean = false,
    val unread: Boolean = false,
    val muted: Boolean = false,
    /** When that ends, if it does. */
    val mutedUntil: Long? = null,
    /** What notifies: 0 all, 1 mentions, 2 nothing. */
    val level: Int = 0,
    val suppressEveryone: Boolean = false,
    val suppressRoles: Boolean = false,
    val muteEvents: Boolean = false,
    val hideMuted: Boolean = false,
    val mobilePush: Boolean = true,
    val settings: Boolean = false,
    /** Whether channels can be made and moved. */
    val channels: Boolean = false,
    val me: String? = null,
)

@Immutable @Serializable
data class ChannelMenu(
    val id: String,
    val name: String,
    val category: Boolean = false,
    val unread: Boolean = false,
    val muted: Boolean = false,
    /** When that ends, if it does. */
    val mutedUntil: Long? = null,
    val level: Int = 3,
    val canInvite: Boolean = false,
    val server: String? = null,
    val manage: Boolean = false,
    val roles: Boolean = false,
    val me: String? = null,
    /** It is a thread or a post. */
    val thread: ThreadState? = null,
    /** It has a list of threads. */
    val threads: Boolean = false,
)

@Immutable @Serializable
data class Named(val id: String, val name: String)

/** Where a bot's app can be added. */
@Immutable @Serializable
data class AddingApp(
    val name: String,
    val text: String,
    val servers: List<Named> = emptyList(),
    val at: Int = 0,
    val toAccount: Boolean = false,
)

@Immutable @Serializable
data class InviteChoices(
    val channels: List<Named> = emptyList(),
    val ages: List<String> = emptyList(),
    val age: Int = 0,
    val uses: List<String> = emptyList(),
)

/** Where an invite leads. */
@Immutable @Serializable
data class Invited(
    val server: String? = null,
    val name: String? = null,
    val icon: String? = null,
    val members: Int? = null,
    val online: Int? = null,
    val joined: Boolean = false,
    val error: String? = null,
)

/** A message in the inbox. */
@Immutable @Serializable
data class Letter(
    val id: String,
    val name: String,
    val color: Int? = null,
    val avatar: String,
    val looks: Looks? = null,
    val millis: Long = 0,
    val text: List<Span> = emptyList(),
    val attached: Boolean = false,
)

@Immutable @Serializable
data class UnreadCard(
    val channel: String,
    val place: String,
    val mentions: Int = 0,
    val earlier: Int = 0,
    val messages: List<Letter> = emptyList(),
)

@Immutable @Serializable
data class Mention(val channel: String, val place: String, val message: Letter)

@Immutable @Serializable
data class Mentions(
    val mentions: List<Mention> = emptyList(),
    val loading: Boolean = true,
    val more: Boolean = false,
    val error: String? = null,
    val server: String? = null,
    val notified: String = "any",
    val roles: Boolean = true,
    val everyone: Boolean = true,
)
