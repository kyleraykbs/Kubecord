package io.github.kyleraykbs.kubecord

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged

/** Who is in the open server or group; only the rows in view are drawn. */
@Composable
fun MembersPage(model: AppModel, page: Page.MemberList) {
    val people = model.people
    val list = people.members
    val title = when {
        list == null -> "Members"
        list.total != null -> "${list.title} · ${list.online} online of ${list.total}"
        else -> list.title
    }
    PageFrame(title, people::back, {
        if (list?.group == true) IconButton({ people.open(Page.Pick(group = page.channel)) }) {
            Icon(painterResource(R.drawable.add), "Add Friends")
        }
    }) {
        if (list == null) return@PageFrame Spinner()
        var chosen by remember { mutableStateOf<MemberRow?>(null) }
        val state = rememberLazyListState()
        // More of a big server's come as the list is scrolled.
        LaunchedEffect(state, page.channel, list.rows.size) {
            snapshotFlow { state.layoutInfo.visibleItemsInfo.let { (it.firstOrNull()?.index ?: 0) to (it.lastOrNull()?.index ?: 0) } }
                .distinctUntilChanged().collectLatest { (first, last) ->
                    delay(150)
                    people.membersSeen(page.channel, first, last)
                }
        }
        LazyColumn(state = state, contentPadding = PaddingValues(8.dp, 4.dp, 8.dp, 32.dp)) {
            // No keys: Discord may list someone twice for a moment.
            items(list.rows, contentType = { it.header == null }) { row ->
                if (row.header != null) return@items Heading(row.header)
                val id = row.id ?: return@items
                PersonRow(
                    row.name, row.avatar, status = row.status, line = row.line, color = row.color, bot = row.bot, looks = row.looks,
                    hold = { chosen = row }, click = { people.openProfile(id, list.server) },
                )
            }
        }
        chosen?.let { MemberMenu(model, page, list, it) { chosen = null } }
    }
}

@Composable
private fun MemberMenu(model: AppModel, page: Page.MemberList, list: Members, row: MemberRow, close: () -> Unit) {
    val id = row.id ?: return
    val people = model.people
    var removing by remember { mutableStateOf(false) }
    if (removing) {
        return Confirm("Remove ${row.name}?", "They can be added again later.", "Remove", close = close) {
            people.removeFromGroup(page.channel, id)
        }
    }
    BottomSheet(close) {
        SheetTitle(row.name)
        val me = id == model.session.id
        val pick = { act: () -> Unit ->
            {
                close()
                act()
            }
        }
        SheetRow("Profile", click = pick { people.openProfile(id, list.server) })
        if (!me && !row.bot) SheetRow("Message", click = pick { people.message(id) })
        if (list.owner && !me) SheetRow("Remove from Group", MaterialTheme.colorScheme.error) { removing = true }
    }
}
