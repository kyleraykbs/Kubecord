package io.github.kyleraykbs.kubecord

import androidx.compose.runtime.Immutable
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

/** What the Rust side answers about conversations:
 * `crates/kc-android/src/view/parts.rs` and `app/chat.rs`, field for field. */

/** An emoji on a button or answer: [text], or the picture at [url]. */
@Immutable @Serializable
data class SmallEmoji(val text: String = "", val url: String? = null)

@Immutable @Serializable
data class PollAnswer(
    val id: Int,
    val text: String,
    val emoji: SmallEmoji? = null,
    val votes: String = "",
    val percent: Int = 0,
    val mine: Boolean = false,
    val won: Boolean = false,
)

@Immutable @Serializable
data class Poll(
    val question: String,
    val hint: String = "",
    val answers: List<PollAnswer> = emptyList(),
    val several: Boolean = false,
    val closed: Boolean = false,
    val voted: Boolean = false,
    val votes: String = "",
    val left: String? = null,
)

@Immutable @Serializable
data class Choice(
    val label: String,
    val value: String,
    val detail: String = "",
    val emoji: SmallEmoji? = null,
    val chosen: Boolean = false,
)

/** A piece of an app's message; [kind] says which of the rest it has. */
@Immutable @Serializable
data class Part(
    val kind: String,
    val parts: List<Part> = emptyList(),
    val accessory: Part? = null,
    val text: List<Span> = emptyList(),
    val label: String? = null,
    val emoji: SmallEmoji? = null,
    val style: String? = null,
    val url: String? = null,
    val id: String? = null,
    val component: Int? = null,
    val disabled: Boolean = false,
    val choices: List<Choice> = emptyList(),
    val min: Int = 1,
    val max: Int = 1,
    val pictures: List<Picture> = emptyList(),
    val height: Int = 0,
    val files: List<FileRow> = emptyList(),
    val color: Int? = null,
    val line: Boolean = false,
    val large: Boolean = false,
)

/** Something to put in place of what is typed: [from]..[to] in the text. */
@Immutable @Serializable
data class Suggestion(
    val title: String,
    val detail: String = "",
    val icon: String? = null,
    val glyph: String? = null,
    val display: String = "",
    val raw: String = "",
    val trail: Boolean = false,
    /** The command option a file is to be picked for. */
    val file: String? = null,
    val from: Int = 0,
    val to: Int = 0,
)

@Immutable @Serializable
data class Suggestions(val items: List<Suggestion> = emptyList(), val hint: Boolean = false)

/** [tokens]: what is shown, and what that is sent as. */
@Immutable @Serializable
data class EditText(val text: String, val tokens: List<List<String>> = emptyList())

@Immutable @Serializable
data class Gif(
    val id: String = "",
    val url: String = "",
    val src: String = "",
    @SerialName("gif_src") val gifSrc: String = "",
    val preview: String = "",
    val width: Int = 0,
    val height: Int = 0,
    val video: Boolean = false,
)

@Immutable @Serializable
data class StickerGroup(val name: String, val stickers: List<StickerChoice>)

@Immutable @Serializable
data class StickerChoice(val id: String, val name: String, val tags: String = "", val sticker: Sticker)

@Immutable @Serializable
data class AppCommand(val id: String, val name: String, val app: String? = null)

@Immutable @Serializable
data class Destination(val id: String, val title: String, val place: String? = null)

/** A message away from its channel. */
@Immutable @Serializable
data class Found(val channel: String, val place: String = "", val message: MessageRow)

@Immutable @Serializable
data class SearchPage(val total: Int = 0, val next: Int = 0, val found: List<Found> = emptyList())

@Immutable @Serializable
data class SearchHint(val title: String, val detail: String = "", val insert: String, val from: Int, val to: Int)

@Immutable @Serializable
data class Post(val id: String, val name: String, val millis: Long = 0, val unread: Boolean = false, val mentions: Int = 0)

@Immutable @Serializable
data class Forum(val title: String, val topic: String? = null, val posts: List<Post> = emptyList())

/** A form an app opened. */
@Immutable @Serializable
data class AppForm(val title: String, val app: String = "", val text: String = "", val fields: List<FormField> = emptyList())

@Immutable @Serializable
data class FormField(
    /** `text`, `select`, `files` or `unknown`. */
    val kind: String,
    val label: String = "",
    val detail: String = "",
    val required: Boolean = false,
    /** Its place among those submitted. */
    val field: Int? = null,
    val value: String = "",
    val placeholder: String = "",
    val long: Boolean = false,
    val min: Int = 0,
    val max: Int = 4000,
    val choices: List<Choice> = emptyList(),
)

/** What was typed and not sent, and what each completed part is sent as. */
@Serializable
data class Draft(val text: String, val tokens: List<List<String>> = emptyList())

@Serializable
data class Drafts(val account: String, val drafts: Map<String, Draft> = emptyMap())

@Immutable @Serializable
data class Link(val channel: String, val message: String)

@Immutable @Serializable
data class MediaLink(val url: String, val name: String, val video: Boolean = false)

@Immutable @Serializable
data class Version(val text: List<Span> = emptyList(), val millis: Long = 0)

@Immutable @Serializable
data class Game(val name: String, val icon: String? = null)

/** The message a link leads to; [instead] of text, what it holds. */
@Immutable @Serializable
data class LinkedMessage(
    val channel: String,
    val message: String,
    val name: String,
    val color: Int? = null,
    val avatar: String,
    val millis: Long = 0,
    val text: List<Span> = emptyList(),
    val instead: String? = null,
    val picture: Picture? = null,
    val place: String = "",
)

/** The server an invite leads to, made at [since]. */
@Immutable @Serializable
data class Invitation(
    val code: String,
    val server: String,
    val name: String,
    val icon: String? = null,
    val online: Int = 0,
    val members: Int = 0,
    val since: Long = 0,
    val joined: Boolean = false,
)

@Immutable @Serializable
data class Reactor(val name: String, val username: String, val avatar: String)

@Immutable @Serializable
data class Reactors(val people: List<Reactor> = emptyList(), val more: Int = 0)

/** A stretch of code in one colour. */
@Immutable @Serializable
data class CodeRun(val text: String, val color: Int, val bold: Boolean = false, val italic: Boolean = false)

@Serializable
data class KeepPair(val text: String, val media: String)

@Serializable
data class LogKinds(val viewed: Boolean, val notifying: Boolean, val other: Boolean, val pinned: Boolean)

/** kc-app's `LoggerPrefs`, by its own names. */
@Serializable
data class LogPrefs(
    val viewed: KeepPair,
    val notifying: KeepPair,
    val other: KeepPair,
    @SerialName("pinned_servers") val pinnedServers: KeepPair,
    @SerialName("pinned_dms") val pinnedDms: KeepPair,
    @SerialName("pinned_people") val pinnedPeople: KeepPair,
    @SerialName("per_message_mb") val perMessage: Int,
    @SerialName("week_cap_mb") val week: Int,
    @SerialName("month_cap_mb") val month: Int,
    @SerialName("year_cap_mb") val year: Int,
    val collect: LogKinds,
)

@Serializable
data class LogKeep(val key: String, val label: String)

@Serializable
data class LogState(
    val prefs: LogPrefs,
    val keeps: List<LogKeep>,
    val messages: Long = 0,
    val deleted: Long = 0,
    val bytes: Long = 0,
)
