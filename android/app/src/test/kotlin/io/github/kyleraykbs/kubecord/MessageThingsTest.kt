package io.github.kyleraykbs.kubecord

import android.Manifest
import android.app.Activity
import android.app.Application
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Color
import android.net.Uri
import android.os.Looper
import android.provider.MediaStore
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.ByteBuffer
import java.time.Duration
import java.util.zip.CRC32
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf

/** What messages carry and what is kept of them: cards, voice messages,
 * stickers, code, drafts and the log. All made up. */
@OptIn(ExperimentalTestApi::class)
class MessageThingsTest : ChatBench() {
    private val app get() = RuntimeEnvironment.getApplication()

    private fun row(id: Int, more: String) =
        """{"id": "$id", "key": "$id", "name": "Ann", "avatar": "", "millis": ${1766390000000 + id * 60_000}, $more}"""

    /** The phone's clock, which stands still in a test. */
    private fun pass(millis: Long) {
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(millis))
        compose.waitForIdle()
    }

    /** Waits, letting the phone's side work meanwhile. */
    private fun until(done: () -> Boolean) = compose.waitUntil(60000) {
        compose.waitForIdle()
        done()
    }

    private fun text(text: String) = compose.waitUntilAtLeastOneExists(hasText(text), 60000)

    // -- drafts

    @Test
    fun aDraftComesBackAndIsKeptForItsAccount() {
        answers["drafts"] = { """{"account": "main", "drafts": {"10": {"text": "Hi @Ann", "tokens": [["@Ann", "<@2>"]]}}}""" }
        open()
        text("Hi @Ann")
        box.performTextInput("!")
        val kept = wait("keepDraft")
        assertEquals("main", kept.getString("account"))
        assertTrue(kept.getString("text").contains("!"))
        assertEquals("""[["@Ann","<@2>"]]""", kept.getJSONArray("tokens").toString())
        compose.onNodeWithContentDescription("Send").performClick()
        wait("send")
        until { asked("keepDraft").last().getString("text").isEmpty() }
        // Another account: this one's drafts leave the screen, and are not emptied.
        val before = asked("keepDraft").size
        answers["drafts"] = { """{"account": "9", "drafts": {"11": {"text": "other", "tokens": []}}}""" }
        model.onEvent("""{"type": "switched", "account": "9"}""")
        model.onEvent("""{"type": "changed", "what": ["session"]}""")
        until { model.drafts["11"] == "other" }
        assertNull(model.drafts["10"])
        assertEquals(before, asked("keepDraft").size)
    }

    // -- cards

    @Test
    fun linksShowWhatTheyLeadToAndJoiningAsksWhenToldTo() {
        chat = chat(row(1, """"text": [{"text": "Hello all"}], "linked": [{"channel": "10", "message": "900"}], "invites": ["roses", "gone"]"""))
        answers["linked"] = { JSONObject("""{"channel": "10", "message": "900", "name": "Sam", "avatar": "", "millis": 1766300000000,
            "text": [{"text": "Water them at dawn"}], "place": "Garden Club › #general"}""") }
        answers["invite"] = {
            if (it.getString("code") == "gone") null
            else JSONObject("""{"code": "roses", "server": "77", "name": "Rose Growers", "online": 1204, "members": 5310, "since": 1577836800000}""")
        }
        answers["joinFrom"] = { if (it.optBoolean("anyway")) "null" else """{"ask": {"title": "Join Another Server?", "text": "That is a lot of servers."}}""" }
        open()
        text("Water them at dawn")
        text("Rose Growers")
        text("Invalid or expired invite")
        picture("message-links")
        compose.onNodeWithText("Join").performClick()
        text("That is a lot of servers.")
        assertFalse(wait("joinFrom").optBoolean("anyway"))
        compose.runOnIdle { model.people.asked!!.again() }
        until { asked("joinFrom").last().optBoolean("anyway") }
        assertTrue(asked("joinFrom").last().run { getString("message") == "1" && getString("code") == "roses" && getString("channel") == "10" })
        compose.runOnIdle { model.people.closeAll() }
        compose.onNodeWithText("Water them at dawn").performClick()
        assertEquals("900", wait("jump").getString("message"))
    }

    @Test
    fun embedsShowTheirAuthorThumbnailAndTime() {
        chat = chat(row(1, """"text": [{"text": "Hello all"}], "cards": [{"color": 5763719, "site": "Garden News", "author": "Ann Green", "authorIcon": "a",
            "title": "Ferns in winter", "url": "https://example.com", "text": [{"text": "Keep them out of the sun and water them once a week."}],
            "thumbnail": {"x": 0, "y": 0, "width": 80, "height": 80, "url": "t", "full": "t"}, "footer": "Page 1", "millis": 1766300000000}]""") + "," +
            row(2, """"text": [], "game": {"name": "Chess in the Park"}"""))
        open()
        text("Ann Green")
        assertTrue(compose.onAllNodesWithText("Page 1 • ", substring = true).fetchSemanticsNodes().isNotEmpty())
        text("Activities cannot run on the phone.")
        picture("embeds")
    }

    @Test
    fun whoReactedIsListed() {
        chat = chat(row(1, """"text": [{"text": "Hello all"}], "reactions": [{"text": "🌹", "count": 5, "key": "🌹"}]"""))
        answers["reactors"] = { JSONObject("""{"people": [{"name": "Ann", "username": "ann.g", "avatar": ""}, {"name": "Sam", "username": "sam", "avatar": ""}], "more": 3}""") }
        open()
        compose.onNodeWithText("🌹", useUnmergedTree = true).performTouchInput { longClick() }
        text("ann.g")
        text("and 3 more")
        picture("who-reacted")
        assertTrue(wait("reactors").run { getString("message") == "1" && getString("emoji") == "🌹" && !getBoolean("burst") })
        assertTrue("holding does not react", asked("react").isEmpty())
    }

    @Test
    fun someoneNewIsWavedAt() {
        chat = chat(MESSAGES + "," + row(5, """"system": "Kim just joined", "wave": {"name": "Wave"}"""))
        open()
        text("Wave to say hi!")
        picture("wave")
        compose.onNodeWithText("Wave to say hi!").performClick()
        assertEquals("5", wait("wave").getString("message"))
        compose.onNodeWithText("Wave to say hi!").performClick()
        compose.waitForIdle()
        assertEquals("once is enough", 1, asked("wave").size)
    }

    @Test
    fun codeGetsItsColors() {
        val code = "let bees = 3;\n"
        chat = chat(row(1, """"text": [{"text": "Hello all"}, {"text": ${JSONObject.quote(code)}, "style": ${Span.CODE_BLOCK}, "language": "rust"}]"""))
        answers["highlight"] = { JSONArray("""[{"text": "let", "color": 16711680, "bold": true}, {"text": " bees = 3;", "color": 5763719}]""") }
        open()
        text("rust")
        assertTrue(wait("highlight").run { getString("language") == "rust" && getString("code").startsWith("let bees") })
        until { model.talk.knownColors(asked("highlight").last().getString("code"), "rust", asked("highlight").last().getBoolean("dark")) != null }
        text("let bees = 3;")
        picture("code")
    }

    // -- voice messages

    private class Pretend(val file: File) : Recording {
        var stopped = false
        override fun level() = 0.5f
        override fun stop() {
            stopped = true
        }
    }

    @Test
    fun aPhotoIsTakenWithThePhonesCameraAndGoesWithTheMessage() {
        chat = chat(MESSAGES, """"canAttach": true, "uploadLimit": 10485760, """)
        open()
        fun take() {
            compose.onNodeWithContentDescription("Attach").performClick()
            picture("attach-menu")
            compose.onNodeWithText("Take Photo").performClick()
            compose.waitForIdle()
        }
        val phone = shadowOf(compose.activity)
        fun camera() = generateSequence { phone.nextStartedActivityForResult }.firstOrNull { it.intent.action == MediaStore.ACTION_IMAGE_CAPTURE }
        shadowOf(app).denyPermissions(Manifest.permission.CAMERA)
        take()
        assertNull("not before it is allowed", camera())

        shadowOf(app).grantPermissions(Manifest.permission.CAMERA)
        // Closed without a photo.
        take()
        compose.runOnIdle { phone.receiveResult(camera()!!.intent, Activity.RESULT_CANCELED, null) }
        compose.waitForIdle()
        assertTrue(model.uploads["10"].orEmpty().isEmpty())

        take()
        val asked = camera()!!.intent
        val place = asked.getParcelableExtra(MediaStore.EXTRA_OUTPUT, Uri::class.java)!!
        app.contentResolver.openOutputStream(place)!!.use { Bitmap.createBitmap(40, 30, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.JPEG, 90, it) }
        compose.runOnIdle { phone.receiveResult(asked, Activity.RESULT_OK, null) }
        until { model.uploads["10"].orEmpty().size == 1 }
        val upload = model.uploads["10"]!!.single()
        assertTrue(upload.name, Regex("photo-\\d{8}-\\d{6}\\.jpg").matches(upload.name))
        assertEquals(40 to 30, upload.width to upload.height)
    }

    @Test
    fun aVoiceMessageIsRecordedOnlyWhenAskedAndSent() {
        chat = chat(MESSAGES, """"canVoice": true, """)
        var worked = false
        answers["sendVoice"] = { if (worked) true else null }
        open()
        val opened = mutableListOf<Pretend>()
        model.voice.open = { _, file -> Pretend(file.apply { writeText("sound") }).also(opened::add) }
        shadowOf(app).denyPermissions(Manifest.permission.RECORD_AUDIO)
        compose.onNodeWithContentDescription("Attach").performClick()
        compose.onNodeWithText("Voice Message").performClick()
        compose.waitForIdle()
        assertTrue("not before it is allowed", opened.isEmpty())

        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
        compose.runOnIdle { model.reply(model.chat!!.messages[0]) }
        compose.onNodeWithContentDescription("Attach").performClick()
        compose.onNodeWithText("Voice Message").performClick()
        pass(1200)
        assertTrue("${model.voice.levels.size}", model.voice.levels.size >= 8)
        picture("voice-recording")
        // Leaving the chat stops the microphone and keeps the recording.
        compose.runOnIdle { model.showChat(false) }
        until { opened.single().stopped }
        compose.runOnIdle { model.showChat(true) }
        assertNotNull(model.voice.channel)
        compose.runOnIdle { model.discardVoice() }
        assertFalse(opened.single().file.exists())
        assertEquals("the reply is still there", "1", model.replies["10"]?.id)

        compose.runOnIdle { model.record(app) }
        pass(700)
        assertTrue(model.voice.millis >= VoiceRecorder.SHORTEST)
        compose.onNodeWithContentDescription("Send Voice Message").performClick()
        val sent = wait("sendVoice")
        assertTrue(sent.run { getString("channel") == "10" && getString("replyTo") == "1" && getDouble("seconds") >= 0.5 && getJSONArray("levels").length() > 0 })
        assertEquals(opened.last().file.path, sent.getString("path"))
    }

    @Test
    fun aVoiceMessageShowsItsSound() {
        val levels = (0 until 128).joinToString(",") { "${(it * 37) % 256}" }
        chat = chat(row(1, """"text": [{"text": "Hello all"}]""") + "," +
            row(2, """"text": [], "files": [{"name": "voice-message.ogg", "url": "https://example.com/v.ogg", "plays": true, "voice": {"seconds": 14.2, "levels": [$levels]}}]"""))
        open()
        compose.onNodeWithContentDescription("Play Voice Message").assertExists()
        compose.onNodeWithContentDescription("Voice message, 0:14").assertExists()
        picture("voice-message")
    }

    // -- compressing

    /** As large as its pixels and quality say. */
    private fun pretend(width: Int, height: Int) =
        Compressor(width, height) { w, h, quality -> ByteArray((w.toLong() * h * quality / 400).toInt()) }

    @Test
    fun compressingGivesUpTheLeastThatFits() {
        val large = pretend(4000, 3000)
        val fit = large.fit(1_000_000)!!
        assertTrue(fit.bytes.size in 800_000..1_000_000)
        assertEquals(4f / 3, fit.width.toFloat() / fit.height, 0.01f)
        // Past the cap more pixels are worth nothing: quality first.
        val roomy = large.fit(2_000_000)!!
        assertTrue("${roomy.width}", roomy.width >= 2300)
        assertEquals("nothing fits", null, large.fit(1000))
        assertEquals("a small one keeps its size", 200, pretend(200, 100).fit(1_000_000)!!.width)
        assertEquals("rose.jpg", Compressor.jpegName("rose.png"))
        assertEquals(".hidden.jpg", Compressor.jpegName(".hidden"))
    }

    @Test
    fun aPictureOverTheLimitIsAskedAbout() {
        chat = chat(MESSAGES)
        open()
        val png = ByteArrayOutputStream().also { Bitmap.createBitmap(300, 300, Bitmap.Config.ARGB_8888).run {
            for (x in 0 until 300) for (y in 0 until 300) setPixel(x, y, Color.rgb(x * y % 256, x * 7 % 256, y * 13 % 256))
            compress(Bitmap.CompressFormat.PNG, 100, it)
        } }.toByteArray()
        val uri = android.net.Uri.parse("content://made.up/rose.png")
        shadowOf(app.contentResolver).registerInputStream(uri, png.inputStream())
        compose.runOnIdle { model.attach(app, listOf(uri)) }
        until { model.tooLarge.isNotEmpty() }
        text("File Too Large")
        picture("too-large")
        compose.onNodeWithText("Cancel").performClick()
        until { model.tooLarge.isEmpty() }
        assertTrue(model.uploads["10"].isNullOrEmpty())
    }

    /** The keyboard goes with the message box's focus. */
    @Test
    fun aPictureClosesTheKeyboard() {
        chat = chat(MESSAGES)
        open()
        val box = compose.onNode(androidx.compose.ui.test.hasSetTextAction())
        box.performClick()
        box.assertIsFocused()
        compose.runOnIdle { model.viewing = Picture(0, 0, 100, 100, "https://x/small", "https://x/large") }
        compose.waitForIdle()
        box.assertIsNotFocused()
    }

    // -- saving

    @Test
    fun thingsAreNamedAndOnlyOurFilesAreRead() {
        val folder = app.cacheDir.resolve("test-files").apply { mkdirs() }
        val png = folder.resolve("a").apply { writeBytes(byteArrayOf(0x89.toByte(), 0x50, 0x4e, 0x47, 0, 0, 0, 0, 0, 0, 0, 0)) }
        assertEquals("rose.png", Saver.nameOf("rose", png))
        assertEquals("rose.webp", Saver.nameOf("rose.webp", png))
        assertEquals("_etc_x.png", Saver.nameOf("../etc/x".removePrefix(".."), png))
        assertNull(LocalFiles.at("file://${png.path}"))
        LocalFiles.allow(folder)
        assertNotNull(LocalFiles.at("file://${png.path}"))
        assertNull(LocalFiles.at("file://${folder.path}/../other"))
        assertNull(LocalFiles.at("https://example.com/a"))
    }

    @Test
    fun aPictureIsSharedFromTheMenu() {
        chat = chat(row(1, """"text": [{"text": "Hello all"}], "pictures": [{"x": 0, "y": 0, "width": 200, "height": 100, "url": "small", "full": "https://example.com/rose.png?ex=1"}], "picturesHeight": 100"""))
        Saver.source = { url, path ->
            File(path).writeText(url)
            true
        }
        open()
        compose.onNodeWithText("Hello all").performTouchInput { longClick() }
        text("Forward")
        picture("save-menu")
        text("Share Picture")
        text("Save Picture")
        compose.onNodeWithText("Share Picture").performClick()
        var started: Intent? = null
        until { shadowOf(app).nextStartedActivity?.also { started = it } != null }
        val send = started!!.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)!!
        assertEquals("image/png", send.type)
        val uri = send.getParcelableExtra(Intent.EXTRA_STREAM, android.net.Uri::class.java)!!
        assertEquals("io.github.kyleraykbs.kubecord.files", uri.authority)
        assertTrue(uri.path!!.endsWith("/rose.png"))
        Saver.source = { _, _ -> false }
    }

    // -- stickers

    private fun chunks(png: ByteArray): List<Pair<String, ByteArray>> {
        val from = ByteBuffer.wrap(png).apply { position(8) }
        return buildList {
            while (from.remaining() >= 12) {
                val length = from.getInt()
                val name = ByteArray(4).also(from::get).decodeToString()
                add(name to ByteArray(length).also(from::get))
                from.getInt()
            }
        }
    }

    private fun square(size: Int, color: Int) = ByteArrayOutputStream().also {
        Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888).apply { eraseColor(color) }.compress(Bitmap.CompressFormat.PNG, 100, it)
    }.toByteArray().let(::chunks)

    @Test
    fun anAnimatedPngIsDrawnFrameByFrame() {
        val out = ByteArrayOutputStream()
        fun chunk(name: String, body: ByteArray) {
            out.write(ByteBuffer.allocate(4).putInt(body.size).array())
            out.write(name.toByteArray())
            out.write(body)
            val sum = CRC32().apply { update(name.toByteArray() + body) }
            out.write(ByteBuffer.allocate(4).putInt(sum.value.toInt()).array())
        }
        var turn = 0
        fun control(size: Int, at: Int, dispose: Int) = chunk("fcTL", ByteBuffer.allocate(26).putInt(turn++).putInt(size).putInt(size).putInt(at).putInt(at)
            .putShort(5).putShort(100).put(dispose.toByte()).put(1).array())
        val (red, blue) = square(8, Color.RED) to square(4, Color.BLUE)
        out.write(byteArrayOf(0x89.toByte(), 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a))
        chunk("IHDR", red.first { it.first == "IHDR" }.second)
        chunk("acTL", ByteBuffer.allocate(8).putInt(3).putInt(0).array())
        control(8, 0, 0)
        red.filter { it.first == "IDAT" }.forEach { chunk("IDAT", it.second) }
        // A small blue square in the corner, taken away again after it.
        repeat(2) {
            control(4, 4 * it, 2)
            blue.filter { it.first == "IDAT" }.forEach { chunk("fdAT", ByteBuffer.allocate(4).putInt(turn++).array() + it.second) }
        }
        chunk("IEND", ByteArray(0))

        val png = Apng.parse(out.toByteArray())!!
        assertEquals(3, png.frames.size)
        assertEquals(50L, png.frames[0].millis)
        val player = png.Player()
        fun colors(index: Int) = player.draw(index)!!.asAndroidBitmap().let { it.getPixel(1, 1) to it.getPixel(6, 6) }
        assertEquals(Color.RED to Color.RED, colors(0))
        assertEquals(Color.BLUE to Color.RED, colors(1))
        assertEquals("the last one was taken away", Color.RED to Color.BLUE, colors(2))
        assertEquals(Color.BLUE to Color.RED, png.Player().rest()!!.asAndroidBitmap().let { it.getPixel(1, 1) to it.getPixel(6, 6) })
        assertNull("broken", Apng.parse(out.toByteArray().let { it.copyOf(it.size / 2) }))
        assertNull("still", Apng.parse(ByteArrayOutputStream().also { Bitmap.createBitmap(4, 4, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()))
    }

    /** The still is red all over, the moving one blue on the left and nothing on the right. */
    @Test
    fun aStillDoesNotShowThroughItsMovingPicture() {
        fun png(right: Int) = ByteArrayOutputStream().also { out ->
            Bitmap.createBitmap(40, 40, Bitmap.Config.ARGB_8888).apply {
                eraseColor(if (right == 0) Color.BLUE else right)
                if (right == 0) for (x in 20 until 40) for (y in 0 until 40) setPixel(x, y, 0)
            }.compress(Bitmap.CompressFormat.PNG, 100, out)
        }.toByteArray()
        Media.source = { if ("still-under" in it) png(Color.RED) else png(0) }
        compose.setContent {
            KubecordTheme { Mosaic(listOf(Picture(0, 0, 100, 100, "https://x/still-under", "https://x/f", moving = "https://x/moving-over")), 100) {} }
        }
        until { Media.ready("https://x/moving-over") != null && Media.ready("https://x/still-under") != null }
        compose.mainClock.advanceTimeBy(1000)
        compose.waitForIdle()
        val view = windows().last()
        val drawn = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        compose.runOnUiThread { view.draw(android.graphics.Canvas(drawn)) }
        val side = (100 * view.resources.displayMetrics.density).toInt()
        assertEquals(Color.BLUE, drawn.getPixel(side / 4, side / 2))
        assertTrue("the still shows through", drawn.getPixel(side * 3 / 4, side / 2).let { Color.red(it) < 100 || Color.blue(it) > 100 })
    }

    // -- the message log

    @Test
    fun deletedAndEditedMessagesAreShownAndForgotten() {
        chat = chat(row(1, """"text": [{"text": "Hello all"}]""") + "," + row(5, """"text": [{"text": "after"}], "edited": true, "versions": [{"text": [{"text": "before"}], "millis": 1766300000000}]""") + "," +
            row(6, """"text": [{"text": "oops"}], "deleted": true"""))
        open()
        text("before")
        text("Deleted")
        picture("log-chat")
        compose.onNodeWithText("oops").performTouchInput { longClick() }
        text("Remove from Log")
        for (gone in listOf("Reply", "Forward", "Pin", "Delete")) assertTrue(gone, compose.onAllNodesWithText(gone).fetchSemanticsNodes().isEmpty())
        picture("log-menu")
        compose.onNodeWithText("Remove from Log").performClick()
        assertTrue(wait("forgetLogged").run { getString("message") == "6" && !getBoolean("edits") })
        compose.onNodeWithText("after", substring = true).performTouchInput { longClick() }
        text("Remove Edit History")
        compose.onNodeWithText("Remove Edit History").performScrollTo().performClick()
        until { asked("forgetLogged").last().run { getString("message") == "5" && getBoolean("edits") } }
    }

    @Test
    fun whatTheLogKeepsIsChosen() {
        answers["logSettings"] = { JSONObject("""{"prefs": {"viewed": {"text": "forever", "media": "off"}, "notifying": {"text": "year", "media": "off"},
            "other": {"text": "week", "media": "off"}, "pinned_servers": {"text": "year", "media": "off"}, "pinned_dms": {"text": "forever", "media": "off"},
            "pinned_people": {"text": "year", "media": "off"}, "per_message_mb": 25, "week_cap_mb": 256, "month_cap_mb": 512, "year_cap_mb": 1024,
            "collect": {"viewed": true, "notifying": true, "other": true, "pinned": false}},
            "keeps": [{"key": "off", "label": "Don't Log"}, {"key": "week", "label": "1 Week"}, {"key": "year", "label": "1 Year"}, {"key": "forever", "label": "Forever"}],
            "messages": 1200, "deleted": 14, "bytes": 0}""") }
        make()
        compose.setContent { KubecordTheme { androidx.compose.material3.Surface { SettingsScreen(model) {} } } }
        compose.onNodeWithText("Message Log").performClick()
        text("Everything Else")
        picture("log-settings")
        compose.onNodeWithText("1 Week").performClick()
        text("Text: Everything Else")
        picture("log-choice")
        compose.onAllNodesWithText("1 Year").onLast().performClick()
        val prefs = wait("setLogPrefs").getJSONObject("prefs")
        assertEquals("year", prefs.getJSONObject("other").getString("text"))
        assertEquals("off", prefs.getJSONObject("other").getString("media"))
        assertEquals("not on the phone, but kept", "year", prefs.getJSONObject("pinned_servers").getString("text"))
        compose.onNodeWithText("Clear Log…").performScrollTo().performClick()
        text("Clear the Message Log?")
        compose.onNodeWithText("Clear Log").performClick()
        wait("clearLog")
    }

    // -- left from the first half

    @Test
    fun aPickedEmojiGoesInTheBoxAndIsSentWhole() {
        open()
        box.performTextInput("hi ")
        compose.onNodeWithContentDescription("Emoji, GIFs and Stickers").performClick()
        compose.waitUntilAtLeastOneExists(hasContentDescription("bee"), 60000)
        picture("sheet-emoji")
        compose.onNodeWithContentDescription("bee").performClick()
        until { model.writing == "hi :bee: " }
        compose.runOnIdle { model.send() }
        assertEquals("""[[":bee:","<:bee:5>"]]""", wait("send").getJSONArray("tokens").toString())
    }

    @Test
    fun anAppsMenuIsChosenFrom() {
        open()
        compose.onNodeWithText("Choose a plant").performClick()
        text("Fern")
        picture("sheet-choice")
        compose.onAllNodesWithText("Fern").onFirst().performClick()
        compose.waitForIdle()
        if (asked("useComponent").isEmpty()) compose.onAllNodesWithText("Done").onFirst().performClick()
        assertTrue(wait("useComponent").run { getString("id") == "plant" && getInt("component") == 3 && getJSONArray("values").toString() == """["f"]""" })
    }

    @Test
    fun afterAJumpNewerMessagesAreLoaded() {
        chat = chat(MESSAGES, """"detached": true, """)
        open()
        assertEquals("10", wait("newer").getString("channel"))
        compose.onNodeWithContentDescription("Newest Messages").performClick()
        wait("present")
        assertTrue("an old stretch does not read the channel", asked("reading").none { it.getBoolean("reading") })
    }

    @Test
    fun theMenuAndForwardingLookRight() {
        open()
        compose.onNodeWithText("Hello all").performTouchInput { longClick() }
        text("Forward")
        picture("sheet-menu")
        compose.onNodeWithText("Forward").performClick()
        text("#roses")
        picture("sheet-forward")
    }
}
