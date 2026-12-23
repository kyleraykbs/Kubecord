package io.github.kyleraykbs.kubecord

import android.app.Application
import android.graphics.Bitmap
import android.graphics.Canvas
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.core.net.toUri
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
    private var login = """{"busy": false}"""

    private fun model() = AppModel(TokenStore(RuntimeEnvironment.getApplication()), bridge = { request ->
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
            "send", "edit" -> "true"
            "emojis" -> EMOJIS
            else -> "null"
        }
    })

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
    fun editingDeletingAndReacting() {
        val model = model()
        show(model)
        compose.runOnIdle { model.openChannel("10") }
        compose.waitUntilAtLeastOneExists(hasText("My own words"))
        // Tapping a reaction that is there.
        compose.onNodeWithText("🌿").performClick()
        compose.waitUntil { asked("react").size == 1 }
        assertTrue(asked("react").single().run { !getBoolean("add") && getBoolean("inline") && getString("message") == "7" })
        // Another, from the message's menu and its search.
        compose.onNodeWithText("My own words").performTouchInput { longClick() }
        compose.waitUntilAtLeastOneExists(hasText("Edit"))
        picture("message-menu")
        compose.onNodeWithContentDescription("More Emoji").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Search Emoji"))
        compose.onNodeWithText("Search Emoji").performTextInput("ros")
        compose.waitUntilAtLeastOneExists(hasContentDescription("rose"))
        picture("emoji")
        compose.onNodeWithContentDescription("rose").performClick()
        compose.waitUntil { asked("react").size == 2 }
        assertTrue(asked("react").last().run { getString("emoji") == "🌹" && getBoolean("add") && !getBoolean("inline") })
        // Editing leaves the draft alone.
        compose.runOnIdle { model.edited("a draft") }
        compose.onNodeWithText("My own words").performTouchInput { longClick() }
        compose.waitUntilAtLeastOneExists(hasText("Edit"))
        compose.onNodeWithText("Edit").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Editing Message"))
        picture("editing")
        compose.runOnIdle { model.edited("Better words") }
        compose.onNodeWithContentDescription("Send").performClick()
        compose.waitUntil { asked("edit").size == 1 }
        assertTrue(asked("edit").single().getString("text") == "Better words" && asked("send").isEmpty())
        compose.waitUntilAtLeastOneExists(hasText("a draft"))
        // Deleting asks first.
        compose.onNodeWithText("My own words").performTouchInput { longClick() }
        compose.waitUntilAtLeastOneExists(hasText("Delete"))
        compose.onNodeWithText("Delete").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Delete Message?"))
        assertTrue(asked("delete").isEmpty())
        compose.onNodeWithText("Delete").performClick()
        compose.waitUntil { asked("delete").size == 1 }
    }

    @Test
    fun picturesAreSent() {
        val model = model()
        show(model)
        compose.runOnIdle { model.openChannel("10") }
        compose.waitUntilAtLeastOneExists(hasText("My own words"))
        val png = java.io.ByteArrayOutputStream().also {
            Bitmap.createBitmap(40, 20, Bitmap.Config.ARGB_8888).apply { eraseColor(0xFF40A060.toInt()) }
                .compress(Bitmap.CompressFormat.PNG, 100, it)
        }.toByteArray()
        val (garden, big) = listOf("garden.png", "big.bin").map { "content://picked/$it".toUri() }
        shadowOf(compose.activity.contentResolver).run {
            registerInputStream(garden, png.inputStream())
            registerInputStream(big, ByteArray(3000).inputStream())
        }
        compose.runOnIdle { model.attach(compose.activity, listOf(big, garden)) }
        compose.waitUntilAtLeastOneExists(hasContentDescription("Remove garden.png"), 5000)
        picture("attached")
        compose.onNodeWithContentDescription("Send").performClick()
        compose.waitUntil { asked("send").size == 1 }
        val file = asked("send").single().getJSONArray("files").run { getJSONObject(0).also { assertTrue(length() == 1) } }
        assertTrue(file.getString("name") == "garden.png" && file.getInt("width") == 40 && file.getInt("height") == 20)
        assertTrue(File(file.getString("path")).readBytes().contentEquals(png))
        assertTrue(model.uploads["10"].isNullOrEmpty())
    }

    private companion object {
        const val EMOJIS = """[{"name": "Garden Club", "emojis": [{"key": "bee:5", "name": "bee", "url": "bee"}]},
            {"name": "Nature", "emojis": [{"key": "🌹", "name": "rose"}, {"key": "🌵", "name": "cactus"}]}]"""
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
            {"id": "33", "name": "Kim", "status": "online-mobile"},
            {"id": "34", "name": "Lee"},
            {"id": "31", "name": "Book Club", "people": 4},
            {"id": "32", "name": "Sam", "status": "idle"}]"""
        val CHAT = """{"id": "10", "title": "general", "topic": "Anything about gardens", "canSend": true, "canAttach": true, "canReact": true, "uploadLimit": 2000,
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
            {"id": "6", "key": "6", "name": "Robin", "avatar": "", "millis": 1766390110000, "continued": true, "text": [{"text": "On its way"}], "sent": "sending", "nonce": "2", "mine": true},
            {"id": "7", "key": "7", "name": "Robin", "avatar": "", "millis": 1766390120000, "text": [{"text": "My own words"}], "raw": "My own words", "mine": true, "reactions": [{"text": "🌿", "count": 2, "mine": true}]}]}"""
    }
}
