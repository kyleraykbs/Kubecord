package io.github.kyleraykbs.kubecord

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.text.format.Formatter
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.core.content.IntentCompat
import java.io.File
import kotlin.concurrent.thread
import org.json.JSONObject
import org.json.JSONTokener

/**
 * Newer versions of Kubecord: looked for on GitHub shortly after the start and
 * every few hours, told of with what is new, and put on by Android's own
 * installer once the user says so. Android refuses one that was not signed by
 * who signed this one.
 */
object Updates {
    data class Found(val version: String, val notes: String, val size: Long)

    /** What there is to update to. */
    var found by mutableStateOf<Found?>(null)
        private set
    /** Whether that is on the screen. */
    var shown by mutableStateOf(false)
        private set
    /** How much of it is here, of a hundred; none while nothing is fetched. */
    var percent by mutableStateOf<Int?>(null)
        private set
    /** Android has it, and asks the user or puts it on. */
    var installing by mutableStateOf(false)
        private set
    var looking by mutableStateOf(false)
        private set
    /** How the last look or try went, for Settings and the dialog. */
    var said by mutableStateOf<String?>(null)
        private set

    private const val AFTER_START = 10_000L
    private const val FOR_ANSWER = 2_000L
    private const val OUT_OF_SIGHT = 60_000L
    private const val AGAIN = 10 * 60_000L
    private const val EVERY = 3 * 60 * 60 * 1000L

    private val main = Handler(Looper.getMainLooper())
    private var bridge: Bridge? = null
    private var asked = false
    /** The version already told of since the start: not again by itself. */
    private var told: String? = null
    private var last = 0L

    // Without asking, where that is wanted: once the app has been out of sight
    // for a while, so that it never closes while it is used.
    var inCall: () -> Boolean = { false }
    private var front = false
    /** What is under way was not asked for by the user. */
    var quietly = false
        private set
    /** The version last tried quietly: if that did not work, the user is asked. */
    private var tried: String? = null
    private var app: Context? = null
    private val step = Runnable { quietStep() }

