package io.github.kyleraykbs.kubecord

import androidx.compose.runtime.Immutable
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** What the Rust side answers: `crates/kc-android/src/view.rs`, field for field. */
val json = Json {
    ignoreUnknownKeys = true
    coerceInputValues = true
}

@Immutable @Serializable
data class SessionState(
    val signedIn: Boolean = false,
    /** What the Rust side calls the account shown. */
    val account: String = "",
    val ready: Boolean = false,
    val signedOut: Boolean = false,
    val connection: String = "",
    val name: String? = null,
    val avatar: String? = null,
    val id: String? = null,
    val username: String? = null,
    /** Its own: online, idle, dnd or invisible. */
    val status: String = "online",
    val line: StatusText? = null,
    /** Its emoji as [EmojiSheet] gives it. */
    val emoji: String? = null,
)

@Immutable @Serializable
data class LoginState(
    val code: Boolean = false,
    val prompt: String? = null,
    val canText: Boolean = false,
    val busy: Boolean = false,
    val loginError: String? = null,
    val passwordError: String? = null,
    val codeError: String? = null,
    val error: String? = null,
)

@Immutable @Serializable
data class Server(
    val id: String,
    val name: String,
    val icon: String? = null,
    val unread: Boolean = false,
    val mentions: Int = 0,
)

@Immutable @Serializable
data class RailItem(
    val folder: String? = null,
    val name: String? = null,
    val color: Int? = null,
    val servers: List<Server> = emptyList(),
)

@Immutable @Serializable
data class ChannelRow(
    val id: String,
    val name: String,
    val kind: String,
    val opens: Boolean,
    val unread: Boolean = false,
    val mentions: Int = 0,
    val muted: Boolean = false,
    /** The account may not view it. */
    val hidden: Boolean = false,
)

@Immutable @Serializable
data class Section(val id: String? = null, val name: String? = null, val channels: List<ChannelRow> = emptyList())

@Immutable @Serializable
data class DmRow(
    val id: String,
    val name: String,
    val avatar: String? = null,
    val status: String? = null,
    /** Their custom status, or what they are doing. */
    val line: StatusText? = null,
    val people: Int? = null,
    val unread: Boolean = false,
    val mentions: Int = 0,
    /** The other person; none for a group. */
    val user: String? = null,
    val looks: Looks? = null,
    val pinned: Boolean = false,
    val muted: Boolean = false,
    val mutedUntil: Long? = null,
)

@Immutable @Serializable
data class Span(
    val text: String = "",
    val style: Int = 0,
    val link: String? = null,
    val mention: Int? = null,
    val emoji: String? = null,
    val time: Long? = null,
    val format: String? = null,
    /** A code block's language. */
    val language: String? = null,
) {
    fun has(bit: Int) = style and bit != 0
    val heading get() = (style shr 9) and 3

    companion object {
        const val BOLD = 1
        const val ITALIC = 1 shl 1
        const val UNDERLINE = 1 shl 2
        const val STRIKE = 1 shl 3
        const val CODE = 1 shl 4
        const val CODE_BLOCK = 1 shl 5
        const val SPOILER = 1 shl 6
        const val QUOTE = 1 shl 7
        const val SUBTEXT = 1 shl 8
    }
}

@Immutable @Serializable
data class Picture(
    val x: Int,
    val y: Int,
    val width: Int,
    val height: Int,
    val url: String,
    val full: String,
    val video: Boolean = false,
    /** The video's file, to play here. */
    val play: String? = null,
    /** Without one: the site's own player. With neither, [full] is opened. */
    val web: WebVideo? = null,
    /** The moving picture [url] is a still of. */
    val moving: String? = null,
    /** The silent, looping video [url] is a still of. */
    val clip: String? = null,
    val spoiler: Boolean = false,
    val alt: String? = null,
    /** All that were sent together with it, once it is opened from among them. */
    @kotlinx.serialization.Transient val album: List<Picture> = emptyList(),
)

/** A video in its site's embedded player ([player], on [origin]). */
@Immutable @Serializable
data class WebVideo(val player: String, val origin: String, /** Made for phones. */ val tall: Boolean = false)

@Immutable @Serializable
data class FileRow(
    val name: String, val size: Long = 0, val url: String, val plays: Boolean = false,
    /** Text, to be read here. */
    val reads: Boolean = false,
    /** A recorded voice message. */
    val voice: Voice? = null,
)

/** [levels]: its loudness over time, 0 to 255. */
@Immutable @Serializable
data class Voice(val seconds: Double = 0.0, val levels: List<Int> = emptyList())

@Immutable @Serializable
data class Field(val name: String, val text: List<Span> = emptyList())

@Immutable @Serializable
data class Card(
    val color: Int? = null,
    val site: String? = null,
    val author: String? = null,
    val authorIcon: String? = null,
    val title: String? = null,
    val url: String? = null,
    val text: List<Span> = emptyList(),
    val fields: List<Field> = emptyList(),
    /** Small, beside the text. */
    val thumbnail: Picture? = null,
    val picture: Picture? = null,
    val footer: String? = null,
    /** When it happened, after the footer. */
    val millis: Long? = null,
)

@Immutable @Serializable
data class Sticker(val name: String, val url: String? = null, /** `picture`, `apng` or `lottie`. */ val kind: String = "picture")

@Immutable @Serializable
data class ReactionChip(
    val text: String,
    val emoji: String? = null,
    val count: Int,
    val mine: Boolean = false,
    /** What to react with to add to it. */
    val key: String = text,
    /** Only super reactions. */
    val burst: Boolean = false,
)

