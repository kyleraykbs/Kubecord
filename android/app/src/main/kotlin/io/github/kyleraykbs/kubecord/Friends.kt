package io.github.kyleraykbs.kubecord

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.PrimaryScrollableTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

private val TABS = listOf("Online", "All", "Pending", "Blocked")

@Composable
fun FriendsPage(model: AppModel) {
    val people = model.people
    val all = people.friends
    var tab by rememberSaveable { mutableStateOf(0) }
    var adding by remember { mutableStateOf(false) }
    PageFrame("Friends", people::back, {
        IconButton({ adding = true }) { Icon(painterResource(R.drawable.add), "Add Friend") }
    }) {
        PrimaryScrollableTabRow(tab, edgePadding = 8.dp) {
            TABS.forEachIndexed { index, name ->
                val count = if (index == 2) all?.incoming?.size ?: 0 else 0
                Tab(tab == index, { tab = index }, text = { Text(if (count > 0) "$name · $count" else name) })
            }
        }
        if (all == null) return@PageFrame Spinner()
        EachMinute(tab == 1 && people.pages.lastOrNull() == Page.FriendList && all.friends.any { it.lastSeen != null }) { people.changed("people") }
        val lists = when (tab) {
            0 -> listOf(null to all.friends.filter { it.status != "offline" })
            1 -> listOf(null to all.friends)
            2 -> listOf("Received" to all.incoming, "Sent" to all.outgoing)
            else -> listOf(null to all.blocked)
        }.filter { it.second.isNotEmpty() }
        if (lists.isEmpty()) return@PageFrame Nothing(
            when (tab) {
                0 -> "No friends online"
                1 -> "No friends yet"
                2 -> "No friend requests"
                else -> "Nobody is blocked"
            },
        )
        LazyColumn(contentPadding = PaddingValues(8.dp, 8.dp, 8.dp, 32.dp)) {
            for ((title, list) in lists) {
                if (title != null) item(title) { Heading("$title · ${list.size}") }
                items(list, { "$title ${it.id}" }) { friend ->
                    PersonRow(
                        friend.name, friend.avatar, Modifier.animateItem(), friend.status, friend.line, friend.lastSeen ?: friend.username, looks = friend.looks,
                        click = { people.openProfile(friend.id, null) },
                        end = { FriendButtons(people, tab, title == "Received", friend) },
                    )
                }
            }
        }
    }
    if (adding) AskText(
        "Add Friend", "", "Username", "Send Request", 40, empty = false, close = { adding = false }, done = people::addFriend,
    )
}

@Composable
private fun FriendButtons(people: PeopleModel, tab: Int, received: Boolean, friend: Friend) {
    when {
        tab < 2 -> IconButton({ people.message(friend.id) }) { Icon(painterResource(R.drawable.messages), "Message ${friend.name}") }
        received -> {
            IconButton({ people.befriend(friend.id, "friends") }) { Icon(painterResource(R.drawable.check), "Accept ${friend.name}") }
            IconButton({ people.unfriend(friend.id, "friends") }) { Icon(painterResource(R.drawable.close), "Ignore ${friend.name}") }
        }
        tab == 2 -> TextButton({ people.unfriend(friend.id, "friends") }) { Text("Cancel") }
        else -> TextButton({ people.unfriend(friend.id, "friends") }) { Text("Unblock") }
    }
}

/** Messages from strangers, held back until accepted. */
@Composable
fun RequestsPage(model: AppModel) {
    val people = model.people
    PageFrame("Message Requests", people::back) {
        val list = people.requests ?: return@PageFrame Spinner()
        if (list.isEmpty()) return@PageFrame Nothing("No message requests")
        LazyColumn(contentPadding = PaddingValues(8.dp, 8.dp, 8.dp, 32.dp)) {
            for (spam in listOf(false, true)) {
                val here = list.filter { it.spam == spam }
                if (here.isEmpty()) continue
                item("note $spam") {
                    Column(Modifier.padding(8.dp)) {
                        if (spam) Heading("Spam")
                        Dim(
                            if (spam) "Discord thinks these are spam. Be careful with links and files."
                            else "They can't see whether you've read their message until you accept.",
                        )
                    }
                }
                items(here, { it.channel }) { request ->
                    PersonRow(
                        request.name, request.avatar, Modifier.animateItem(), detail = request.text,
                        click = { people.go(request.channel) },
                        end = {
                            IconButton({ people.answerRequest(request.channel, true) }) {
                                Icon(painterResource(R.drawable.check), "Accept ${request.name}")
                            }
                            IconButton({ people.answerRequest(request.channel, false) }) {
                                Icon(painterResource(R.drawable.close), "Ignore ${request.name}")
                            }
                        },
                    )
                }
            }
        }
    }
}

