package io.github.kyleraykbs.kubecord

import androidx.compose.runtime.getValue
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
import kotlinx.serialization.serializer

/** Discord wants a captcha: the page showing it, and the browser it is for. */
class Captcha(val page: String, val userAgent: String)

/**
 * What the screens show, read again from the Rust side whenever it says
 * something changed. It lives as long as the process, not a screen.
 */
class AppModel(private val tokens: TokenStore, private val bridge: Bridge = Core) : Core.Listener {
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

    /** The server whose channels are listed; none: the DMs. */
    var server by mutableStateOf<Server?>(null)
        private set
    /** The channel open in the chat, and whether the chat is in front. */
    var channel by mutableStateOf<String?>(null)
        private set
    var chatShown by mutableStateOf(false)
        private set

    /** What was typed and not sent, per channel. */
    val drafts = mutableStateMapOf<String, String>()
    val replies = mutableStateMapOf<String, MessageRow>()

    /** Voice channels and calls. */
    val calls = CallModel(scope, order, bridge)

    private val noticeQueue = Channel<String>(Channel.BUFFERED)
    val notices = noticeQueue.receiveAsFlow()

    private var chatWidth = 300
    private var chatScale = 3f

    fun resume() {
        scope.launch {
            withContext(order) {
                tokens.load()?.let { bridge.ask("resume", "token" to it.token, "name" to it.name) }
            }
            refresh(listOf("session"))
            started = true
        }
    }

    override fun onEvent(event: String) {
        val text = event
        val event = json.decodeFromString<Event>(event)
        if (calls.onEvent(event.type, text)) return
        // Saved at once, even if the app is about to be closed.
        if (event.type == "signedIn") tokens.save(event.token, event.name)
        scope.launch {
            when (event.type) {
                "changed" -> refresh(event.what)
                "captcha" -> captcha = Captcha(event.page, event.userAgent)
                "notice" -> noticeQueue.send(event.text)
                "signedIn" -> captcha = null
            }
        }
    }

    private suspend fun refresh(what: List<String>) {
        for (part in what) when (part) {
            "session" -> read<SessionState>("session")?.let { session = it }
            "login" -> read<LoginState>("login")?.let { login = it }
            "servers" -> servers = read<List<RailItem>>("servers").orEmpty()
            "dms" -> dms = read<List<DmRow>>("dms").orEmpty()
            "channels" -> readChannels()
            "messages" -> readChat()
            "calls" -> calls.refresh()
            "typing" -> typing = read<String>("typingLine").orEmpty()
        }
    }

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

    private fun tell(what: String, vararg fields: Pair<String, Any?>) {
        scope.launch(order) { bridge.ask(what, *fields) }
    }

    // -- signing in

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

    /** Forgets the login on this phone. */
    fun logOut() {
        tokens.clear()
        closeAll()
        tell("logOut")
    }

    private fun closeAll() {
        server = null
        calls.watch(null)
        channel = null
        chat = null
        chatShown = false
        channels = emptyList()
        drafts.clear()
        replies.clear()
    }

    // -- moving around

    fun showDms() {
        server = null
        calls.watch(null)
    }

    fun showServer(open: Server) {
        if (server?.id == open.id) return
        server = open
        channels = emptyList()
        tell("openServer", "server" to open.id)
        calls.watch(open.id)
        scope.launch { readChannels() }
    }

    fun openChannel(id: String) {
        if (channel != id) {
            chat = null
            typing = ""
        }
        channel = id
        chatShown = true
        tell("openChannel", "channel" to id)
        scope.launch { readChat() }
    }

    fun showChat(shown: Boolean) {
        chatShown = shown && channel != null
        if (!chatShown) reading(false)
    }

    /** Whether the newest message is in view: only then is the channel read. */
    fun reading(reading: Boolean) = tell("reading", "reading" to (reading && chatShown))

    fun setFocused(focused: Boolean) = tell("focus", "focused" to focused)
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
        drafts[open] = text
        // As the web client: nothing while the text starts with a slash.
        if (text.isNotBlank() && !text.startsWith("/")) tell("typing")
    }

    fun send() {
        val open = channel ?: return
        val text = drafts[open].orEmpty()
        if (text.isBlank()) return
        val reply = replies.remove(open)
        drafts.remove(open)
        scope.launch {
            val sent = read<Boolean>("send", "channel" to open, "text" to text, "replyTo" to reply?.id) == true
            // Not sent (too long, say): the text goes back unless something
            // new was typed.
            if (!sent) {
                if (drafts[open].isNullOrEmpty()) drafts[open] = text
                if (reply != null) replies.putIfAbsent(open, reply)
            }
        }
    }

    fun reply(message: MessageRow?) {
        val open = channel ?: return
        if (message == null) replies.remove(open) else replies[open] = message
    }

    fun retry(message: MessageRow) = tell("retry", "channel" to channel, "nonce" to message.nonce)
    fun discard(message: MessageRow) = tell("discard", "channel" to channel, "nonce" to message.nonce)
}
