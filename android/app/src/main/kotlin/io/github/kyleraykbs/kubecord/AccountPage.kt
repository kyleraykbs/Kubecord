package io.github.kyleraykbs.kubecord

import android.text.format.DateUtils
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable

@Serializable
data class OwnAccount(val name: String, val username: String, val email: String? = null, val phone: String? = null, val mfa: Boolean? = null)

/** Somewhere the account is logged in; [used] in Unix ms. */
@Serializable
data class Device(val id: String, val title: String, val where: String? = null, val used: Long? = null, val here: Boolean = false)

fun hiddenEmail(email: String) = if ('@' in email) "*".repeat(email.indexOf('@')) + email.substring(email.indexOf('@')) else "*".repeat(email.length)
fun hiddenPhone(phone: String) = "*".repeat((phone.length - 4).coerceAtLeast(0)) + phone.takeLast(4)

@Composable
fun AccountPage(model: AppModel) {
    val account by produceState<OwnAccount?>(null, model.session.id) { value = model.talk.read("ownAccount") }
    val me = account ?: return Spinner()
    SettingsRow("Display Name", me.name)
    SettingsRow("Username", me.username)
    Hidden("Email", me.email, "You haven't added an email address.", ::hiddenEmail)
    Hidden("Phone Number", me.phone, "You haven't added a phone number.", ::hiddenPhone)
    SettingsRow("Multi-Factor Authentication", when (me.mfa) {
        true -> "Enabled"
        false -> "Not enabled"
        null -> "Unknown"
    })
    Dim("Email, phone and password are changed in the official Discord app or website.", Modifier.padding(horizontal = 20.dp, vertical = 4.dp))
    Devices(model)
}

@Composable
private fun Hidden(title: String, value: String?, none: String, hide: (String) -> String) {
    var shown by remember { mutableStateOf(false) }
    SettingsRow(title, if (value.isNullOrEmpty()) none else if (shown) value else hide(value)) {
        if (!value.isNullOrEmpty()) TextButton({ shown = !shown }) { Text(if (shown) "Hide" else "Reveal") }
    }
}

@Composable
private fun Devices(model: AppModel) {
    var turn by remember { mutableIntStateOf(0) }
    var devices by remember { mutableStateOf<Result<List<Device>>?>(null) }
    LaunchedEffect(turn, model.session.id) {
        devices = null
        devices = model.talk.find<List<Device>>("devices")
    }
    var leaving by remember { mutableStateOf<List<Device>?>(null) }
    var problem by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    Heading("Devices")
    val came = devices ?: return Spinner()
    val list = came.getOrNull()
    if (list == null) {
        Dim("Could not load your devices: ${came.exceptionOrNull()?.message}", Modifier.padding(horizontal = 20.dp))
        TextButton({ turn++ }, Modifier.padding(horizontal = 12.dp)) { Text("Try Again") }
        return
    }
    Dim("Where your account is logged in. Log out any you don't recognize.", Modifier.padding(horizontal = 20.dp))
    problem?.let { Dim(it, Modifier.padding(horizontal = 20.dp, vertical = 4.dp)) }
    if (list.none { it.here }) SettingsRow("Kubecord", "This device. This login isn't in Discord's list yet.")
    val others = list.filterNot { it.here }
    for (device in list.filter { it.here } + others) SettingsRow(
        device.title,
        listOfNotNull(
            if (device.here) "This device" else null, device.where,
            device.used?.let { "Last used: ${DateUtils.getRelativeTimeSpanString(it)}" },
        ).joinToString("  ·  "),
    ) { if (!device.here) TextButton({ leaving = listOf(device) }) { Text("Log Out") } }
    if (others.size > 1) SettingsRow("Log Out All Known Devices", "This one stays logged in", { leaving = others }) {}
    leaving?.let { them ->
        Confirm(
            if (them.size == 1) "Log Out This Device?" else "Log Out All Known Devices?",
            (if (them.size == 1) them.single().title else "${them.size} devices") + " will be logged out of your Discord account.",
            "Log Out", close = { leaving = null },
        ) {
            scope.launch {
                problem = model.talk.find<Boolean>("logOutDevices", "devices" to org.json.JSONArray(them.map { it.id }))
                    .exceptionOrNull()?.let { "Could not log out: ${it.message}" }
                turn++
            }
        }
    }
}
