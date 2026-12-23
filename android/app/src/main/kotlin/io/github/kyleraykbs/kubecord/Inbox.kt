package io.github.kyleraykbs.kubecord

import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.PrimaryTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** What is unread everywhere, and where the account was mentioned. */
@Composable
fun InboxPage(model: AppModel) {
    val people = model.people
    PageFrame("Inbox", people::back) {
        val mentions = people.onMentions ?: return@PageFrame Spinner()
        PrimaryTabRow(if (mentions) 1 else 0) {
            Tab(!mentions, { people.showMentions(false) }, text = { Text("Unreads") })
            Tab(mentions, { people.showMentions(true) }, text = { Text("Mentions") })
        }
        if (mentions) MentionList(model) else UnreadList(model)
    }
}

@Composable
private fun UnreadList(model: AppModel) {
    val people = model.people
    val cards = people.unreads ?: return Spinner()
    if (cards.isEmpty()) return Nothing("Nothing unread")
    LazyColumn(contentPadding = PaddingValues(12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        items(cards, { it.channel }) { card ->
            Card(Modifier.animateItem(), { people.go(card.channel) }) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Place(card.place, Modifier.weight(1f))
                    Badge(card.mentions)
                    IconButton({ people.markRead(card.channel) }) { Icon(painterResource(R.drawable.check), "Mark as Read") }
                }
                if (card.earlier > 0) Dim("${card.earlier} earlier unread messages")
                for (message in card.messages) LetterRow(message)
                if (card.messages.isEmpty()) {
                    var asked by remember { mutableStateOf(false) }
                    TextButton({
                        asked = true
                        people.showUnread(card.channel)
                    }, enabled = !asked) { Text("Show Messages") }
                }
            }
        }
    }
}

@Composable
private fun MentionList(model: AppModel) {
    val people = model.people
    val found = people.mentions
    Filters(model, found)
    if (found.mentions.isEmpty() && !found.loading) return Nothing(found.error ?: "No mentions")
    LazyColumn(contentPadding = PaddingValues(12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        items(found.mentions, { it.message.id }) { mention ->
            Card(Modifier.animateItem(), {
                while (people.pages.isNotEmpty()) people.back()
                model.goTo(mention.channel, mention.message.id)
            }) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Place(mention.place, Modifier.weight(1f))
                    IconButton({ people.removeMention(mention.message.id) }) {
                        Icon(painterResource(R.drawable.close), "Remove Mention")
                    }
                }
                LetterRow(mention.message)
            }
        }
        if (found.loading) item("loading") { Spinner() }
        else if (found.error != null) item("error") { Text(found.error, color = MaterialTheme.colorScheme.error) }
        else if (found.more) item("more") {
            // The end of the list came into view.
            LaunchedEffect(found.mentions.size) { people.moreMentions() }
            Spinner()
        }
    }
}

@Composable
private fun Filters(model: AppModel, found: Mentions) {
    val change = model.people::filterMentions
    val here = model.server
    Row(
        Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 12.dp),
        Arrangement.spacedBy(8.dp),
    ) {
        FilterChip(found.everyone, { change(found.copy(everyone = !found.everyone)) }, { Text("@everyone") })
        FilterChip(found.roles, { change(found.copy(roles = !found.roles)) }, { Text("Roles") })
        if (here != null || found.server != null) FilterChip(
            found.server != null, { change(found.copy(server = if (found.server == null) here?.id else null)) },
            { Text("This Server") },
        )
        FilterChip(
            found.notified == "on", { change(found.copy(notified = if (found.notified == "on") "any" else "on")) },
            { Text("Notifications On") },
        )
        FilterChip(
            found.notified == "off", { change(found.copy(notified = if (found.notified == "off") "any" else "off")) },
            { Text("Notifications Off") },
        )
    }
}

@Composable
private fun Card(modifier: Modifier, click: () -> Unit, content: @Composable () -> Unit) {
    Column(
        modifier.fillMaxWidth().pressable(sink = 0.98f, onClick = click).clip(RoundedCornerShape(16.dp))
            .background(MaterialTheme.colorScheme.surfaceContainer).padding(start = 14.dp, end = 4.dp, bottom = 10.dp),
    ) { content() }
}

@Composable
private fun Place(name: String, modifier: Modifier) {
    Text(name, modifier, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
}

@Composable
private fun LetterRow(letter: Letter) {
    Row(Modifier.fillMaxWidth().padding(end = 10.dp, bottom = 6.dp), Arrangement.spacedBy(10.dp)) {
        Face(letter.avatar, letter.name, Modifier.size(32.dp).clip(CircleShape), 12)
        Column(Modifier.weight(1f)) {
            Row(Modifier, Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
                Text(
                    letter.name, Modifier.weight(1f, fill = false), color = roleColor(letter.color),
                    fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
                Dim(clock(letter.millis))
            }
            Box { if (letter.text.isNotEmpty()) RichText(letter.text) }
            if (letter.attached) Dim("Attachment")
        }
    }
}
