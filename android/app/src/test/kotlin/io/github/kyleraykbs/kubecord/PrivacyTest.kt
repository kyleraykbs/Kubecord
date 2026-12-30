package io.github.kyleraykbs.kubecord

import android.app.Application
import android.content.ClipboardManager
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Who may do what, and the logs. */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], application = Application::class, qualifiers = "w412dp-h892dp-420dpi")
class PrivacyTest : ChatBench() {
    @Test
    fun theDefaultsAskAboutTheServersThereAre() {
        answers["privacy"] = { """{"messages": true, "filterRequests": true, "activity": "unset", "fromAnyone": false, "fromFriendsOfFriends": true, "fromServerMembers": false}""" }
        sheet { Column(Modifier.verticalScroll(rememberScrollState())) { PrivacyPage(model) } }
        compose.waitUntilAtLeastOneExists(hasText("Discord Decides"), 60000)
        picture("privacy")
        compose.onNodeWithText("Direct Messages From Server Members").performClick()
        assertEquals("messages false", wait("setPrivacy").run { getString("what") + " " + getBoolean("on") })
        compose.onNodeWithText("Only New Servers").performClick()
        assertTrue(asked("privacyEverywhere").isEmpty())
        compose.onNodeWithText("In None").performScrollTo().performClick()
        assertEquals("nowhere", wait("shareActivity").getString("with"))
        picture("privacy-servers-too")
        compose.onNodeWithText("All My Servers").performClick()
        assertEquals("activity", wait("privacyEverywhere").getString("what"))
        compose.onNodeWithText("Everyone").performScrollTo().performClick()
        compose.waitUntil(60000) { asked("setPrivacy").last().getString("what") == "fromAnyone" }
    }

    @Test
    fun aServersOwn() {
        answers["serverPrivacy"] = { """{"name": "Garden Club", "known": true, "messages": false, "filterRequests": true, "activity": true, "joining": false}""" }
        sheet { ServerPrivacyView(model, "5") }
        compose.waitUntilAtLeastOneExists(hasText("Garden Club"), 60000)
        picture("privacy-server")
        compose.onNodeWithText("Message Requests").assertIsNotEnabled()
        compose.onNodeWithText("Activity Joining").performClick()
        assertEquals("5 joining true", wait("setServerPrivacy").run { getString("server") + " " + getString("what") + " " + getBoolean("on") })
    }

    @Test
    fun theAccountAndItsDevices() {
        answers["ownAccount"] = { """{"name": "Robin", "username": "robin", "email": "robin@example.org", "phone": "+4915112345678", "mfa": true}""" }
        val list = """[{"id": "a", "title": "Android · Kubecord", "where": "Berlin, Germany", "used": ${System.currentTimeMillis()}, "here": true},
            {"id": "b", "title": "Windows · Chrome", "where": "Hamburg, Germany", "used": ${System.currentTimeMillis() - 7_200_000}},
            {"id": "c", "title": "iOS · Discord iOS"}]"""
        answers["later"] = {
            val what = it.getJSONObject("ask").getString("do")
            model.onEvent("""{"type": "answer", "ticket": ${it.getLong("ticket")}, "value": ${if (what == "devices") list else "true"}}""")
            "null"
        }
        sheet { Column(Modifier.verticalScroll(rememberScrollState())) { AccountPage(model) } }
        compose.waitUntilAtLeastOneExists(hasText("Windows · Chrome"), 60000)
        compose.onNodeWithText("*****@example.org").assertExists()
        compose.onNodeWithText("**********5678").assertExists()
        picture("account")
        compose.onAllNodesWithText("Log Out").onFirst().performScrollTo().performClick()
        assertEquals(1, asked("later").size)
        compose.onAllNodesWithText("Log Out").onLast().performClick()
        compose.waitUntil(60000) { asked("later").size == 3 }
        assertEquals("""["b"]""", asked("later")[1].getJSONObject("ask").getJSONArray("devices").toString())
    }

    @Test
    fun aTextFileIsReadHere() {
        assertEquals("a\nb", textOf(byteArrayOf(-17, -69, -65) + "a\r\nb".toByteArray()))
        assertEquals("é", textOf(byteArrayOf(0xE9.toByte())))
        assertEquals(null, textOf(byteArrayOf(1, 0, 2)))
        Media.source = { "fn main() {\n    println!(\"hello\");\n}\n".toByteArray() }
        sheet { FileCard(FileRow("main.rs", 40, "https://cdn.test/main.rs", reads = true)) {} }
        compose.onNodeWithText("main.rs").performClick()
        compose.waitUntilAtLeastOneExists(hasText("println", substring = true), 60000)
        picture("text-file")
    }

    @Test
    fun aRunsLogIsCopied() {
        answers["logText"] = { if (it.getBoolean("last")) "null" else """{"text": "it began", "cut": false}""" }
        sheet { DebugPage(model) }
        compose.onAllNodesWithText("Copy").onFirst().performClick()
        compose.waitUntilAtLeastOneExists(hasText("This run's log is copied."), 60000)
        val clipboard = RuntimeEnvironment.getApplication().getSystemService(ClipboardManager::class.java)
        assertEquals("it began", clipboard.primaryClip!!.getItemAt(0).text.toString())
        picture("debug")
        compose.onAllNodesWithText("Copy")[1].performClick()
        compose.waitUntilAtLeastOneExists(hasText("The last run's log is empty or was not kept."), 60000)
    }
}
