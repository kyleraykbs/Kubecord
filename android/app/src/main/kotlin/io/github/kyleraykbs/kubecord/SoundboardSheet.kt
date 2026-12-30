package io.github.kyleraykbs.kubecord

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** Around who plays a sound, as on the desktop. */
val SoundBlue = Color(0xFF00A8FC)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SoundboardSheet(calls: CallModel, close: () -> Unit) {
    ModalBottomSheet(close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) { SoundboardView(calls) }
}

@Composable
fun SoundboardView(calls: CallModel) {
    DisposableEffect(Unit) {
        calls.openSoundboard()
        onDispose(calls::closeSoundboard)
    }
    var search by remember { mutableStateOf("") }
    val board = calls.soundboard
    val shown = remember(board, search) {
        val word = search.trim()
        board?.groups.orEmpty().map { group -> group.copy(sounds = group.sounds.filter { it.name.contains(word, ignoreCase = true) }) }
            .filter { it.sounds.isNotEmpty() }
    }
    Column(Modifier.fillMaxWidth().height(520.dp)) {
        OutlinedTextField(
            search, { search = it }, Modifier.fillMaxWidth().padding(16.dp, 4.dp), placeholder = { Text("Find a sound") }, singleLine = true,
            leadingIcon = { Icon(painterResource(R.drawable.search), null) },
        )
        if (board != null) Dim(
            if (board.mayPlay) "Tap to play to the channel · hold to hear it yourself" else "You can't use the soundboard here",
            Modifier.padding(20.dp, 4.dp),
        )
        if (shown.isEmpty()) return@Column if (board == null || board.groups.isEmpty()) Spinner() else Nothing("No sounds found")
        LazyVerticalGrid(
            GridCells.Fixed(2), contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            shown.forEachIndexed { index, group ->
                item("$index", { GridItemSpan(maxLineSpan) }, "name") {
                    Text(
                        group.name, Modifier.padding(start = 4.dp, top = 10.dp), style = MaterialTheme.typography.labelLarge,
                        color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    )
                }
                items(group.sounds, { "$index ${it.id}" }, contentType = { "sound" }) { sound ->
                    Row(
                        Modifier.fillMaxWidth().height(48.dp).alpha(if (board?.mayPlay == true) 1f else 0.5f)
                            .pressable(onLongClick = { calls.hearSound(sound.id) }) { if (board?.mayPlay == true) calls.playSound(sound.id) }
                            .clip(RoundedCornerShape(12.dp)).background(MaterialTheme.colorScheme.surfaceContainerHighest).padding(horizontal = 12.dp),
                        Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
                    ) {
                        if (sound.emoji != null) SmallEmojiPicture(sound.emoji, 20)
                        else Icon(painterResource(R.drawable.volume), null, Modifier.size(20.dp))
                        Text(sound.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        }
    }
}