/** Friends to write to: one is a DM, more are a group. */
@Composable
fun PickPage(model: AppModel, page: Page.Pick) {
    val people = model.people
    val from by produceState<Picking?>(null) { value = people.picking(page) }
    val picked = remember { mutableStateListOf<String>().apply { page.with?.let(::add) } }
    var search by remember { mutableStateOf("") }
    PageFrame(if (page.group == null) "New Message" else "Add to ${from?.title.orEmpty()}", people::back) {
        val picking = from ?: return@PageFrame Spinner()
        val room = picking.most - picking.members - picked.size
        OutlinedTextField(
            search, { search = it }, Modifier.fillMaxWidth().padding(16.dp, 12.dp, 16.dp, 4.dp),
            placeholder = { Text("Search Friends") }, singleLine = true,
        )
        val words = search.trim().lowercase()
        val shown = picking.friends.filter { words in it.name.lowercase() || words in it.username.lowercase() }
        LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(8.dp)) {
            items(shown, { it.id }) { friend ->
                val on = friend.id in picked
                val turn = {
                    if (on) picked -= friend.id else if (room > 0) picked += friend.id
                }
                PersonRow(
                    friend.name, friend.avatar, Modifier.animateItem(), friend.status, detail = friend.username, looks = friend.looks, click = turn,
                    end = { Checkbox(on, { turn() }, enabled = on || room > 0) },
                )
            }
        }
        BottomBar {
            Dim(if (room == 1) "1 more can be added" else "$room more can be added", Modifier.weight(1f))
            Button(
                {
                    people.back()
                    people.gather(page.group, picked.toList())
                },
                enabled = picked.isNotEmpty(),
            ) {
                Text(if (page.group != null) "Add" else if (picked.size > 1) "Create Group" else "Message")
            }
        }
    }
}

/** A conversation's own menu, by holding it in the list. */
@Composable
fun DmMenu(model: AppModel, dm: DmRow) {
    val people = model.people
    var asking by remember { mutableStateOf("") }
    val group = dm.user == null
    if (asking == "rename") {
        return AskText("Group Name", if (group) dm.name else "", "Group Name", "Save", close = people::closeSheet) {
            people.renameGroup(dm.id, it)
        }
    }
    if (asking == "leave") {
        return Confirm("Leave ${dm.name}?", "Only someone in the group can add you again.", "Leave", close = people::closeSheet) {
            people.closeDm(dm.id)
        }
    }
    val pick = { act: () -> Unit ->
        {
            people.closeSheet()
            act()
        }
    }
    BottomSheet(people::closeSheet) {
        SheetTitle(dm.name)
        if (dm.unread) SheetRow("Mark as Read", click = pick { people.markRead(dm.id) })
        if (dm.user != null) SheetRow("Profile") { people.openProfile(dm.user, null) }
        if (group) SheetRow("Members") { people.open(Page.MemberList(dm.id)) }
        SheetRow(if (dm.pinned) "Unpin" else "Pin", click = pick { people.pinDm(dm.id) })
        MuteRow("", dm.muted, dm.mutedUntil) {
            people.closeSheet()
            people.muteChannel(dm.id, it)
        }
        if (group) {
            SheetRow("Add Friends") { people.open(Page.Pick(group = dm.id)) }
            SheetRow("Rename Group") { asking = "rename" }
            SheetRow("Leave Group", MaterialTheme.colorScheme.error) { asking = "leave" }
        } else {
            SheetRow("New Group with ${dm.name}") { people.open(Page.Pick(with = dm.user)) }
            SheetRow("Close Conversation", click = pick { people.closeDm(dm.id) })
        }
    }
}

private val moment = DateTimeFormatter.ofLocalizedDateTime(FormatStyle.MEDIUM, FormatStyle.SHORT)

/** Who and what removed the account, kept on this phone. */
@Composable
fun RemovalsPage(model: AppModel) {
    val people = model.people
    var again by remember { mutableStateOf(0) }
    val list by produceState<List<Gone>?>(null, again) { value = people.removals() }
    PageFrame("Removals", people::back, {
        if (!list.isNullOrEmpty()) TextButton({
            people.clearRemovals()
            again++
        }) { Text("Clear") }
    }) {
        val shown = list ?: return@PageFrame Spinner()
        if (shown.isEmpty()) return@PageFrame Nothing("Nobody has removed you")
        LazyColumn(contentPadding = PaddingValues(8.dp)) {
            items(shown) {
                val at = moment.format(Instant.ofEpochMilli(it.at).atZone(ZoneId.systemDefault()))
                // Found out later: the time is when, not since when.
                val time = if (it.whileClosed) "Noticed $at" else at
                PersonRow(it.name, it.icon, detail = "${it.what} · $time", click = {})
            }
        }
    }
}