    /** Whether Android lets the app replace itself without a question. That takes one update by hand. */
    fun canItself(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < 31 || !context.packageManager.canRequestPackageInstalls()) return false
        val by = runCatching { context.packageManager.getInstallSourceInfo(context.packageName).installingPackageName }.getOrNull()
        return by == context.packageName
    }

    private fun itself(version: String) = Prefs.checkUpdates && Prefs.autoUpdate && tried != version && app?.let(::canItself) == true

    private fun quietStep() {
        main.removeCallbacks(step)
        val context = app ?: return
        val version = found?.version ?: return
        if (front || percent != null || installing || !itself(version)) return
        val network = context.getSystemService(ConnectivityManager::class.java)
        if (inCall() || network?.isActiveNetworkMetered != false) {
            main.postDelayed(step, AGAIN)
            return
        }
        quietly = true
        fetch(context)
    }

    /** Android was sent to ask the user, and has not said what they answered. */
    private var question = false
    private val unanswered = Runnable {
        if (question && installing) failed(UpdateReceiver.words(PackageInstaller.STATUS_FAILURE_ABORTED))
    }

    /** From the start of the app on. */
    fun watch(context: Context, bridge: Bridge) {
        this.bridge = bridge
        app = context.applicationContext
        file(context).delete()
        // Those are tests' own, which ask nobody for anything.
        if (context.packageName.endsWith(".calltest") || context.packageName.endsWith(".probe")) return
        main.postDelayed(object : Runnable {
            override fun run() {
                lookIfDue()
                main.postDelayed(this, EVERY)
            }
        }, AFTER_START)
    }

    /** A sleeping phone holds the timer up: also when the app is opened. */
    fun lookIfDue() {
        if (bridge == null || !Prefs.checkUpdates || percent != null || installing) return
        val now = SystemClock.elapsedRealtime()
        if (now < AFTER_START || (last != 0L && now - last < EVERY - 60_000)) return
        look(asked = false)
    }

    /** [asked]: by the user, who is told whatever comes of it. */
    fun look(asked: Boolean) {
        val bridge = bridge ?: return
        this.asked = this.asked || asked
        if (looking) return
        looking = true
        last = SystemClock.elapsedRealtime()
        bridge.ask("lookForUpdate")
    }

    fun show() {
        shown = found != null
    }

    /** What is new in the version that runs, as Markdown. */
    fun notes(): String {
        val said = bridge?.ask("releaseNotes") ?: "null"
        return runCatching { JSONTokener(said).nextValue() as? String }.getOrNull().orEmpty()
    }

    /** Later: a download ends. */
    fun later() {
        quietly = false
        shown = false
        if (percent != null) bridge?.ask("stopUpdate")
        percent = null
        installing = false
    }

    fun fetch(context: Context) {
        said = null
        percent = 0
        bridge?.ask("fetchUpdate", "path" to file(context).path)
    }

    /** Whether the event was about this. From any thread. */
    fun onEvent(context: Context, type: String, text: String): Boolean {
        if (!type.startsWith("update")) return false
        val event = JSONObject(text)
        main.post { heard(context, type, event) }
        return true
    }

    private fun heard(context: Context, type: String, event: JSONObject) {
        when (type) {
            "update" -> {
                val version = event.optString("version")
                val wanted = asked
                looking = false
                asked = false
                said = when {
                    event.optBoolean("failed") -> "Could not reach GitHub"
                    version.isEmpty() -> "You have the newest version"
                    else -> "$version is available"
                }
                if (version.isEmpty()) {
                    // Out of reach, what was found before is still there.
                    if (!event.optBoolean("failed")) found = null
                    return
                }
                found = Found(version, event.optString("notes"), event.optLong("size"))
                if (!wanted && itself(version)) {
                    if (!front) main.postDelayed(step, OUT_OF_SIGHT)
                    return
                }
                if (wanted || told != version) shown = true
                told = version
            }
            // After Later nothing of it counts any more.
            "updateHere" -> if (percent != null) percent = event.optInt("percent")
            "updateFailed" -> if (percent != null) failed(event.optString("why"))
            "updateReady" -> if (percent != null) when {
                !quietly -> install(context)
                // The app was opened, or a call came: another time.
                front || inCall() -> {
                    percent = null
                    quietly = false
                    file(context).delete()
                    if (!front) main.postDelayed(step, AGAIN)
                }
                else -> {
                    tried = found?.version
                    install(context)
                }
            }
        }
    }

    fun asking() {
        question = true
    }

    /**
     * The app is in front again. Whoever goes back from the page where Android
     * is allowed to install leaves its question open for good, and nothing is
     * said of that: without an answer soon, it counts as a no.
     */
    fun inFront(yes: Boolean) {
        front = yes
        main.removeCallbacks(step)
        if (!yes && found != null) main.postDelayed(step, OUT_OF_SIGHT)
        main.removeCallbacks(unanswered)
        if (yes && question) main.postDelayed(unanswered, FOR_ANSWER)
    }

    fun failed(why: String?) {
        // The user is told of the version instead, the next time they look.
        if (quietly && why != null) shown = found != null
        quietly = false
        question = false
        percent = null
        installing = false
        said = why
    }

    private fun install(context: Context) {
        question = false
        percent = null
        installing = true
        val app = context.applicationContext
        // Tens of megabytes are copied.
        thread(name = "update") {
            runCatching { hand(app, file(app)) }.onFailure { error ->
                main.post { failed("Android did not take the update: ${error.message}") }
            }
        }
    }

    private fun hand(context: Context, file: File) {
        val installer = context.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
        params.setAppPackageName(context.packageName)
        params.setSize(file.length())
        params.setInstallReason(PackageManager.INSTALL_REASON_USER)
        // Asked here already: Android need not ask again, where it lets us.
        if (Build.VERSION.SDK_INT >= 31) params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
        // One whose question was left open: Android keeps it, and its file.
        for (old in installer.mySessions) runCatching { installer.abandonSession(old.sessionId) }
        val id = installer.createSession(params)
        try {
            installer.openSession(id).use { session ->
                session.openWrite("kubecord", 0, file.length()).use { out ->
                    file.inputStream().use { it.copyTo(out, 1 shl 16) }
                    session.fsync(out)
                }
                val mutable = if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0
                val back = PendingIntent.getBroadcast(
                    context, id, Intent(context, UpdateReceiver::class.java), PendingIntent.FLAG_UPDATE_CURRENT or mutable,
                )
                session.commit(back.intentSender)
            }
        } catch (error: Exception) {
            runCatching { installer.abandonSession(id) }
            throw error
        } finally {
            file.delete()
        }
    }

    private fun file(context: Context) = context.cacheDir.resolve("update.apk")
}

/** What Android says of an update handed to it. When it is put on, this app ends and is started anew (`RestartReceiver`). */
class UpdateReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                // Nobody is looking: it is asked for when they are.
                if (Updates.quietly) return Updates.failed(words(PackageInstaller.STATUS_FAILURE_ABORTED))
                val ask = IntentCompat.getParcelableExtra(intent, Intent.EXTRA_INTENT, Intent::class.java) ?: return
                Updates.asking()
                runCatching { context.startActivity(ask.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
                    .onFailure { Updates.failed("Android could not ask you. Open Kubecord and try again.") }
            }
            PackageInstaller.STATUS_SUCCESS -> Updates.failed(null)
            else -> Updates.failed(words(status))
        }
    }

    companion object {
        fun words(status: Int): String = when (status) {
            PackageInstaller.STATUS_FAILURE_ABORTED -> "The update was not installed."
            PackageInstaller.STATUS_FAILURE_BLOCKED -> "This phone does not allow it."
            PackageInstaller.STATUS_FAILURE_STORAGE -> "There is not enough space on this phone."
            PackageInstaller.STATUS_FAILURE_CONFLICT, PackageInstaller.STATUS_FAILURE_INCOMPATIBLE,
            PackageInstaller.STATUS_FAILURE_INVALID,
            -> "Android refused it: it was not made for this phone, or not by who made this Kubecord."
            else -> "Android could not install it."
        }
    }
}

