package io.github.kyleraykbs.kubecord

import android.Manifest
import android.content.Context
import android.content.Intent
import android.os.Build
import android.provider.Settings
import android.text.format.Formatter
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Badge
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.app.NotificationManagerCompat
import androidx.lifecycle.compose.LifecycleResumeEffect
import kotlin.math.roundToInt
import kotlinx.coroutines.launch

internal const val SOURCE = "https://github.com/kyleraykbs/Kubecord"

/** The pages of Settings: a new one is an entry here. */
enum class SettingsPage(val title: String, val about: String, val body: @Composable ColumnScope.(AppModel) -> Unit) {
    ACCOUNT("Account", "Your address, and where you are logged in", { AccountPage(it) }),
    LOOK("Appearance", "Theme, colors, text size", { LookPage() }),
    CHAT("Chat", "GIFs, typing, time", { ChatPage(it) }),
    NITRO("Nitro", "Profiles, avatars and names of people who have it", { NitroPage() }),
    NOTIFICATIONS("Notifications", "What makes a sound, running in the background", { NotificationsPage() }),
    PRIVACY("Privacy", "Who may write to you, see what you play and add you", { PrivacyPage(it) }),
    LOG("Message Log", "Deleted and edited messages, and how long they are kept", { LogPage(it) }),
    VOICE("Voice and Video", "Microphone, output, camera and screen share quality", { VoicePage(it) }),
    SOUNDS("Call Sounds", "Joining, muting, calling, seasonal sounds", { SoundsPage(it) }),
    STORAGE("Storage", "Pictures kept on this phone", { StoragePage() }),
    UPDATES("Updates", "New versions of Kubecord", { UpdatesPage() }),
    DEBUG("Debug", "The log of this run and of the last", { DebugPage(it) }),
}

@Composable
fun SettingsScreen(model: AppModel, close: () -> Unit) {
    var page by rememberSaveable { mutableStateOf<SettingsPage?>(null) }
    BackHandler { if (page != null) page = null else close() }
    Surface(Modifier.fillMaxSize()) {
        AnimatedContent(
            page,
            transitionSpec = {
                val way = if (targetState != null) 1 else -1
                (fadeIn() + slideInHorizontally(Motion.quick()) { way * it / 8 }) togetherWith
                    (fadeOut() + slideOutHorizontally(Motion.quick()) { -way * it / 8 })
            },
            label = "settings",
        ) { shown ->
            Column(Modifier.fillMaxSize().sides().statusBarsPadding()) {
                Row(Modifier.fillMaxWidth().padding(4.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                    IconButton({ if (shown != null) page = null else close() }) { Icon(painterResource(R.drawable.back), "Back") }
                    Text(shown?.title ?: "Settings", style = MaterialTheme.typography.titleLarge)
                }
                Column(
                    Modifier.weight(1f).verticalScroll(rememberScrollState()).navigationBarsPadding().padding(bottom = 16.dp),
                ) {
                    if (shown == null) Pages(model) { page = it } else shown.body(this, model)
                }
            }
        }
    }
}

@Composable
private fun ColumnScope.Pages(model: AppModel, open: (SettingsPage) -> Unit) {
    val context = LocalContext.current
    var leaving by remember { mutableStateOf(false) }
    val session = model.session
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp),
        Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
    ) {
        Face(session.avatar, session.name.orEmpty(), Modifier.size(56.dp).clip(CircleShape), 20)
        Text(
            session.name.orEmpty(), Modifier.weight(1f), style = MaterialTheme.typography.titleMedium,
            maxLines = 1, overflow = TextOverflow.Ellipsis,
        )
        TextButton({ leaving = true }) { Text("Log Out", color = MaterialTheme.colorScheme.error) }
    }
    for (page in SettingsPage.entries) {
        val update = Updates.found?.takeIf { page == SettingsPage.UPDATES }
        SettingsRow(page.title, if (update != null) "Kubecord ${update.version} is ready" else page.about, { open(page) }) {
            if (update != null) Badge(containerColor = MaterialTheme.colorScheme.primary)
            Chevron()
        }
    }
    val version = remember { context.packageManager.getPackageInfo(context.packageName, 0).versionName }
    SettingsRow("Kubecord $version", "Source code", { context.open(SOURCE) })

    if (leaving) AlertDialog(
        { leaving = false },
        title = { Text("Log out of ${session.name ?: "this account"}?") },
        text = { Text("This removes the saved login from this phone. You will need to log in again to use it.") },
        confirmButton = {
            TextButton({
                leaving = false
                model.logOut()
            }) { Text("Log Out", color = MaterialTheme.colorScheme.error) }
        },
        dismissButton = { TextButton({ leaving = false }) { Text("Cancel") } },
    )
}

