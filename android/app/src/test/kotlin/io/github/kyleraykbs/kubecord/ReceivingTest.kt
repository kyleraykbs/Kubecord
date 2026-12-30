package io.github.kyleraykbs.kubecord

import android.app.Application
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.net.Uri
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.size
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
import androidx.compose.ui.unit.dp
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.util.concurrent.CopyOnWriteArrayList
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** What other apps share to this one, a profile that stays where it is, and
 * icons with nothing behind them. */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], application = Application::class, qualifiers = "w412dp-h892dp-420dpi")
class ReceivingTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val asked = CopyOnWriteArrayList<JSONObject>()
    private var mayAttach = true
    private val model by lazy {
        AppModel(TokenStore(RuntimeEnvironment.getApplication()), bridge = { request ->
            val request = JSONObject(request)
            asked += request
            when (request.getString("do")) {
                "destinations" -> """[{"id": "30", "title": "Ann"}, {"id": "11", "title": "#roses", "place": "Garden Club"}]"""
                "chat" -> """{"id": "${request.getString("channel")}", "title": "roses", "canAttach": $mayAttach, "uploadLimit": 1000}"""
                "profile" -> """{"id": "2", "username": "ann", "globalName": "Ann", "global": {"name": "Ann", "avatar": "", "full": "", "color": 3066993, "bio": [{"text": "Roses"}]},
                    "status": "offline", "created": 1500000000000, "friends": [], "servers": []}"""
                else -> "null"
            }
        })
    }

    private val own = "io.github.kyleraykbs.kubecord"
    private fun share(vararg files: String, text: String? = null) = Intent(if (files.size > 1) Intent.ACTION_SEND_MULTIPLE else Intent.ACTION_SEND).apply {
        type = "*/*"
        if (files.size > 1) putParcelableArrayListExtra(Intent.EXTRA_STREAM, ArrayList(files.map(Uri::parse)))
        else files.firstOrNull()?.let { putExtra(Intent.EXTRA_STREAM, Uri.parse(it)) }
        text?.let { putExtra(Intent.EXTRA_TEXT, it) }
    }

    @Test
    fun onlyWhatAnotherAppHandsOutIsTaken() {
        assertEquals(2, share("content://media/1", "content://media/2").received(own)!!.files.size)
        assertEquals("a link", share(text = " a link ").received(own)!!.text)
        assertNull("a bare path", share("file:///data/data/$own/files/accounts").received(own))
        assertNull("this app's own files", share("content://$own.files/uploads/1").received(own))
        assertNull("nor by another name", share("content://0@$own.files/uploads/1").received(own))
        assertNull(share().received(own))
        assertNull(Intent(Intent.ACTION_MAIN).received(own))
    }

    @Test
    fun aSharedFileWaitsInTheMessageBox() {
        val file = Uri.parse("content://picked/7")
        shadowOf(RuntimeEnvironment.getApplication().contentResolver).registerInputStreamSupplier(file) { ByteArrayInputStream(ByteArray(10)) }
        compose.setContent { KubecordTheme { model.received?.let { ReceivedPlaces(model, it) } } }
        compose.runOnIdle { model.receive(Received(listOf(file), "look")) }
        compose.waitUntilAtLeastOneExists(hasText("#roses"))
        compose.onNodeWithText("Share 1 File To").assertExists()
        mayAttach = false
        compose.onNodeWithText("#roses").performClick()
        compose.waitUntil { asked.any { it.getString("do") == "chat" } }
        compose.waitForIdle()
        assertTrue("where files may not go it asks on", model.received != null && model.uploads["11"].isNullOrEmpty())
        mayAttach = true
        compose.onNodeWithText("#roses").performClick()
        compose.waitUntil(10000) {
            compose.waitForIdle()
            model.uploads["11"].orEmpty().size == 1
        }
        assertEquals("look", model.drafts["11"])
        assertNull(model.received)
        assertTrue("nothing is sent by itself", asked.none { it.getString("do") == "send" })
    }

    /** One lower than the screen has nowhere to scroll: flung, it stays. */
    @Test
    fun aShortProfileStaysWhereItIs() {
        compose.setContent { KubecordTheme { ProfileSheet(model) {} } }
        compose.runOnIdle { model.people.openProfile("2", null) }
        compose.waitUntilAtLeastOneExists(hasText("Member Since"))
        compose.waitForIdle()
        fun at() = compose.onNodeWithText("Member Since").fetchSemanticsNode().positionInWindow.y
        val rest = at()
        for (down in listOf(0f, 60f)) {
            compose.mainClock.autoAdvance = false
            compose.onNodeWithText("Member Since").performTouchInput {
                if (down > 0) swipe(center, center.copy(y = center.y + down), 60)
                swipe(center, center.copy(y = center.y - 700f), 60)
            }
            var highest = rest
            repeat(90) {
                compose.mainClock.advanceTimeByFrame()
                highest = minOf(highest, at())
            }
            println("profile: rests at $rest, went to $highest")
            assertTrue("flung from $rest to $highest", highest >= rest - 2)
            compose.mainClock.autoAdvance = true
            compose.waitForIdle()
            assertEquals(rest, at(), 1f)
        }
    }

    /** The icon is blue on its left, and nothing on its right. */
    @Test
    fun nothingIsBehindAnIcon() {
        val icon = Bitmap.createBitmap(80, 80, Bitmap.Config.ARGB_8888)
        for (x in 0 until 20) for (y in 0 until 80) icon.setPixel(x, y, Color.BLUE)
        Media.source = { ByteArrayOutputStream().also { icon.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray() }
        compose.setContent { KubecordTheme { Face("https://x/see-through", "WWW", Modifier.size(100.dp), 40) } }
        compose.waitUntil(8000) { Media.ready("https://x/see-through") != null }
        compose.mainClock.advanceTimeBy(1000)
        compose.waitForIdle()
        val view = compose.activity.window.decorView
        val drawn = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        compose.runOnUiThread { view.draw(Canvas(drawn)) }
        val side = (100 * view.resources.displayMetrics.density).toInt()
        val behind = (side / 3 until side).flatMap { x -> (0 until side step 3).map { y -> drawn.getPixel(x, y) } }.toSet()
        assertEquals("the letters show through", 1, behind.size)
    }
}
