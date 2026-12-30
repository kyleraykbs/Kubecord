package io.github.kyleraykbs.kubecord

import android.app.Application
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Shader
import android.graphics.Typeface
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Finding favourite GIFs by what they say; what reads them is made up, as
 * the app's Tesseract only runs on a phone. */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], application = Application::class, qualifiers = "w412dp-h892dp-420dpi")
class CaptionTest : ChatBench() {
    private val names = listOf("kitten", "office", "rain", "bees")
    private val known = CopyOnWriteArrayList<String>()
    private val seen = CopyOnWriteArrayList<Triple<ByteArray, Int, Int>>()
    private var closed = 0
    private val font by lazy {
        File.createTempFile("caption", ".ttf").apply {
            deleteOnExit()
            CaptionTest::class.java.getResourceAsStream("/fonts/DroidSans-Bold.ttf")!!.use { from -> outputStream().use(from::copyTo) }
        }
    }

    /** White letters with a black edge over a busy picture. */
    private fun meme(name: String, text: String): ByteArray {
        val bitmap = Bitmap.createBitmap(480, 360, Bitmap.Config.ARGB_8888)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG)
        val canvas = Canvas(bitmap)
        val hue = names.indexOf(name) * 90f
        fun shade(turn: Float, light: Float) = Color.HSVToColor(floatArrayOf((hue + turn) % 360, 0.7f, light))
        paint.shader = LinearGradient(0f, 0f, 480f, 360f, shade(0f, 0.8f), shade(60f, 0.4f), Shader.TileMode.CLAMP)
        canvas.drawPaint(paint)
        paint.shader = null
        for (spot in 0..60) {
            paint.color = shade(spot * 7f, 0.3f + spot % 7 / 10f)
            canvas.drawCircle(spot * 83f % 480, spot * 47f % 360, 14f, paint)
        }
        paint.typeface = Typeface.createFromFile(font)
        paint.textSize = 46f
        paint.textAlign = Paint.Align.CENTER
        paint.style = Paint.Style.STROKE
        paint.strokeWidth = 7f
        paint.color = Color.BLACK
        canvas.drawText(text, 240f, 330f, paint)
        paint.style = Paint.Style.FILL
        paint.color = Color.WHITE
        canvas.drawText(text, 240f, 330f, paint)
        return ByteArrayOutputStream().also { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
    }

    private fun gif(name: String) =
        JSONObject("""{"url": "https://example.com/$name", "src": "https://example.com/$name.png", "preview": "https://example.com/$name.png", "width": 480, "height": 360}""")

    private fun shown(name: String) = Media.ready("https://example.com/$name.png") != null

    @Before fun favorites() {
        Prefs.load(RuntimeEnvironment.getApplication())
        Prefs.captionsPaused = false
        Media.cacheIn(RuntimeEnvironment.getApplication().cacheDir.resolve("captions").apply { mkdirs() })
        Media.source = { url -> url.substringAfterLast('/').removeSuffix(".png").let { meme(it, if (it == "office") "FINALLY FRIDAY" else it.uppercase()) } }
        Captions.reader = {
            object : Reader {
                override fun read(grey: ByteArray, width: Int, height: Int): String {
                    seen += Triple(grey, width, height)
                    return "read"
                }
                override fun close() = Unit
            }
        }
        answers["favoriteGifs"] = { JSONArray(names.map(::gif)) }
        answers["unreadGif"] = {
            val left = names.filter { it !in known }
            JSONObject().put("gif", left.firstOrNull()?.let(::gif) ?: JSONObject.NULL).put("left", left.size).put("all", names.size)
        }
        answers["gifRead"] = {
            known += it.getJSONObject("gif").getString("url").substringAfterLast('/')
            "null"
        }
        answers["searchFavorites"] = { if (it.getString("query") == "friday" && "office" in known) JSONArray(listOf(gif("office"))) else JSONArray() }
        answers["gifWords"] = { "\"at work\"" }
    }

    @After fun back() {
        Prefs.captionsPaused = false
    }

    private fun favorites(ready: () -> Boolean) {
        sheet { Pickers(model, 1, { closed++ }) {} }
        compose.onNodeWithText("Favorites").performClick()
        compose.waitUntil(15_000) { ready() }
    }

    @Test
    fun aFavoriteIsFoundByWhatItSays() {
        favorites { known.size == names.size }
        assertEquals("each once, one after another", names, known.toList())
        assertEquals("the white alone, and as it is", 2 * names.size, seen.size)
        assertTrue(seen.all { it.second == 1000 && it.third == 750 && it.first.size == 750_000 })
        // For a look, and for Tesseract on a PC to read.
        seen.forEachIndexed { index, (grey, width, height) ->
            File("build/captions/$index.pgm").apply { parentFile!!.mkdirs() }.outputStream().use {
                it.write("P5\n$width $height\n255\n".toByteArray())
                it.write(grey)
            }
        }
        compose.onNode(hasSetTextAction()).performTextInput("friday")
        compose.waitUntil(60000) { compose.onAllNodesWithContentDescription("GIF").fetchSemanticsNodes().size == 1 }
        compose.waitUntil(8000) { shown("office") }
        picture("gif-captions-found")
        compose.onNodeWithContentDescription("GIF").performClick()
        val sent = wait("sendGif")
        assertEquals("friday https://example.com/office", sent.getString("query") + " " + sent.getJSONObject("gif").getString("url"))
        assertTrue(sent.getBoolean("favorite"))
    }

    @Test
    fun readingIsPausedAndAFavoriteGetsWordsOfYourOwn() {
        Prefs.captionsPaused = true
        favorites { Captions.left == 4 to 4 }
        compose.waitUntilAtLeastOneExists(hasText("Paused: 0 of 4"), 60000)
        compose.waitUntil(8000) { names.all(::shown) }
        assertTrue(known.isEmpty() && seen.isEmpty())
        picture("gif-captions")
        compose.onAllNodesWithContentDescription("GIF").onFirst().performTouchInput { longClick() }
        compose.waitUntilAtLeastOneExists(hasText("at work"), 60000)
        compose.onNodeWithText("at work").performTextInput("me ")
        picture("gif-words")
        compose.onNodeWithText("Save").performClick()
        assertTrue(wait("nameGif").getString("words").let { "me" in it && "at work" in it })
        compose.waitUntil(60000) { compose.onAllNodesWithText("Save").fetchSemanticsNodes().isEmpty() }
        compose.onNodeWithContentDescription("Resume Reading Captions").performClick()
        compose.waitUntil(60000) { !Prefs.captionsPaused }
        compose.waitUntil(15_000) {
            compose.waitForIdle()
            known.size == names.size
        }
        compose.waitUntil(60000) { compose.onAllNodesWithContentDescription("Pause Reading Captions").fetchSemanticsNodes().isEmpty() }
        assertEquals(0, closed)
    }
}