// -- pages -------------------------------------------------------------------

@Composable
private fun LookPage() {
    Heading("Theme")
    Options(Prefs.Look.entries, Prefs.look, { it.label }) { Prefs.look = it }
    if (Build.VERSION.SDK_INT >= 31) SwitchRow("Use the Phone's Colors", "From your wallpaper", Prefs.phoneColors) { Prefs.phoneColors = it }
    Heading("Text Size")
    var size by remember { mutableFloatStateOf(Prefs.textSize) }
    Text(
        "This is how messages will look.", Modifier.padding(horizontal = 20.dp),
        // The rest of the screen follows on letting go, so the slider stays put.
        fontSize = MaterialTheme.typography.bodyLarge.fontSize * (size / Prefs.textSize),
    )
    Row(Modifier.padding(horizontal = 20.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Slider(
            size, { size = (it * 20).roundToInt() / 20f }, Modifier.weight(1f),
            valueRange = 0.8f..1.5f, onValueChangeFinished = { Prefs.textSize = size },
        )
        Text("${(size * 100).roundToInt()}%")
    }
}

@Composable
private fun ChatPage(model: AppModel) {
    SwitchRow("Play GIFs", "Off: they play when you open them", Prefs.playGifs) { Prefs.playGifs = it }
    SwitchRow("Show When You're Typing", null, Prefs.showTyping) { Prefs.showTyping = it }
    SwitchRow("Remove Trackers from Links", "Parts of a link that only follow who opened it, in what you send", Prefs.cleanLinks) { Prefs.cleanLinks = it }
    Heading("GIF Search")
    SwitchRow(
        "Read Captions in Favorite GIFs",
        "So that searching your favorites finds what a GIF says. Each is read once, on this phone, while your favorites are open",
        !Prefs.captionsPaused,
    ) { Prefs.captionsPaused = !it }
    val scope = rememberCoroutineScope()
    var read by remember { mutableIntStateOf(0) }
    LaunchedEffect(Unit) { read = model.talk.captionsRead() }
    SettingsRow("Captions Read", "$read ${if (read == 1) "GIF" else "GIFs"}. Once cleared they are read again. Words you gave a GIF yourself stay") {
        TextButton({
            scope.launch {
                model.talk.clearCaptions()
                read = model.talk.captionsRead()
            }
        }, enabled = read > 0) { Text("Clear") }
    }
    Heading("Time")
    Options(Prefs.Clock.entries, Prefs.clock, { it.label }) { Prefs.clock = it }
}

@Composable
private fun NotificationsPage() {
    val context = LocalContext.current
    // Counts returns from Android's own settings, to look again.
    var looks by remember { mutableIntStateOf(0) }
    LifecycleResumeEffect(Unit) {
        looks++
        onPauseOrDispose {}
    }
    val manager = remember { NotificationManagerCompat.from(context) }
    val allowed = remember(looks) { manager.areNotificationsEnabled() }
    val background = remember(looks) { Setup.BATTERY.done(context) }
    SettingsRow("Allowed on This Phone", if (allowed) "Yes" else "No: nothing will appear", { context.startActivity(notificationSettings(context)) }) { Chevron() }
    SettingsRow(
        "Running in the Background", if (background) "Allowed" else "Limited: messages can arrive late",
        { context.startActivity(if (background) Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS) else batteryQuestion(context)) },
    ) { Chevron() }
    Heading("Sound and Vibration")
    val channels = remember(looks) { manager.notificationChannelsCompat }
    for (channel in channels) {
        val quiet = channel.importance == NotificationManagerCompat.IMPORTANCE_NONE
        SettingsRow(channel.name.toString(), if (quiet) "Off" else channel.description, {
            context.startActivity(
                Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS)
                    .putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName).putExtra(Settings.EXTRA_CHANNEL_ID, channel.id),
            )
        }) { Chevron() }
    }
}

@Composable
private fun VoicePage(model: AppModel) {
    val context = LocalContext.current
    val choice = CallCenter.instance?.sound ?: return
    DisposableEffect(choice) {
        choice.watch()
        onDispose(choice::unwatch)
    }
    val allow = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        choice.choose(true, choice.input)
        CallService.running?.update()
    }
    DeviceChoices(model.calls.sound, { choice.choose(true, it) }, { choice.choose(false, it) }) {
        allow.launch(Manifest.permission.RECORD_AUDIO)
    }
    Heading("Voice Processing")
    MicrophoneSettings()
    SwitchRow("Echo Cancellation", "So others do not hear themselves from your loudspeaker", Prefs.echoCancelling) {
        CallMicrophone.changed { Prefs.echoCancelling = it }
    }
    SwitchRow("Automatic Gain Control", "Keeps your voice at an even level", Prefs.autoGain) { CallMicrophone.changed { Prefs.autoGain = it } }
    VideoQualitySettings(Modifier.padding(start = 20.dp, end = 20.dp, bottom = 16.dp))
    lockScreenSettings(context)?.let { SettingsRow("Show Calls over the Lock Screen", "Not allowed yet", { context.startActivity(it) }) { Chevron() } }
}

