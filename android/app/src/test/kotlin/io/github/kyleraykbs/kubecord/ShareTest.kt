package io.github.kyleraykbs.kubecord

import android.content.ClipboardManager
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.os.Looper
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasStateDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import java.io.ByteArrayOutputStream
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.robolectric.Shadows.shadowOf
import org.robolectric.shadows.ShadowLooper

/** Choosing messages and sharing them, with a made-up Rust side. */
class ShareTest : ChatBench() {
    private val context get() = compose.activity

    private fun row(id: Int, text: String = "Message $id", more: String = "") =
        """{"id": "$id", "key": "$id", "name": "${if (id % 2 == 0) "Ann" else "Sam"}", "avatar": "", "millis": ${1766390000000 + id * 60_000L}, "text": [{"text": "$text"}]$more}"""

    /** kc-app's rules, as far as these tests go. */
    private fun choose(request: JSONObject): Any {
        val chosen = json.decodeFromString(Chosen.serializer(), request.getJSONObject("selection").toString())
        val act = request.getJSONObject("act")
        val next = if (act.has("range")) act.getJSONArray("range").let {
            chosen.copy(anchor = null, hover = null, range = Chosen.between(it.getString(0), it.getString(1)))
        } else {
            val id = act.getString("tap")
            fun List<String>.toggled() = if (id in this) this - id else this + id
            val ends = chosen.range
            when {
                ends == null && chosen.anchor == null -> chosen.copy(anchor = id)
                ends == null -> chosen.copy(anchor = null, range = Chosen.between(chosen.anchor!!, id))
                id.toInt() in ends[0].toInt()..ends[1].toInt() -> chosen.copy(excluded = chosen.excluded.toggled())
                else -> chosen.copy(included = chosen.included.toggled())
            }
        }
        return JSONObject(json.encodeToString(Chosen.serializer(), next))
    }

    private val canvas = android.graphics.Canvas(Bitmap.createBitmap(100, 100, Bitmap.Config.ARGB_8888))
    private var lines = listOf<String>()

    @Before fun rust() {
        // It remembers the folders of the test before.
        val known = androidx.core.content.FileProvider::class.java.getDeclaredField("sCache").apply { isAccessible = true }.get(null) as MutableMap<*, *>
        known.clear()
        answers["choose"] = ::choose
        answers["gatherShare"] = { JSONObject().put("count", lines.size).put("name", "general-2026-05-06") }
        answers["shareRows"] = { JSONArray("[${lines.drop(it.getInt("from")).take(10).joinToString()}]") }
        chat = chat((1..6).joinToString { row(it, if (it == 1) "Hello all" else "Message $it") })
    }

    private fun start() {
        open()
        compose.onNodeWithContentDescription("More").performClick()
        compose.onNodeWithText("Share Messages").performClick()
        compose.waitForIdle()
    }

    private fun tap(id: Int) {
        message(id).performClick()
        until { true }
    }

    private fun message(id: Int) = compose.onNodeWithContentDescription("${if (id % 2 == 0) "Ann" else "Sam"}: ${if (id == 1) "Hello all" else "Message $id"}")

    private fun until(what: String = "", ready: () -> Boolean) {
        val end = System.currentTimeMillis() + 20_000
        while (true) {
            compose.waitForIdle()
            shadowOf(Looper.getMainLooper()).idle()
            // A phone draws its window all the time; here nothing does.
            if (model.sharing.drawing != null) compose.runOnUiThread { compose.activity.window.decorView.draw(canvas) }
            if (ready()) return
            check(System.currentTimeMillis() < end) { "waited too long: $what" }
            compose.mainClock.advanceTimeByFrame()
            Thread.sleep(5)
        }
    }

    private fun mark(id: Int, mark: Chosen.Mark) = until("$id is $mark") { model.sharing.chosen.mark("$id") == mark }

