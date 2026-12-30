package io.github.kyleraykbs.kubecord

import android.content.ClipData
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Larger ones are only saved. */
const val MOST_TEXT = 4L * 1024 * 1024
/** Longer lines are broken: one of a megabyte would take seconds to lay out. */
private const val LONGEST_LINE = 1000
/** More than Android's clipboard passes on. */
private const val MOST_COPIED = 200_000

/** A file's bytes as text; none for what is no text (`text_pieces.rs`). */
fun textOf(bytes: ByteArray): String? {
    fun starts(vararg with: Int) = bytes.size >= with.size && with.indices.all { bytes[it] == with[it].toByte() }
    val text = when {
        starts(0xEF, 0xBB, 0xBF) -> String(bytes, 3, bytes.size - 3, Charsets.UTF_8)
        // What Windows' programs like to save.
        starts(0xFF, 0xFE) -> String(bytes, 2, bytes.size - 2, Charsets.UTF_16LE)
        starts(0xFE, 0xFF) -> String(bytes, 2, bytes.size - 2, Charsets.UTF_16BE)
        bytes.any { it == 0.toByte() } -> return null
        // Old Western European files: each byte is a letter.
        else -> runCatching { bytes.decodeToString(throwOnInvalidSequence = true) }.getOrElse { String(bytes, Charsets.ISO_8859_1) }
    }
    return text.replace("\r\n", "\n").replace('\r', '\n')
}

private class Read(val text: String?, val lines: List<String>, val problem: String? = null)

/** A text file sent in a chat, read here. */
@Composable
fun TextFile(file: FileRow, close: () -> Unit) {
    val read by produceState<Read?>(null, file.url) {
        value = withContext(Dispatchers.IO) {
            val bytes = Media.source(file.url) ?: return@withContext Read(null, emptyList(), "Could not load the file. It may be gone.")
            val text = textOf(bytes) ?: return@withContext Read(null, emptyList(), "This is not a text file. Save it to open it in another app.")
            Read(text, text.split('\n').flatMap { if (it.length <= LONGEST_LINE) listOf(it) else it.chunked(LONGEST_LINE) })
        }
    }
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    Dialog(close, DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        Surface(Modifier.fillMaxSize()) {
            Column(Modifier.systemBarsPadding()) {
                Row(Modifier.fillMaxWidth().padding(4.dp), verticalAlignment = Alignment.CenterVertically) {
                    IconButton(close) { Icon(painterResource(R.drawable.back), "Back") }
                    Column(Modifier.weight(1f)) {
                        Text(file.name, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
                        read?.text?.let { Dim("${read!!.lines.size} lines") }
                    }
                    val text = read?.text
                    if (text != null && text.length <= MOST_COPIED) TextButton({
                        scope.launch { clipboard.setClipEntry(ClipEntry(ClipData.newPlainText(file.name, text))) }
                    }) { Text("Copy") }
                }
                val now = read
                when {
                    now == null -> Spinner()
                    now.problem != null -> Dim(now.problem, Modifier.padding(24.dp))
                    else -> SelectionContainer {
                        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(16.dp, 8.dp)) {
                            items(now.lines) { Text(it, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace) }
                        }
                    }
                }
            }
        }
    }
}
