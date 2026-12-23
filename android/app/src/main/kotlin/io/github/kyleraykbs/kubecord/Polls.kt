package io.github.kyleraykbs.kubecord

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@Composable
fun SmallEmojiPicture(emoji: SmallEmoji, size: Int) {
    if (emoji.url != null) RemotePicture(emoji.url, emoji.text, Modifier.size(size.dp), ContentScale.Fit)
    else Text(emoji.text, fontSize = (size - 3).sp)
}

/** A poll in its message. [talk]: none where it cannot be voted in. */
@Composable
fun PollCard(row: MessageRow, poll: Poll, talk: ChatModel?) {
    var picked by remember(row.id, poll.voted) { mutableStateOf(emptySet<Int>()) }
    var asked by remember(row.id) { mutableStateOf(false) }
    // The results show once voted, when it is over, or when asked for.
    val results = poll.voted || poll.closed || asked
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    Column(
        Modifier.widthIn(max = 420.dp).fillMaxWidth().clip(RoundedCornerShape(12.dp))
            .background(MaterialTheme.colorScheme.surfaceContainerHigh).padding(12.dp),
        Arrangement.spacedBy(8.dp),
    ) {
        Text(poll.question, style = MaterialTheme.typography.titleMedium)
        Text(poll.hint, style = MaterialTheme.typography.bodySmall, color = dim)
        for (answer in poll.answers) {
            val chosen = answer.id in picked
            val share by animateFloatAsState(if (results) answer.percent / 100f else 0f, Motion.quick(), label = "share")
            Box(
                Modifier.fillMaxWidth().height(IntrinsicSize.Min).pressable(!results && talk != null) {
                    picked = when {
                        chosen -> picked - answer.id
                        poll.several -> picked + answer.id
                        else -> setOf(answer.id)
                    }
                }.clip(RoundedCornerShape(10.dp)).background(MaterialTheme.colorScheme.surfaceContainerHighest),
            ) {
                Box(
                    Modifier.fillMaxHeight().fillMaxWidth(share.coerceIn(0f, 1f))
                        .background(if (answer.mine || answer.won) MaterialTheme.colorScheme.primary.copy(alpha = 0.35f) else MaterialTheme.colorScheme.outline.copy(alpha = 0.3f)),
                )
                Row(Modifier.padding(12.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
                    answer.emoji?.let { SmallEmojiPicture(it, 20) }
                    Text(answer.text, Modifier.weight(1f), fontWeight = if (answer.won) FontWeight.SemiBold else null)
                    if (results) Column(horizontalAlignment = Alignment.End) {
                        Text("${answer.percent}%", style = MaterialTheme.typography.labelLarge)
                        Text(answer.votes, style = MaterialTheme.typography.bodySmall, color = dim)
                    }
                    if (answer.mine || chosen) Icon(painterResource(R.drawable.check), if (chosen) "Chosen" else "Your vote", Modifier.size(20.dp), MaterialTheme.colorScheme.primary)
                }
            }
        }
        Text(listOfNotNull(poll.votes, poll.left).joinToString(" · "), style = MaterialTheme.typography.bodySmall, color = dim)
        if (talk != null && !poll.closed) Row(Modifier, Arrangement.spacedBy(8.dp)) {
            when {
                poll.voted -> TextButton({ talk.vote(row, emptyList()) }) { Text("Remove Vote") }
                asked -> TextButton({ asked = false }) { Text("Go Back to Vote") }
                else -> {
                    Button({ talk.vote(row, picked) }, enabled = picked.isNotEmpty()) { Text("Vote") }
                    TextButton({ asked = true }) { Text("Show Results") }
                }
            }
            if (row.mine) TextButton({ talk.endPoll(row) }) { Text("End Now", color = MaterialTheme.colorScheme.error) }
        }
    }
}

/** Discord's limits, as `kc_app::polls` has them. */
private const val MOST_ANSWERS = 10
private const val LONGEST_QUESTION = 300
private const val LONGEST_ANSWER = 55
private val DURATIONS = listOf("1 Hour" to 1, "4 Hours" to 4, "8 Hours" to 8, "24 Hours" to 24, "3 Days" to 72, "1 Week" to 168, "2 Weeks" to 336)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun NewPollSheet(model: AppModel, close: () -> Unit) {
    ModalBottomSheet(close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) { NewPoll(model, close) }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun NewPoll(model: AppModel, close: () -> Unit) {
    var question by remember { mutableStateOf("") }
    val answers = remember { mutableStateListOf<Pair<String, String?>>("" to null, "" to null) }
    var hours by remember { mutableIntStateOf(24) }
    var several by remember { mutableStateOf(false) }
    var emojiFor by remember { mutableStateOf<Int?>(null) }
    Column(
        Modifier.fillMaxWidth().imePadding().verticalScroll(rememberScrollState()).padding(start = 20.dp, end = 20.dp, bottom = 24.dp),
        Arrangement.spacedBy(10.dp),
    ) {
        Text("Create Poll", style = MaterialTheme.typography.titleLarge)
        OutlinedTextField(question, { question = it.take(LONGEST_QUESTION) }, Modifier.fillMaxWidth(), label = { Text("Question") })
        answers.forEachIndexed { index, (text, emoji) ->
            OutlinedTextField(
                text, { answers[index] = it.take(LONGEST_ANSWER) to emoji }, Modifier.fillMaxWidth(), label = { Text("Answer ${index + 1}") }, singleLine = true,
                leadingIcon = {
                    IconButton({ emojiFor = index }) {
                        if (emoji != null) Text(emoji, fontSize = 20.sp) else Icon(painterResource(R.drawable.emoji), "Emoji for answer ${index + 1}")
                    }
                },
                trailingIcon = if (answers.size > 1) {
                    { IconButton({ answers.removeAt(index) }) { Icon(painterResource(R.drawable.close), "Remove answer ${index + 1}", Modifier.size(20.dp)) } }
                } else null,
            )
        }
        if (answers.size < MOST_ANSWERS) TextButton({ answers += "" to null }) { Text("Add an Answer") }
        Text("Duration", style = MaterialTheme.typography.labelLarge)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for ((name, length) in DURATIONS) FilterChip(hours == length, { hours = length }, { Text(name) })
        }
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text("Allow Several Answers", Modifier.weight(1f))
            Switch(several, { several = it })
        }
        val given = answers.filter { it.first.isNotBlank() }
        Button(
            {
                model.talk.createPoll(question.trim(), given, hours, several)
                close()
            },
            Modifier.fillMaxWidth(), question.isNotBlank() && given.isNotEmpty(),
        ) { Text("Post Poll") }
    }
    emojiFor?.let { index ->
        EmojiSheet(model, { key ->
            // A poll takes the standard emoji only, as on the desktop.
            if (':' in key) model.say("A poll's answers take standard emoji only")
            else answers[index] = answers[index].first to key
        }) { emojiFor = null }
    }
}
