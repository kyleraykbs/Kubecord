package io.github.kyleraykbs.kubecord

import android.app.Application
import android.graphics.Bitmap
import android.graphics.Canvas
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** What a conversation can do beyond text, from made-up answers. */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], application = Application::class, qualifiers = "w412dp-h892dp-420dpi")
class ChatTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val asked = CopyOnWriteArrayList<JSONObject>()
    private var chat = chat(MESSAGES)
    private lateinit var model: AppModel

    private fun make(): AppModel {
        model = AppModel(TokenStore(RuntimeEnvironment.getApplication()), bridge = { text ->
            val request = JSONObject(text)
            asked += request
            when (request.getString("do")) {
                "session" -> """{"signedIn": true, "ready": true, "connection": "Connected", "name": "Robin"}"""
                "servers" -> """[{"servers": [{"id": "5", "name": "Garden Club"}]}]"""
                "channels" -> """[{"channels": [{"id": "10", "name": "general", "kind": "text", "opens": true},
                    {"id": "15", "name": "questions", "kind": "forum", "opens": true}]}]"""
                "dms" -> "[]"
                "chat" -> chat
                "send", "edit" -> "true"
                "complete" -> complete(request.getString("before"))
                "editText" -> """{"text": "Ask @Ann about it", "tokens": [["@Ann", "<@2>"]]}"""
                "messageCommands" -> """[{"id": "70", "name": "Translate", "app": "Dictionary"}]"""
                "destinations" -> """[{"id": "30", "title": "Ann"}, {"id": "11", "title": "#roses", "place": "Garden Club"}]"""
                "emojis" -> """[{"name": "Frequently Used", "emojis": [{"key": "🌹", "name": "rose"}]},
                    {"name": "Garden Club", "emojis": [{"key": "bee:5", "name": "bee", "url": "bee", "raw": "<:bee:5>"}]}]"""
                "stickers" -> """[{"name": "Garden Club", "stickers": [{"id": "80", "name": "Waving Bee", "tags": "wave", "sticker": {"name": "Waving Bee"}}]}]"""
                "forum" -> """{"title": "questions", "topic": "Ask anything about plants", "posts": [
                    {"id": "50", "name": "Why are my leaves yellow?", "millis": 1766390000000, "unread": true, "mentions": 1},
                    {"id": "51", "name": "Best soil for cacti", "millis": 1766300000000}]}"""
                "searchHints" -> if (request.getString("text") == "fr") """[{"title": "from:", "detail": "Who sent it", "insert": "from:", "from": 0, "to": 2}]""" else "[]"
                "later" -> {
                    val ask = request.getJSONObject("ask")
                    asked += ask
                    answer(ask)?.let {
                        val value = JSONObject().put("type", "answer").put("ticket", request.getLong("ticket"))
                        // The bridge is asked on another thread than events come on.
                        Thread { model.onEvent(value.put("value", it).toString()) }.start()
                    }
                    "null"
                }
                else -> "null"
            }
        })
        model.onEvent("""{"type": "changed", "what": ["session", "servers", "dms"]}""")
        return model
    }

    private fun complete(before: String) = when (before) {
        "Hi @an" -> """{"items": [{"title": "Ann", "detail": "ann.g", "display": "@Ann", "raw": "<@2>", "trail": true, "from": 3, "to": 6},
            {"title": "Anders", "detail": "anders", "display": "@Anders", "raw": "<@4>", "trail": true, "from": 3, "to": 6}]}"""
        "/ro" -> """{"items": [{"title": "/roll", "detail": "Roll some dice", "display": "/roll", "raw": "/roll", "trail": true, "from": 0, "to": 3}]}"""
        else -> "null"
    }

    private fun answer(ask: JSONObject): Any? = when (ask.getString("do")) {
        "pins" -> JSONArray("[$FOUND]")
        "search" -> JSONObject("""{"total": 1, "next": 25, "found": [$FOUND]}""")
        "gifs" -> JSONArray("""[{"id": "1", "url": "https://example.com/dance", "src": "https://example.com/dance.gif", "preview": "p", "width": 200, "height": 150},
            {"id": "2", "url": "https://example.com/rain", "src": "https://example.com/rain.gif", "preview": "q", "width": 100, "height": 200}]""")
        "favoriteGifs" -> JSONArray("[]")
        else -> null
    }

    private fun open() {
        make()
        compose.setContent { KubecordTheme { HomeScreen(model) } }
        compose.runOnIdle { model.openChannel("10") }
        compose.waitUntilAtLeastOneExists(hasText("Hello all"), 5000)
    }

    /** What a sheet holds, without the sheet: that is a window of its own. */
    private fun sheet(content: @Composable () -> Unit) {
        make()
        compose.runOnIdle { model.openChannel("10") }
        compose.waitUntil(5000) { model.channel != null }
        compose.setContent { KubecordTheme { Surface { Column { content() } } } }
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
    private fun wait(what: String): JSONObject {
        compose.waitUntil(5000) { asked(what).isNotEmpty() }
        return asked(what).last()
    }
    private val box get() = compose.onNode(hasSetTextAction())

    @Test
    fun aNameIsCompletedAndSentAsItsId() {
        open()
        box.performTextInput("Hi @an")
        compose.waitUntilAtLeastOneExists(hasText("Anders"), 5000)
        picture("chat-completion")
        compose.onNodeWithText("ann.g").performClick()
        compose.waitUntil { model.writing == "Hi @Ann " }
        compose.onNodeWithContentDescription("Send").performClick()
        val sent = wait("send")
        assertEquals("Hi @Ann", sent.getString("text").trim())
        assertEquals("""[["@Ann","<@2>"]]""", sent.getJSONArray("tokens").toString())
        assertTrue(sent.getBoolean("mention"))
        compose.waitUntil { model.writing.isEmpty() }
        assertTrue("the next message starts afresh", model.talk.tokens["10"].isNullOrEmpty())
    }

    @Test
    fun aCommandIsCompleted() {
        open()
        box.performTextInput("/ro")
        compose.waitUntilAtLeastOneExists(hasText("Roll some dice"), 5000)
        compose.onNodeWithText("Roll some dice").performClick()
        compose.waitUntil { model.writing == "/roll " }
    }

    @Test
    fun editingShowsNamesAndLeavesTheDraft() {
        open()
        box.performTextInput("a draft")
        compose.onNodeWithText("Mine to change").performTouchInput { longClick() }
        compose.waitUntilAtLeastOneExists(hasText("Edit"), 5000)
        compose.onNodeWithText("Edit").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Ask @Ann about it"), 5000)
        compose.onNodeWithContentDescription("Send").performClick()
        assertEquals("""[["@Ann","<@2>"]]""", wait("edit").getJSONArray("tokens").toString())
        compose.waitUntilAtLeastOneExists(hasText("a draft"), 5000)
    }

    @Test
    fun swipingAnswersWithoutAPing() {
        open()
        compose.onNodeWithText("Hello all").performTouchInput { swipe(centerRight, centerRight - Offset(500f, 0f), 300) }
        compose.waitUntilAtLeastOneExists(hasText("Replying to Ann"), 5000)
        compose.onNodeWithText("@ On").performClick()
        box.performTextInput("hi")
        picture("chat-reply")
        compose.onNodeWithContentDescription("Send").performClick()
        wait("send").run { assertTrue(getString("replyTo") == "1" && !getBoolean("mention")) }
        assertTrue("the next reply pings again", model.talk.ping)
    }

    @Test
    fun pollsAndButtonsWork() {
        open()
        picture("chat-parts")
        compose.onNodeWithText("Tulips").performClick()
        compose.onNodeWithText("Vote").performClick()
        wait("vote").run { assertTrue(getString("message") == "2" && getJSONArray("answers").toString() == "[1]") }
        compose.onNodeWithText("Water").performClick()
        wait("useComponent").run { assertTrue(getString("message") == "3" && getString("id") == "water" && getInt("component") == 2) }
    }

    @Test
    fun theMenuPinsForwardsAndRunsCommands() {
        open()
        val menu = {
            compose.onNodeWithText("Hello all").performTouchInput { longClick() }
            compose.waitUntilAtLeastOneExists(hasText("Forward"), 5000)
        }
        menu()
        compose.onNodeWithText("Pin").performClick()
        assertTrue(wait("pin").run { getBoolean("pinned") && getString("message") == "1" })
        menu()
        compose.waitUntilAtLeastOneExists(hasText("Apps"), 5000)
        compose.onNodeWithText("Apps").performClick()
        compose.onNodeWithText("Translate", substring = true).performClick()
        assertTrue(wait("runMessageCommand").run { getString("command") == "70" && getString("message") == "1" })
        menu()
        compose.onNodeWithText("Forward").performClick()
        compose.waitUntilAtLeastOneExists(hasText("#roses"), 5000)
        compose.onNodeWithText("#roses").performClick()
        compose.onAllNodesWithText("Forward").onFirst().performClick()
        assertEquals("""["11"]""", wait("forward").getJSONArray("to").toString())
    }

    @Test
    fun searchFindsAndGoesThere() {
        open()
        compose.onNodeWithContentDescription("Search Messages").performClick()
        val field = compose.onNode(hasSetTextAction() and hasText("Search This Server"))
        field.performTextInput("fr")
        compose.waitUntilAtLeastOneExists(hasText("from:"), 5000)
        picture("search-hints")
        compose.onNodeWithText("Who sent it").performClick()
        compose.onNode(hasSetTextAction() and hasText("from:")).performImeAction()
        assertEquals("from:", wait("search").getString("text"))
        compose.waitUntilAtLeastOneExists(hasText("1 result"), 5000)
        picture("search")
        compose.onNodeWithText("Water them at dawn").performClick()
        assertTrue(wait("jump").run { getString("channel") == "10" && getString("message") == "900" })
        compose.waitUntil { compose.onAllNodesWithText("1 result").fetchSemanticsNodes().isEmpty() }
        assertEquals(1, asked("search").size)
    }

    @Test
    fun theUnreadLineIsWhereReadingStopped() {
        chat = chat(MESSAGES, """"unreadAfter": "1", """)
        open()
        compose.waitUntilAtLeastOneExists(hasText("New"), 5000)
        picture("chat-unread")
    }

    @Test
    fun aForumListsItsPosts() {
        make()
        compose.setContent { KubecordTheme { HomeScreen(model) } }
        compose.runOnIdle { model.showServer(Server("5", "Garden Club")) }
        compose.waitUntilAtLeastOneExists(hasText("questions"), 5000)
        compose.onNodeWithText("questions").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Best soil for cacti"), 5000)
        picture("forum")
        assertTrue("a forum is no channel to open", asked("openChannel").isEmpty())
        compose.onNodeWithText("Best soil for cacti").performClick()
        assertEquals("51", wait("openChannel").getString("channel"))
    }

    @Test
    fun aRequestIsAnsweredInPlaceOfWriting() {
        chat = chat(MESSAGES, """"request": true, "private": true, """)
        open()
        picture("chat-request")
        compose.onNodeWithText("Accept").performClick()
        assertTrue(wait("answerRequest").getBoolean("accept"))
        compose.onNodeWithText("Ignore").assertIsNotEnabled()
    }

    @Test
    fun slowmodeHoldsSending() {
        chat = chat(MESSAGES, """"slowmode": 60, "slowUntil": ${System.currentTimeMillis() + 60_000}, """)
        open()
        box.performTextInput("too soon")
        compose.waitUntilAtLeastOneExists(hasText("Slowmode", substring = true), 5000)
        picture("chat-slowmode")
        assertTrue(compose.onAllNodesWithContentDescription("Send").fetchSemanticsNodes().isEmpty())
    }

    @Test
    fun gifsAreFoundStarredAndSent() {
        var closed = 0
        sheet { Pickers(model, 1, { closed++ }) {} }
        compose.waitUntilAtLeastOneExists(hasContentDescription("Add to Favorites"), 5000)
        picture("gifs")
        compose.onAllNodesWithContentDescription("Add to Favorites").onFirst().performClick()
        assertTrue(wait("favoriteGif").run { getBoolean("favorite") && getJSONObject("gif").getString("id") == "1" })
        compose.waitUntilAtLeastOneExists(hasContentDescription("Remove from Favorites"), 5000)
        assertTrue("a star sends nothing", asked("sendGif").isEmpty())
        compose.onAllNodesWithContentDescription("GIF").onFirst().performClick()
        assertEquals("10", wait("sendGif").getString("channel"))
        assertEquals(1, closed)
    }

    @Test
    fun aStickerIsSent() {
        sheet { Pickers(model, 2, {}) {} }
        compose.waitUntilAtLeastOneExists(hasText("Waving Bee"), 5000)
        picture("stickers")
        compose.onNodeWithText("Waving Bee").performClick()
        assertEquals("80", wait("sendSticker").getString("sticker"))
    }

    @Test
    fun pinsAreListed() {
        sheet { Pins(model) {} }
        compose.waitUntilAtLeastOneExists(hasText("Water them at dawn"), 5000)
        picture("pins")
        compose.onNodeWithText("Water them at dawn").performClick()
        assertEquals("900", wait("jump").getString("message"))
    }

    @Test
    fun aPollIsMade() {
        sheet { NewPoll(model) {} }
        compose.onNodeWithText("Post Poll").assertIsNotEnabled()
        compose.onNodeWithText("Question").performTextInput("When do we plant?")
        compose.onNodeWithText("Answer 1").performTextInput("Saturday")
        compose.onNodeWithText("3 Days").performClick()
        picture("poll-new")
        compose.onNodeWithText("Post Poll").performClick()
        wait("createPoll").run {
            assertEquals("When do we plant?", getString("question"))
            assertEquals(72, getInt("hours"))
            assertEquals(1, getJSONArray("answers").length())
        }
    }

    @Test
    fun anAppsFormIsFilledIn() {
        val form = json.decodeFromString(AppForm.serializer(), """{"title": "New Plant", "app": "Garden Bot", "text": "Tell us about it.", "fields": [
            {"kind": "text", "label": "Name", "required": true, "field": 0, "placeholder": "A plant", "min": 2, "max": 40},
            {"kind": "select", "label": "Place", "field": 1, "placeholder": "Choose one", "min": 0, "max": 1, "choices": [{"label": "Shade", "value": "s"}]},
            {"kind": "files", "label": "A Photo", "field": 2, "max": 1}]}""")
        sheet { Form(model, form) }
        compose.onNodeWithText("Submit").assertIsNotEnabled()
        compose.onNodeWithText("A plant").performTextInput("Fern")
        picture("app-form")
        compose.onNodeWithText("Submit").performClick()
        val fields = wait("submitForm").getJSONArray("fields")
        assertEquals(3, fields.length())
        assertEquals("Fern", fields.getJSONObject(0).getString("text"))
    }

    private companion object {
        const val FOUND = """{"channel": "10", "place": "#general", "message": {"id": "900", "key": "900", "name": "Ann", "avatar": "", "millis": 1766300000000,
            "text": [{"text": "Water them at dawn"}]}}"""
        const val MESSAGES = """
            {"id": "1", "key": "1", "name": "Ann", "avatar": "", "millis": 1766390000000, "text": [{"text": "Hello all"}]},
            {"id": "2", "key": "2", "name": "Sam", "avatar": "", "millis": 1766390060000, "poll": {"question": "What do we plant?", "hint": "Select one answer",
                "answers": [{"id": 1, "text": "Tulips", "emoji": {"text": "🌷"}, "votes": "2 votes", "percent": 67}, {"id": 2, "text": "Roses", "votes": "1 vote", "percent": 33}],
                "votes": "3 votes", "left": "5 hours left"}},
            {"id": "3", "key": "3", "name": "Garden Bot", "bot": true, "avatar": "", "millis": 1766390120000, "parts": [
                {"kind": "container", "color": 5763719, "parts": [
                    {"kind": "text", "text": [{"text": "The ferns are dry."}]}, {"kind": "separator", "line": true},
                    {"kind": "row", "parts": [{"kind": "button", "label": "Water", "style": "success", "id": "water", "component": 2},
                        {"kind": "button", "label": "Later", "style": "secondary", "id": "later", "component": 2}]},
                    {"kind": "row", "parts": [{"kind": "select", "label": "Choose a plant", "id": "plant", "component": 3, "choices": [{"label": "Fern", "value": "f"}]}]}]}]},
            {"id": "4", "key": "4", "name": "Robin", "avatar": "", "millis": 1766390180000, "mine": true, "raw": "Ask <@2>", "forwarded": false,
                "text": [{"text": "Mine to change"}]}"""

        fun chat(messages: String, more: String = "") = """{"id": "10", "title": "general", "server": "5", "canSend": true, "canAttach": true, "canReact": true,
            "canPin": true, "canPoll": true, "uploadLimit": 2000, $more"loaded": true, "reachedTop": true, "messages": [$messages]}"""
    }
}
