package io.github.kyleraykbs.kubecord

import android.text.format.DateUtils
import androidx.activity.compose.BackHandler
import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.ProvideTextStyle
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged

/** As `kc_app::threads::NAME_LIMIT`. */
private const val NAME_LIMIT = 100

/** Discord takes no more on one post. */
private const val MOST_TAGS = 5

private val ORDERS = listOf("activity" to "Recently Active", "creation" to "Date Posted")

/** A forum's posts, in place of the channel list. */
@Composable
fun ForumList(model: AppModel, id: String, title: @Composable (String, @Composable () -> Unit) -> Unit) {
    BackHandler(!model.chatShown) { model.showForum(null) }
    val posts = rememberPosts(model, id)
    Column {
        Row(verticalAlignment = Alignment.Bottom) {
            IconButton({ model.showForum(null) }) { Icon(painterResource(R.drawable.back), "Back to Channels") }
            title(posts.forum?.title.orEmpty()) {
                if (posts.forum?.canPost == true) IconButton({ model.people.show(Sheet.NewThread(id)) }) {
                    Icon(painterResource(R.drawable.add), "New Post")
                }
            }
        }
        Posts(model, posts, model::openChannel)
    }
}

/** The threads of a text channel, open and closed. */
@Composable
fun ThreadsPage(model: AppModel, page: Page.Threads) {
    val people = model.people
    val posts = rememberPosts(model, page.channel)
    val forum = posts.forum
    PageFrame(forum?.let { "Threads in #${it.title}" } ?: "Threads", people::back, {
        if (forum?.canPost == true || forum?.canPrivate == true) IconButton({ people.show(Sheet.NewThread(page.channel)) }) {
            Icon(painterResource(R.drawable.add), "New Thread")
        }
    }) { Posts(model, posts, people::go) }
}

@Composable
private fun rememberPosts(model: AppModel, channel: String): PostList {
    val scope = rememberCoroutineScope()
    val posts = remember(channel) { PostList(channel, model.talk, scope, model.chatScale) }
    LaunchedEffect(posts, model.threads.changes) { posts.read() }
    return posts
}

@Composable
private fun Posts(model: AppModel, posts: PostList, open: (String) -> Unit) {
    val forum = posts.forum ?: return Spinner()
    val list = rememberLazyListState()
    // Once those in view have settled, not each that scrolls past.
    LaunchedEffect(posts, list) {
        snapshotFlow {
            val unknown = posts.forum?.run { (this.posts + closed).filter { it.unknown }.map { it.id } }.orEmpty().toSet()
            list.layoutInfo.visibleItemsInfo.mapNotNull { it.key as? String }.filter { it in unknown }
        }.distinctUntilChanged().collectLatest {
            if (it.isEmpty()) return@collectLatest
            delay(250)
            posts.look(it)
        }
    }
    val what = if (forum.posted) "posts" else "threads"
    val card: @Composable (Post, Modifier) -> Unit = { post, modifier ->
        PostCard(post, forum, posts.order ?: forum.order, post.id == model.channel, modifier, { model.people.show(Sheet.OfChannel(post.id)) }) { open(post.id) }
    }
    LazyColumn(Modifier.fillMaxSize().imePadding(), list, PaddingValues(8.dp, 4.dp, 8.dp, 24.dp)) {
        item("search") { PostSearch(posts, what) }
        if (forum.posted) item("filter") { PostFilter(posts, forum) }
        if (forum.posted && forum.topic.isNotEmpty()) item("topic") { Guidelines(forum.topic) }
        when {
            posts.seeking -> item("seeking") { Spinner() }
            posts.found != null && forum.posts.isEmpty() -> item("none") { Dim("No $what with this in their name.", Modifier.padding(8.dp, 24.dp)) }
            forum.posts.isEmpty() -> item("none") { Dim("No active $what", Modifier.padding(8.dp, 16.dp)) }
            else -> items(forum.posts, { it.id }) { card(it, Modifier.animateItem()) }
        }
        val failed = posts.failed
        if (posts.seeking) return@LazyColumn
        if (posts.found != null || failed != null && posts.sought.isNotEmpty()) {
            if (failed != null) item("failed") { Refused(failed) { posts.seek(posts.sought) } }
            return@LazyColumn
        }
        // The rest of the open ones, before the closed ones.
        if (forum.posts.size < forum.open) return@LazyColumn item("open ${forum.posts.size}") {
            LaunchedEffect(Unit) { posts.showMore() }
            Box(Modifier.size(1.dp))
        }
        if (forum.closed.isNotEmpty()) {
            item("closed") { Heading(if (forum.posted) "Closed Posts" else "Closed Threads") }
            items(forum.closed, { it.id }) { card(it, Modifier.animateItem()) }
        }
        when {
            failed != null -> item("failed") { Refused(failed, posts::loadClosed) }
            // Reached: the next page.
            posts.more -> item("more ${posts.answered}") {
                LaunchedEffect(Unit) { posts.loadClosed() }
                Spinner()
            }
        }
    }
}

