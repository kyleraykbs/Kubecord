package io.github.kyleraykbs.kubecord

import android.app.Application
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Shader
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** People with Nitro: everything of it made up here. */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], application = Application::class, qualifiers = "w412dp-h892dp-420dpi")
class NitroTest : ChatBench() {
    private val loaded: MutableSet<String> = ConcurrentHashMap.newKeySet()

    private fun drawn(width: Int, height: Int, draw: Canvas.(Paint) -> Unit): ByteArray {
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        Canvas(bitmap).draw(Paint(Paint.ANTI_ALIAS_FLAG))
        return ByteArrayOutputStream().also { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
    }

    @Before fun pictures() {
        Media.source = { url ->
            loaded += url
            when {
                "banner" in url -> drawn(600, 240) {
                    it.shader = LinearGradient(0f, 0f, 600f, 240f, intArrayOf(Color.rgb(255, 90, 160), Color.rgb(90, 60, 220), Color.rgb(20, 200, 210)), null, Shader.TileMode.CLAMP)
                    drawPaint(it)
                }
                "avatar" in url -> drawn(160, 160) {
                    it.color = Color.rgb(250, 190, 80)
                    drawPaint(it)
                }
                "/70/" in url -> drawn(288, 288) {
                    it.style = Paint.Style.STROKE
                    it.strokeWidth = 22f
                    it.color = Color.rgb(80, 220, 140)
                    drawCircle(144f, 144f, 128f, it)
                    it.style = Paint.Style.FILL
                    it.color = Color.rgb(230, 70, 90)
                    for (corner in listOf(60f to 50f, 228f to 50f, 144f to 270f)) drawCircle(corner.first, corner.second, 17f, it)
                }
                "effect" in url -> drawn(450, 880) {
                    it.color = Color.argb(170, 255, 255, 255)
                    for (n in 0..40) drawCircle(n * 97f % 450, n * 53f % 880, 4f + n % 5, it)
                }
                "staple" in url -> drawn(1312, 420) {
                    it.color = Color.rgb(240, 200, 90)
                    drawArc(56f, 180f, 1256f, 660f, 180f, 180f, true, it)
                    drawCircle(656f, 180f, 120f, it)
                }
                "border" in url -> drawn(1312, 400) {
                    it.color = Color.rgb(240, 200, 90)
                    drawRect(20f, 0f, 70f, 400f, it)
                    drawRect(1242f, 0f, 1292f, 400f, it)
                }
                "badge" in url || "role" in url -> drawn(40, 40) {
                    it.color = Color.rgb(90, 140, 255)
                    drawCircle(20f, 20f, 18f, it)
                }
                else -> null
            }
        }
        // One that comes with the pretend Android.
        val font = File.createTempFile("name", ".ttf").apply {
            deleteOnExit()
            NitroTest::class.java.getResourceAsStream("/fonts/DancingScript-Regular.ttf")!!.use { it.copyTo(outputStream()) }
        }
        answers["nameFonts"] = { JSONObject().put("3", JSONObject().put("file", font.path).put("weight", 400).put("spacing", 40)) }
        answers["profile"] = { profile(it) }
        answers["profileFrame"] = {
            JSONObject("""{"beside": 0.0467, "above": 0.2533, "below": 0.17,
                "behind": [{"url": "border", "piece": "Border", "at": "Middle"}], "before": [{"url": "staple", "piece": "Staple", "at": "Top"}]}""")
        }
        answers["profileEffect"] = { JSONObject("""{"pictures": [{"url": "effect", "start": 0, "lasts": 60000, "again": 0}]}""") }
        answers["serverCard"] = { JSONObject("""{"name": "Rose Society", "online": 1200, "members": 1, "about": "For those who grow them", "joined": true}""") }
    }

    @After fun switches() {
        Prefs.profileColors = true
        Prefs.profileFrames = true
        Prefs.nameEffects = true
        Prefs.nameFonts = true
        Prefs.serverTags = true
        Prefs.avatarDecorations = true
        Prefs.look = Prefs.Look.SYSTEM
    }

    /** Waits until these are in; those of an earlier test may be already. */
    private fun here(vararg urls: String) = compose.waitUntil(8000) { urls.all { Media.ready(it) != null } }

    private var theme = """{"light": false, "card": [2759990, 1057582], "button": 9388288}"""
    private var frame: String? = null

    private fun profile(@Suppress("UNUSED_PARAMETER") ask: JSONObject) = JSONObject(
        """{"id": "2", "username": "ann.g", "globalName": "Ann", "status": "online", "created": 1500000000000, "relation": "friend", "note": "",
        "tag": {"server": "8", "text": "ROSE", "badge": "badge"}, "roles": [{"name": "Gardeners", "color": 3066993}],
        "doing": [{"title": "Celeste", "badges": [{"sign": "game", "text": "Playing"}]}],
        "global": {"name": "Ann", "avatar": "https://x/avatar/a_1.png?size=160", "full": "", "banner": "https://x/banner/a_2.png?size=600", "color": 255,
            "bio": [{"text": "I grow roses."}], "pronouns": "she/her", "theme": $theme, "around": "https://x/70/static", "effect": "71",
            ${frame?.let { """"frame": "$it",""" }.orEmpty()}
            "fancy": {"font": 3, "effect": 4, "colors": {"dark": [16740040], "light": [12582980]}}}}""",
    )

    private fun shown() {
        sheet { CompositionLocalProvider(LocalModel provides model) { ProfileSheet(model) {} } }
        compose.runOnIdle { model.people.openProfile("2", null) }
        compose.waitUntilAtLeastOneExists(hasText("I grow roses.", substring = true), 60000)
        here("effect", "https://x/banner/a_2.png?size=600", "https://x/avatar/a_1.webp?size=160&animated=true", "https://x/70/animated")
        compose.waitUntil(60000) { frame == null || model.nitro.frames.isNotEmpty() }
        compose.waitForIdle()
    }

    @Test
    fun aProfileInItsOwnersColors() {
        shown()
        picture("nitro-profile")
        here("https://x/banner/a_2.webp?size=600&animated=true")
        compose.onNodeWithText("ROSE").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Rose Society"), 60000)
        compose.waitUntilAtLeastOneExists(hasText("1,200 online · 1 member"), 60000)
        picture("nitro-server-card")
        assertEquals("8", asked("serverCard").last().getString("server"))
    }

    @Test
    fun aLightProfileWithAFrame() {
        theme = """{"light": true, "card": [16766688, 16773577], "button": 12076426}"""
        frame = "72"
        shown()
        here("staple", "border")
        picture("nitro-frame")
    }

    @Test
    fun allOfItGoesWithItsSwitch() {
        frame = "72"
        for (off in listOf({ Prefs.profileColors = false }, { Prefs.profileFrames = false }, { Prefs.nameEffects = false }, { Prefs.nameFonts = false },
            { Prefs.serverTags = false }, { Prefs.avatarDecorations = false }, { Prefs.profileEffects = false }, { Prefs.profileBanners = false }, { Prefs.profileBackdrop = false })) off()
        sheet { CompositionLocalProvider(LocalModel provides model) { ProfileSheet(model) {} } }
        compose.runOnIdle { model.people.openProfile("2", null) }
        compose.waitUntilAtLeastOneExists(hasText("I grow roses.", substring = true), 60000)
        picture("nitro-off")
        for (what in listOf("profileFrame", "profileEffect", "nameFonts")) assertTrue("$what is not asked for", asked(what).isEmpty())
        assertTrue(loaded.none { "/70/" in it || "banner" in it })
        compose.onNodeWithText("ROSE").assertDoesNotExist()
        Prefs.profileEffects = true
        Prefs.profileBanners = true
        Prefs.profileBackdrop = true
    }

    @Test
    fun everyEffectOfANameIsDrawn() {
        make()
        val colors = NameColors(listOf(0xff5fa2, 0x7fd0ff), listOf(0xc0006a, 0x0060a8))
        compose.setContent {
            KubecordTheme {
                CompositionLocalProvider(LocalModel provides model) {
                    Surface(Modifier.fillMaxSize()) {
                        Column(Modifier.padding(20.dp), Arrangement.spacedBy(14.dp)) {
                            val style = MaterialTheme.typography.headlineMedium
                            for ((name, effect) in listOf("Gradient" to GRADIENT, "Neon Lights" to NEON, "Toon" to TOON, "Popping" to POP, "Glow" to GLOW, "Prism" to PRISM, "Gummy 🐻 Bears" to GUMMY)) {
                                Row(Modifier, Arrangement.spacedBy(24.dp)) {
                                    FancyName(name, Fancy(null, effect, colors), style = style, at = 0f)
                                    FancyName(name, Fancy(null, effect, colors), style = style, at = 0.7f)
                                }
                            }
                            PersonName("A role of three colours, over and over", Looks(colors = colors.copy(dark = listOf(0xff5fa2, 0x7fd0ff, 0xff5fa2), every = 13)))
                            PersonName("In a font of its own", Looks(font = 3))
                        }
                    }
                }
            }
        }
        compose.waitUntil(10_000) {
            // The names ask for their fonts once they are drawn.
            compose.waitForIdle()
            model.nitro.fonts.isNotEmpty()
        }
        picture("nitro-names")
    }

    @Test
    fun effectsMoveAndRest() {
        assertEquals(Pose(), Pose.at(TOON, 0f))
        assertEquals(1f, Pose.at(TOON, 3f).slid)
        assertEquals(0.5f, Pose.at(PRISM, 1f).slid)
        assertTrue(Pose.at(NEON, 0.88f).dimmed && !Pose.at(NEON, 2f).dimmed)
        assertEquals(0f, Pose.at(GUMMY, 3.5f).time)
    }

    @Test
    fun aFrameGoesWhereTheDesktopPutsIt() {
        val frame = Frame(beside = 0.1f, above = 0.2f, below = 0.05f)
        fun at(piece: String, at: String, tall: Boolean = false, height: Float = 2000f) = placed(ShopPicture("", piece = piece, at = at, onlyTall = tall), frame, 1000f, height, IntSize(1200, 300))
        assertEquals(Spot(-100f, -200f, 1200f, 300f, 1, false), at("Staple", "Top"))
        assertEquals(Spot(-100f, 850f, 1200f, 300f, 1, true), at("Rail", "Middle"))
        assertEquals(7, at("Border", "Middle")!!.times)
        assertNull("they would meet", at("Rail", "Top", tall = true, height = 1500f))
    }

    @Test
    fun onlyPicturesThatMoveHaveAMovingOne() {
        assertEquals("https://x/a_9.webp?size=160&animated=true", movingPicture("https://x/a_9.png?size=160", 160))
        assertNull(movingPicture("https://x/b9.png?size=160", 160))
        assertNull(movingPicture("https://x/embed/avatars/1.png", 160))
    }

    @Test
    fun peopleInTheChatAndTheLists() {
        val looks = """{"font": 3, "colors": {"dark": [16740040, 8376575, 16740040], "light": [12582980, 24744, 12582980], "every": 13},
            "around": "https://x/chat/70/static", "tag": {"server": "8", "text": "ROSE", "badge": "badge"}, "role": {"name": "Waver", "picture": "role"}}"""
        val rows = JSONObject(chat)
        val messages = rows.getJSONArray("messages")
        for (n in 0 until messages.length()) messages.getJSONObject(n).put("looks", JSONObject(looks)).put("avatar", "https://x/chat/avatar/a_1.png?size=160")
        answers["chat"] = { rows }
        answers["dms"] = { JSONArray("""[{"id": "11", "name": "Ann", "avatar": "https://x/chat/avatar/a_1.png?size=160", "status": "online", "user": "2", "unread": true, "looks": $looks}, {"id": "12", "name": "sam", "status": "idle"}]""") }
        open()
        here("https://x/chat/70/static", "https://x/chat/avatar/a_1.png?size=160", "badge")
        picture("nitro-chat")
        assertTrue("lists stay still", loaded.none { "animated" in it && "chat" in it })
        compose.runOnIdle { model.showChat(false) }
        compose.waitUntilAtLeastOneExists(hasText("sam"), 60000)
        picture("nitro-dms")
    }

    @Test
    fun roleIconsStandAfterTheName() {
        val rows = JSONObject(chat)
        val messages = rows.getJSONArray("messages")
        messages.getJSONObject(0).put("looks", JSONObject("""{"role": {"name": "Waver", "emoji": "👋"}}"""))
        messages.getJSONObject(1).put("looks", JSONObject("""{"role": {"name": "Captain", "picture": "role"}, "tag": {"server": "8", "text": "ROSE"}}"""))
        answers["chat"] = { rows }
        open()
        here("role")
        compose.onNodeWithContentDescription("Captain").assertExists()
        picture("nitro-role-icons")
        compose.runOnIdle { Prefs.roleIcons = false }
        compose.waitForIdle()
        compose.onNodeWithContentDescription("Captain").assertDoesNotExist()
        compose.onNodeWithContentDescription("Waver").assertDoesNotExist()
        Prefs.roleIcons = true
    }

    @Test
    fun theSwitches() {
        sheet { CompositionLocalProvider(LocalModel provides model) { NitroPage() } }
        picture("nitro-settings")
        compose.onNodeWithText("Profile Frames").performClick()
        compose.runOnIdle { assertTrue(!Prefs.profileFrames) }
    }
}
