package io.github.kyleraykbs.kubecord

import android.app.Application
import android.content.pm.PackageInstaller
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Looper
import androidx.activity.ComponentActivity
import androidx.compose.material3.Surface
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import java.io.File
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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

/** An update from being found to being handed to Android, without GitHub. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], application = Application::class, qualifiers = "w412dp-h892dp-420dpi")
class UpdatesTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val app: Application get() = RuntimeEnvironment.getApplication()
    private val asked = mutableListOf<JSONObject>()
    private fun said(what: String) = asked.count { it.getString("do") == what }

    private fun hear(text: String) {
        assertTrue(Updates.onEvent(app, JSONObject(text).getString("type"), text))
        shadowOf(Looper.getMainLooper()).idle()
        compose.waitForIdle()
    }

    private fun begin() {
        Updates.watch(app) { request ->
            asked += JSONObject(request)
            "null"
        }
    }

    @After fun end() = Updates.later()

    private fun picture(name: String) {
        compose.waitForIdle()
        val roots = org.robolectric.util.ReflectionHelpers.callInstanceMethod<Any>(
            org.robolectric.util.ReflectionHelpers.callStaticMethod<Any>(Class.forName("android.view.WindowManagerGlobal"), "getInstance"), "getWindowViews",
        ) as List<*>
        for ((at, view) in roots.filterIsInstance<android.view.View>().withIndex()) {
            if (view.width == 0) continue
            val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
            view.draw(Canvas(bitmap))
            File("build/screens").apply { mkdirs() }.resolve("$name-$at.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
        }
    }

    @Test fun foundFetchedAndHandedToAndroid() {
        begin()
        val notes = File("../../docs/releases/3.0.0.md").readText()
        compose.setContent {
            KubecordTheme {
                Surface { androidx.compose.foundation.layout.Column { UpdatesPage() } }
                UpdateDialog(inCall = false)
            }
        }
        compose.onNodeWithText("Check Now").performClick()
        assertEquals(1, said("lookForUpdate"))
        hear("""{"type": "update"}""")
        compose.onNodeWithText("You have the newest version").assertExists()
        assertFalse(Updates.shown)

        compose.onNodeWithText("Check Now").performClick()
        hear(JSONObject().put("type", "update").put("version", "9.0.0").put("notes", notes).put("size", 71_000_000).toString())
        compose.onNodeWithText("Kubecord 9.0.0").assertExists()
        picture("update")

        compose.onNodeWithText("Update").performClick()
        val path = File(asked.last { it.getString("do") == "fetchUpdate" }.getString("path"))
        hear("""{"type": "updateHere", "percent": 40}""")
        assertEquals(40, Updates.percent)
        picture("update-fetching")
        path.writeBytes(ByteArray(5000) { 7 })
        hear("""{"type": "updateReady"}""")
        assertTrue(Updates.installing)
        // Copied on a thread of its own, and gone from here then.
        val until = System.currentTimeMillis() + 60_000
        while (path.exists() && System.currentTimeMillis() < until) Thread.sleep(20)
        shadowOf(Looper.getMainLooper()).idle()
        assertNull(Updates.said)
        assertEquals(1, app.packageManager.packageInstaller.mySessions.size)
        assertEquals(app.packageName, app.packageManager.packageInstaller.mySessions[0].appPackageName)

        // Android's answer: refused, and it can be tried again.
        compose.runOnIdle { Updates.failed(UpdateReceiver.words(PackageInstaller.STATUS_FAILURE_CONFLICT)) }
        // In Settings and over it.
        compose.onAllNodesWithText("Android refused it", substring = true).assertCountEquals(2)
        assertFalse(Updates.installing)
        // Later: in Settings there is a button to it, and one to look again.
        compose.onNodeWithText("Later").performClick()
        compose.onNodeWithText("Update to 9.0.0").assertExists()
        compose.onNodeWithText("Check Now").assertExists()
        picture("update-settings")
        compose.onNodeWithText("Update to 9.0.0").performClick()
        assertTrue(Updates.shown)
        // Not there any more, it is not offered.
        hear("""{"type": "update"}""")
        compose.onNodeWithText("Update to 9.0.0").assertDoesNotExist()
    }

    @Test fun laterIsLaterAndEndsADownload() {
        begin()
        compose.setContent { KubecordTheme { UpdateDialog(inCall = true) } }
        val update = """{"type": "update", "version": "9.1.0", "notes": "", "size": 5000000}"""
        hear(update)
        compose.onNodeWithText("This ends your call", substring = true).assertExists()
        compose.onNodeWithText("Update").performClick()
        compose.onNodeWithText("Cancel").performClick()
        assertEquals(1, said("stopUpdate"))
        // What was still on its way installs nothing.
        hear("""{"type": "updateReady"}""")
        assertFalse(Updates.installing)
        // Found again by itself hours later: not shown a second time.
        hear(update)
        assertFalse(Updates.shown)
        // A newer one is.
        hear(update.replace("9.1.0", "9.2.0"))
        assertTrue(Updates.shown)
    }

    @Test fun aQuestionLeftOpenIsANo() {
        begin()
        compose.setContent { KubecordTheme { UpdateDialog(inCall = false) } }
        fun handed() {
            compose.onNodeWithText("Update").performClick()
            val path = File(asked.last { it.getString("do") == "fetchUpdate" }.getString("path"))
            path.writeBytes(ByteArray(5000) { 7 })
            hear("""{"type": "updateReady"}""")
            val until = System.currentTimeMillis() + 60_000
            while (path.exists() && System.currentTimeMillis() < until) Thread.sleep(20)
            assertTrue(Updates.installing)
        }
        hear("""{"type": "update", "version": "9.3.0", "notes": "", "size": 5000000}""")
        handed()
        // Android puts it on without asking: coming back changes nothing.
        Updates.inFront(true)
        pass(5)
        assertTrue(Updates.installing)
        // It asks, and the user comes back; then to the question once more.
        Updates.inFront(false)
        Updates.asking()
        Updates.inFront(true)
        pass(1)
        Updates.inFront(false)
        pass(5)
        assertTrue(Updates.installing)
        // Back for good.
        Updates.inFront(true)
        pass(3)
        assertFalse(Updates.installing)
        compose.onNodeWithText("The update was not installed.").assertExists()
        // And again, with nothing left of the first.
        handed()
        assertEquals(1, app.packageManager.packageInstaller.mySessions.size)
    }

    /** As Android has it once an update was put on by hand. */
    private fun mayReplaceItself(wifi: Boolean = true) {
        shadowOf(app.packageManager).setCanRequestPackageInstalls(true)
        shadowOf(app.packageManager).setInstallSourceInfo(app.packageName, app.packageName, app.packageName)
        val network = app.getSystemService(android.net.ConnectivityManager::class.java)
        shadowOf(network).setActiveNetworkInfo(network.getNetworkInfo(if (wifi) android.net.ConnectivityManager.TYPE_WIFI else android.net.ConnectivityManager.TYPE_MOBILE))
    }

    private fun pass(seconds: Long) {
        shadowOf(Looper.getMainLooper()).idleFor(seconds, java.util.concurrent.TimeUnit.SECONDS)
        compose.waitForIdle()
    }

    @Test fun byItselfOnlyOutOfSightOnWifiAndWithoutACall() {
        Prefs.autoUpdate = true
        var call = false
        try {
            begin()
            Updates.inCall = { call }
            fun update(version: String) = hear("""{"type": "update", "version": "$version", "notes": "", "size": 5000000}""")
            // Android would ask: the user is told, as without it.
            Updates.inFront(true)
            update("9.4.0")
            assertTrue(Updates.shown)
            Updates.later()

            mayReplaceItself(wifi = false)
            update("9.5.0")
            assertFalse(Updates.shown)
            pass(600)
            assertEquals("in front", 0, said("fetchUpdate"))
            Updates.inFront(false)
            pass(70)
            assertEquals("not on Wi-Fi", 0, said("fetchUpdate"))
            mayReplaceItself()
            call = true
            pass(601)
            assertEquals("in a call", 0, said("fetchUpdate"))
            call = false
            pass(601)
            assertEquals(1, said("fetchUpdate"))
            // Opened just then: not under the user's hands.
            Updates.inFront(true)
            hear("""{"type": "updateReady"}""")
            assertFalse(Updates.installing)
            Updates.inFront(false)
            pass(61)
            assertEquals(2, said("fetchUpdate"))
            File(asked.last { it.getString("do") == "fetchUpdate" }.getString("path")).writeBytes(ByteArray(5000) { 7 })
            hear("""{"type": "updateReady"}""")
            assertTrue(Updates.installing)
            // It did not work: the user is asked, and it is not tried again.
            Updates.failed("No")
            assertTrue(Updates.shown)
            Updates.later()
            pass(3600)
            assertEquals(2, said("fetchUpdate"))
        } finally {
            Prefs.autoUpdate = false
            Updates.inCall = { false }
        }
    }

    @Test fun releaseNotes() {
        Updates.watch(app) { if ("releaseNotes" in it) JSONObject.quote("## New\n- **Nitro** \"things\"") else "null" }
        compose.setContent { KubecordTheme { Surface { androidx.compose.foundation.layout.Column { UpdatesPage() } } } }
        picture("updates-page")
        compose.onNodeWithText("Release Notes").performClick()
        compose.onNodeWithText("Nitro \"things\"").assertExists()
        compose.onNodeWithText("Close").performClick()
        compose.onNodeWithText("Nitro \"things\"").assertDoesNotExist()
    }

    @Test fun boldWords() {
        assertEquals("Nitro and more", bold("**Nitro** and more").text)
        assertEquals(1, bold("**Nitro** and more").spanStyles.size)
        assertEquals("2 ** 3", bold("2 ** 3").text)
    }
}