/** What Discord said to a question, and a way to ask again. */
@Composable
private fun Refused(why: String, again: () -> Unit) {
    Column(Modifier.fillMaxWidth().padding(8.dp)) {
        Text(why, color = MaterialTheme.colorScheme.error)
        TextButton(again) { Text("Try Again") }
    }
}

@Composable
private fun PostSearch(posts: PostList, what: String) {
    var text by remember { mutableStateOf(posts.sought) }
    val keyboard = LocalSoftwareKeyboardController.current
    OutlinedTextField(
        text, { text = it.take(NAME_LIMIT) }, Modifier.fillMaxWidth().padding(vertical = 4.dp),
        placeholder = { Text("Search ${what.replaceFirstChar(Char::uppercase)} by Name", maxLines = 1, overflow = TextOverflow.Ellipsis) },
        singleLine = true, shape = RoundedCornerShape(16.dp),
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(onSearch = {
            keyboard?.hide()
            posts.seek(text)
        }),
        trailingIcon = {
            if (text.isNotEmpty()) IconButton({
                text = ""
                posts.seek("")
            }) { Icon(painterResource(R.drawable.close), "Clear") }
            else Icon(painterResource(R.drawable.search), null)
        },
    )
}

/** How the posts are sorted, and the tags they are narrowed to. */
@Composable
private fun PostFilter(posts: PostList, forum: Forum) {
    var sorting by remember { mutableStateOf(false) }
    val order = posts.order ?: forum.order
    Row(
        Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
    ) {
        Box {
            TextButton({ sorting = true }, contentPadding = PaddingValues(horizontal = 8.dp)) {
                Text(ORDERS.first { it.first == order }.second)
                Icon(painterResource(R.drawable.chevron), "Sort", Modifier.size(18.dp))
            }
            DropdownMenu(sorting, { sorting = false }) {
                for ((key, name) in ORDERS) DropdownMenuItem({ Text(name) }, {
                    sorting = false
                    posts.sort(key)
                }, trailingIcon = { if (key == order) Icon(painterResource(R.drawable.check), "Chosen", Modifier.size(20.dp)) })
            }
        }
        for (tag in forum.tags) FilterChip(tag.id in posts.tags, { posts.turn(tag.id) }, { TagName(tag) })
    }
}