// -- on the screen -----------------------------------------------------------

@Composable
fun UpdatesPage() {
    val context = androidx.compose.ui.platform.LocalContext.current
    Updates.found?.let { found ->
        SettingsRow("An update is ready", "${Formatter.formatShortFileSize(context, found.size)}. Shows what is new first") {
            Button(Updates::show) { Text("Update to ${found.version}") }
        }
    }
    SwitchRow(
        "Check Automatically", "Looks on GitHub at the start and every few hours, and tells you what is new before it changes anything.",
        Prefs.checkUpdates,
    ) { Prefs.checkUpdates = it }
    val itself = remember { Updates.canItself(context) }
    if (Build.VERSION.SDK_INT >= 31) SwitchRow(
        "Update Automatically",
        "On Wi-Fi, a minute after you leave Kubecord and never during a call." +
            if (itself) "" else " Android asks you about the first update, the ones after it go on by themselves.",
        Prefs.autoUpdate,
    ) { Prefs.autoUpdate = it }
    val version = remember { context.packageManager.getPackageInfo(context.packageName, 0).versionName }
    var notes by remember { mutableStateOf<String?>(null) }
    SettingsRow("Kubecord $version", if (Updates.looking) "Looking…" else Updates.said) {
        TextButton({ Updates.look(asked = true) }, enabled = !Updates.looking) { Text("Check Now") }
    }
    SettingsRow("Release Notes", "What is new in Kubecord $version", { notes = Updates.notes() }) { Chevron() }
    SettingsRow("All Versions", "Every release and its notes, on GitHub", { context.open("$SOURCE/releases") }) { Chevron() }
    notes?.let { text ->
        AlertDialog(
            { notes = null },
            title = { Text("Kubecord $version") },
            text = { Column(Modifier.heightIn(max = 480.dp).verticalScroll(rememberScrollState())) { PatchNotes(text) } },
            confirmButton = { TextButton({ notes = null }) { Text("Close") } },
        )
    }
}

/** What is new, over whatever is open. [inCall]: that would end it. */
@Composable
fun UpdateDialog(inCall: Boolean) {
    val found = Updates.found?.takeIf { Updates.shown } ?: return
    val context = androidx.compose.ui.platform.LocalContext.current
    val percent = Updates.percent
    val busy = percent != null || Updates.installing
    AlertDialog(
        // A touch beside it does not end a download.
        { if (!busy) Updates.later() },
        title = { Text("Kubecord ${found.version}") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Column(Modifier.weight(1f, fill = false).heightIn(max = 420.dp).verticalScroll(rememberScrollState())) { PatchNotes(found.notes) }
                val size = Formatter.formatShortFileSize(context, found.size)
                Text(
                    when {
                        Updates.installing -> "Installing. Kubecord closes and connects again by itself."
                        percent != null -> "Downloading, $percent % of $size"
                        Updates.said != null && Updates.said != "${found.version} is available" -> Updates.said.orEmpty()
                        inCall -> "$size. This ends your call."
                        else -> "$size. Android may ask you to allow it."
                    },
                    style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                if (Updates.installing) LinearProgressIndicator(Modifier.fillMaxWidth())
                else if (percent != null) LinearProgressIndicator({ percent / 100f }, Modifier.fillMaxWidth())
            }
        },
        confirmButton = { TextButton({ Updates.fetch(context) }, enabled = !busy) { Text("Update") } },
        dismissButton = { TextButton(Updates::later, enabled = !Updates.installing) { Text(if (percent != null) "Cancel" else "Later") } },
    )
}

/** Patch notes as they are written for GitHub: headings, lists and bold words. */
@Composable
fun PatchNotes(notes: String) {
    if (notes.isBlank()) return Text("No patch notes were written for this version.")
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        for (line in notes.lines()) {
            val text = line.trim()
            when {
                text.isEmpty() -> {}
                text.startsWith("#") -> Text(
                    bold(text.trimStart('#').trim()), Modifier.padding(top = 8.dp),
                    style = if (text.startsWith("## ") || text.startsWith("# ")) MaterialTheme.typography.titleMedium else MaterialTheme.typography.titleSmall,
                    color = MaterialTheme.colorScheme.onSurface,
                )
                text.startsWith("- ") || text.startsWith("* ") -> Row(Modifier.padding(start = 4.dp), Arrangement.spacedBy(8.dp)) {
                    Text("•")
                    Text(bold(text.drop(2)))
                }
                else -> Text(bold(text))
            }
        }
    }
}

/** `**bold**` as such. A mark without its other one stays as it is. */
internal fun bold(text: String) = buildAnnotatedString {
    val parts = text.split("**")
    for ((at, part) in parts.withIndex()) when {
        at % 2 == 0 -> append(part)
        at == parts.lastIndex -> append("**$part")
        else -> withStyle(SpanStyle(fontWeight = FontWeight.Bold)) { append(part) }
    }
}
