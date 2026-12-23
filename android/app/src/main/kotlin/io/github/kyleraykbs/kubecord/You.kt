package io.github.kyleraykbs.kubecord

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.PickVisualMedia
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** The account: its status, profile and what goes with it. */
@Composable
fun YouView(model: AppModel) {
    val people = model.people
    val session = model.session
    Column {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 4.dp),
            Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
        ) {
            Box {
                Face(session.avatar, session.name.orEmpty(), Modifier.size(56.dp).clip(CircleShape), 20)
                StatusDot(session.status, Modifier.align(Alignment.BottomEnd))
            }
            Column(Modifier.weight(1f)) {
                Text(session.name.orEmpty(), style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold)
                session.username?.let { Dim(it) }
            }
        }
        CustomStatus(model)
        for (status in listOf("online", "idle", "dnd", "invisible")) {
            RadioRow(statusName(status), session.status == status) { people.setStatus(status) }
        }
        HorizontalDivider(Modifier.padding(vertical = 8.dp))
        Accounts(model)
        HorizontalDivider(Modifier.padding(vertical = 8.dp))
        SheetRow("Edit Profile") { people.open(Page.EditProfile()) }
        session.id?.let { me -> SheetRow("View Profile") { people.openProfile(me, null, own = true) } }
        SheetRow("Removals", detail = "Friends, servers and groups that removed you") { people.open(Page.Removals) }
    }
}

/** Everyone signed in: a tap shows theirs, holding logs them out. */
@Composable
private fun Accounts(model: AppModel) {
    var leaving by remember { mutableStateOf<AccountRow?>(null) }
    Column(Modifier.padding(horizontal = 16.dp)) {
        for (account in model.people.accounts) PersonRow(
            account.name ?: "Account", account.avatar,
            detail = if (account.signedOut) "Logged out by Discord" else account.username,
            hold = { leaving = account },
            click = {
                if (!account.front) {
                    model.people.closeSheet()
                    model.switchTo(account.key)
                }
            },
            end = {
                Badge(if (account.front) 0 else account.mentions)
                if (account.front) Icon(painterResource(R.drawable.check), "Shown", Modifier.size(20.dp))
                IconButton({ leaving = account }) {
                    Icon(painterResource(R.drawable.log_out), "Log Out of ${account.name}", Modifier.size(20.dp))
                }
            },
        )
    }
    SheetRow("Add an Account", icon = R.drawable.add) { model.addAccount(true) }
    leaving?.let {
        Confirm(
            "Log out of ${it.name ?: "this account"}?",
            "This removes the saved login from this phone. You will need to log in again to use it.",
            "Log Out", close = { leaving = null },
        ) {
            model.people.closeSheet()
            model.logOut(it.key)
        }
    }
}

@Composable
private fun CustomStatus(model: AppModel) {
    val session = model.session
    var text by remember(session.line) { mutableStateOf(session.line?.text.orEmpty()) }
    var emoji by remember(session.emoji) { mutableStateOf(session.emoji) }
    var picking by remember { mutableStateOf(false) }
    val changed = text.trim() != session.line?.text.orEmpty() || emoji != session.emoji
    OutlinedTextField(
        text, { text = it.take(128) }, Modifier.fillMaxWidth().padding(24.dp, 8.dp),
        placeholder = { Text("Set a custom status") }, singleLine = true,
        leadingIcon = {
            Box(Modifier.size(40.dp).pressable(sink = 0.85f) { picking = true }, Alignment.Center) {
                val kept = emoji
                val picture = session.line?.picture
                when {
                    kept == null -> Text("☺", color = MaterialTheme.colorScheme.onSurfaceVariant)
                    ':' !in kept -> Text(kept)
                    kept == session.emoji && picture != null -> RemotePicture(picture, "Emoji", Modifier.size(22.dp))
                    // Its picture comes once it is saved.
                    else -> Text(":", fontWeight = FontWeight.Bold)
                }
            }
        },
        trailingIcon = {
            if (changed) TextButton({ model.people.setCustomStatus(text.trim(), emoji) }) { Text("Save") }
            else if (text.isNotEmpty() || emoji != null) TextButton({ model.people.setCustomStatus("", null) }) { Text("Clear") }
        },
    )
    if (picking) EmojiSheet(model, { emoji = it }) { picking = false }
}

/** The account's name, picture and words, everywhere or in one server. */
@Composable
fun EditProfilePage(model: AppModel, page: Page.EditProfile) {
    val people = model.people
    PageFrame(if (page.server == null) "Edit Profile" else "Edit Server Profile", people::back) {
        val from = people.mine ?: return@PageFrame Spinner()
        var name by remember { mutableStateOf(from.name) }
        var pronouns by remember { mutableStateOf(from.pronouns) }
        // The bio comes a moment later.
        var bio by remember(from.bio) { mutableStateOf(from.bio.orEmpty()) }
        // None: kept as it is; empty: taken away.
        var avatar by remember { mutableStateOf<String?>(null) }
        val context = LocalContext.current.applicationContext
        val scope = rememberCoroutineScope()
        val pick = rememberLauncherForActivityResult(PickVisualMedia()) { uri ->
            if (uri != null) scope.launch {
                withContext(Dispatchers.IO) { Upload.copy(context, uri, AVATAR_LIMIT) }
                    .onSuccess { avatar = it.file.path }
                    .onFailure { model.tellUser((it as? TooLarge)?.message ?: "That picture could not be read") }
            }
        }
        Column(
            Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(20.dp),
            Arrangement.spacedBy(16.dp),
        ) {
            Row(horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically) {
                val shown = when (avatar) {
                    null -> from.avatar
                    "" -> null
                    else -> "file://$avatar"
                }
                Face(shown, name.ifEmpty { from.globalName }, Modifier.size(84.dp).clip(CircleShape), 26)
                Column {
                    TextButton({ pick.launch(PickVisualMediaRequest(PickVisualMedia.ImageOnly)) }) { Text("Change Avatar") }
                    TextButton({ avatar = "" }) { Text("Remove Avatar") }
                }
            }
            OutlinedTextField(
                name, { name = it.take(32) }, Modifier.fillMaxWidth(),
                label = { Text(if (page.server == null) "Display Name" else "Server Nickname") },
                placeholder = { Text(if (page.server == null) from.username else from.globalName) }, singleLine = true,
            )
            OutlinedTextField(
                pronouns, { pronouns = it.take(40) }, Modifier.fillMaxWidth(), label = { Text("Pronouns") }, singleLine = true,
            )
            OutlinedTextField(
                bio, { bio = it.take(190) }, Modifier.fillMaxWidth(), enabled = from.bio != null,
                label = { Text("About Me") }, minLines = 3, supportingText = { Text("${bio.length}/190") },
            )
        }
        val changes = listOf(
            name.trim().takeIf { it != from.name },
            bio.takeIf { from.bio != null && it != from.bio },
            pronouns.trim().takeIf { it != from.pronouns },
            avatar,
        )
        BottomBar {
            Box(Modifier.weight(1f))
            Button(
                {
                    people.saveProfile(page.server, changes[0], changes[1], changes[2], changes[3])
                    people.back()
                },
                Modifier.imePadding(), enabled = changes.any { it != null },
            ) { Text("Save") }
        }
    }
}

/** Discord's own limit. */
private const val AVATAR_LIMIT = 10L * 1024 * 1024