@Composable
private fun SoundsPage(model: AppModel) {
    val row = @Composable { title: String, about: String?, on: Boolean, set: (Boolean) -> Unit ->
        SwitchRow(title, about, on) {
            set(it)
            model.soundsChanged()
        }
    }
    Column(Modifier.padding(start = 20.dp, end = 20.dp, top = 12.dp)) {
        VolumeSlider("Soundboard Volume", Prefs.soundboardVolume, most = 1f) {
            Prefs.soundboardVolume = it
            model.calls.setSoundboardVolume(it)
        }
        Dim("How loud soundboard sounds play here. Hold someone in a call for how loud theirs are.")
    }
    row("Call Sounds", null, Prefs.callSounds) { Prefs.callSounds = it }
    AnimatedVisibility(Prefs.callSounds) {
        Column {
            row("Joining and Leaving", null, Prefs.joinSounds) { Prefs.joinSounds = it }
            row("Mute and Deafen", null, Prefs.muteSounds) { Prefs.muteSounds = it }
            row("Calling Someone", null, Prefs.ringSounds) { Prefs.ringSounds = it }
            row("Your Stream", "Starting, ending, and who watches", Prefs.streamSounds) { Prefs.streamSounds = it }
            Heading("Sound Pack")
            row("Seasonal Sounds", "Halloween's and winter's, while they last", Prefs.seasonalSounds) { Prefs.seasonalSounds = it }
            Options(Prefs.Pack.entries, Prefs.soundPack, { it.label }) {
                Prefs.soundPack = it
                model.soundsChanged()
            }
        }
    }
}

@Composable
private fun StoragePage() {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var kept by remember { mutableStateOf<Long?>(null) }
    LaunchedEffect(Unit) { kept = Media.keptBytes() }
    SettingsRow("Pictures and GIFs", kept?.let { Formatter.formatShortFileSize(context, it) }.orEmpty()) {
        TextButton({
            scope.launch {
                Media.clear()
                kept = Media.keptBytes()
            }
        }, enabled = (kept ?: 0) > 0) { Text("Clear") }
    }
    Text(
        "They are kept so they open at once, and downloaded again when needed. The oldest go when there are too many.",
        Modifier.padding(horizontal = 20.dp, vertical = 8.dp),
        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

// -- the pieces, for pages kept elsewhere too --------------------------------

@Composable
fun Heading(text: String) = Text(
    text, Modifier.padding(start = 20.dp, end = 20.dp, top = 20.dp, bottom = 6.dp),
    style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary,
)

@Composable
fun Chevron() = Icon(
    painterResource(R.drawable.chevron), null, Modifier.size(20.dp).rotate(-90f), MaterialTheme.colorScheme.onSurfaceVariant,
)

@Composable
fun SettingsRow(title: String, about: String? = null, click: (() -> Unit)? = null, end: @Composable () -> Unit = {}) {
    Row(
        Modifier.fillMaxWidth().then(if (click != null) Modifier.pressable(sink = 0.985f, onClick = click) else Modifier)
            .heightIn(min = 60.dp).padding(horizontal = 20.dp, vertical = 10.dp),
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        Words(title, about, Modifier.weight(1f))
        end()
    }
}

@Composable
fun SwitchRow(title: String, about: String?, on: Boolean, set: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().toggleable(on, role = Role.Switch, onValueChange = set)
            .heightIn(min = 60.dp).padding(horizontal = 20.dp, vertical = 10.dp),
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        Words(title, about, Modifier.weight(1f))
        Switch(on, null)
    }
}

@Composable
private fun Words(title: String, about: String?, modifier: Modifier) = Column(modifier) {
    Text(title, style = MaterialTheme.typography.bodyLarge)
    if (!about.isNullOrEmpty()) Text(about, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
fun <T> Options(options: List<T>, chosen: T, name: (T) -> String, choose: (T) -> Unit) {
    for (option in options) Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).selectable(option == chosen, role = Role.RadioButton) { choose(option) }
            .heightIn(min = 48.dp).padding(horizontal = 20.dp),
        Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
    ) {
        RadioButton(option == chosen, null)
        Text(name(option), style = MaterialTheme.typography.bodyLarge)
    }
}