    @Test fun `a range is tapped, changed and left`() {
        start()
        compose.onNodeWithText("Tap the first message").assertIsDisplayed()
        tap(2)
        until { model.sharing.chosen.anchor == "2" }
        compose.onNodeWithText("Tap the last message").assertIsDisplayed()
        tap(4)
        until { model.sharing.chosen.range == listOf("2", "4") }
        compose.onNodeWithText("3 messages").assertIsDisplayed()
        tap(3)
        mark(3, Chosen.Mark.Redacted)
        compose.onNodeWithText("Redacted").assertIsDisplayed()
        tap(6)
        mark(6, Chosen.Mark.In)
        compose.onNodeWithText("3 messages, 1 redacted").assertIsDisplayed()
        compose.onAllNodes(hasStateDescription("Shared")).assertCountEquals(3)
        picture("share-mode")
        tap(3)
        mark(3, Chosen.Mark.In)
        tap(3)
        mark(3, Chosen.Mark.Redacted)

        // Holding, and dragging sideways, do nothing meanwhile.
        message(4).performTouchInput { longClick() }
        message(5).performTouchInput {
            down(center)
            repeat(8) { moveBy(Offset(-60f, 0f)) }
            up()
        }
        compose.waitForIdle()
        assertNull(model.replies["10"])
        compose.onAllNodesWithText("Copy Text").assertCountEquals(0)

        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
        compose.waitForIdle()
        assertNull(model.sharing.channel)
        assertTrue(model.chatShown)
        box.assertIsDisplayed()
    }

    @Test fun `the ends are dragged or tapped to another message`() {
        start()
        tap(3)
        tap(4)
        until { model.sharing.chosen.range == listOf("3", "4") }
        fun drag(from: String, to: Int) {
            // Over the list, not on the handle: it is only drawn.
            val handle = compose.onNodeWithContentDescription(from).fetchSemanticsNode().boundsInRoot
            val target = message(to).fetchSemanticsNode().boundsInRoot
            compose.onNodeWithContentDescription(from).performTouchInput {
                down(center)
                repeat(10) { moveBy(Offset(0f, (target.center.y - handle.center.y) / 10)) }
                up()
            }
            compose.waitForIdle()
        }
        drag("First Message", 2)
        until("the start moved: ${model.sharing.chosen}") { model.sharing.chosen.range == listOf("2", "4") }
        drag("Last Message", 6)
        until("the end moved: ${model.sharing.chosen}") { model.sharing.chosen.range == listOf("2", "6") }
        // Past the other end, they change places.
        drag("First Message", 6)
        until { model.sharing.chosen.range == listOf("6", "6") }
        compose.onNodeWithContentDescription("First Message").performClick()
        until { model.sharing.moving != null }
        tap(1)
        until("tapped") { model.sharing.chosen.range == listOf("1", "6") }
        assertNull(model.sharing.moving)
    }

    @Test fun `dragging past the top scrolls and older messages load`() {
        chat = chat((30..60).joinToString { row(it) } + ", " + row(61, "Hello all"), """"unused": 0, """).replace("\"reachedTop\": true", "\"reachedTop\": false")
        start()
        compose.runOnIdle {
            model.sharing.range("58", "60")
        }
        until { model.sharing.chosen.range != null }
        compose.onNodeWithContentDescription("First Message").performTouchInput {
            down(center)
            repeat(20) { moveBy(Offset(0f, -100f)) }
        }
        until("scrolled") { model.sharing.chosen.range!![0].toInt() < 40 }
        until("older asked for") { asked("loadOlder").isNotEmpty() || asked.any { it.getString("do").contains("lder") } }
        compose.onNodeWithContentDescription("First Message").performTouchInput { up() }
        until { model.sharing.chosen.range!![1] == "60" }
    }

