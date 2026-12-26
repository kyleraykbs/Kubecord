package io.github.kyleraykbs.kubecord

import android.app.Application
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Surface
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isOn
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.serialization.json.JsonObject
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Running a server: the pages are what the Rust side sends (`admin_tests.rs`). */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], application = Application::class, qualifiers = "w412dp-h892dp-420dpi")
class AdminScreensTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val pages = JSONObject(javaClass.getResource("/admin.json")!!.readText())
    private val asked = CopyOnWriteArrayList<JSONObject>()
    private var done = "true"

    private val answers = mutableMapOf(
        "session" to """{"signedIn": true, "account": "main", "ready": true, "connection": "Connected", "name": "Robin", "id": "1", "username": "robin.b", "status": "online"}""",
        "servers" to """[{"servers": [{"id": "5", "name": "Garden"}]}, {"servers": [{"id": "6", "name": "Pond"}]},
            {"folder": "99", "name": "Work", "color": 3447003, "servers": [{"id": "7", "name": "Office"}, {"id": "8", "name": "Lab"}]}]""",
        "dms" to """[{"id": "10", "name": "Ann", "pinned": true}, {"id": "11", "name": "Book Club", "people": 3, "pinned": true}, {"id": "12", "name": "sam"}]""",
        "channels" to """[{"channels": [{"id": "20", "name": "general", "kind": "text", "opens": true}, {"id": "33", "name": "secret", "kind": "text", "opens": true, "hidden": true}]}]""",
        "serverMenu" to """{"id": "5", "name": "Garden", "canInvite": true, "owner": true, "settings": true, "channels": true, "me": "1"}""",
        "channelMenu" to """{"id": "20", "name": "general", "canInvite": true, "server": "5", "manage": true, "roles": true, "me": "1"}""",
    )

    private val model by lazy {
        AppModel(TokenStore(RuntimeEnvironment.getApplication()), bridge = { request ->
            val told = JSONObject(request)
            asked += told
            when (val what = told.getString("do")) {
                "admin" -> pages.optJSONObject(told.getJSONObject("place").getString("at"))?.toString() ?: "null"
                "adminDo" -> done
                else -> answers[what] ?: "null"
            }
        })
    }

    @After
    fun forget() {
        Prefs.hiddenChannels = false
    }

    private fun changed(vararg what: String) =
        model.onEvent("""{"type": "changed", "what": [${what.joinToString { "\"$it\"" }}]}""")

    private fun home() {
        changed("session", "servers", "dms", "people")
        compose.setContent { KubecordTheme { HomeScreen(model) } }
        compose.waitUntilAtLeastOneExists(hasText("Ann"))
    }

    private fun open(vararg places: JsonObject) {
        home()
        compose.runOnIdle { for (place in places) model.people.open(Page.Admin(place)) }
    }

    /** Drawn without the sheet: that is another window. */
    private fun sheet(place: JsonObject) {
        compose.setContent {
            KubecordTheme {
                Surface(Modifier.fillMaxSize()) { Column(Modifier.verticalScroll(rememberScrollState())) { AdminSheet(model, place) } }
            }
        }
        compose.runOnIdle { model.people.show(Sheet.Admin(place)) }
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

    private fun wait(what: String): JSONObject {
        compose.waitUntil(what) { asked.any { it.getString("do") == what } }
        return asked.last { it.getString("do") == what }
    }

    private fun there(text: String) = compose.waitUntilAtLeastOneExists(hasText(text))

    private fun none(what: String) = asked.none { it.getString("do") == what }

    @Test
    fun everyPageDraws() {
        home()
        for (at in pages.keys()) {
            val title = pages.getJSONObject(at).getString("title")
            compose.runOnIdle { model.people.open(Page.Admin(place(at, "server" to "5"))) }
            there(title)
            compose.waitForIdle()
            picture("admin-$at")
            compose.runOnIdle { model.people.back() }
        }
    }

    @Test
    fun aRoleIsEdited() {
        open(place("server", "server" to "5"))
        there("Roles")
        compose.onNodeWithText("Roles").performClick()
        there("Gardeners")
        compose.onNodeWithText("Gardeners").performClick()
        there("Display Separately")
        compose.onNodeWithText("Display Separately").performClick()
        val set = wait("adminDo")
        assertEquals("role hoist false", "${set.getJSONObject("place").getString("at")} ${set.getString("id")} ${set.getBoolean("value")}")
        compose.onNodeWithContentDescription("#3498db").performClick()
        compose.waitUntil { asked.last { it.getString("do") == "adminDo" }.getString("id") == "color" }
        // Deleted elsewhere: its screen goes, the list stays.
        model.onEvent("""{"type": "adminGone", "place": {"at": "role", "server": "5", "role": "50"}}""")
        compose.waitUntil { model.people.pages.size == 2 }
        model.onEvent("""{"type": "adminGo", "place": {"at": "role", "server": "5", "role": "52"}}""")
        compose.waitUntil { model.people.pages.size == 3 }
    }

    @Test
    fun aRefusedSwitchGoesBack() {
        val role = place("role", "server" to "5", "role" to "50")
        open(role)
        there("Display Separately")
        val on = { compose.onAllNodes(isOn()).fetchSemanticsNodes().size }
        val before = on()
        compose.onNodeWithText("Display Separately").performClick()
        wait("adminDo")
        compose.waitUntil { on() == before - 1 }
        // Still on, as Discord has it.
        pages.getJSONObject("role").put("drawn", 2)
        changed("admin")
        compose.waitUntil { on() == before }
    }

    @Test
    fun banningIsAForm() {
        sheet(place("ban", "server" to "5", "user" to "2"))
        there("Ban Annie")
        compose.onNodeWithText("Reason for Ban").performTextInput("spam")
        assertTrue("nothing before the button", none("adminDo"))
        done = "false"
        compose.onNodeWithText("Ban").performClick()
        val value = wait("adminDo").getJSONObject("value")
        assertEquals("""{"history":0,"reason":"spam"}""", value.toString())
        compose.waitForIdle()
        assertTrue("it stays when it could not be sent", model.people.sheet != null)
        done = "true"
        compose.onNodeWithText("Ban").performClick()
        compose.waitUntil { model.people.sheet == null }
    }

    @Test
    fun deletingAServerWantsItsName() {
        sheet(place("deleteServer", "server" to "5"))
        there("Delete Server")
        compose.onNodeWithText("Delete Server").assertIsNotEnabled()
        compose.onNode(hasSetTextAction()).performTextInput("garden")
        compose.onNodeWithText("Delete Server").assertIsNotEnabled()
        compose.onNode(hasSetTextAction()).performTextInput("x")
        compose.onNodeWithText("Delete Server").performClick()
        compose.waitForIdle()
        assertTrue(none("adminDo"))
    }

    @Test
    fun deletingAnEmojiAsksFirst() {
        open(place("emoji", "server" to "5"))
        there(":bee:")
        compose.onNodeWithContentDescription("More for :bee:").performClick()
        there("Rename")
        compose.onNodeWithText("Delete").performClick()
        there("Delete Emoji?")
        assertTrue(none("adminDo"))
        compose.onNodeWithText("Delete").performClick()
        assertEquals("delete:70", wait("adminDo").getString("id"))
    }

    @Test
    fun aTwoFactorQuestion() {
        home()
        model.onEvent("""{"type": "mfa", "text": "Discord wants your two-factor code to delete this server.", "methods": [{"id": "totp", "name": "Authenticator App"}]}""")
        there("Confirm It's You")
        compose.onNode(hasSetTextAction()).performTextInput("123456")
        compose.onNodeWithText("Confirm").performClick()
        val told = wait("mfa")
        assertEquals("totp 123456", told.getString("method") + " " + told.getString("code"))
        compose.waitUntil { model.people.mfa == null }
    }

    @Test
    fun serversAreDraggedIntoFoldersAndHeldForTheirMenu() {
        home()
        answers["moveServer"] = "\"77\""
        compose.onNodeWithContentDescription("Work, folder, closed").assertExists()
        // The middle of Pond, from Garden, a row (56 dp) below.
        compose.onNodeWithContentDescription("Garden").performTouchInput {
            down(center)
            advanceEventTime(700)
            moveBy(Offset(0f, 28.dp.toPx()))
            moveBy(Offset(12.dp.toPx(), 16.dp.toPx()))
        }
        picture("rail-dragged")
        compose.onNodeWithContentDescription("Garden").performTouchInput { up() }
        val moved = wait("moveServer")
        assertEquals("""{"server":"5"} {"server":"6"}""", "${moved.getJSONObject("dragged")} ${moved.getJSONObject("target")}")
        assertTrue("in the middle: ${moved.getDouble("fraction")}", moved.getDouble("fraction") in 0.25..0.75)
        compose.waitForIdle()
        assertTrue("dragging is not tapping", none("openServer") && model.people.sheet == null)

        compose.onNodeWithContentDescription("Pond").performTouchInput { longClick() }
        compose.waitUntil { model.people.sheet == Sheet.OfServer("6") }
        assertTrue("holding is not tapping", none("openServer"))
        compose.runOnIdle { model.people.closeSheet() }
        compose.onNodeWithContentDescription("Work, folder, closed").performTouchInput { longClick() }
        compose.waitUntil { model.people.sheet == Sheet.Admin(place("folder", "folder" to "99")) }
    }

    @Test
    fun pinnedDmsAreDraggedAndOthersAreNot() {
        home()
        compose.onNodeWithText("Ann").performTouchInput {
            down(center)
            advanceEventTime(700)
            moveBy(Offset(0f, 40.dp.toPx()))
            moveBy(Offset(0f, 30.dp.toPx()))
            up()
        }
        val moved = wait("movePin")
        assertEquals("10 11 true", "${moved.getString("channel")} ${moved.getString("target")} ${moved.getBoolean("after")}")
        compose.onNodeWithText("sam").performTouchInput {
            down(center)
            advanceEventTime(700)
            moveBy(Offset(0f, -70.dp.toPx()))
            up()
        }
        compose.waitForIdle()
        assertEquals(1, asked.count { it.getString("do") == "movePin" })
        assertTrue(none("openChannel"))
    }

    @Test
    fun channelsAreDraggedIntoOrder() {
        open(place("order", "server" to "5"))
        there("Beds")
        compose.onNodeWithText("roses", substring = true).performTouchInput {
            down(center)
            advanceEventTime(700)
            moveBy(Offset(0f, -30.dp.toPx()))
            moveBy(Offset(0f, -20.dp.toPx()))
            up()
        }
        val moved = wait("moveChannel")
        assertEquals("5 channel:31", moved.getString("server") + " " + moved.getString("dragged"))
    }

    @Test
    fun hiddenChannelsAreLockedAndNeverOpened() {
        home()
        compose.onNodeWithContentDescription("Garden").performClick()
        there("secret")
        picture("channels-hidden")
        compose.onNodeWithText("secret").performClick()
        compose.waitUntil { model.people.pages.isNotEmpty() || asked.any { it.optJSONObject("place")?.optString("at") == "hidden" } }
        assertTrue(none("openChannel"))
        compose.runOnIdle { model.people.showHidden(true) }
        assertEquals(true, wait("showHidden").getBoolean("on"))
        assertTrue(Prefs.hiddenChannels)
    }

    @Test
    fun aStillEmojiBecomesASquare() {
        val wide = Bitmap.createBitmap(200, 100, Bitmap.Config.ARGB_8888).apply { eraseColor(Color.RED) }
        val made = fitted(wide)
        assertEquals("128 128", "${made.width} ${made.height}")
        assertEquals(Color.RED, made.getPixel(64, 64))
        assertEquals("clear above it", 0, made.getPixel(64, 10))
    }
}
