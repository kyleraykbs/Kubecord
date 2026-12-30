package io.github.kyleraykbs.kubecord

import android.content.Context
import android.net.Uri
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.serializer
import org.json.JSONArray
import org.json.JSONObject

/** Discord wants a captcha: the page showing it, and the browser it is for. */
class Captcha(val page: String, val userAgent: String)

/**
 * What the screens show, read again from the Rust side whenever it says
 * something changed. It lives as long as the process, not a screen.
 */
class AppModel(
    private val tokens: TokenStore,
    /** Whether a screen is up: without one, nothing is read for it. */
    inFront: Boolean = true,
    private val onLogOut: () -> Unit = {},
    private val bridge: Bridge = Core,
) : Core.Listener {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    /** One at a time, so requests reach the Rust side in the order made. */
    private val order = Dispatchers.Default.limitedParallelism(1)

    var session by mutableStateOf(SessionState())
        private set
    /** Whether the saved login was looked for: until then no screen shows. */
    var started by mutableStateOf(false)
        private set
    var login by mutableStateOf(LoginState())
        private set
    var captcha by mutableStateOf<Captcha?>(null)
        private set
    var servers by mutableStateOf(emptyList<RailItem>())
        private set
    var channels by mutableStateOf(emptyList<Section>())
        private set
    var dms by mutableStateOf(emptyList<DmRow>())
        private set
    var chat by mutableStateOf<Chat?>(null)
        private set
    var typing by mutableStateOf("")
        private set
    /** Who the open DM is with, and how they are; none in a group or server. */
    var partner by mutableStateOf<Partner?>(null)
        private set

    /** Counts the times a notification led to the chat already open: it
     * shows its newest message then, wherever it was scrolled to. */
    var toNewest by mutableIntStateOf(0)
        private set

    /** The picture or video of the chat that is over everything. */
    var viewing by mutableStateOf<Picture?>(null)

    /** The server whose channels are listed; none: the DMs. */
    var server by mutableStateOf<Server?>(null)
        private set
    /** The channel open in the chat, and whether the chat is in front. */
    var channel by mutableStateOf<String?>(null)
        private set
    var chatShown by mutableStateOf(false)
        private set

    var settingsShown by mutableStateOf(false)
        private set

    fun showSettings(shown: Boolean) {
        settingsShown = shown
    }

    /** What was typed and not sent, per channel. */
    val drafts = mutableStateMapOf<String, String>()
    val replies = mutableStateMapOf<String, MessageRow>()
    /** The files picked to go with it. */
    val uploads = mutableStateMapOf<String, List<Upload>>()

    /** The message being edited in the open channel, and its new text. */
    var editing by mutableStateOf<MessageRow?>(null)
        private set
    var editText by mutableStateOf("")
        private set

    /** The conversation's pickers, polls, apps, search and so on. */
    val talk = ChatModel(scope, order, bridge) { channel }

    /** What is in the message box. */
    val writing get() = if (editing != null) editText else channel?.let { drafts[it] }.orEmpty()

    /** Voice channels and calls. */
    val calls = CallModel(scope, order, bridge)

    /** The voice message being recorded. */
    val voice = VoiceRecorder(scope, calls)

    /** Plays the voice messages. */
    val player = VoicePlayer(calls)

    /** Threads and posts being made. */
    val threads = ThreadsModel(scope, talk, uploads, ::threadMade) {
        // Where it is written says so itself.
        if (!writes(it)) tellUser("Not made: ${it.name}. ${it.failed}")
    }

    /** Saves and shares what is in messages. */
    val saver = Saver(scope, ::tellUser)

    /** Choosing messages of the chat to share. */
    val sharing = Sharing(scope, talk, saver, ::tellUser)

    /** Files picked that are over the limit, asked about one by one. */
    var tooLarge by mutableStateOf(emptyList<TooLarge>())
        private set

    var inFront = inFront
        private set

    private val noticeQueue = Channel<String>(Channel.BUFFERED)

    /** What people with Nitro look like. */
    val nitro = NitroModel(scope, order, bridge)
    val privacy = PrivacyModel(scope, order, bridge)

    /** Profiles, friends, member lists, server menus and the inbox. */
    val people = PeopleModel(scope, order, bridge, noticeQueue::send, ::openChannel) {
        wantedServer = it
        openWantedServer()
    }

    val notices = noticeQueue.receiveAsFlow()

    /** What changed while no screen was up. */
    private val missed = linkedSetOf<String>()

    /** A channel to open once it is known. */
    private var wanted: String? = null
    private var wantedAccount = ""
    private var wantedServer: String? = null
    private var atNewest = false

    private var chatWidth = 300
    var chatScale = 3f
        private set

    /** The room for a message found elsewhere: it is on a card. */
    val foundWidth get() = chatWidth - 24

    fun resume() {
        scope.launch {
            withContext(order) {
                if (Prefs.hiddenChannels) bridge.ask("showHidden", "on" to true)
                bridge.ask("sounds", "wishes" to soundWishes())
                bridge.ask("soundboardVolume", "volume" to Prefs.soundboardVolume.toDouble())
                tokens.load().forEachIndexed { index, login ->
                    bridge.ask(
                        "resume", "token" to login.token, "name" to login.name, "key" to login.account, "front" to (index == 0),
                    )
                }
            }
            refresh(listOf("session"))
            started = true
        }
    }

    /** This run's log or the last one's; none when nothing was kept. */
    suspend fun logText(last: Boolean): LogText? = withContext(Dispatchers.IO) { json.decodeFromString(bridge.ask("logText", "last" to last)) }
    suspend fun logFile(path: String): Boolean = withContext(Dispatchers.IO) { bridge.ask("logFile", "path" to path) == "true" }

    private fun soundWishes() = JSONObject().put("on", Prefs.callSounds).put("joining", Prefs.joinSounds).put("muting", Prefs.muteSounds)
        .put("calling", Prefs.ringSounds).put("streams", Prefs.streamSounds).put("pack", Prefs.soundPack.key).put("seasonal", Prefs.seasonalSounds)

    /** What Settings says of the call's sounds changed. */
    fun soundsChanged() = tell("sounds", "wishes" to soundWishes())

    override fun onEvent(event: String) {
        val text = event
        val event = json.decodeFromString<Event>(event)
        if (privacy.onEvent(event.type) || calls.onEvent(event.type, text) || talk.onEvent(event.type, text) || people.onEvent(event.type, text)) return
        // Saved at once, even if the app is about to be closed.
        when (event.type) {
            "signedIn" -> tokens.save(event.account, event.token, event.name)
            "switched" -> tokens.front = event.account
            "loggedOut" -> forget(event.account)
        }
        scope.launch {
            when (event.type) {
                "changed" -> if (inFront) refresh(event.what) else missed += event.what
                "captcha" -> captcha = Captcha(event.page, event.userAgent)
                "notice" -> noticeQueue.send(event.text)
                "signedIn" -> {
                    captcha = null
                    addingAccount = false
                }
                "switched" -> closeAll()
                // A refused command, or a message that was not sent.
                "restore" -> if (drafts[event.channel].isNullOrEmpty()) {
                    drafts[event.channel] = event.text
                    keepDraft(event.channel)
                }
            }
        }
    }

    private suspend fun refresh(what: List<String>) {
        what.forEach(people::changed)
        what.forEach(nitro::changed)
        for (part in what) when (part) {
            "session" -> read<SessionState>("session")?.let {
                session = it
                loadDrafts()
            }
            "login" -> read<LoginState>("login")?.let { login = it }
            "servers" -> servers = read<List<RailItem>>("servers").orEmpty()
            "dms" -> dms = read<List<DmRow>>("dms").orEmpty()
            "channels" -> {
                threads.changes++
                readChannels()
            }
            "messages" -> readChat()
            "partner" -> readPartner()
            "typing" -> typing = read<String>("typingLine").orEmpty()
        }
        if ("servers" in what) openWantedServer()
        if ("servers" in what || "session" in what) openWanted()
    }

    /** Whose drafts are here. */
    private var draftsOf: String? = null

    /** What was typed before the app was last closed. */
    private suspend fun loadDrafts() {
        if (!session.signedIn || draftsOf != null) return
        val kept = read<Drafts>("drafts") ?: return
        if (draftsOf != null) return
        draftsOf = kept.account
        for ((channel, draft) in kept.drafts) {
            if (!drafts[channel].isNullOrEmpty()) continue
            drafts[channel] = draft.text
            draft.tokens.forEach { talk.note(channel, it[0], it[1]) }
        }
    }

    private fun keepDraft(channel: String) =
        tell("keepDraft", "account" to draftsOf, "channel" to channel, "text" to drafts[channel].orEmpty(), "tokens" to talk.tokensFor(channel))

    private suspend inline fun <reified T : Any> read(what: String, vararg fields: Pair<String, Any?>): T? =
        withContext(order) { json.decodeFromString(serializer<T?>(), bridge.ask(what, *fields)) }

    private suspend fun readChannels() {
        val open = server ?: return
        val read = read<List<Section>>("channels", "server" to open.id).orEmpty()
        if (server?.id == open.id) channels = read
    }

    private suspend fun readChat() {
        val open = channel ?: return
        val read = read<Chat>("chat", "channel" to open, "width" to chatWidth, "scale" to chatScale)
        if (channel == open) chat = read
    }

    private suspend fun readPartner() {
        val open = channel ?: return
        val read = read<Partner>("partner", "channel" to open)
        if (channel == open) partner = read
    }

    private fun tell(what: String, vararg fields: Pair<String, Any?>) {
        scope.launch(order) { bridge.ask(what, *fields) }
    }

    // -- signing in

    /** A line at the bottom of the screen. */
    fun tellUser(text: String) {
        noticeQueue.trySend(text)
    }

    fun openLogin() = tell("loginOpen")
    fun logIn(name: String, password: String) = tell("loginPassword", "login" to name, "password" to password)
    fun submitCode(code: String) = tell("loginCode", "code" to code)
    fun textCode() = tell("loginSms")
    fun logInWithToken(token: String) = tell("loginToken", "token" to token)
    fun cancelLogin() = tell("loginCancel")

    fun captchaAnswered(key: String?) {
        captcha = null
        tell("loginCaptcha", "key" to key)
    }

    /** Forgets an account's login on this phone; the one shown unless said. */
    fun logOut(account: String = session.account) {
        forget(account)
        if (account == session.account) {
            wanted = null
            closeAll()
        }
        tell("logOut", "account" to account)
    }

    private fun forget(account: String) {
        val before = tokens.saved
        tokens.remove(account)
        if (before && !tokens.saved) onLogOut()
    }

    fun switchTo(account: String) = tell("switchAccount", "account" to account)

    /** The login screen is up to add an account. */
    var addingAccount by mutableStateOf(false)
        private set

    fun addAccount(adding: Boolean) {
        people.closeSheet()
        if (!adding && addingAccount) cancelLogin()
        addingAccount = adding
    }

    private fun closeAll() {
        voice.discard()
        player.close()
        sharing.stop()
        tooLarge = emptyList()
        tooLong = null
        draftsOf = null
        wantedServer = null
        people.closeAll()
        server = null
        calls.watch(null)
        channel = null
        chat = null
        partner = null
        viewing = null
        chatShown = false
        settingsShown = false
        channels = emptyList()
        drafts.clear()
        draftsOf = null
        replies.clear()
        for (files in uploads.values) files.forEach { it.file.delete() }
        uploads.clear()
        editing = null
        showForum(null)
        threads.forget()
        talk.forget()
    }

    // -- moving around

    fun showDms() {
        server = null
        showForum(null)
        calls.watch(null)
    }

    fun showServer(open: Server) {
        if (server?.id == open.id) return
        server = open
        showForum(null)
        channels = emptyList()
        tell("openServer", "server" to open.id)
        calls.watch(open.id)
        scope.launch { readChannels() }
    }

    /** The forum whose posts are listed. */
    var forum by mutableStateOf<String?>(null)
        private set

    fun showForum(id: String?) {
        if (forum == id) return
        forum = id
        // On screen it is read, as the web client does.
        if (id != null) talk.openForum(id) else talk.closeForum()
    }

    private fun writes(new: NewThread) = people.sheet == Sheet.NewThread(new.channel, new.from)

    private fun threadMade(new: NewThread, made: MadeThread) {
        if (made.failed != null) {
            tellUser("The thread was made, but not its first message: ${made.failed}")
            if (drafts[made.thread].isNullOrEmpty()) {
                drafts[made.thread] = new.text
                keepDraft(made.thread)
            }
        }
        // Not away from what is being read since.
        if (writes(new)) people.go(made.thread) else tellUser("Made: ${new.name}")
    }

    /** What says how long ago someone was here is not told as changed. */
    fun readPartnerAgain() {
        scope.launch { readPartner() }
    }

    /** Shows a message, in whichever channel it is. */
    fun goTo(inChannel: String, message: String) {
        scope.launch {
            if (inChannel != channel) {
                wanted = inChannel
                openWanted()
                if (channel != inChannel) {
                    wanted = null
                    return@launch noticeQueue.send("That channel isn't available.")
                }
            }
            chatShown = true
            talk.jump(inChannel, message)
        }
    }

    fun openChannel(id: String) {
        if (channel != id) {
            sharing.stop()
            tooLong = null
            talk.jumpTo = null
            chat = null
            partner = null
            viewing = null
            typing = ""
            editing = null
        }
        channel = id
        chatShown = true
        tell("openChannel", "channel" to id)
        scope.launch {
            // First, so the name does not come before the status beside it.
            readPartner()
            readChat()
        }
    }

    fun showChat(shown: Boolean) {
        chatShown = shown && channel != null
        if (!chatShown) sharing.stop()
        reading(atNewest)
    }

    /** Shows a server's channels, in place of the chat. */
    fun goToServer(id: String) {
        wantedServer = id
        openWantedServer()
    }

    private fun openWantedServer() {
        val found = servers.flatMap { it.servers }.firstOrNull { it.id == wantedServer } ?: return
        wantedServer = null
        while (people.pages.isNotEmpty()) people.back()
        chatShown = false
        showServer(found)
    }

    /** The chat in front, to open again should Android end the app. */
    val place get() = channel?.takeIf { chatShown }?.let { "${session.account}/$it" }

    /** Android ended the app and brings it back: where it was. */
    fun returnTo(place: String) {
        if (channel == null && wanted == null) openFromOutside(place)
    }

    /** From a notification, which may have started the app. */
    fun openFromOutside(place: String) {
        wanted = place.substringAfter('/')
        wantedAccount = place.substringBefore('/', "")
        if (wantedAccount.isNotEmpty() && wantedAccount != session.account) switchTo(wantedAccount)
        scope.launch { openWanted() }
    }

    private suspend fun openWanted() {
        val id = wanted ?: return
        if (wantedAccount.isNotEmpty() && wantedAccount != session.account) return
        // Not known before Discord has sent the account: tried again then.
        read<Chat>("chat", "channel" to id, "width" to chatWidth, "scale" to chatScale) ?: return
        val inServer = read<String>("serverOf", "channel" to id)
        if (wanted != id) return
        wanted = null
        settingsShown = false
        val found = servers.flatMap { it.servers }.firstOrNull { it.id == inServer }
        if (found == null) showDms() else showServer(found)
        if (channel == id) {
            viewing = null
            toNewest++
        }
        openChannel(id)
    }

    /** Whether the newest message is in view: only then is the channel read. */
    fun reading(reading: Boolean) {
        atNewest = reading
        tell("reading", "reading" to (reading && chatShown), "shown" to chatShown)
    }

    fun setFocused(focused: Boolean) {
        tell("focus", "focused" to focused)
        inFront = focused
        if (focused && missed.isNotEmpty()) {
            val what = missed.toList()
            missed.clear()
            scope.launch { refresh(what) }
        }
    }

    fun setWindowHeight(dp: Int) = tell("window", "height" to dp)

    fun setChatSize(width: Int, scale: Float) {
        if (width == chatWidth && scale == chatScale) return
        chatWidth = width
        chatScale = scale
        scope.launch { readChat() }
    }

    // -- the chat

    fun loadOlder() {
        channel?.let { tell("older", "channel" to it) }
    }

    fun edited(text: String) {
        val open = channel ?: return
        if (editing != null) {
            editText = text
            return
        }
        drafts[open] = text
        keepDraft(open)
        // As the web client: nothing while the text starts with a slash.
        if (Prefs.showTyping && text.isNotBlank() && !text.startsWith("/")) tell("typing")
    }

    /** A message of the open channel that is too long: how it goes is asked. */
    var tooLong by mutableStateOf<TooLong?>(null)
        private set

    fun keepWriting() {
        tooLong = null
    }

    fun sendInParts() {
        tooLong = null
        send(split = true)
    }

    fun sendAsFile(context: Context) {
        val long = tooLong ?: return
        val open = channel ?: return
        tooLong = null
        scope.launch {
            val file = withContext(Dispatchers.IO) { runCatching { Upload.of(context.applicationContext, long.text, "message.txt") }.getOrNull() }
                ?: return@launch noticeQueue.send("The file could not be made")
            if (channel != open) return@launch file.file.delete().let {}
            send(asFile = file)
        }
    }

    fun send(split: Boolean = false, asFile: Upload? = null) {
        val open = channel ?: return
        if (editing != null) return saveEdit(open)
        val text = drafts[open].orEmpty()
        val files = uploads[open].orEmpty()
        if (text.isBlank() && files.isEmpty()) return
        val reply = replies.remove(open)
        val tokens = talk.tokensFor(open)
        val kept = talk.tokens.remove(open)
        val ping = talk.ping
        talk.ping = true
        drafts.remove(open)
        keepDraft(open)
        uploads.remove(open)
        scope.launch {
            val answer = read<JsonElement>(
                "send", "channel" to open, "text" to if (asFile == null) text else "", "replyTo" to reply?.id,
                "tokens" to tokens, "mention" to ping, "clean" to Prefs.cleanLinks, "split" to split,
                "files" to JSONArray((files + listOfNotNull(asFile)).map(Upload::toJson)),
            )
            val sent = (answer as? JsonPrimitive)?.booleanOrNull == true
            if (!sent) {
                asFile?.file?.delete()
                talk.ping = ping
                val long = (answer as? JsonObject)?.get("tooLong")
                if (long != null && channel == open) tooLong = json.decodeFromJsonElement<TooLong>(long)
            }
            // Not sent (too long, say): the text goes back unless something
            // new was typed.
            if (!sent) {
                if (drafts[open].isNullOrEmpty()) {
                    drafts[open] = text
                    if (kept != null) talk.tokens[open] = kept
                    keepDraft(open)
                }
                if (reply != null) replies.putIfAbsent(open, reply)
                if (files.isNotEmpty()) uploads[open] = files + uploads[open].orEmpty()
            }
        }
    }

    private fun saveEdit(open: String) {
        val message = editing ?: return
        val text = editText
        if (text.isBlank()) return
        editing = null
        scope.launch {
            val taken = read<Boolean>("edit", "channel" to open, "message" to message.id, "text" to text, "tokens" to talk.tokensFor(EDIT), "clean" to Prefs.cleanLinks) == true
            if (!taken && editing == null && channel == open) {
                editing = message
                editText = text
            }
        }
    }

    fun edit(message: MessageRow?) {
        talk.tokens.remove(EDIT)
        if (message == null) {
            editing = null
            return
        }
        val open = channel
        scope.launch {
            // With names where Discord's text has ids.
            val shown = read<EditText>("editText", "channel" to open, "message" to message.id)
            if (channel != open) return@launch
            shown?.tokens?.forEach { talk.note(EDIT, it[0], it[1]) }
            editText = shown?.text ?: message.raw.orEmpty()
            editing = message
        }
    }

    /** Where what is completed in the message box is noted. */
    val tokenKey get() = if (editing != null) EDIT else channel.orEmpty()

    fun delete(message: MessageRow) {
        if (editing?.id == message.id) editing = null
        tell("delete", "channel" to channel, "message" to message.id)
    }

    /** [inline]: by tapping a reaction that is there. */
    fun react(message: MessageRow, emoji: String, add: Boolean, inline: Boolean) =
        tell("react", "channel" to channel, "message" to message.id, "emoji" to emoji, "add" to add, "inline" to inline)

    fun say(text: String) {
        scope.launch { noticeQueue.send(text) }
    }

    suspend fun emojis(): List<EmojiGroup> = read<List<EmojiGroup>>("emojis").orEmpty()

    fun attach(context: Context, picked: List<Uri>, to: String? = channel, most: Long? = chat?.uploadLimit) {
        val open = to ?: return
        val limit = most ?: return
        val app = context.applicationContext
        scope.launch {
            for (uri in picked) {
                if (uploads[open].orEmpty().size >= Upload.MOST) {
                    noticeQueue.send("A message can carry at most ${Upload.MOST} files")
                    break
                }
                withContext(Dispatchers.IO) { Upload.copy(app, uri, limit) }
                    .onSuccess { uploads[open] = uploads[open].orEmpty() + it }
                    .onFailure {
                        if (it is TooLarge && !it.still) noticeQueue.send(it.message.orEmpty())
                        else if (it is TooLarge) tooLarge = tooLarge + it.also { large -> large.channel = open }
                        else noticeQueue.send("That file could not be read")
                    }
            }
        }
    }

    /** What another app shared to this one, until it is said where it goes. */
    var received by mutableStateOf<Received?>(null)
        private set

    fun receive(shared: Received?) {
        received = shared
    }

    /** Puts what was shared into the message box of [to] and goes there.
     * Nothing is sent before the user does. */
    fun placeReceived(context: Context, shared: Received, to: String) {
        scope.launch {
            val chat = read<Chat>("chat", "channel" to to, "width" to chatWidth, "scale" to chatScale)
                ?: return@launch noticeQueue.send("That chat could not be opened. Try again in a moment.")
            if (shared.files.isNotEmpty() && !chat.canAttach) return@launch noticeQueue.send("You cannot send files there")
            received = null
            if (shared.text.isNotEmpty()) {
                drafts[to] = listOf(drafts[to].orEmpty(), shared.text).filter { it.isNotBlank() }.joinToString("\n")
                keepDraft(to)
            }
            openFromOutside(to)
            attach(context, shared.files, to, chat.uploadLimit)
        }
    }

    /** What to do with the first of [tooLarge] is decided: [fitted] goes
     * with the message in its place. */
    fun answerTooLarge(large: TooLarge, fitted: Upload? = null) {
        tooLarge = tooLarge - large
        if (fitted != null) uploads[large.channel] = uploads[large.channel].orEmpty() + fitted
    }

    /** Sends the recording; it stays to be tried again when that fails. */
    fun sendVoice() {
        val reply = voice.replyTo
        scope.launch {
            val clip = voice.finish() ?: return@launch
            if (clip.millis < VoiceRecorder.SHORTEST) {
                voice.discard()
                return@launch noticeQueue.send("Too short to send")
            }
            voice.sending = true
            talk.find<Boolean>(
                "sendVoice", "channel" to clip.channel, "path" to clip.file.path, "seconds" to clip.millis / 1000.0,
                "levels" to JSONArray(clip.levels.map { it.toDouble() }), "replyTo" to reply?.id,
            ).onSuccess { voice.discard() }.onFailure {
                voice.sending = false
                noticeQueue.send("Could not send the voice message: ${it.message}")
            }
        }
    }

    /** Starts recording for the open channel; the reply being written goes
     * with it. */
    fun record(context: Context) {
        val open = channel ?: return
        player.pause()
        if (calls.call != null) return tellUser("You can record once the call has ended.")
        if (voice.start(context.applicationContext, open, replies[open])) replies.remove(open)
        else tellUser("The microphone could not be used")
    }

    fun discardVoice() {
        val (open, reply) = voice.channel to voice.replyTo
        voice.discard()
        if (open != null && reply != null) replies.putIfAbsent(open, reply)
    }

    fun detach(upload: Upload, from: String? = channel) {
        val open = from ?: return
        uploads[open] = uploads[open].orEmpty() - upload
        upload.file.delete()
    }

    fun reply(message: MessageRow?) {
        val open = channel ?: return
        editing = null
        talk.ping = true
        if (message == null) replies.remove(open) else replies[open] = message
    }

    fun retry(message: MessageRow) = tell("retry", "channel" to channel, "nonce" to message.nonce)
    fun discard(message: MessageRow) = tell("discard", "channel" to channel, "nonce" to message.nonce)

    companion object {
        private const val EDIT = "edit"
    }
}
