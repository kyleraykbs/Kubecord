package io.github.kyleraykbs.kubecord

import android.text.format.DateUtils
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

@Composable
private fun Middle(text: String?) = Box(Modifier.fillMaxSize().padding(32.dp), Alignment.Center) {
    if (text == null) CircularProgressIndicator()
    else Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
}

/** A message found somewhere: tapping goes to it. */
@Composable
private fun FoundRow(found: Found, open: () -> Unit) {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 5.dp).clip(RoundedCornerShape(14.dp))
            .background(MaterialTheme.colorScheme.surfaceContainer).padding(vertical = 6.dp),
    ) {
        Text(
            "${found.place}  ·  ${DateUtils.getRelativeTimeSpanString(found.message.millis)}", Modifier.padding(horizontal = 12.dp),
            style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis,
        )
        Message(found.message, false, null, emptyList(), view = { open() }, react = {}, tap = open, choose = open)
    }
}

/** The messages pinned in the open channel. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PinsSheet(model: AppModel, close: () -> Unit) {
    ModalBottomSheet(close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) { Pins(model, close) }
}

@Composable
fun Pins(model: AppModel, close: () -> Unit) {
    val answer by produceState<Result<List<Found>>?>(null) {
        value = model.talk.find("pins", "channel" to model.channel, "width" to model.foundWidth, "scale" to model.chatScale)
    }
    Column(Modifier.fillMaxWidth().heightIn(min = 240.dp)) {
        Text("Pinned Messages", Modifier.padding(horizontal = 20.dp), style = MaterialTheme.typography.titleLarge)
        val pins = answer?.getOrNull()
        when {
            answer?.isFailure == true -> Middle("Could not load the pins: ${answer?.exceptionOrNull()?.message}")
            pins == null -> Middle(null)
            pins.isEmpty() -> Middle("Nothing is pinned here yet")
            else -> LazyColumn(contentPadding = PaddingValues(vertical = 10.dp)) {
                items(pins, { it.message.id }) { found ->
                    FoundRow(found) {
                        close()
                        model.goTo(found.channel, found.message.id)
                    }
                }
            }
        }
    }
}

private val TABS = listOf("Messages", "Media", "Links", "Files", "Pins")
private val SORTS = listOf("Newest", "Oldest", "Most Relevant")

/** Search in the open server or DM, over the chat. */
@Composable
fun SearchScreen(model: AppModel, close: () -> Unit) {
    BackHandler(onBack = close)
    val talk = model.talk
    val scope = rememberCoroutineScope()
    val keyboard = LocalSoftwareKeyboardController.current
    val focus = remember { FocusRequester() }
    var text by remember { mutableStateOf(TextFieldValue()) }
    var hints by remember { mutableStateOf(emptyList<SearchHint>()) }
    var tab by remember { mutableStateOf(TABS[0]) }
    var sort by remember { mutableStateOf(SORTS[0]) }
    var page by remember { mutableStateOf<SearchPage?>(null) }
    var failed by remember { mutableStateOf<String?>(null) }
    var running by remember { mutableStateOf<Job?>(null) }
    val found = remember { mutableStateListOf<Found>() }

    fun ask(from: Int) {
        running?.cancel()
        if (from == 0) {
            page = null
            found.clear()
        }
        failed = null
        running = scope.launch {
            talk.find<SearchPage>(
                "search", "channel" to model.channel, "text" to text.text, "tab" to tab, "sort" to sort, "offset" to from,
                "width" to model.foundWidth, "scale" to model.chatScale,
            ).onSuccess {
                page = it
                found += it.found
            }.onFailure { failed = it.message }
            running = null
        }
    }
    val search = {
        hints = emptyList()
        keyboard?.hide()
        if (text.text.isNotBlank() || tab != TABS[0]) ask(0)
    }
    LaunchedEffect(Unit) { focus.requestFocus() }
    LaunchedEffect(text) { hints = talk.searchHints(text.text, text.selection.end) }

    Surface(Modifier.fillMaxSize()) {
        Column(Modifier.sides().imePadding()) {
            Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
                Column(Modifier.statusBarsPadding()) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        IconButton(close) { Icon(painterResource(R.drawable.back), "Close Search") }
                        TextField(
                            text, { text = it }, Modifier.weight(1f).focusRequester(focus),
                            placeholder = { Text(if (model.chat?.private == true) "Search This Conversation" else "Search This Server") },
                            singleLine = true, keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                            keyboardActions = KeyboardActions(onSearch = { search() }),
                            colors = TextFieldDefaults.colors(
                                focusedContainerColor = Color.Transparent, unfocusedContainerColor = Color.Transparent,
                                focusedIndicatorColor = Color.Transparent, unfocusedIndicatorColor = Color.Transparent,
                            ),
                        )
                        if (text.text.isNotEmpty()) IconButton({
                            text = TextFieldValue()
                            page = null
                            found.clear()
                        }) { Icon(painterResource(R.drawable.close), "Clear") }
                        IconButton({ search() }) { Icon(painterResource(R.drawable.search), "Search") }
                    }
                    Row(
                        Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 12.dp),
                        Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
                    ) {
                        for (name in TABS) FilterChip(tab == name, {
                            tab = name
                            search()
                        }, { Text(name) })
                        var sorting by remember { mutableStateOf(false) }
                        Box {
                            TextButton({ sorting = true }) { Text(sort) }
                            DropdownMenu(sorting, { sorting = false }) {
                                for (name in SORTS) DropdownMenuItem({ Text(name) }, {
                                    sorting = false
                                    sort = name
                                    search()
                                })
                            }
                        }
                    }
                }
            }
            LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(vertical = 8.dp)) {
                // While typing: what could come next, not old results.
                if (hints.isNotEmpty() && running == null && page == null) {
                    items(hints) { hint ->
                        Row(
                            Modifier.fillMaxWidth().pressable(sink = 0.98f) {
                                val typed = text.text.replaceRange(hint.from.coerceAtMost(text.text.length), hint.to.coerceAtMost(text.text.length), hint.insert)
                                text = TextFieldValue(typed, TextRange(hint.from + hint.insert.length))
                            }.padding(horizontal = 20.dp, vertical = 13.dp),
                            Arrangement.spacedBy(12.dp),
                        ) {
                            Text(hint.title, fontWeight = FontWeight.Medium)
                            Text(hint.detail, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
                page?.let {
                    item("total") {
                        Text(
                            when (it.total) {
                                0 -> "No results. Try fewer filters or other words."
                                1 -> "1 result"
                                else -> "${it.total} results"
                            },
                            Modifier.padding(20.dp, 8.dp), color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                items(found, { it.message.id }) { result ->
                    FoundRow(result) {
                        close()
                        model.goTo(result.channel, result.message.id)
                    }
                }
                val here = page
                if (running != null) item("loading") {
                    Box(Modifier.fillMaxWidth().padding(24.dp), Alignment.Center) { CircularProgressIndicator() }
                } else if (failed == null && here != null && here.found.isNotEmpty() && here.next < here.total) item("more ${here.next}") {
                    // Reached: the next page.
                    LaunchedEffect(here.next) { ask(here.next) }
                    Box(Modifier.size(1.dp))
                }
                failed?.let { item("failed") { Text(it, Modifier.padding(20.dp), color = MaterialTheme.colorScheme.error) } }
            }
        }
    }
}

/** Where to forward [row], and a note to go with it. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ForwardSheet(model: AppModel, row: MessageRow, close: () -> Unit) {
    ModalBottomSheet(close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) { Forward(model, row, close) }
}

/** Discord forwards to at most this many places at once. */
private const val MOST_PLACES = 5

@Composable
fun Forward(model: AppModel, row: MessageRow, close: () -> Unit) {
    var search by remember { mutableStateOf("") }
    var note by remember { mutableStateOf("") }
    var chosen by remember { mutableStateOf(emptyList<String>()) }
    val places by produceState(emptyList<Destination>(), search) { value = model.talk.destinations(search) }
    Column(Modifier.fillMaxWidth().imePadding().padding(bottom = 16.dp)) {
        Text("Forward To", Modifier.padding(horizontal = 20.dp), style = MaterialTheme.typography.titleLarge)
        OutlinedTextField(search, { search = it }, Modifier.fillMaxWidth().padding(16.dp, 8.dp), placeholder = { Text("Search") }, singleLine = true)
        LazyColumn(Modifier.weight(1f, fill = false)) {
            items(places, { it.id }) { place ->
                val on = place.id in chosen
                Row(
                    Modifier.fillMaxWidth().pressable(on || chosen.size < MOST_PLACES, sink = 0.98f) {
                        chosen = if (on) chosen - place.id else chosen + place.id
                    }.padding(horizontal = 20.dp, vertical = 10.dp),
                    Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(place.title, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        place.place?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                    }
                    Checkbox(on, null)
                }
            }
        }
        OutlinedTextField(note, { note = it.take(2000) }, Modifier.fillMaxWidth().padding(16.dp, 8.dp), placeholder = { Text("Add a message") }, maxLines = 4)
        Button(
            {
                model.talk.forward(row, chosen, note)
                close()
            },
            Modifier.fillMaxWidth().padding(horizontal = 16.dp), chosen.isNotEmpty(),
        ) { Text(if (chosen.size > 1) "Forward to ${chosen.size}" else "Forward") }
    }
}

/** A forum's posts, in place of the channel list. */
@Composable
fun ForumList(model: AppModel, id: String, title: @Composable (String) -> Unit) {
    BackHandler(!model.chatShown) { model.showForum(null) }
    val forum by produceState<Forum?>(null, id, model.channels) { value = model.talk.forum(id) }
    Column {
        Row(verticalAlignment = Alignment.Bottom) {
            IconButton({ model.showForum(null) }) { Icon(painterResource(R.drawable.back), "Back to Channels") }
            title(forum?.title.orEmpty())
        }
        val shown = forum ?: return@Column
        LazyColumn(contentPadding = PaddingValues(horizontal = 8.dp, vertical = 4.dp)) {
            shown.topic?.let {
                item("topic") {
                    Text(it, Modifier.padding(8.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 4, overflow = TextOverflow.Ellipsis)
                }
            }
            if (shown.posts.isEmpty()) item("none") {
                Text("No active posts", Modifier.padding(8.dp, 24.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            items(shown.posts, { it.id }) { post ->
                Row(
                    Modifier.animateItem().fillMaxWidth().padding(vertical = 4.dp).pressable { model.openChannel(post.id) }.clip(RoundedCornerShape(12.dp))
                        .background(if (post.id == model.channel) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surfaceContainer)
                        .padding(12.dp),
                    Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(post.name, fontWeight = if (post.unread) FontWeight.SemiBold else FontWeight.Normal, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        Text(
                            DateUtils.getRelativeTimeSpanString(post.millis).toString(),
                            style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Badge(post.mentions)
                }
            }
        }
    }
}
