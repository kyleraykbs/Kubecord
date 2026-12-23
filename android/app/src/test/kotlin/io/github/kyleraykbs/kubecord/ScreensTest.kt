package io.github.kyleraykbs.kubecord

import android.app.Application
import android.graphics.Bitmap
import android.graphics.Canvas
import androidx.activity.ComponentActivity
import androidx.compose.material3.Surface
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import org.json.JSONObject
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * The screens drawn on the PC from made-up answers of the Rust side: no
 * phone, account or network. Pictures of them go to `build/screens`.
 */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], application = Application::class, qualifiers = "w412dp-h892dp-420dpi")
class ScreensTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val asked = CopyOnWriteArrayList<JSONObject>()
    private var signedIn = true
    private var call = "null"
    private var login = """{"busy": false}"""

    private fun model() = AppModel(TokenStore(RuntimeEnvironment.getApplication())) { request ->
        val request = JSONObject(request)
        asked += request
        when (request.getString("do")) {
            "session" -> """{"signedIn": $signedIn, "ready": true, "connection": "Connected", "name": "Robin"}"""
            "login" -> login
            "servers" -> SERVERS
            "channels" -> CHANNELS
            "dms" -> DMS
            "chat" -> CHAT
            "typingLine" -> "\"Ann is typing…\""
            "send" -> "true"
            "call" -> call
            "dmCalls" -> """["31"]"""
            "voicePeople" -> """{"14": [{"id": "2", "name": "Ann"}, {"id": "1", "name": "Robin"}, {"id": "3", "name": "Sam"}]}"""
            else -> "null"
        }
    }

    private fun show(model: AppModel) {
        model.onEvent("""{"type": "changed", "what": ["session", "login", "servers", "dms"]}""")
        compose.setContent { KubecordTheme { if (signedIn) HomeScreen(model) else LoginScreen(model) } }
        compose.waitForIdle()
    }

    private fun picture(name: String) {
        compose.waitForIdle()
        val file = File("build/screens/$name.png").apply { parentFile!!.mkdirs() }
        file.outputStream().use {
            val view = compose.activity.window.decorView
            val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
            compose.runOnUiThread { view.draw(Canvas(bitmap)) }
            bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)
        }
    }

    private fun asked(what: String) = asked.filter { it.getString("do") == what }

    @Test
    fun loggingIn() {
        signedIn = false
        val model = model()
        show(model)
        picture("login")
        compose.waitUntil { asked("loginOpen").size == 1 }
        compose.onNodeWithText("Email or Phone Number").performTextInput("robin@example.com")
        compose.onNodeWithText("Password").performTextInput("made up")
        compose.onNodeWithText("Log In").performClick()
        compose.waitUntil { asked("loginPassword").size == 1 }
        login = """{"code": true, "prompt": "Enter the 6-digit code from your authenticator app.", "canText": true, "codeError": "That code is not valid. Check it and try again."}"""
        model.onEvent("""{"type": "changed", "what": ["login"]}""")
        compose.waitUntilAtLeastOneExists(hasText("Text Me a Code"))
        picture("login-code")
    }

    @Test
    fun listsAndChat() {
        val model = model()
        show(model)
        compose.waitUntilAtLeastOneExists(hasText("Ann"))
        picture("dms")
        compose.runOnIdle { model.showServer(Server("5", "Garden Club")) }
        compose.waitUntilAtLeastOneExists(hasText("general"))
        picture("channels")
        compose.onNodeWithText("general").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Good morning", substring = true))
        model.onEvent("""{"type": "changed", "what": ["typing"]}""")
        compose.waitUntilAtLeastOneExists(hasText("Ann is typing…"))
        picture("chat")
        assertTrue(asked("openChannel").single().getString("channel") == "10")
        compose.onNodeWithText("Message #general").performTextInput("hello")
        compose.onNodeWithContentDescription("Send").performClick()
        compose.waitUntil { asked("send").size == 1 }
        assertTrue(asked("send").single().getString("text") == "hello")
        assertTrue(asked("typing").isNotEmpty())
        compose.onNodeWithContentDescription("Back").performClick()
        compose.waitUntil { !model.chatShown }
    }

    @Test
    fun callsInTheLists() {
        val model = model()
        call = CALL
        show(model)
        model.onEvent("""{"type": "changed", "what": ["calls"]}""")
        compose.waitUntilAtLeastOneExists(hasText("Potting Shed"))
        picture("dms-in-call")
        compose.runOnIdle { model.showServer(Server("5", "Garden Club")) }
        compose.waitUntilAtLeastOneExists(hasText("general"))
        picture("channels-in-call")
        compose.onNodeWithContentDescription("Mute").performClick()
        compose.waitUntil { asked("mute").size == 1 }
        compose.onNodeWithContentDescription("Leave Call").performClick()
        compose.waitUntil { asked("leaveCall").size == 1 }
    }

    @Test
    fun inACall() {
        val model = model()
        call = CALL
        model.onEvent("""{"type": "changed", "what": ["calls"]}""")
        model.onEvent("""{"type": "speaking", "user": "2", "speaking": true}""")
        val sound = CallSoundChoice(RuntimeEnvironment.getApplication())
        compose.setContent { KubecordTheme { Surface { CallScreen(model.calls, sound, {}, {}) } } }
        compose.waitUntilAtLeastOneExists(hasText("Ann"))
        picture("call")
        compose.onNodeWithContentDescription("Deafen").performClick()
        compose.waitUntil { asked("deafen").single().getBoolean("deafened") }
    }

    @Test
    fun choosingTheSound() {
        val phone = SoundDevice("Phone", "Phone", SoundKind.Phone, emptyList())
        val buds = SoundDevice("Bluetooth:Buds", "Buds", SoundKind.Bluetooth, emptyList())
        val speaker = SoundDevice("Speaker", "Speaker", SoundKind.Speaker, emptyList())
        val chosen = mutableListOf<String?>()
        val state = SoundState(listOf(phone, buds), listOf(speaker, buds), null, "Bluetooth:Buds", "Phone", "Buds")
        compose.setContent { KubecordTheme { Surface { SoundChoices(state, {}, { chosen += it }, {}) } } }
        picture("call-sound")
        compose.onAllNodesWithText("Buds")[2].performClick()
        compose.runOnIdle { assertTrue(chosen == listOf<String?>("Bluetooth:Buds")) }
    }

    @Test
    fun aRingIsAnsweredOnlyBySlidingToTheEnd() {
        val model = model()
        model.onEvent("""{"type": "ring", "channel": "30", "name": "Ann", "avatar": null, "group": false, "silent": false}""")
        var accepted = 0
        val sound = CallSoundChoice(RuntimeEnvironment.getApplication())
        compose.setContent { KubecordTheme { Surface { CallScreen(model.calls, sound, { accepted++ }, {}) } } }
        compose.waitUntilAtLeastOneExists(hasText("Ann"))
        picture("call-ringing")
        val slide = compose.onNodeWithContentDescription("Accept")
        slide.performTouchInput { click(center) }
        slide.performTouchInput { click(centerLeft + Offset(80f, 0f)) }
        slide.performTouchInput { swipe(centerLeft + Offset(80f, 0f), center, 300) }
        compose.runOnIdle { assertTrue("a tap or half a slide does nothing", accepted == 0) }
        slide.performTouchInput { swipe(centerLeft + Offset(80f, 0f), centerRight, 400) }
        compose.waitForIdle()
        assertTrue(accepted == 1)
        compose.onNodeWithText("Decline").performClick()
        compose.waitUntil { asked("declineCall").size == 1 }
        assertTrue(asked("acceptCall").isEmpty() && asked("joinCall").isEmpty())
    }

    @Test
    fun aRingIsANotificationThatGoesAway() {
        val app = RuntimeEnvironment.getApplication()
        shadowOf(app).grantPermissions(android.Manifest.permission.POST_NOTIFICATIONS)
        val model = model()
        CallCenter(app, model)
        val shown = shadowOf(app.getSystemService(android.app.NotificationManager::class.java))
        val ring = """{"type": "ring", "channel": "30", "name": "Ann", "avatar": null, "group": false, "silent": false}"""
        model.onEvent(ring)
        compose.waitUntil { shown.size() == 1 }
        val notification = shown.allNotifications.single()
        assertTrue(notification.fullScreenIntent != null)
        assertTrue(notification.flags and android.app.Notification.FLAG_INSISTENT != 0)
        assertTrue("too soon to be meant", !model.calls.mayAccept("30"))
        android.os.SystemClock.sleep(CallModel.ACCEPT_AFTER)
        assertTrue(model.calls.mayAccept("30"))
        assertTrue(!model.calls.mayAccept("31"))
        model.onEvent("""{"type": "ringStopped", "channel": "30"}""")
        compose.waitUntil { shown.size() == 0 }
        assertTrue(asked("acceptCall").isEmpty())
    }

    private companion object {
        const val CALL = """{"channel": "14", "title": "Potting Shed", "server": "Garden Club", "state": "connected", "since": 1766390000000,
            "people": [{"id": "2", "name": "Ann"}, {"id": "1", "name": "Robin", "me": true},
                {"id": "3", "name": "Sam", "muted": true, "deafened": true, "serverMuted": true}]}"""
        const val SERVERS = """[
            {"servers": [{"id": "5", "name": "Garden Club", "unread": true}]},
            {"folder": "1", "name": "Games", "color": 15105570, "servers": [
                {"id": "6", "name": "Chess"}, {"id": "7", "name": "Go", "mentions": 3}]},
            {"servers": [{"id": "8", "name": "Tea House"}]}]"""
        const val CHANNELS = """[
            {"channels": [{"id": "9", "name": "rules", "kind": "announcement", "opens": true}]},
            {"id": "20", "name": "Text Channels", "channels": [
                {"id": "10", "name": "general", "kind": "text", "opens": true, "unread": true},
                {"id": "11", "name": "roses", "kind": "text", "opens": true, "mentions": 2, "unread": true},
                {"id": "12", "name": "pruning tips", "kind": "thread", "opens": true},
                {"id": "13", "name": "quiet", "kind": "text", "opens": true, "muted": true}]},
            {"id": "21", "name": "Voice Channels", "channels": [
                {"id": "14", "name": "Potting Shed", "kind": "voice", "opens": false}]}]"""
        const val DMS = """[
            {"id": "30", "name": "Ann", "status": "online", "unread": true, "mentions": 1},
            {"id": "31", "name": "Book Club", "people": 4},
            {"id": "32", "name": "Sam", "status": "idle"}]"""
        val CHAT = """{"id": "10", "title": "general", "topic": "Anything about gardens", "canSend": true,
            "loaded": true, "reachedTop": true, "messages": [
            {"id": "1", "key": "1", "name": "Ann", "color": 3447003, "avatar": "", "millis": 1766300000000,
             "text": [{"text": "Good morning! "}, {"text": "Bold", "style": 1}, {"text": ", "}, {"text": "code", "style": 16},
                {"text": " and "}, {"text": "a link", "link": "https://example.com"}, {"text": " for "}, {"text": "@Robin", "mention": 0}],
             "reactions": [{"text": "🌱", "count": 3, "mine": true}, {"text": "👍", "count": 1}], "mentionsMe": true},
            {"id": "2", "key": "2", "name": "Ann", "avatar": "", "millis": 1766300060000, "continued": true,
             "text": [{"text": "fn main() {\n    println!(\"hi\");\n}", "style": 32}, {"text": "\nA quote:\n"}, {"text": "Plant in spring.", "style": 128}]},
            {"id": "3", "key": "3", "name": "Sam", "avatar": "", "millis": 1766300070000, "system": "Sam joined the server."},
            {"id": "4", "key": "4", "name": "Sam", "avatar": "", "bot": true, "millis": 1766390000000,
             "reply": {"name": "Ann", "text": "Good morning!"}, "text": [{"text": "Three pictures"}], "edited": true, "picturesHeight": 230,
             "pictures": [{"x": 0, "y": 0, "width": 200, "height": 230, "url": "a", "full": "a"},
                {"x": 204, "y": 0, "width": 130, "height": 113, "url": "b", "full": "b", "video": true},
                {"x": 204, "y": 117, "width": 130, "height": 113, "url": "c", "full": "c", "spoiler": true}],
             "files": [{"name": "planting calendar.pdf", "size": 48213, "url": "https://example.com/a.pdf"}],
             "cards": [{"color": 5763719, "site": "Example", "title": "How to grow roses", "url": "https://example.com", "text": [{"text": "Everything about roses."}]}]},
            {"id": "5", "key": "5", "name": "Robin", "avatar": "", "millis": 1766390100000, "text": [{"text": "This one failed"}], "sent": "failed", "nonce": "1", "mine": true},
            {"id": "6", "key": "6", "name": "Robin", "avatar": "", "millis": 1766390110000, "continued": true, "text": [{"text": "On its way"}], "sent": "sending", "nonce": "2", "mine": true}]}"""
    }
}
