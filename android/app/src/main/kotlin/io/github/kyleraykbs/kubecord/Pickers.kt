package io.github.kyleraykbs.kubecord

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.staggeredgrid.LazyVerticalStaggeredGrid
import androidx.compose.foundation.lazy.staggeredgrid.StaggeredGridCells
import androidx.compose.foundation.lazy.staggeredgrid.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.PrimaryTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

/** Emoji, GIFs and stickers to write with. An emoji goes in the text, the
 * others are sent at once (so not [sending] while a message is edited). */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PickerSheet(model: AppModel, sending: Boolean, close: () -> Unit, emoji: (EmojiChoice) -> Unit) {
    var tab by rememberSaveable { mutableIntStateOf(0) }
    ModalBottomSheet(close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
        Column(Modifier.fillMaxWidth().height(560.dp)) {
            if (sending) PrimaryTabRow(tab, containerColor = Color.Transparent) {
                listOf("Emoji", "GIFs", "Stickers").forEachIndexed { index, name ->
                    Tab(tab == index, { tab = index }, text = { Text(name) })
                }
            }
            Pickers(model, if (sending) tab else 0, close, emoji)
        }
    }
}

/** One picker of the sheet's: 0 emoji, 1 GIFs, 2 stickers. */
@Composable
fun Pickers(model: AppModel, tab: Int, close: () -> Unit, emoji: (EmojiChoice) -> Unit) {
    when (tab) {
        0 -> EmojiGrid(model, emoji)
        1 -> GifGrid(model, close)
        else -> StickerGrid(model, close)
    }
}

@Composable
private fun Search(text: String, hint: String, change: (String) -> Unit) = OutlinedTextField(
    text, change, Modifier.fillMaxWidth().padding(16.dp, 8.dp), placeholder = { Text(hint) }, singleLine = true,
    leadingIcon = { Icon(painterResource(R.drawable.search), null) },
)

@Composable
private fun Note(text: String?) = Box(Modifier.fillMaxSize().padding(24.dp), Alignment.Center) {
    if (text == null) CircularProgressIndicator()
    else Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
}

@Composable
private fun GifGrid(model: AppModel, close: () -> Unit) {
    val talk = model.talk
    var search by remember { mutableStateOf("") }
    // The favourites first, as on the desktop; typing searches everywhere.
    var starred by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { talk.gifsOpened() }
    val answer by produceState<Result<List<Gif>>?>(null, search, starred) {
        value = null
        if (starred) return@produceState
        // One search for a word, not one for each letter.
        if (search.isNotBlank()) delay(400)
        value = talk.gifs(search.trim())
    }
    Search(search, if (starred) "Search Favorites" else "Search GIFs") { search = it }
    Box(Modifier.padding(horizontal = 16.dp)) {
        FilterChip(starred, { starred = !starred }, { Text("Favorites") }, leadingIcon = { Icon(painterResource(R.drawable.star), null, Modifier.size(18.dp)) })
    }
    val words = search.trim().lowercase().split(' ').filter { it.isNotEmpty() }
    val shown = if (starred) talk.favorites?.filter { gif -> words.all { it in gif.url.lowercase() } } else answer?.getOrNull()
    val failed = answer?.exceptionOrNull()
    when {
        !starred && failed != null -> Note("Could not load GIFs: ${failed.message}")
        shown == null -> Note(null)
        shown.isEmpty() -> Note(if (starred && words.isEmpty()) "Star a GIF to keep it here" else "No GIFs found")
        else -> LazyVerticalStaggeredGrid(
            StaggeredGridCells.Adaptive(150.dp), Modifier.fillMaxSize(), contentPadding = PaddingValues(12.dp),
            verticalItemSpacing = 6.dp, horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            items(shown.distinctBy { it.url + it.src }, { it.url + it.src }) { gif ->
                GifTile(gif, talk.isFavorite(gif), { talk.favorite(gif, it) }) {
                    talk.sendGif(gif, search.trim(), starred)
                    close()
                }
            }
        }
    }
}

@Composable
private fun GifTile(gif: Gif, starred: Boolean, star: (Boolean) -> Unit, send: () -> Unit) {
    val shape = if (gif.width > 0 && gif.height > 0) (gif.width.toFloat() / gif.height).coerceIn(0.4f, 3f) else 1.5f
    Box(
        Modifier.fillMaxWidth().aspectRatio(shape).semantics { contentDescription = "GIF" }.pressable(onClick = send).clip(RoundedCornerShape(10.dp))
            .background(MaterialTheme.colorScheme.surfaceContainerHighest),
    ) {
        val moves = rememberMotionAllowed()
        val media = gif.src.ifEmpty { gif.gifSrc }
        val isPicture = media.substringBefore('?').let { it.endsWith(".gif") || it.endsWith(".webp") || it.endsWith(".png") }
        if (gif.preview.isNotEmpty()) RemotePicture(gif.preview, null, Modifier.fillMaxSize(), still = true)
        if (isPicture) RemotePicture(media, null, Modifier.fillMaxSize(), still = !moves)
        else if (moves && media.isNotEmpty()) Clip(media, Modifier.fillMaxSize())
        Box(
            Modifier.align(Alignment.TopEnd).size(44.dp).pressable(sink = 0.8f) { star(!starred) }.padding(8.dp).clip(CircleShape)
                .background(Color.Black.copy(alpha = 0.5f)),
            Alignment.Center,
        ) {
            Icon(
                painterResource(if (starred) R.drawable.star else R.drawable.star_outline),
                if (starred) "Remove from Favorites" else "Add to Favorites", Modifier.size(18.dp),
                if (starred) Color(0xFFF0B232) else Color.White,
            )
        }
    }
}

@Composable
private fun StickerGrid(model: AppModel, close: () -> Unit) {
    val talk = model.talk
    var search by remember { mutableStateOf("") }
    val groups by produceState<List<StickerGroup>?>(null) {
        value = talk.stickers()
        talk.stickerPacks().onSuccess { value = it }
    }
    val word = search.trim().lowercase()
    val shown = remember(groups, word) {
        groups?.map { group -> group.copy(stickers = group.stickers.filter { word in it.name.lowercase() || word in it.tags.lowercase() }) }
            ?.filter { it.stickers.isNotEmpty() }
    }
    Search(search, "Search Stickers") { search = it }
    when {
        shown == null -> Note(null)
        shown.isEmpty() -> Note("No stickers found")
        else -> LazyVerticalGrid(GridCells.Adaptive(88.dp), Modifier.fillMaxSize(), contentPadding = PaddingValues(12.dp)) {
            shown.forEachIndexed { index, group ->
                item("heading $index", { GridItemSpan(maxLineSpan) }, "heading") {
                    Text(
                        group.name, Modifier.padding(6.dp, 10.dp, 6.dp, 4.dp),
                        style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                items(group.stickers, { "$index ${it.id}" }, contentType = { "sticker" }) { sticker ->
                    Box(
                        Modifier.aspectRatio(1f).pressable(sink = 0.88f) {
                            val open = model.channel
                            talk.sendSticker(sticker, open?.let { model.replies[it] }?.id)
                            model.reply(null)
                            close()
                        }.padding(6.dp),
                        Alignment.Center,
                    ) { StickerPicture(sticker.sticker, Modifier.fillMaxSize()) }
                }
            }
        }
    }
}

@Composable
fun StickerPicture(sticker: Sticker, modifier: Modifier) {
    if (sticker.url != null) RemotePicture(sticker.url, sticker.name, modifier, ContentScale.Fit)
    else Box(modifier, Alignment.Center) {
        Text(sticker.name, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
    }
}
