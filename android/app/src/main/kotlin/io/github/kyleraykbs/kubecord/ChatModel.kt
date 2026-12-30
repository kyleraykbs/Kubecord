package io.github.kyleraykbs.kubecord

import android.util.LruCache
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.serializer
import org.json.JSONArray
import org.json.JSONObject

/** What Discord answered instead of what was asked for. */
class Refused(message: String) : Exception(message)

/** A conversation beyond its messages: suggestions, pickers, polls, apps,
 * pins, search and moving about (`crates/kc-android/src/app/chat.rs`). */
class ChatModel(
    private val scope: CoroutineScope,
    private val order: CoroutineDispatcher,
    private val bridge: Bridge,
    private val channel: () -> String?,
) {
    /** What could stand in place of the word being typed. */
    var suggestions by mutableStateOf(Suggestions())
        private set
    private var before: String? = null

    /** What was completed in each channel's draft (and in the edit): what it
     * shows, and what that is sent as. */
    val tokens = mutableStateMapOf<String, List<Pair<String, String>>>()

    /** Whether the reply being written pings who it answers. */
    var ping by mutableStateOf(true)

    var form by mutableStateOf<AppForm?>(null)
        private set

    /** A message to bring into view. */
    var jumpTo by mutableStateOf<String?>(null)

    /** The GIFs marked with a star, once they were asked for. */
    var favorites by mutableStateOf<List<Gif>?>(null)
        private set

    private val tickets = AtomicLong()
    private val waiting = ConcurrentHashMap<Long, CompletableDeferred<JSONObject>>()

    fun onEvent(type: String, text: String): Boolean {
        when (type) {
            "answer" -> {
                val answer = JSONObject(text)
                waiting.remove(answer.getLong("ticket"))?.complete(answer)
            }
            "completions" -> scope.launch { before?.let(::look) }
            "form" -> scope.launch { form = json.decodeFromString(AppForm.serializer(), JSONObject(text).getJSONObject("form").toString()) }
            "jump" -> scope.launch { if (JSONObject(text).getString("channel") == channel()) jumpTo = JSONObject(text).getString("message") }
            "favorites" -> scope.launch { loadFavorites() }
            else -> return false
        }
        return true
    }

    fun forget() {
        suggestions = Suggestions()
        before = null
        tokens.clear()
        form = null
        jumpTo = null
        favorites = null
        for (ticket in waiting.keys) waiting.remove(ticket)?.cancel()
    }

    suspend inline fun <reified T : Any> read(what: String, vararg fields: Pair<String, Any?>): T? =
        json.decodeFromString(serializer<T?>(), ask(what, *fields))

    @PublishedApi internal suspend fun ask(what: String, vararg fields: Pair<String, Any?>): String =
        withContext(order) { bridge.ask(what, *fields) }

    private fun tell(what: String, vararg fields: Pair<String, Any?>) {
        scope.launch(order) { bridge.ask(what, *fields) }
    }

    /** Marks the open channel read and takes the "NEW" line away. */
    fun readNew(channel: String) = tell("readNew", "channel" to channel)

    /** Asks something Discord has to answer. */
    suspend inline fun <reified T> find(what: String, vararg fields: Pair<String, Any?>): Result<T> = runCatching {
        json.decodeFromString(serializer<T>(), later(what, *fields))
    }.onFailure { if (it is kotlinx.coroutines.CancellationException) throw it }

    @PublishedApi internal suspend fun later(what: String, vararg fields: Pair<String, Any?>): String {
        val question = JSONObject().put("do", what)
        for ((name, value) in fields) question.put(name, value ?: JSONObject.NULL)
        val ticket = tickets.incrementAndGet()
        val answer = CompletableDeferred<JSONObject>()
        waiting[ticket] = answer
        try {
            tell("later", "ticket" to ticket, "ask" to question)
            val came = answer.await()
            if (came.has("error")) throw Refused(came.getString("error"))
            return came.opt("value")?.toString() ?: "null"
        } finally {
            waiting.remove(ticket)
        }
    }

    // -- typing

    /** Suggests for the text up to the cursor; none when it is not typed in. */
    fun look(text: String?) {
        before = text
        val word = text?.substringAfterLast(' ')?.substringAfterLast('\n').orEmpty()
        if (text == null || !text.startsWith("/") && word.firstOrNull() !in listOf('@', '#', ':')) {
            suggestions = Suggestions()
            return
        }
        scope.launch {
            val found = read<Suggestions>("complete", "before" to text) ?: Suggestions()
            if (before == text) suggestions = found
        }
    }

    fun note(key: String, shown: String, sent: String) {
        if (shown.isEmpty() || shown == sent) return
        tokens[key] = tokens[key].orEmpty().filter { it.first != shown } + (shown to sent)
    }

    fun tokensFor(key: String) = JSONArray(tokens[key].orEmpty().map { JSONArray(listOf(it.first, it.second)) })

    fun commandFile(option: String, file: Upload) = tell("commandFile", "option" to option, "file" to file.toJson())

    // -- pickers

    fun emojiOpened() = tell("emojiOpened")

    fun gifsOpened() {
        tell("gifsOpened")
        if (favorites == null) scope.launch { loadFavorites() }
    }

    private suspend fun loadFavorites() {
        find<List<Gif>>("favoriteGifs").onSuccess { favorites = it }
    }

    suspend fun gifs(query: String) = find<List<Gif>>("gifs", "query" to query.ifBlank { null })

    fun isFavorite(gif: Gif) = favorites.orEmpty().any { it.url == gif.url || gif.src.isNotEmpty() && it.src == gif.src }

    /** [query] is what was searched for. */
    fun favorite(gif: Gif, on: Boolean, query: String = "") {
        favorites = if (on) listOf(gif) + favorites.orEmpty()
        else favorites.orEmpty().filterNot { it.url == gif.url || gif.src.isNotEmpty() && it.src == gif.src }
        tell("favoriteGif", "gif" to gif.toJson(), "favorite" to on, "query" to query)
    }

    /** The favourites that answer [query], the best first. */
    suspend fun searchFavorites(query: String): List<Gif> = read<List<Gif>>("searchFavorites", "query" to query).orEmpty()
    suspend fun gifWords(gif: Gif): String = read<String>("gifWords", "gif" to gif.toJson()).orEmpty()
    suspend fun nameGif(gif: Gif, words: String) {
        withContext(order) { bridge.ask("nameGif", "gif" to gif.toJson(), "words" to words) }
    }

    suspend fun unreadGif() = read<UnreadGif>("unreadGif") ?: UnreadGif()

    /** Off the main thread; [texts] is none when it cannot be read. */
    suspend fun gifRead(gif: Gif, texts: List<String>?) {
        // The list of words is gone through: not in the way of other requests.
        withContext(Dispatchers.IO) { bridge.ask("gifRead", "gif" to gif.toJson(), "texts" to texts?.let(::JSONArray)) }
    }

    suspend fun captionsRead(): Int = read<Int>("captionsRead") ?: 0
    suspend fun clearCaptions() {
        withContext(order) { bridge.ask("clearCaptions") }
    }

    fun sendGif(gif: Gif, query: String, favorite: Boolean) =
        tell("sendGif", "channel" to channel(), "gif" to gif.toJson(), "query" to query, "favorite" to favorite)

    private fun Gif.toJson() = JSONObject(json.encodeToString(Gif.serializer(), this))

    suspend fun stickers() = read<List<StickerGroup>>("stickers").orEmpty()
    suspend fun stickerPacks() = find<List<StickerGroup>>("stickerPacks")

    fun sendSticker(sticker: StickerChoice, replyTo: String?) =
        tell("sendSticker", "channel" to channel(), "sticker" to sticker.id, "replyTo" to replyTo, "mention" to ping)

    // -- apps

    fun use(message: MessageRow, part: Part, values: List<String>? = null) = tell(
        "useComponent", "channel" to channel(), "message" to message.id, "component" to part.component,
        "id" to part.id, "values" to values?.let { JSONArray(it) },
    )

    /** [filled]: one for each field that is submitted, in order. */
    fun submit(filled: List<JSONObject>) {
        form = null
        tell("submitForm", "fields" to JSONArray(filled))
    }

    fun closeForm() {
        form = null
    }

    suspend fun messageCommands() = read<List<AppCommand>>("messageCommands").orEmpty()
    fun run(command: AppCommand, message: MessageRow) =
        tell("runMessageCommand", "command" to command.id, "message" to message.id)

    fun dismiss(message: MessageRow) = tell("dismiss", "channel" to channel(), "message" to message.id)

    // -- polls

    fun vote(message: MessageRow, answers: Collection<Int>) =
        tell("vote", "channel" to channel(), "message" to message.id, "answers" to JSONArray(answers))

    fun endPoll(message: MessageRow) = tell("endPoll", "channel" to channel(), "message" to message.id)

    fun createPoll(question: String, answers: List<Pair<String, String?>>, hours: Int, several: Boolean) = tell(
        "createPoll", "channel" to channel(), "question" to question, "hours" to hours, "several" to several,
        "answers" to JSONArray(answers.map { JSONObject().put("text", it.first).put("emoji", it.second ?: JSONObject.NULL) }),
    )

    // -- messages

    fun pin(message: MessageRow, pinned: Boolean) =
        tell("pin", "channel" to channel(), "message" to message.id, "pinned" to pinned)

    fun removePreviews(message: MessageRow) = tell("removePreviews", "channel" to channel(), "message" to message.id)

    suspend fun destinations(query: String) = read<List<Destination>>("destinations", "query" to query).orEmpty()

    fun forward(message: MessageRow, to: Collection<String>, note: String) =
        tell("forward", "channel" to channel(), "message" to message.id, "to" to JSONArray(to), "note" to note)

    // -- moving about

    fun jump(channel: String, message: String) = tell("jump", "channel" to channel, "message" to message)
    fun loadNewer() = tell("newer", "channel" to channel())
    fun toPresent() = tell("present", "channel" to channel())

    // -- threads and forums

    fun openForum(id: String) = tell("openForum", "channel" to id)
    fun closeForum() = tell("closeForum")

    /** [known]: the closed ones to list, among others. [found]: only these. */
    suspend fun forum(
        id: String, order: String? = null, tags: Set<String> = emptySet(), most: Int = 0, known: Set<String> = emptySet(),
        found: List<String>? = null, scale: Float = 1f,
    ) = read<Forum>(
        "forum", "channel" to id, "order" to order, "tags" to JSONArray(tags), "most" to most, "closed" to JSONArray(known),
        "found" to found?.let { JSONArray(it) }, "scale" to scale,
    )

    fun previewPosts(id: String, posts: List<String>) = tell("postPreviews", "channel" to id, "posts" to JSONArray(posts))

    suspend fun threadName(channel: String, message: String) = read<String>("threadName", "channel" to channel, "message" to message).orEmpty()

    /** [act]: see [ThreadAct]. [place]: `header`, or `list` from holding it there. */
    fun setThread(id: String, act: String, place: String) = tell("setThread", "thread" to id, "act" to act, "place" to place)

    suspend fun searchHints(text: String, cursor: Int) =
        read<List<SearchHint>>("searchHints", "text" to text, "cursor" to cursor).orEmpty()

    fun answerRequest(accept: Boolean) = tell("answerRequest", "channel" to channel(), "accept" to accept)

    // -- what a message's cards look up

    /** [known]: only what was looked up before. */
    suspend fun linked(link: Link, width: Int, scale: Float, known: Boolean = false) = find<LinkedMessage?>(
        "linked", "channel" to link.channel, "message" to link.message, "width" to width, "scale" to scale, "known" to known,
    ).getOrNull()

    suspend fun invitation(code: String, known: Boolean = false) = find<Invitation?>("invite", "code" to code, "known" to known)

    /** The messages made ready to be shared are not needed any more. */
    fun shareDone() = tell("shareDone")

    fun wave(message: MessageRow) = tell("wave", "channel" to channel(), "message" to message.id)

    suspend fun reactors(message: MessageRow, reaction: ReactionChip) = find<Reactors?>(
        "reactors", "channel" to channel(), "message" to message.id, "emoji" to reaction.key, "burst" to reaction.burst,
    ).getOrNull() ?: Reactors()

    private val colored = LruCache<String, List<CodeRun>>(60)

    fun knownColors(code: String, language: String, dark: Boolean): List<CodeRun>? = colored["$dark $language\n$code"]

    /** [code] in colours; none for a language nobody knows. */
    suspend fun colors(code: String, language: String, dark: Boolean): List<CodeRun>? =
        knownColors(code, language, dark)
            ?: find<List<CodeRun>?>("highlight", "code" to code, "language" to language, "dark" to dark).getOrNull()
                ?.also { colored.put("$dark $language\n$code", it) }

    // -- the message log

    suspend fun log() = find<LogState>("logSettings").getOrNull()

    fun setLog(prefs: LogPrefs) =
        tell("setLogPrefs", "prefs" to JSONObject(json.encodeToString(LogPrefs.serializer(), prefs)))

    fun clearLog() = tell("clearLog")

    fun forgetLogged(message: MessageRow, edits: Boolean) =
        tell("forgetLogged", "channel" to channel(), "message" to message.id, "edits" to edits)
}
