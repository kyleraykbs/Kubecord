package io.github.kyleraykbs.kubecord

import android.text.format.Formatter
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp

/** One kind of message: how its times are read and changed. */
private class LogKind(val title: String, val about: String, val get: (LogPrefs) -> KeepPair, val set: (LogPrefs, KeepPair) -> LogPrefs)

private val KINDS = listOf(
    LogKind("Channels You're Viewing", "In the channel open in Kubecord", { it.viewed }, { all, pair -> all.copy(viewed = pair) }),
    LogKind("Messages That Would Notify", "Even while on Do Not Disturb", { it.notifying }, { all, pair -> all.copy(notifying = pair) }),
    LogKind("Everything Else", "Every other message Discord sends", { it.other }, { all, pair -> all.copy(other = pair) }),
    LogKind("Pinned DMs", "At least this long", { it.pinnedDms }, { all, pair -> all.copy(pinnedDms = pair) }),
    LogKind("People in Pinned DMs", "Their messages in servers, at least this long", { it.pinnedPeople }, { all, pair -> all.copy(pinnedPeople = pair) }),
)

/** Megabytes; 0: no limit. */
private val SIZES = listOf(0, 5, 25, 50, 100, 256, 512, 1024, 2048, 5120, 10240)

private fun sizeText(mb: Int) = when {
    mb == 0 -> "No limit"
    mb >= 1024 -> "${(mb / 1024.0).toBigDecimal().setScale(2, java.math.RoundingMode.HALF_UP).stripTrailingZeros().toPlainString()} GB"
    else -> "$mb MB"
}

/** What is being chosen, in a dialog. */
private class Choosing(val title: String, val options: List<Pair<String, () -> Unit>>, val chosen: String)

@Composable
fun ColumnScope.LogPage(model: AppModel) {
    val context = LocalContext.current
    var looks by remember { mutableIntStateOf(0) }
    var state by remember { mutableStateOf<LogState?>(null) }
    var choosing by remember { mutableStateOf<Choosing?>(null) }
    var clearing by remember { mutableStateOf(false) }
    LaunchedEffect(looks) { state = model.talk.log() }
    val known = state ?: return
    val prefs = known.prefs
    val set = { changed: LogPrefs ->
        state = known.copy(prefs = changed)
        model.talk.setLog(changed)
    }
    val label = { key: String -> known.keeps.firstOrNull { it.key == key }?.label ?: key }

    Note("Deleted messages stay in the chat, marked in red, and edited ones keep what they said before. Nothing is asked of Discord for it. Kept attachments are copied when a message arrives, which uses data.")
    for (kind in KINDS) {
        Heading(kind.title)
        Note(kind.about)
        val pair = kind.get(prefs)
        @Composable
        fun Row(what: String, key: String, change: (String) -> KeepPair) = SettingsRow(what, label(key), {
            choosing = Choosing("$what: ${kind.title}", known.keeps.map { it.label to { set(kind.set(prefs, change(it.key))) } }, label(key))
        }) { Chevron() }
        Row("Text", pair.text) { pair.copy(text = it) }
        Row("Attachments", pair.media) { pair.copy(media = it) }
    }

    Heading("Size Limits")
    Note("Past a limit, attachments go first, the largest first, then the oldest text.")
    @Composable
    fun Limit(title: String, about: String, mb: Int, change: (Int) -> LogPrefs) = SettingsRow(title, "$about: ${sizeText(mb)}", {
        choosing = Choosing(title, (SIZES + mb).distinct().sorted().map { sizeText(it) to { set(change(it)) } }, sizeText(mb))
    }) { Chevron() }
    Limit("Attachments per Message", "The largest are left out first", prefs.perMessage) { prefs.copy(perMessage = it) }
    Limit("Per Week", "What arrived in the last week", prefs.week) { prefs.copy(week = it) }
    Limit("Per Month", "What arrived in the last month", prefs.month) { prefs.copy(month = it) }
    Limit("Per Year", "What arrived in the last year", prefs.year) { prefs.copy(year = it) }

    Heading("Clean Up")
    Note("What the size limits may remove")
    val collect = prefs.collect
    SwitchRow("Channels You're Viewing", null, collect.viewed) { set(prefs.copy(collect = collect.copy(viewed = it))) }
    SwitchRow("Messages That Would Notify", null, collect.notifying) { set(prefs.copy(collect = collect.copy(notifying = it))) }
    SwitchRow("Everything Else", null, collect.other) { set(prefs.copy(collect = collect.copy(other = it))) }
    SwitchRow("Pinned DMs and Their People", null, collect.pinned) { set(prefs.copy(collect = collect.copy(pinned = it))) }

    Heading("Log")
    SettingsRow("Logged", "${known.messages} messages, ${known.deleted} deleted, ${Formatter.formatShortFileSize(context, known.bytes)} of media") {
        TextButton({ clearing = true }, enabled = known.messages > 0) { Text("Clear Log…", color = MaterialTheme.colorScheme.error) }
    }

    choosing?.let { choice ->
        AlertDialog(
            { choosing = null },
            title = { Text(choice.title) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    Options(choice.options, choice.options.firstOrNull { it.first == choice.chosen }, { it!!.first }) {
                        it!!.second()
                        choosing = null
                    }
                }
            },
            confirmButton = { TextButton({ choosing = null }) { Text("Cancel") } },
        )
    }
    if (clearing) AlertDialog(
        { clearing = false },
        title = { Text("Clear the Message Log?") },
        text = { Text("Every logged message and its media is removed, and deleted messages shown from the log disappear.") },
        confirmButton = {
            TextButton({
                clearing = false
                model.talk.clearLog()
                looks++
            }) { Text("Clear Log", color = MaterialTheme.colorScheme.error) }
        },
        dismissButton = { TextButton({ clearing = false }) { Text("Cancel") } },
    )
}

@Composable
private fun Note(text: String) = Text(
    text, Modifier.padding(horizontal = 20.dp, vertical = 4.dp),
    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
)
