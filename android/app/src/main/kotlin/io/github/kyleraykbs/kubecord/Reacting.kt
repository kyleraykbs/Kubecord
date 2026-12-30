package io.github.kyleraykbs.kubecord

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private val QUICK = listOf("👍" to "Thumbs Up", "❤️" to "Heart", "😂" to "Laughing", "😮" to "Surprised", "😢" to "Crying", "🔥" to "Fire")

/** The usual reactions, and a way to the rest. */
@Composable
fun QuickReactions(pick: (String) -> Unit, more: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp), Arrangement.SpaceBetween) {
        for ((emoji, name) in QUICK) Emoji(emoji, name, null) { pick(emoji) }
        Emoji("＋", "More Emoji", null, more)
    }
}

@Composable
private fun Emoji(text: String, name: String, url: String?, pick: () -> Unit) {
    Box(
        Modifier.size(46.dp).pressable(sink = 0.8f, onClick = pick).semantics { contentDescription = name },
        Alignment.Center,
    ) {
        if (url != null) RemotePicture(url, null, Modifier.size(30.dp), ContentScale.Fit) else Text(text, fontSize = 27.sp)
    }
}

/** Every emoji that can be used here, with a search. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun EmojiSheet(model: AppModel, pick: (String) -> Unit, close: () -> Unit) {
    ModalBottomSheet(close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
        Column(Modifier.fillMaxWidth().height(520.dp)) {
            EmojiGrid(model) {
                pick(it.key)
                close()
            }
        }
    }
}

@Composable
fun EmojiGrid(model: AppModel, pick: (EmojiChoice) -> Unit) {
    val groups by produceState(emptyList<EmojiGroup>()) { value = model.emojis() }
    LaunchedEffect(Unit) { model.talk.emojiOpened() }
    var search by remember { mutableStateOf("") }
    val shown = remember(groups, search) {
        val words = search.trim().lowercase()
        if (words.isEmpty()) groups
        // Those used often are in their own group too.
        else groups.filterNot { it.name == "Frequently Used" }
            .map { group -> EmojiGroup(group.name, group.emojis.filter { words in it.name.lowercase() }) }
            .filter { it.emojis.isNotEmpty() }
    }
    OutlinedTextField(
        search, { search = it }, Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
        placeholder = { Text("Search Emoji") }, singleLine = true,
    )
    LazyVerticalGrid(GridCells.Adaptive(46.dp), Modifier.fillMaxSize(), contentPadding = PaddingValues(12.dp)) {
        shown.forEachIndexed { index, group ->
            item("heading $index", { GridItemSpan(maxLineSpan) }, "heading") {
                Text(
                    group.name, Modifier.padding(6.dp, 10.dp, 6.dp, 4.dp),
                    style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            items(group.emojis, { "$index ${it.key}" }, contentType = { "emoji" }) {
                Emoji(it.key, it.name, it.url) { pick(it) }
            }
        }
    }
}