    @Test fun `the message held is the first one`() {
        open()
        compose.onNodeWithText("Message 3").performTouchInput { longClick() }
        compose.waitForIdle()
        compose.onNodeWithText("Share Messages…").performClick()
        until { model.sharing.chosen.anchor == "3" }
        compose.onNodeWithText("Tap the last message").assertIsDisplayed()
        // Another channel is another matter.
        compose.runOnIdle { model.openChannel("15") }
        assertNull(model.sharing.channel)
    }

    @Test fun `the options are the desktop's`() {
        sheet { ShareChoices(model.sharing) }
        for (text in listOf("Picture", "Show times", "High resolution (2×)", "Blocked out")) compose.onNodeWithText(text).assertIsDisplayed()
        assertEquals(ShareOptions(picture = true, times = true, highResolution = true, markdown = false, leaveOutRedacted = false), model.sharing.options)
        picture("share-options")
        compose.onNodeWithText("Text").performClick()
        compose.onNodeWithText("High resolution (2×)").assertDoesNotExist()
        compose.onNodeWithText("Markdown").performClick()
        compose.onNodeWithText("Left out").performClick()
        compose.runOnIdle { assertEquals(ShareOptions(picture = false, markdown = true, leaveOutRedacted = true), model.sharing.options) }
        picture("share-options-text")
    }

    @Test fun `text is copied with the phone's times`() {
        val now = System.currentTimeMillis()
        answers["shareText"] = { JSONArray("""[{"text": "["}, {"millis": $now}, {"text": "] Ann: at "}, {"time": 1700000000, "format": "D"}]""") }
        lines = listOf("")
        start()
        tap(2)
        until { model.sharing.chosen.anchor != null }
        compose.runOnIdle { model.sharing.options = ShareOptions(picture = false, leaveOutRedacted = true) }
        compose.runOnIdle { model.sharing.export(context, ShareTo.Copy) }
        until("copied") { model.sharing.channel == null }
        val text = context.getSystemService(ClipboardManager::class.java).primaryClip!!.getItemAt(0).text.toString()
        assertEquals("[${clock(now)}] Ann: at ${moment(1700000000, "D")}", text)
        // Only one was chosen.
        val asked = asked("gatherShare").last()
        assertEquals("""["2","2"]""", asked.getJSONObject("selection").getJSONArray("range").toString())
        assertEquals(true, asked.getBoolean("leaveOutRedacted"))
        assertEquals(1, asked("shareDone").size)
    }

    /** Draws [lines], and gives the pictures handed to another app. */
    private fun drawn(options: ShareOptions = ShareOptions()): List<File> {
        Saver.clear(context)
        start()
        tap(2)
        until { model.sharing.chosen.anchor != null }
        compose.runOnIdle {
            model.sharing.options = options
            model.sharing.export(context, ShareTo.Send)
        }
        val said = java.util.concurrent.CopyOnWriteArrayList<String>()
        CoroutineScope(Dispatchers.IO).launch { model.notices.collect { said += it } }
        until("drawn") {
            check(said.isEmpty()) { "$said" }
            model.sharing.channel == null
        }
        assertEquals(Intent.ACTION_CHOOSER, shadowOf(context).nextStartedActivity.action)
        return context.cacheDir.resolve("shared").walk().filter { it.isFile }.sortedBy { it.name }.toList()
    }

    private fun flower(): ByteArray = ByteArrayOutputStream().also {
        Bitmap.createBitmap(300, 200, Bitmap.Config.ARGB_8888).apply { eraseColor(Color.rgb(200, 40, 90)) }.compress(Bitmap.CompressFormat.PNG, 100, it)
    }.toByteArray()