@Immutable @Serializable
data class EmojiGroup(val name: String, val emojis: List<EmojiChoice>)

/** [name] is what it is found by; [url] a server emoji's picture. */
@Immutable @Serializable
data class EmojiChoice(
    val key: String,
    val name: String,
    val url: String? = null,
    /** What it is in a message, where that is not [key]. */
    val raw: String? = null,
)

@Immutable @Serializable
data class Reply(val name: String, val text: String, /** While it exists. */ val id: String? = null)

@Immutable @Serializable
data class MessageRow(
    val id: String,
    val key: String,
    /** Who wrote it, where that is someone with a profile. */
    val user: String? = null,
    val name: String,
    val color: Int? = null,
    val avatar: String,
    val looks: Looks? = null,
    val bot: Boolean = false,
    val millis: Long = 0,
    val continued: Boolean = false,
    val system: String? = null,
    val reply: Reply? = null,
    val text: List<Span> = emptyList(),
    val jumbo: Boolean = false,
    val edited: Boolean = false,
    val pictures: List<Picture> = emptyList(),
    val picturesHeight: Int = 0,
    val files: List<FileRow> = emptyList(),
    val cards: List<Card> = emptyList(),
    val stickers: List<Sticker> = emptyList(),
    val poll: Poll? = null,
    val parts: List<Part> = emptyList(),
    val forwarded: Boolean = false,
    val pinned: Boolean = false,
    val thinking: Boolean = false,
    val ephemeral: Boolean = false,
    /** The thread it leads to. */
    val thread: String? = null,
    /** Has link previews this account may take off. */
    val removable: Boolean = false,
    val unsupported: Boolean = false,
    val reactions: List<ReactionChip> = emptyList(),
    val sent: String = "sent",
    val nonce: String? = null,
    val mentionsMe: Boolean = false,
    val mine: Boolean = false,
    /** The text to edit, of a message that can be. */
    val raw: String? = null,
    /** The text as Discord has it. */
    val source: String? = null,
    /** Links to messages, invites, and media no embed shows. */
    val linked: List<Link> = emptyList(),
    val invites: List<String> = emptyList(),
    val media: List<MediaLink> = emptyList(),
    /** The sticker to greet someone who joined with. */
    val wave: Sticker? = null,
    /** Deleted on Discord, kept by the message log. */
    val deleted: Boolean = false,
    /** What the text was before it was edited, oldest first. */
    val versions: List<Version> = emptyList(),
    val game: Game? = null,
)

@Immutable @Serializable
data class Chat(
    val id: String,
    val title: String,
    val private: Boolean = false,
    val topic: String? = null,
    val canSend: Boolean = false,
    val canAttach: Boolean = false,
    val canReact: Boolean = false,
    val canManage: Boolean = false,
    val uploadLimit: Long = 0,
    val loading: Boolean = false,
    /** Its messages could not be fetched, and whether as they may not be read. */
    val failed: Boolean = false,
    val refused: Boolean = false,
    /** What was written before may not be read. */
    val noHistory: Boolean = false,
    val reachedTop: Boolean = false,
    val loaded: Boolean = false,
    /** The server it is in; none for a DM. */
    val server: String? = null,
    val canPin: Boolean = false,
    val canPoll: Boolean = false,
    val canVoice: Boolean = false,
    /** The messages stop short of the newest ones. */
    val detached: Boolean = false,
    val slowmode: Int? = null,
    val slowUntil: Long? = null,
    /** A message request, and whether Discord takes it for spam. */
    val request: Boolean? = null,
    /** The last message read before the channel was opened. */
    val unreadAfter: String? = null,
    /** Buttons and menus whose app has not answered yet. */
    val busy: List<String> = emptyList(),
    /** It has a list of threads, and whether one can be started from a message. */
    val threads: Boolean = false,
    val canThread: Boolean = false,
    /** It is a thread or a post itself. */
    val thread: ThreadState? = null,
    val messages: List<MessageRow> = emptyList(),
)

/** A text too long for one message, and why it cannot go in some way. */
@Immutable @Serializable
data class TooLong(
    val length: Int,
    val limit: Int,
    val parts: Int,
    val slowmode: Boolean = false,
    val mayAttach: Boolean = false,
    val filesFull: Boolean = false,
    /** What a file of it holds. */
    val text: String = "",
) {
    val asFile get() = mayAttach && !filesFull

    val reason get() = listOfNotNull(
        "Slowmode is on here, so it can't be split.".takeIf { slowmode },
        if (!mayAttach) "You can't attach files here." else "There is no room for another file.".takeIf { filesFull },
    ).joinToString(" ")
}

@Serializable
data class Sender(val id: String, val name: String, val avatar: String)

@Serializable
data class Event(
    val type: String,
    val what: List<String> = emptyList(),
    val text: String = "",
    val page: String = "",
    val userAgent: String = "",
    val token: String = "",
    val name: String = "",
    // The connection.
    val inMs: Long = 0,
    val state: String = "",
    // Notifications.
    val channel: String = "",
    val kind: String = "",
    val title: String = "",
    val group: Boolean = false,
    val picture: String? = null,
    val message: String = "",
    val sender: Sender? = null,
    val millis: Long = 0,
    val upTo: String = "",
    /** The account it is about. */
    val account: String = "",
) {
    /** One conversation of one account. */
    val place get() = if (account.isEmpty()) channel else "$account/$channel"

    // Holds the token once: never let it be printed.
    override fun toString() = "Event($type)"
}
