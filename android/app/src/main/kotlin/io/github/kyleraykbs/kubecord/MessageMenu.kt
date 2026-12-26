package io.github.kyleraykbs.kubecord

import android.content.ClipData
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

private enum class Step { Menu, Emoji, Delete, Previews, Forward, Apps, Raw }

/** What can be done with a message that was held. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MessageMenu(model: AppModel, row: MessageRow, close: () -> Unit) {
    val talk = model.talk
    var step by remember { mutableStateOf(Step.Menu) }
    val react = { emoji: String ->
        // A second time takes it off, as tapping it under the message does.
        val mine = row.reactions.any { it.mine && it.key == emoji }
        model.react(row, emoji, !mine, inline = false)
    }
    when (step) {
        Step.Emoji -> return EmojiSheet(model, react, close)
        Step.Forward -> return ForwardSheet(model, row, close)
        Step.Delete -> return Confirm("Delete Message?", "This cannot be undone.", "Delete", close) { model.delete(row) }
        Step.Previews -> return Confirm("Remove All Previews?", "The link previews under this message go away for everyone.", "Remove", close) {
            talk.removePreviews(row)
        }
        else -> {}
    }
    val context = LocalContext.current
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    val copy = { text: String -> scope.launch { clipboard.setClipEntry(ClipEntry(ClipData.newPlainText("Message", text))) } }
    @Composable
    fun Choice(text: String, color: Color = LocalContentColor.current, act: () -> Unit) {
        Text(
            text,
            Modifier.fillMaxWidth().pressable {
                act()
                close()
            }.padding(horizontal = 24.dp, vertical = 15.dp),
            color = color,
        )
    }
    @Composable
    fun Further(text: String, to: Step, color: Color = LocalContentColor.current) {
        Text(text, Modifier.fillMaxWidth().pressable { step = to }.padding(horizontal = 24.dp, vertical = 15.dp), color = color)
    }
    val commands by produceState(emptyList<AppCommand>()) { value = talk.messageCommands() }
    ModalBottomSheet(close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = step != Step.Menu)) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 16.dp)) {
            when (step) {
                Step.Raw -> SelectionContainer {
                    Text(row.source.orEmpty(), Modifier.fillMaxWidth().padding(24.dp, 8.dp), fontFamily = FontFamily.Monospace)
                }
                Step.Apps -> for (command in commands) Choice(command.name + (command.app?.let { "  ·  $it" }).orEmpty()) { talk.run(command, row) }
                else -> {
                    if (row.sent == "failed") {
                        Choice("Try Again") { model.retry(row) }
                        Choice("Delete", MaterialTheme.colorScheme.error) { model.discard(row) }
                    }
                    val chat = model.chat
                    val here = row.sent == "sent" && !row.ephemeral && !row.deleted
                    if (here && chat?.canReact == true) QuickReactions({
                        react(it)
                        close()
                    }) { step = Step.Emoji }
                    if (here && chat?.canSend == true) Choice("Reply") { model.reply(row) }
                    if (here && !row.raw.isNullOrEmpty()) Choice("Edit") { model.edit(row) }
                    if (here && row.system == null) Further("Forward", Step.Forward)
                    if (row.thread != null) Choice("Open Thread") { model.openChannel(row.thread) }
                    else if (here && row.system == null && chat?.canThread == true) Choice("Create Thread") {
                        model.people.show(Sheet.NewThread(chat.id, row.id))
                    }
                    val text = plainText(row.text)
                    if (text.isNotBlank()) Choice("Copy Text") { copy(text) }
                    val things = if (row.sent == "sent") row.savable() else emptyList()
                    if (things.isNotEmpty()) {
                        val what = if (things.size > 1) "All (${things.size})" else if (row.files.isEmpty()) "Picture" else "File"
                        Choice("Save $what") { model.saver.save(context, things) }
                        Choice("Share $what") { model.saver.share(context, things) }
                    }
                    if (row.sent == "sent" && chat != null) Choice("Share Messages…") { model.sharing.start(chat.id, row) }
                    if (here && chat?.canPin == true) Choice(if (row.pinned) "Unpin" else "Pin") { talk.pin(row, !row.pinned) }
                    if (here && commands.isNotEmpty()) Further("Apps", Step.Apps)
                    if (here && row.removable) Further("Remove Previews", Step.Previews)
                    if (here && chat != null) {
                        Choice("Copy Message Link") { copy("https://discord.com/channels/${chat.server ?: "@me"}/${chat.id}/${row.id}") }
                        Choice("Copy Message ID") { copy(row.id) }
                    }
                    if (here && !row.source.isNullOrEmpty()) Further("View Raw", Step.Raw)
                    if (row.versions.isNotEmpty() && !row.deleted) Choice("Remove Edit History") { talk.forgetLogged(row, edits = true) }
                    if (row.deleted) Choice("Remove from Log", MaterialTheme.colorScheme.error) { talk.forgetLogged(row, edits = false) }
                    if (row.ephemeral) Choice("Dismiss") { talk.dismiss(row) }
                    if (here && (row.mine || chat?.canManage == true)) Further("Delete", Step.Delete, MaterialTheme.colorScheme.error)
                }
            }
        }
    }
}

@Composable
private fun Confirm(title: String, text: String, yes: String, close: () -> Unit, act: () -> Unit) = AlertDialog(
    close,
    confirmButton = {
        TextButton({
            act()
            close()
        }) { Text(yes, color = MaterialTheme.colorScheme.error) }
    },
    dismissButton = { TextButton(close) { Text("Cancel") } },
    title = { Text(title) },
    text = { Text(text) },
)