    @Test fun `a picture has the messages, bars and gaps`() {
        Media.source = { if (it == "flower") flower() else null }
        val photo = """, "pictures": [{"x": 0, "y": 0, "width": 300, "height": 200, "url": "flower", "full": "flower"}], "picturesHeight": 200"""
        lines = listOf(
            """{"row": ${row(2, "Look what came up this morning", photo)}}""",
            """{"redacted": [270, 120]}""",
            """{"row": ${row(3, "Lovely!", """, "reply": {"name": "", "text": "↱ Redacted"}, "reactions": [{"key": "🌹", "text": "🌹", "count": 3}]""")}}""",
            """{"skipped": "4 messages skipped"}""",
            """{"row": ${row(8, "It is a rose, gone", """, "deleted": true, "versions": [{"text": [{"text": "It is a tulip"}], "millis": 1766390000000}]""")}}""",
        )
        val file = drawn().single()
        assertEquals("general-2026-05-06.png", file.name)
        file.copyTo(File("build/screens/share-picture.png").apply { parentFile!!.mkdirs() }, overwrite = true)
        val made = BitmapFactory.decodeFile(file.path)
        assertEquals(1520, made.width)
        assertTrue("${made.height}", made.height in 1400..2600)
        // The photo is there, whole.
        val red = (0 until made.height step 4).count { made.getPixel(500, it) == Color.rgb(200, 40, 90) } * 4
        assertTrue("$red", red in 730..790)
        // Nothing but the pixels is in the file.
        val names = file.readBytes().let { bytes ->
            buildList {
                var at = 8
                while (at < bytes.size) {
                    add(String(bytes, at + 4, 4))
                    at += 12 + java.nio.ByteBuffer.wrap(bytes, at, 4).int
                }
            }
        }
        assertEquals(setOf("IHDR", "IDAT", "IEND"), names.toSet())
        assertEquals(0, asked("linked").size + asked("invite").size)
    }

    @Test fun `without times there are none`() {
        lines = listOf("""{"row": ${row(2)}}""", """{"row": ${row(3)}}""")
        val file = drawn(ShareOptions(times = false, highResolution = false)).single()
        file.copyTo(File("build/screens/share-picture-no-times.png"), overwrite = true)
        val made = BitmapFactory.decodeFile(file.path)
        assertEquals(760, made.width)
        // Both messages are in it.
        for (half in 0..1) assertTrue("$half is empty", (0 until made.height / 2).any { made.getPixel(145, half * made.height / 2 + it) != made.getPixel(759, 0) })
    }

    @Test fun `a long one is drawn small and in parts`() {
        val long = "A line of it.\\n".repeat(60)
        lines = (1..40).map { """{"row": ${row(it, "$it $long")}}""" }
        val files = drawn()
        assertEquals((1..files.size).map { "general-2026-05-06-$it.png" }, files.map { it.name })
        assertTrue("${files.size}", files.size in 2..6)
        val sizes = files.map { file ->
            BitmapFactory.Options().apply { inJustDecodeBounds = true }.also { BitmapFactory.decodeFile(file.path, it) }
        }
        files[1].copyTo(File("build/screens/share-long-2.png"), overwrite = true)
        // Something is drawn from top to bottom of each.
        for (file in files) BitmapFactory.decodeFile(file.path).let { made ->
            for (top in 0 until made.height - 1000 step 1000) assertTrue("$top is empty", (top until top + 1000 step 3).any { y ->
                (140 until 300 step 2).any { x -> made.getPixel(x, y) != made.getPixel(759, 0) }
            })
        }
        assertTrue(sizes.all { it.outWidth == 760 && it.outHeight <= 30_000 })
        // Every message was asked for, in order, at 2x and then at 1x.
        val asked = asked("shareRows").map { it.getInt("from") }
        assertEquals(listOf(0, 10, 20, 30), asked.takeLast(4))
    }

    @Test fun `a picture that cannot be made says so and keeps the choice`() {
        lines = listOf("")
        answers["shareRows"] = { null }
        start()
        tap(2)
        until { model.sharing.chosen.anchor != null }
        compose.runOnIdle { model.sharing.export(context, ShareTo.Save) }
        until("failed") { model.sharing.busy == null }
        assertNotNull(model.sharing.channel)
        assertEquals(listOf("2", "2"), model.sharing.chosen.range)
        ShadowLooper.idleMainLooper()
    }
}
