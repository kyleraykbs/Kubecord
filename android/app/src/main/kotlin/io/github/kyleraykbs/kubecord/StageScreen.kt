package io.github.kyleraykbs.kubecord

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp

/** A stage: its topic, who speaks, who wants to, and who listens. */
@Composable
fun StageGrid(calls: CallModel, call: Call, modifier: Modifier, about: (CallPerson) -> Unit) {
    val stage = call.stage ?: return
    val speakers = call.people.filter { !it.listening }
    val hands = call.people.filter { it.hand }
    val audience = call.people.filter { it.listening }
    val whole: (Int) -> GridItemSpan = { GridItemSpan(it) }
    LazyVerticalGrid(
        GridCells.Adaptive(84.dp), modifier, contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp), horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        item("topic", { whole(maxLineSpan) }) { Topic(calls, call, stage, speakers.size, audience.size) }
        item("speakers", { whole(maxLineSpan) }) { Heading("Speakers") }
        if (speakers.isEmpty()) item("nobody", { whole(maxLineSpan) }) { Dim("No one is speaking", Modifier.padding(horizontal = 16.dp)) }
        items(speakers, { it.id }) { person -> OnStage(person, 72, person.id in calls.speaking) { about(person) } }
        if (hands.isNotEmpty()) {
            item("hands", { whole(maxLineSpan) }) { Heading("Requested to Speak — ${hands.size}") }
            items(hands, { "hand ${it.id}" }, { whole(maxLineSpan) }) { person ->
                Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                    WornFace(person.avatar, person.name, person.looks, Modifier.size(36.dp))
                    PersonName(person.name, person.looks, Modifier.weight(1f))
                    Text("✋")
                    if (stage.moderator) FilledTonalButton({ calls.stageSpeaker(call.channel, person.id, false) }) { Text("Invite to Speak") }
                }
            }
        }
        item("audience", { whole(maxLineSpan) }) { Heading("Audience — ${audience.size}") }
        items(audience, { it.id }) { person -> OnStage(person, 48, false) { about(person) } }
    }
}

@Composable
private fun OnStage(person: CallPerson, size: Int, speaking: Boolean, click: () -> Unit) = Column(
    Modifier.pressable(enabled = !person.me, onClick = click).padding(vertical = 4.dp),
    Arrangement.spacedBy(4.dp), Alignment.CenterHorizontally,
) {
    WornFace(
        person.avatar, person.name, person.looks, Modifier.size(size.dp), moves = speaking,
        rim = if (speaking) Modifier.border(3.dp, Green, CircleShape) else Modifier,
    )
    Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
        if (!person.listening) Switches(person)
        PersonName(person.name, person.looks, style = MaterialTheme.typography.labelMedium)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Topic(calls: CallModel, call: Call, stage: Stage, speaking: Int, listening: Int) {
    var writing by remember { mutableStateOf(false) }
    var ending by remember { mutableStateOf(false) }
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp)).background(MaterialTheme.colorScheme.surfaceContainerHigh).padding(16.dp),
        Arrangement.spacedBy(6.dp),
    ) {
        Text(stage.topic ?: "Nothing is live on this stage", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
        Dim("$speaking speaking  ·  $listening listening" + if (stage.topic != null) "  ·  Live" else "")
        if (stage.moderator) FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (stage.topic == null) Button({ writing = true }) { Text("Start Stage") } else {
                FilledTonalButton({ writing = true }) { Text("Edit Topic") }
                TextButton({ ending = true }) { Text("End Stage", color = MaterialTheme.colorScheme.error) }
            }
        }
    }
    if (writing) TopicDialog(stage.topic, { writing = false }) { topic, notify ->
        if (stage.topic == null) calls.startStage(call.channel, topic, notify) else calls.stageTopic(call.channel, topic)
    }
    if (ending) Confirm("End the Stage?", "Everyone stays in the channel, but the stage stops being live.", "End Stage", close = { ending = false }) {
        calls.endStage(call.channel)
    }
}

@Composable
private fun TopicDialog(current: String?, close: () -> Unit, done: (String, Boolean) -> Unit) {
    var topic by remember { mutableStateOf(current.orEmpty()) }
    var notify by remember { mutableStateOf(false) }
    val send = {
        if (topic.isNotBlank()) {
            close()
            done(topic.trim(), notify)
        }
    }
    AlertDialog(
        close,
        title = { Text(if (current == null) "Start a Stage" else "Edit Topic") },
        text = {
            Column {
                OutlinedTextField(
                    topic, { topic = it.take(120) }, Modifier.fillMaxWidth(), label = { Text("What is the stage about?") }, singleLine = true,
                    keyboardActions = KeyboardActions { send() },
                )
                if (current == null) SwitchRow("Notify server members", notify) { notify = it }
            }
        },
        confirmButton = { TextButton(send, enabled = topic.isNotBlank()) { Text(if (current == null) "Start Stage" else "Save") } },
        dismissButton = { TextButton(close) { Text("Cancel") } },
    )
}

/** Our own way up and down. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun StageActions(calls: CallModel, call: Call) {
    val stage = call.stage ?: return
    val me = call.people.find { it.me } ?: return
    FlowRow(Modifier.fillMaxWidth().padding(horizontal = 16.dp), Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally)) {
        if (!me.listening) FilledTonalButton({ calls.stageSelf(call.channel, listen = true) }) { Text("Move to Audience") } else {
            if (me.hand) FilledTonalButton({ calls.stageSelf(call.channel, hand = false) }) { Text("Lower Hand") }
            else Button({ calls.stageSelf(call.channel, hand = true) }) { Text("Request to Speak") }
            // Moderators step up themselves, others once invited: Discord
            // refuses it until then.
            if (stage.moderator || me.hand) FilledTonalButton({ calls.stageSelf(call.channel, listen = false, hand = false) }) {
                Text(if (stage.moderator) "Become a Speaker" else "Start Speaking")
            }
        }
    }
}