@Composable
private fun TagName(tag: ForumTag, modifier: Modifier = Modifier) {
    Row(modifier, Arrangement.spacedBy(5.dp), Alignment.CenterVertically) {
        val emoji = tag.emoji
        if (emoji?.url != null) RemotePicture(emoji.url, null, Modifier.size(16.dp))
        else if (emoji != null) Text(emoji.text)
        Text(tag.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** A forum's guidelines: their start, and all of them once tapped. */
@Composable
private fun Guidelines(topic: List<Span>) {
    var whole by remember { mutableStateOf(false) }
    var cut by remember { mutableStateOf(false) }
    Column(
        Modifier.fillMaxWidth().padding(vertical = 4.dp).clip(RoundedCornerShape(12.dp))
            .pressable(cut || whole, sink = 0.98f) { whole = !whole }.animateContentSize(Motion.quick()).padding(8.dp),
        Arrangement.spacedBy(4.dp),
    ) {
        if (whole) RichText(topic)
        else Text(
            plainText(topic), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 3, overflow = TextOverflow.Ellipsis, onTextLayout = { cut = it.hasVisualOverflow },
        )
        if (cut || whole) Text(
            if (whole) "Show Less" else "Show Guidelines", color = MaterialTheme.colorScheme.primary, style = MaterialTheme.typography.labelLarge,
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PostCard(post: Post, forum: Forum, order: String, open: Boolean, modifier: Modifier, hold: () -> Unit, click: () -> Unit) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    Row(
        modifier.fillMaxWidth().padding(vertical = 4.dp).pressable(onLongClick = hold, sink = 0.98f, onClick = click).clip(RoundedCornerShape(12.dp))
            .background(if (open) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surfaceContainer)
            .padding(12.dp),
        Arrangement.spacedBy(12.dp),
    ) {
        Column(Modifier.weight(1f), Arrangement.spacedBy(4.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                if (post.pinned) Icon(painterResource(R.drawable.pin), "Pinned", Modifier.padding(top = 3.dp).size(16.dp), dim)
                if (post.locked) Icon(painterResource(R.drawable.lock), "Locked", Modifier.padding(top = 3.dp).size(16.dp), dim)
                Text(
                    post.name, Modifier.weight(1f), color = if (post.closed) dim else MaterialTheme.colorScheme.onSurface,
                    fontWeight = if (post.unread) FontWeight.Bold else FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis,
                )
                Badge(post.mentions)
            }
            if (post.author != null || post.text != null) Text(
                buildAnnotatedString {
                    withStyle(SpanStyle(roleColor(post.color), fontWeight = FontWeight.Medium)) { append(post.author.orEmpty()) }
                    if (post.author != null && post.text != null) append(": ")
                    append(post.text.orEmpty())
                },
                style = MaterialTheme.typography.bodyMedium, color = dim, maxLines = 2, overflow = TextOverflow.Ellipsis,
            )
            val tags = forum.tags.filter { it.id in post.tags }
            if (tags.isNotEmpty()) FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                for (tag in tags) ProvideTextStyle(MaterialTheme.typography.labelMedium) {
                    TagName(
                        tag,
                        Modifier.clip(RoundedCornerShape(8.dp)).background(MaterialTheme.colorScheme.surfaceContainerHighest).padding(8.dp, 3.dp),
                    )
                }
            }
            val said = when {
                post.messages == 0 -> if (forum.posted) "No replies yet" else null
                post.messages == 1 -> if (forum.posted) "1 reply" else "1 message"
                else -> "${post.messages} ${if (forum.posted) "replies" else "messages"}"
            }
            val at = DateUtils.getRelativeTimeSpanString(if (order == "creation") post.created else post.millis).toString()
            Dim(listOfNotNull(said, at, "Closed".takeIf { post.closed }).joinToString("  ·  "), lines = 1)
        }
        if (post.picture != null) RemotePicture(post.picture, "Picture", Modifier.size(72.dp).clip(RoundedCornerShape(10.dp)), loading = 20.dp)
    }
}

/** Writing a post, or starting a thread, about a message or not. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun NewThreadView(model: AppModel, sheet: Sheet.NewThread) {
    val new = remember { model.threads.writing(sheet.channel, sheet.message) }
    val read by produceState<Forum?>(null, model.threads.changes) { value = model.talk.forum(sheet.channel) ?: value }
    val forum = read ?: return Spinner(Modifier.height(240.dp))
    LaunchedEffect(Unit) {
        if (new.begun) return@LaunchedEffect
        new.begun = true
        if (new.text.isEmpty()) new.text = forum.template
        new.private = !forum.canPost && forum.canPrivate
        if (sheet.message != null && new.name.isEmpty()) new.name = model.talk.threadName(sheet.channel, sheet.message)
    }
    val post = forum.posted
    val files = if (post) model.uploads[sheet.channel].orEmpty() else emptyList()
    Column(Modifier.imePadding().padding(horizontal = 24.dp), Arrangement.spacedBy(12.dp)) {
        Column {
            Text(if (post) "New Post" else "New Thread", style = MaterialTheme.typography.titleLarge)
            Dim(if (sheet.message != null) "About a message in #${forum.title}" else "In ${if (post) "" else "#"}${forum.title}", lines = 1)
        }
        OutlinedTextField(
            new.name, { new.name = it.replace('\n', ' ').take(NAME_LIMIT) }, Modifier.fillMaxWidth(), !new.sending,
            label = { Text(if (post) "Title" else "Thread Name") }, singleLine = true,
            keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences, imeAction = ImeAction.Next),
        )
        // One it has already may be taken off, also a moderated one.
        val tags = forum.tags.filter { !it.moderated || forum.manages || it.id in new.tags }
        if (post && tags.isNotEmpty()) Column {
            Dim(if (forum.needsTag) "Tags (at least one)" else "Tags")
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (tag in tags) {
                    val on = tag.id in new.tags
                    FilterChip(
                        on, { new.tags = if (on) new.tags - tag.id else new.tags + tag.id }, { TagName(tag) },
                        enabled = !new.sending && (on || new.tags.size < MOST_TAGS),
                    )
                }
            }
        }
        OutlinedTextField(
            new.text, { new.text = it }, Modifier.fillMaxWidth(), !new.sending,
            label = { Text(if (post) "Message" else "First Message (optional)") }, minLines = if (post) 4 else 2, maxLines = 10,
            keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences),
        )
        if (files.isNotEmpty()) UploadTray(files) { if (!new.sending) model.detach(it, sheet.channel) }
        if (!post && sheet.message == null && forum.canPrivate) Box(Modifier.fillMaxWidth()) {
            // Without the right to start a public one there is nothing to choose.
            PrivateSwitch(new, forum.canPost && !new.sending)
        }
        new.failed?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        val ready = new.name.isNotBlank() && !new.sending &&
            (!post || (new.text.isNotBlank() || files.isNotEmpty()) && (!forum.needsTag || new.tags.isNotEmpty()))
        Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            if (post && forum.canAttach && !new.sending) AttachButton(model, sheet.channel, forum.uploadLimit, files = true)
            Box(Modifier.weight(1f))
            if (new.sending) CircularProgressIndicator(Modifier.size(28.dp))
            Button({ model.threads.make(new, post) }, enabled = ready) { Text(if (post) "Post" else "Create Thread") }
        }
    }
}

@Composable
private fun PrivateSwitch(new: NewThread, free: Boolean) {
    Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(16.dp), Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text("Private Thread")
            Dim("Only people you mention in it, and moderators, can see it.")
        }
        Switch(new.private, { new.private = it }, enabled = free)
    }
}

/** Something to do with a thread or post; [act] is what the Rust side calls it. */
class ThreadAct(val text: String, val act: String, val icon: Int)

/** What the account may do with a thread as it is. */
fun ThreadState.acts(): List<ThreadAct> {
    val it = if (post) "Post" else "Thread"
    return listOfNotNull(
        // Discord lets nobody in or out of a closed one.
        if (closed) null else if (joined) ThreadAct("Unfollow $it", "unfollow", R.drawable.bell) else ThreadAct("Follow $it", "follow", R.drawable.bell),
        ThreadAct("Close $it", "close", R.drawable.archive).takeIf { canClose },
        ThreadAct("Reopen $it", "open", R.drawable.archive).takeIf { canOpen },
        (if (locked) ThreadAct("Unlock $it", "unlock", R.drawable.lock) else ThreadAct("Lock $it", "lock", R.drawable.lock)).takeIf { canLock },
        (if (pinned) ThreadAct("Unpin $it", "unpin", R.drawable.pin) else ThreadAct("Pin $it", "pin", R.drawable.pin)).takeIf { canPin },
    )
}

/** Over the message box, where a thread is closed. */
@Composable
fun ClosedThread(model: AppModel, id: String, thread: ThreadState) {
    val what = if (thread.post) "post" else "thread"
    Row(Modifier.fillMaxWidth().padding(start = 12.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        Icon(painterResource(if (thread.locked) R.drawable.lock else R.drawable.archive), null, Modifier.size(18.dp), MaterialTheme.colorScheme.onSurfaceVariant)
        Dim(
            when {
                !thread.closed -> "This $what is locked. You can still write, as you manage it."
                thread.locked -> "This $what is closed and locked. Writing in it opens it again."
                else -> "This $what is closed. Writing in it opens it again."
            },
            Modifier.weight(1f),
        )
        if (thread.canOpen) TextButton({ model.talk.setThread(id, "open", "header") }) { Text("Reopen") }
    }
}
