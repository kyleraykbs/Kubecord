package io.github.kyleraykbs.kubecord

import org.junit.Assert.assertEquals
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.getValue
import android.app.Application
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Looper
import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.Surface
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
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
    private var call = "null"
    private var chat = CHAT
    private var sent = "true"
    private var dms = DMS
    private var login = """{"busy": false}"""

    private fun model() = AppModel(TokenStore(RuntimeEnvironment.getApplication()), bridge = { request ->
        val request = JSONObject(request)
        asked += request
        when (request.getString("do")) {
            "session" -> """{"signedIn": $signedIn, "ready": true, "connection": "Connected", "name": "Robin"}"""
            "login" -> login
            "servers" -> SERVERS
            "channels" -> CHANNELS
            "dms" -> dms
            "chat" -> chat
            "typingLine" -> "\"Ann is typing…\""
            "send" -> sent
            "edit" -> "true"
            "emojis" -> EMOJIS
            "call" -> call
            "ringable" -> """[{"id": "3", "name": "Sam", "can": true, "ringing": true}, {"id": "4", "name": "Kit", "can": true}, {"id": "5", "name": "Mo"}]"""
            "soundboard" -> """{"mayPlay": true, "groups": [{"name": "Discord", "sounds": [{"id": "1", "name": "Quack", "emoji": {"text": "🦆"}}, {"id": "2", "name": "Airhorn", "emoji": {"text": "🔊"}}, {"id": "3", "name": "Cricket"}]},
                {"name": "Garden", "sounds": [{"id": "90", "name": "Watering Can", "emoji": {"text": "🌧"}}, {"id": "91", "name": "A Sound With a Long Name"}]}]}"""
            "callIn" -> LOOKED_AT
            "dmCalls" -> """["31"]"""
            "voicePeople" -> """{"14": [{"id": "2", "name": "Ann"}, {"id": "1", "name": "Robin"}, {"id": "3", "name": "Sam"}]}"""
            else -> "null"
        }
    })

    private fun show(model: AppModel) {
        model.onEvent("""{"type": "changed", "what": ["session", "login", "servers", "dms"]}""")
        compose.setContent {
            KubecordTheme {
                if (signedIn) HomeScreen(model) else LoginScreen(model)
                if (model.settingsShown) SettingsScreen(model) { model.showSettings(false) }
            }
        }
        compose.waitForIdle()
    }

    private fun picture(name: String) {
        compose.waitForIdle()
        val file = File("build/screens/$name.png").apply { parentFile!!.mkdirs() }
        file.outputStream().use {
            // A dialog is a window of its own, over the others.
            val global = Class.forName("android.view.WindowManagerGlobal")
            val views = global.getDeclaredField("mViews").apply { isAccessible = true }.get(global.getMethod("getInstance").invoke(null))
            val view = (views as List<*>).filterIsInstance<View>().last { it.width > 0 && it.isShown }
            val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
            compose.runOnUiThread { view.draw(Canvas(bitmap)) }
            bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)
        }
    }

    private fun asked(what: String) = asked.filter { it.getString("do") == what }

    @Test
    fun aDmThatComesToTheTopIsSeenThere() {
        fun rows(vararg ids: Int) = ids.joinToString(",", "[", "]") { """{"id": "$it", "name": "Friend $it"}""" }
        val all = (100..139).toList().toIntArray()
        dms = rows(*all)
        val model = model()
        show(model)
        compose.runOnIdle { model.showDms() }
        compose.waitUntilAtLeastOneExists(hasText("Friend 100"))
        fun now(vararg ids: Int) {
            dms = rows(*ids)
            model.onEvent("""{"type": "changed", "what": ["dms"]}""")
            compose.waitUntil(20000) {
                compose.waitForIdle()
                model.dms.first().id == "${ids[0]}"
            }
            compose.waitForIdle()
        }
        // One from far below, then one that is new.
        now(130, *all.filter { it != 130 }.toIntArray())
        compose.onNodeWithText("Friend 130").assertIsDisplayed()
        now(99, 130, *all.filter { it != 130 }.toIntArray())
        compose.onNodeWithText("Friend 99").assertIsDisplayed()
        // Not while looking further down.
        compose.onNode(hasScrollToIndexAction() and hasAnyDescendant(hasText("Friend 99"))).performScrollToIndex(20)
        compose.onNodeWithText("Friend 118").assertIsDisplayed()
        now(98, 99, 130, *all.filter { it != 130 }.toIntArray())
        compose.onNodeWithText("Friend 118").assertIsDisplayed()
        compose.onNodeWithText("Friend 98").assertDoesNotExist()
    }

    @Test
    fun messagesThatDidNotLoad() {
        chat = """{"id": "10", "title": "general", "failed": true}"""
        val model = model()
        show(model)
        compose.runOnIdle { model.openChannel("10") }
        compose.waitUntilAtLeastOneExists(hasText("Messages Did Not Load"))
        picture("history-failed")
        compose.onNodeWithText("Try Again").performClick()
        compose.waitUntil { asked("openChannel").size == 2 }
        chat = """{"id": "10", "title": "general", "failed": true, "refused": true}"""
        model.onEvent("""{"type": "changed", "what": ["messages"]}""")
        compose.waitUntilAtLeastOneExists(hasText("You Can't Read This Channel"))
        compose.onNodeWithText("Try Again").assertDoesNotExist()
    }

    @Test
    fun aMessageThatIsTooLong() {
        val model = model()
        show(model)
        compose.runOnIdle { model.openChannel("10") }
        compose.waitUntilAtLeastOneExists(hasText("Good morning", substring = true))
        compose.onNodeWithText("Message #general").performTextInput("a long story")
        sent = """{"tooLong": {"length": 5210, "limit": 2000, "parts": 3, "slowmode": false, "mayAttach": true, "filesFull": false, "text": "a long story"}}"""
        compose.onNodeWithContentDescription("Send").performClick()
        compose.waitUntilAtLeastOneExists(hasText("This Message Is Too Long"))
        picture("too-long")
        // Cancelled, it is still in the box.
        compose.onNodeWithText("Cancel").performClick()
        compose.waitForIdle()
        assertTrue(model.drafts["10"] == "a long story" && model.tooLong == null)

        compose.onNodeWithContentDescription("Send").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Send as 3 Messages"))
        sent = "true"
        compose.onNodeWithText("Send as 3 Messages").performClick()
        compose.waitUntil { asked("send").size == 3 }
        assertTrue(asked("send").last().run { getBoolean("split") && getString("text") == "a long story" })
        compose.waitUntil { model.drafts["10"].isNullOrEmpty() }

        compose.runOnIdle { model.edited("a long story") }
        sent = """{"tooLong": {"length": 5210, "limit": 2000, "parts": 3, "slowmode": true, "mayAttach": true, "filesFull": false, "text": "a long story"}}"""
        compose.runOnIdle { model.send() }
        compose.waitUntilAtLeastOneExists(hasText("Slowmode is on here", substring = true))
        compose.onNodeWithText("Send as 3 Messages").assertIsNotEnabled()
        sent = "true"
        compose.onNodeWithText("Send as a File").performClick()
        // Written on another thread, and gone on with on this one.
        compose.waitUntil(60000) {
            shadowOf(Looper.getMainLooper()).idle()
            asked("send").size == 5
        }
        val file = asked("send").last().run {
            assertTrue(getString("text").isEmpty())
            getJSONArray("files").getJSONObject(0)
        }
        assertTrue(file.getString("name") == "message.txt" && File(file.getString("path")).readText() == "a long story")
    }

    @Test
    fun aGroupsCallAsksWhomItRings() {
        shadowOf(RuntimeEnvironment.getApplication()).grantPermissions(android.Manifest.permission.RECORD_AUDIO)
        chat = """{"id": "31", "title": "Book Club", "private": true, "canSend": true, "loaded": true}"""
        val model = model()
        show(model)
        compose.runOnIdle { model.openChannel("31") }
        compose.waitUntilAtLeastOneExists(hasContentDescription("Call"))
        compose.onNodeWithContentDescription("Call").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Call and Ring Everyone"))
        picture("call-group")
        assertTrue(asked("joinCall").isEmpty())
        compose.onNodeWithText("Join Silently").performClick()
        compose.waitUntil { asked("joinCall").size == 1 }
        assertTrue(!asked("joinCall").single().getBoolean("ring"))
    }

    @Test
    fun callSoundsAreChosen() {
        val model = model()
        show(model)
        compose.runOnIdle { model.showSettings(true) }
        compose.onNodeWithText("Call Sounds").performScrollTo().performClick()
        compose.waitUntilAtLeastOneExists(hasText("Seasonal Sounds"))
        compose.waitForIdle()
        picture("settings-sounds")
        assertTrue(Prefs.seasonalSounds)
        compose.onNodeWithText("Mute and Deafen").performClick()
        compose.onNodeWithText("Winter").performClick()
        compose.waitUntil { asked("sounds").size == 2 }
        asked("sounds").last().getJSONObject("wishes").run {
            assertTrue(getBoolean("on") && !getBoolean("muting") && getBoolean("seasonal") && getString("pack") == "winter")
        }
        compose.runOnIdle {
            Prefs.muteSounds = true
            Prefs.soundPack = Prefs.Pack.DEFAULT
        }
    }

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
        model.onEvent("""{"type": "callsChanged"}""")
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
        model.onEvent("""{"type": "callsChanged"}""")
        model.onEvent("""{"type": "speaking", "user": "2", "speaking": true}""")
        val sound = CallSoundChoice(RuntimeEnvironment.getApplication())
        compose.setContent { KubecordTheme { Surface { CallScreen(model.calls, sound, {}, {}) } } }
        compose.waitUntilAtLeastOneExists(hasText("Ann"))
        picture("call")
        compose.onNodeWithContentDescription("Deafen").performClick()
        compose.waitUntil { asked("deafen").single().getBoolean("deafened") }
    }

    @Test
    fun soundsArePlayedAndShownOnWhoPlaysThem() {
        val model = model()
        call = CALL
        model.onEvent("""{"type": "callsChanged"}""")
        var over: (() -> Unit)? = null
        val heard = mutableListOf<String>()
        model.calls.onSoundboard = { url, volume, done ->
            heard += "$url $volume"
            over = done
        }
        val sound = CallSoundChoice(RuntimeEnvironment.getApplication())
        var board by mutableStateOf(false)
        compose.setContent { KubecordTheme { Surface { if (board) SoundboardView(model.calls) else CallScreen(model.calls, sound, {}, {}) } } }
        compose.waitUntilAtLeastOneExists(hasText("Ann"))
        compose.onNodeWithContentDescription("Soundboard").assertExists()
        model.onEvent("""{"type": "soundboard", "person": "2", "url": "https://x/90", "volume": 0.5, "emoji": {"text": "🦆"}}""")
        compose.waitUntilAtLeastOneExists(hasText("🦆"))
        assertEquals(listOf("https://x/90 0.5"), heard)
        picture("call-sound")
        compose.runOnIdle { over!!() }
        compose.waitUntil { model.calls.effects.isEmpty() }
        compose.runOnIdle { board = true }
        compose.waitUntilAtLeastOneExists(hasText("Quack"))
        compose.onNodeWithText("Find a sound").performTextInput("a")
        picture("soundboard")
        compose.onNodeWithText("Quack").performClick()
        compose.waitUntil { asked("playSound").size == 1 }
        compose.onNodeWithText("Airhorn").performTouchInput { longClick() }
        compose.waitUntil { asked("hearSound").size == 1 }
        assertEquals("2 1", asked("hearSound").single().getString("sound") + " " + asked("playSound").single().getString("sound"))
    }

    @Test
    fun aStageHasSpeakersHandsAndAnAudience() {
        val model = model()
        call = """{"channel": "14", "title": "Hall", "server": "Garden Club", "state": "connected", "stage": {"topic": "Roses in winter", "moderator": true},
            "people": [{"id": "2", "name": "Ann"}, {"id": "5", "name": "Mo", "muted": true}, {"id": "1", "name": "Robin", "me": true, "listening": true},
                {"id": "3", "name": "Sam", "listening": true, "hand": true}, {"id": "4", "name": "Kit", "listening": true}]}"""
        model.onEvent("""{"type": "callsChanged"}""")
        val sound = CallSoundChoice(RuntimeEnvironment.getApplication())
        compose.setContent { KubecordTheme { Surface { CallScreen(model.calls, sound, {}, {}) } } }
        compose.waitUntilAtLeastOneExists(hasText("Roses in winter"))
        picture("stage")
        compose.onNodeWithContentDescription("Mute").assertDoesNotExist()
        compose.onNodeWithText("Invite to Speak").performClick()
        compose.waitUntil { asked("stageSpeaker").size == 1 }
        assertEquals("3 false", asked("stageSpeaker").single().run { getString("user") + " " + getBoolean("listen") })
        compose.onNodeWithText("Request to Speak").performClick()
        compose.waitUntil { asked("stageSelf").size == 1 }
        assertTrue(asked("stageSelf").single().run { getBoolean("hand") && isNull("listen") })
        compose.onNodeWithText("End Stage").performClick()
        compose.onNodeWithText("Everyone stays in the channel", substring = true).assertExists()
        assertEquals(0, asked("endStage").size)
    }

    @Test
    fun theOthersOfAGroupAreRungAndAStreamHasItsStill() {
        val model = model()
        call = """{"channel": "11", "title": "Weekend", "state": "connected", "people": [{"id": "1", "name": "Robin", "me": true}, {"id": "2", "name": "Ann", "streaming": true}]}"""
        model.onEvent("""{"type": "callsChanged"}""")
        val sound = CallSoundChoice(RuntimeEnvironment.getApplication())
        var ringing by mutableStateOf(false)
        compose.setContent { KubecordTheme { Surface { if (ringing) Column { RingView(model.calls, model.calls.call!!) } else CallScreen(model.calls, sound, {}, {}) } } }
        compose.waitUntilAtLeastOneExists(hasText("Watch Stream"))
        compose.waitUntil(60000) { compose.waitForIdle(); asked("streamStill").isNotEmpty() }
        model.onEvent("""{"type": "streamStill", "user": "2", "url": "still"}""")
        compose.waitUntil(60000) { model.calls.stills["2"] == "still" }
        picture("call-still")
        compose.onNodeWithContentDescription("Ring").assertExists()
        compose.runOnIdle { ringing = true }
        compose.waitUntilAtLeastOneExists(hasText("Stop Ringing"))
        picture("call-ring")
        compose.onNodeWithText("Ring Everyone").performClick()
        compose.waitUntil { asked("ring").size == 1 }
        compose.onNodeWithText("Stop Ringing").performClick()
        compose.waitUntil { asked("ring").size == 2 }
        assertEquals("true 3", asked("ring").let { "${it[0].isNull("user")} ${it[1].getString("user")}" })
    }

    @Test
    fun theCallScreenSaysWhyItEnded() {
        val model = model()
        val sound = CallSoundChoice(RuntimeEnvironment.getApplication())
        compose.setContent { KubecordTheme { Surface { CallScreen(model.calls, sound, {}, {}) } } }
        model.onEvent("""{"type": "callEnded", "text": "You're in a call on another device now, so it ended here."}""")
        compose.waitUntilAtLeastOneExists(hasText("another device", substring = true))
        picture("call-ended")
    }

    @Test
    fun aCallOfTheOtherAccount() {
        val model = model()
        call = ELSEWHERE
        model.onEvent("""{"type": "callsChanged"}""")
        val sound = CallSoundChoice(RuntimeEnvironment.getApplication())
        var opened: Call? = null
        compose.setContent { KubecordTheme { Surface { CallScreen(model.calls, sound, {}, {}, openChat = { opened = it }) } } }
        compose.waitUntilAtLeastOneExists(hasText("As Sky", substring = true))
        picture("call-elsewhere")
        compose.onNodeWithContentDescription("Open Chat").performClick()
        compose.runOnIdle { assertTrue(opened?.place == "second/14") }
        // Someone calls: answering says what it ends.
        model.onEvent("""{"type": "ring", "account": "first", "channel": "30", "name": "Ann"}""")
        compose.waitUntilAtLeastOneExists(hasText("Slide to End and Accept"))
        picture("call-ringing-in-call")
    }

    @Test
    fun joiningAsksBeforeLeavingTheOtherAccountsCall() {
        val model = model()
        CallCenter(RuntimeEnvironment.getApplication(), model)
        shadowOf(RuntimeEnvironment.getApplication()).grantPermissions(android.Manifest.permission.RECORD_AUDIO)
        call = ELSEWHERE
        model.onEvent("""{"type": "callsChanged"}""")
        model.onEvent("""{"type": "changed", "what": ["session", "servers", "dms"]}""")
        compose.setContent {
            KubecordTheme {
                HomeScreen(model)
                CallOverlay(model)
            }
        }
        compose.waitUntilAtLeastOneExists(hasText("As Sky", substring = true))
        picture("dms-call-elsewhere")
        // The same channel, seen from the account that is not in it.
        compose.runOnIdle { model.calls.look("14") }
        compose.waitUntilAtLeastOneExists(hasText("Switch to This Channel"))
        compose.onNodeWithText("Switch to This Channel").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Leave your current call?"))
        assertTrue(asked("joinCall").isEmpty())
        compose.onNodeWithText("Cancel").performClick()
        compose.waitForIdle()
        assertTrue(asked("joinCall").isEmpty())
        compose.runOnIdle { model.calls.look("14") }
        compose.waitUntilAtLeastOneExists(hasText("Switch to This Channel"))
        compose.onNodeWithText("Switch to This Channel").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Leave and Join"))
        compose.onNodeWithText("Leave and Join").performClick()
        compose.waitUntil { asked("joinCall").singleOrNull()?.getString("channel") == "14" }
    }

    @Test
    fun anAnswerOpensItsConversationOnlyOnItsOwnAccount() {
        val model = model()
        val center = CallCenter(RuntimeEnvironment.getApplication(), model)
        model.onEvent("""{"type": "changed", "what": ["session"]}""")
        for ((account, opens) in listOf("second" to 0, "" to 1)) {
            model.onEvent("""{"type": "ring", "account": "$account", "channel": "30", "name": "Ann"}""")
            compose.waitUntil {
                shadowOf(Looper.getMainLooper()).idle()
                model.calls.ring?.account == account
            }
            asked.clear()
            compose.runOnIdle { center.accept("30") }
            compose.waitUntil {
                shadowOf(Looper.getMainLooper()).idle()
                asked("acceptCall").size == 1
            }
            assertTrue(asked("openChannel").size == opens)
        }
    }

    /** Ann shares her screen, and nothing of anyone's starts by itself. */
    private fun withAStream(): AppModel {
        val app = RuntimeEnvironment.getApplication()
        val model = model()
        val center = CallCenter(app, model)
        call = STREAMING
        model.onEvent("""{"type": "callsChanged"}""")
        compose.setContent { KubecordTheme { Surface { CallScreen(model.calls, center.sound, {}, {}) } } }
        compose.waitUntilAtLeastOneExists(hasText("Watch Stream"))
        assertTrue(listOf("watch", "camera", "share").all { asked(it).isEmpty() })
        return model
    }

    @Test
    fun aStreamIsWatchedOnlyWhenOpened() {
        val model = withAStream()
        picture("call-stream")
        compose.onNodeWithText("Watch Stream").performClick()
        compose.waitUntil { asked("watch").singleOrNull()?.getString("user") == "2" }
        call = STREAMING.replace("\"share\": \"off\"", "\"share\": \"off\", \"watching\": \"2\"")
        model.onEvent("""{"type": "callsChanged"}""")
        compose.waitUntilAtLeastOneExists(hasText("Ann's Stream"), 60000)
        picture("call-stream-open")
        compose.onNodeWithContentDescription("Stop Watching").performClick()
        compose.waitUntil { asked("stopWatching").size == 1 }
    }

    @Test
    @Config(qualifiers = "w892dp-h412dp-land-420dpi")
    fun aCallOnItsSide() {
        withAStream()
        picture("call-wide")
    }

    @Test
    fun theCameraNeedsItsPermission() {
        val model = withAStream()
        compose.onNodeWithContentDescription("Turn Camera On").performClick()
        compose.waitForIdle()
        assertTrue(asked("camera").isEmpty())
        shadowOf(RuntimeEnvironment.getApplication()).grantPermissions(android.Manifest.permission.CAMERA)
        compose.onNodeWithContentDescription("Turn Camera On").performClick()
        compose.waitUntil { asked("camera").singleOrNull()?.getJSONObject("quality")?.getInt("height") == 720 }
        // The Rust side answered that it will not be tried: off again.
        compose.waitUntilAtLeastOneExists(hasContentDescription("Turn Camera On"))
        model.onEvent("""{"type": "callTrouble", "text": "The camera did not start: it is in use"}""")
        compose.waitUntilAtLeastOneExists(hasText("The camera did not start: it is in use"))
        picture("call-trouble")
    }

    @Test
    fun choosingAVideoQuality() {
        CallCenter(RuntimeEnvironment.getApplication(), model())
        compose.setContent { KubecordTheme { Surface { VideoQualitySettings() } } }
        picture("video-quality")
        compose.onAllNodesWithText("1080p")[1].performClick()
        compose.runOnIdle {
            val choices = VideoChoices(RuntimeEnvironment.getApplication())
            assertTrue(choices.share == VideoQuality(1080, 30) && choices.camera == VideoQuality())
        }
        assertTrue("nothing is shared", asked("tuneShare").isEmpty())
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
        compose.waitUntilAtLeastOneExists(hasContentDescription("Remove garden.png"), 60000)
        picture("attached")
        compose.onNodeWithContentDescription("Send").performClick()
        compose.waitUntil { asked("send").size == 1 }
        val file = asked("send").single().getJSONArray("files").run { getJSONObject(0).also { assertTrue(length() == 1) } }
        assertTrue(file.getString("name") == "garden.png" && file.getInt("width") == 40 && file.getInt("height") == 20)
        assertTrue(File(file.getString("path")).readBytes().contentEquals(png))
        assertTrue(model.uploads["10"].isNullOrEmpty())
    }

    @Test
    fun settingsAreKept() {
        val app = RuntimeEnvironment.getApplication()
        Prefs.load(app)
        val model = model()
        show(model)
        compose.onNodeWithContentDescription("Settings").performClick()
        compose.waitUntil { model.settingsShown }
        picture("settings")
        for ((page, inside) in listOf("Appearance" to "Dark", "Chat" to "Play GIFs", "Notifications" to "Sound and Vibration", "Storage" to "Pictures and GIFs")) {
            compose.onNodeWithText(page).performClick()
            compose.waitUntilAtLeastOneExists(hasText(inside))
            compose.waitForIdle()
            picture("settings-${page.lowercase()}")
            if (page == "Appearance") compose.onNodeWithText("Dark").performClick()
            if (page == "Chat") {
                compose.onNodeWithText("Show When You're Typing").performClick()
                compose.onNodeWithText("24-Hour").performClick()
            }
            compose.onNodeWithContentDescription("Back").performClick()
            compose.waitUntilAtLeastOneExists(hasText("Log Out"))
        }
        picture("settings-dark")
        // Read back as after a restart.
        Prefs.load(app)
        assertTrue(Prefs.look == Prefs.Look.DARK && !Prefs.showTyping && Prefs.clock == Prefs.Clock.HOURS_24)
        assertTrue(clock(1766390000000).length == 5)
        // Typing is not told any more.
        compose.runOnIdle {
            model.openChannel("10")
            model.edited("hello")
        }
        compose.waitUntil { asked("openChannel").isNotEmpty() }
        compose.waitForIdle()
        assertTrue(asked("typing").isEmpty())
        compose.runOnIdle {
            Prefs.look = Prefs.Look.SYSTEM
            Prefs.showTyping = true
            Prefs.clock = Prefs.Clock.SYSTEM
        }
        // A tapped notification shows its chat, not Settings over it.
        assertTrue(model.settingsShown)
        compose.runOnIdle { model.openFromOutside("10") }
        compose.waitUntil {
            // The model goes on on the main thread, which is this one.
            shadowOf(Looper.getMainLooper()).idle()
            !model.settingsShown
        }
    }

    private companion object {
        const val CALL = """{"channel": "14", "title": "Potting Shed", "server": "Garden Club", "state": "connected", "since": 1766390000000,
            "people": [{"id": "2", "name": "Ann"}, {"id": "1", "name": "Robin", "me": true},
                {"id": "3", "name": "Sam", "muted": true, "deafened": true, "serverMuted": true}]}"""
        const val ELSEWHERE = """{"channel": "14", "title": "Potting Shed", "server": "Garden Club", "state": "connected", "since": 1766390000000,
            "account": "second", "accountName": "Sky",
            "people": [{"id": "2", "name": "Ann"}, {"id": "60", "name": "Sky", "me": true}, {"id": "3", "name": "Sam"}]}"""
        const val LOOKED_AT = """{"channel": "14", "title": "Potting Shed", "server": "Garden Club",
            "people": [{"id": "2", "name": "Ann"}, {"id": "60", "name": "Sky"}, {"id": "3", "name": "Sam"}]}"""
        const val STREAMING = """{"channel": "14", "title": "Potting Shed", "server": "Garden Club", "state": "connected", "share": "off",
            "people": [{"id": "2", "name": "Ann", "streaming": true}, {"id": "1", "name": "Robin", "me": true}, {"id": "3", "name": "Sam"}]}"""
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
