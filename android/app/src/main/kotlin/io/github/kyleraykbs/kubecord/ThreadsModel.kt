package io.github.kyleraykbs.kubecord

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.SnapshotStateMap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import org.json.JSONArray

/** A thread or post being written. It stays as it is until it is made. */
@Stable
class NewThread(val channel: String, /** The message it is about. */ val from: String?) {
    var name by mutableStateOf("")
    var text by mutableStateOf("")
    var tags by mutableStateOf(emptySet<String>())
    var private by mutableStateOf(false)
    var sending by mutableStateOf(false)
    var failed by mutableStateOf<String?>(null)
    /** It was given the name and text it starts with. */
    var begun = false
}

/** Making threads and posts, and what is done with them. */
class ThreadsModel(
    private val scope: CoroutineScope,
    private val talk: ChatModel,
    /** The files picked, by the channel they are for. */
    private val uploads: SnapshotStateMap<String, List<Upload>>,
    private val made: (NewThread, MadeThread) -> Unit,
    private val failed: (NewThread) -> Unit,
) {
    /** Counts the times something changed in the channels. */
    var changes by mutableIntStateOf(0)

    private val written = HashMap<Pair<String, String?>, NewThread>()

    fun writing(channel: String, from: String?) = written.getOrPut(channel to from) { NewThread(channel, from) }

    fun forget() = written.clear()

    fun make(new: NewThread, post: Boolean) {
        if (new.sending) return
        new.sending = true
        new.failed = null
        val files = if (post) uploads[new.channel].orEmpty() else emptyList()
        scope.launch {
            val answer = if (post) talk.find<MadeThread>(
                "makePost", "channel" to new.channel, "name" to new.name, "text" to new.text, "tags" to JSONArray(new.tags),
                "files" to JSONArray(files.map(Upload::toJson)), "clean" to Prefs.cleanLinks,
            ) else talk.find<MadeThread>(
                "startThread", "channel" to new.channel, "from" to new.from, "name" to new.name, "private" to new.private,
                "text" to new.text, "clean" to Prefs.cleanLinks,
            )
            new.sending = false
            answer.onSuccess {
                written.remove(new.channel to new.from)
                if (post) uploads.remove(new.channel)
                made(new, it)
            }.onFailure {
                new.failed = it.message
                failed(new)
            }
        }
    }
}

/** What is listed of one forum's posts, or of one channel's threads. */
@Stable
class PostList(val channel: String, private val talk: ChatModel, private val scope: CoroutineScope, private val scale: Float) {
    var forum by mutableStateOf<Forum?>(null)
        private set

    /** `activity` or `creation`; none: as the forum has it. */
    var order by mutableStateOf<String?>(null)
        private set
    var tags by mutableStateOf(emptySet<String>())
        private set

    /** The name looked for, and what was found; none: all are listed. */
    var sought by mutableStateOf("")
        private set
    var found by mutableStateOf<List<String>?>(null)
        private set
    var seeking by mutableStateOf(false)
        private set

    /** Whether closed ones are on their way, how many came, and if there are more. */
    var loading by mutableStateOf(false)
        private set
    var answered by mutableIntStateOf(0)
        private set
    var more by mutableStateOf(true)
        private set
    var failed by mutableStateOf<String?>(null)
        private set

    /** The closed ones that came, and the open ones that were listed: one of
     * those that is closed goes below. */
    private var known = linkedSetOf<String>()
    private var most = PAGE
    private val previewed = HashSet<String>()
    private var asking: Job? = null

    /** Lists again what is there now. */
    suspend fun read() {
        val wanted = tags to found
        val read = talk.forum(channel, order, tags, most, known, found, scale) ?: return
        // Something else is wanted by now, and is read for that.
        if (wanted != tags to found) return
        if (found == null) known += read.posts.map { it.id }
        forum = read
    }

    private fun again() {
        scope.launch { read() }
    }

    fun sort(by: String) {
        order = by
        again()
    }

    fun turn(tag: String) {
        tags = if (tag in tags) tags - tag else tags + tag
        restart()
        if (found != null) seek(sought) else again()
    }

    private fun restart() {
        asking?.cancel()
        loading = false
        failed = null
        known = linkedSetOf()
        answered = 0
        more = true
        most = PAGE
    }

    /** The end of the open ones that are listed was reached. */
    fun showMore() {
        most += PAGE
        again()
    }

    /** The next closed ones. */
    fun loadClosed() {
        if (loading || !more) return
        loading = true
        failed = null
        asking = scope.launch {
            talk.find<ThreadPage>("closedThreads", "channel" to channel, "tags" to JSONArray(tags), "offset" to answered).onSuccess {
                known += it.threads
                answered += it.threads.size
                more = it.more && it.threads.isNotEmpty()
            }.onFailure { failed = it.message }
            loading = false
            read()
        }
    }

    /** Those with [name] in their name, open and closed; all when it is blank. */
    fun seek(name: String) {
        sought = name.trim()
        asking?.cancel()
        loading = false
        failed = null
        seeking = false
        if (sought.isEmpty()) {
            found = null
            return again()
        }
        seeking = true
        asking = scope.launch {
            talk.find<ThreadPage>("findThreads", "channel" to channel, "tags" to JSONArray(tags), "name" to sought)
                .onSuccess { found = it.threads }.onFailure { failed = it.message }
            seeking = false
            read()
        }
    }

    /** These are in view: how they start is asked for once. */
    fun look(posts: List<String>) {
        val new = posts.filter(previewed::add)
        if (new.isNotEmpty()) talk.previewPosts(channel, new)
    }

    private companion object {
        const val PAGE = 40
    }
}
