package io.github.kyleraykbs.kubecord

import android.app.Application
import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Before
import org.junit.Rule
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** A chat with made-up messages and a made-up Rust side, and what it was asked. */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], application = Application::class, qualifiers = "w412dp-h892dp-420dpi")
abstract class ChatBench {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    protected val asked = CopyOnWriteArrayList<JSONObject>()
    protected var chat = chat(MESSAGES)
    /** Answers of a test's own, before the usual ones. */
    protected val answers = HashMap<String, (JSONObject) -> Any?>()
    protected lateinit var model: AppModel

    @Before fun forgetFolders() {
        // It remembers the folders of the test before.
        val known = androidx.core.content.FileProvider::class.java.getDeclaredField("sCache").apply { isAccessible = true }.get(null) as MutableMap<*, *>
        known.clear()
    }

    protected fun make(): AppModel {
        model = AppModel(TokenStore(RuntimeEnvironment.getApplication()), bridge = { text ->
            val request = JSONObject(text)
            asked += request
            answers[request.getString("do")]?.let { return@AppModel it(request).toString() }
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
                "forum" -> """{"title": "questions", "topic": [{"text": "Ask anything about plants"}], "posted": true, "open": 2, "posts": [
                    {"id": "50", "name": "Why are my leaves yellow?", "millis": 1766390000000, "unread": true, "mentions": 1},
                    {"id": "51", "name": "Best soil for cacti", "millis": 1766300000000}]}"""
                "searchHints" -> if (request.getString("text") == "fr") """[{"title": "from:", "detail": "Who sent it", "insert": "from:", "from": 0, "to": 2}]""" else "[]"
                "later" -> {
                    val ask = request.getJSONObject("ask")
                    asked += ask
                    val own = answers[ask.getString("do")]
                    (if (own != null) own(ask) ?: JSONObject.NULL else answer(ask))?.let {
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

    protected fun complete(before: String) = when (before) {
        "Hi @an" -> """{"items": [{"title": "Ann", "detail": "ann.g", "display": "@Ann", "raw": "<@2>", "trail": true, "from": 3, "to": 6},
            {"title": "Anders", "detail": "anders", "display": "@Anders", "raw": "<@4>", "trail": true, "from": 3, "to": 6}]}"""
        "/ro" -> """{"items": [{"title": "/roll", "detail": "Roll some dice", "display": "/roll", "raw": "/roll", "trail": true, "from": 0, "to": 3}]}"""
        else -> "null"
    }

    protected fun answer(ask: JSONObject): Any? = when (ask.getString("do")) {
        "pins" -> JSONArray("[$FOUND]")
        "search" -> JSONObject("""{"total": 1, "next": 25, "found": [$FOUND]}""")
        "gifs" -> JSONArray("""[{"id": "1", "url": "https://example.com/dance", "src": "https://example.com/dance.gif", "preview": "p", "width": 200, "height": 150},
            {"id": "2", "url": "https://example.com/rain", "src": "https://example.com/rain.gif", "preview": "q", "width": 100, "height": 200}]""")
        "favoriteGifs" -> JSONArray("[]")
        else -> null
    }

    protected fun open() {
        make()
        compose.setContent { KubecordTheme { HomeScreen(model) } }
        compose.runOnIdle { model.openChannel("10") }
        compose.waitUntilAtLeastOneExists(hasText("Hello all"), 60000)
    }

    /** What a sheet holds, without the sheet: that is a window of its own. */
    protected fun sheet(content: @Composable () -> Unit) {
        make()
        compose.runOnIdle { model.openChannel("10") }
        compose.waitUntil(60000) { model.channel != null }
        compose.setContent { KubecordTheme { Surface { Column { content() } } } }
        compose.waitForIdle()
    }

    protected fun picture(name: String) {
        compose.waitForIdle()
        val file = File("build/screens/$name.png").apply { parentFile!!.mkdirs() }
        file.outputStream().use {
            // A sheet or a dialog is a window of its own, over the others.
            val view = windows().last()
            val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
            compose.runOnUiThread { view.draw(Canvas(bitmap)) }
            bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)
        }
    }

    protected fun asked(what: String) = asked.filter { it.getString("do") == what }
    protected fun wait(what: String): JSONObject {
        compose.waitUntil(60000) { asked(what).isNotEmpty() }
        return asked(what).last()
    }
    protected val box get() = compose.onNode(hasSetTextAction())

    /** The views of every window up, the one in front last. */
    protected fun windows(): List<View> {
        val global = Class.forName("android.view.WindowManagerGlobal")
        val views = global.getDeclaredField("mViews").apply { isAccessible = true }.get(global.getMethod("getInstance").invoke(null))
        return (views as List<*>).filterIsInstance<View>().filter { it.width > 0 && it.isShown }
    }

    protected companion object {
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
