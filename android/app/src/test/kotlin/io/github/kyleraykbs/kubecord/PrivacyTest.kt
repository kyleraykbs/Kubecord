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
        compose.waitUntilAtLeastOneExists(hasText("Discord Decides"), 5000)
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
        compose.waitUntil(5000) { asked("setPrivacy").last().getString("what") == "fromAnyone" }
    }

    @Test
    fun aServersOwn() {
        answers["serverPrivacy"] = { """{"name": "Garden Club", "known": true, "messages": false, "filterRequests": true, "activity": true, "joining": false}""" }
        sheet { ServerPrivacyView(model, "5") }
        compose.waitUntilAtLeastOneExists(hasText("Garden Club"), 5000)
        picture("privacy-server")
        compose.onNodeWithText("Message Requests").assertIsNotEnabled()
        compose.onNodeWithText("Activity Joining").performClick()
        assertEquals("5 joining true", wait("setServerPrivacy").run { getString("server") + " " + getString("what") + " " + getBoolean("on") })
    }

    @Test
    fun aRunsLogIsCopied() {
        answers["logText"] = { if (it.getBoolean("last")) "null" else """{"text": "it began", "cut": false}""" }
        sheet { DebugPage(model) }
        compose.onAllNodesWithText("Copy").onFirst().performClick()
        compose.waitUntilAtLeastOneExists(hasText("This run's log is copied."), 5000)
        val clipboard = RuntimeEnvironment.getApplication().getSystemService(ClipboardManager::class.java)
        assertEquals("it began", clipboard.primaryClip!!.getItemAt(0).text.toString())
        picture("debug")
        compose.onAllNodesWithText("Copy")[1].performClick()
        compose.waitUntilAtLeastOneExists(hasText("The last run's log is empty or was not kept."), 5000)
    }
}
