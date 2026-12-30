package io.github.kyleraykbs.kubecord

import android.os.Looper
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.robolectric.Shadows.shadowOf

/** Small things of every day: where a chat is found again, the keyboard, and
 * what is read out. */
@OptIn(ExperimentalTestApi::class)
class DailyTest : ChatBench() {
    private fun row(id: Int) =
        """{"id": "$id", "key": "$id", "name": "Ann", "avatar": "", "millis": ${1766390000000 + id * 600_000}, "text": [{"text": "${if (id == 1) "Hello all" else "Leaf $id"}"}]}"""

    private fun until(done: () -> Boolean) = compose.waitUntil(60000) {
        shadowOf(Looper.getMainLooper()).idle()
        compose.waitForIdle()
        done()
    }

    private fun changed(what: String) = model.onEvent("""{"type": "changed", "what": ["$what"]}""")

    private fun openLong() {
        chat = chat((1..60).joinToString(",", transform = ::row))
        make()
        compose.setContent { KubecordTheme { HomeScreen(model) } }
        compose.runOnIdle { model.openChannel("10") }
        compose.waitUntilAtLeastOneExists(hasText("Leaf 60"), 60000)
    }

    private fun scrollUp() {
        compose.onNode(hasScrollToIndexAction() and SemanticsMatcher.keyIsDefined(SemanticsProperties.VerticalScrollAxisRange) and
            hasAnyDescendant(hasText("Leaf 60"))).performScrollToIndex(30)
        compose.waitUntilAtLeastOneExists(hasContentDescription("Newest Messages"), 60000)
    }

    @Test
    fun aNotificationForTheOpenChatShowsItsNewestMessage() {
        openLong()
        scrollUp()
        compose.runOnIdle { model.openFromOutside("10") }
        compose.waitUntilDoesNotExist(hasContentDescription("Newest Messages"), 60000)
        compose.onNodeWithText("Leaf 60").assertIsDisplayed()
    }

    @Test
    fun aMessageThatComesWhileReadingAboveIsPointedOut() {
        openLong()
        scrollUp()
        // The newest one is deleted: nothing new.
        chat = chat((1..59).joinToString(",", transform = ::row))
        changed("messages")
        until { model.chat?.messages?.size == 59 }
        compose.waitForIdle()
        compose.onNode(hasContentDescription("Newest Messages")).assertExists()
        chat = chat((1..61).joinToString(",", transform = ::row))
        changed("messages")
        compose.waitUntilAtLeastOneExists(hasContentDescription("New Messages Below"), 60000)
        picture("new-below")
        compose.onNode(hasContentDescription("New Messages Below")).performClick()
        compose.waitUntilAtLeastOneExists(hasText("Leaf 61"), 60000)
    }

    @Test
    fun answeringGoesToTheMessageBox() {
        open()
        box.assertIsNotFocused()
        compose.runOnIdle { model.reply(model.chat!!.messages.first()) }
        compose.waitForIdle()
        box.assertIsFocused()
        compose.onNode(hasContentDescription("Mention Ann") and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Switch)).assertExists()
    }

    @Test
    fun theChatIsOpenedAgainAfterAndroidEndedTheApp() {
        make()
        compose.setContent { KubecordTheme { HomeScreen(model) } }
        assertNull(model.place)
        compose.runOnIdle { model.returnTo("/10") }
        compose.waitUntilAtLeastOneExists(hasText("Hello all"), 60000)
        assertEquals("/10", model.place)
        // Only a new run: what is open stays.
        compose.runOnIdle { model.returnTo("/11") }
        compose.waitForIdle()
        assertEquals("/10", model.place)
        compose.runOnIdle { model.showChat(false) }
        assertNull(model.place)
    }

    @Test
    fun serversAreReadOutByName() {
        make()
        val say = { mentions: Int, unread: Boolean ->
            answers["servers"] = { """[{"servers": [{"id": "5", "name": "Garden Club", "unread": $unread, "mentions": $mentions}]}]""" }
        }
        say(0, true)
        changed("servers")
        compose.setContent { KubecordTheme { HomeScreen(model) } }
        compose.waitUntilAtLeastOneExists(hasContentDescription("Garden Club, unread"), 60000)
        // Not its initials as well.
        compose.onNode(hasContentDescription("Garden Club, unread") and hasClickAction() and hasText("GC")).assertDoesNotExist()
        say(3, true)
        changed("servers")
        compose.waitUntilAtLeastOneExists(hasContentDescription("Garden Club, 3 mentions"), 60000)
        compose.onNode(hasContentDescription("Garden Club, 3 mentions")).performClick()
        compose.waitForIdle()
        compose.onNode(hasContentDescription("Garden Club, 3 mentions")).assertIsSelected()
    }

    @Test
    fun aSwitchIsOneThing() {
        var on = false
        sheet { SwitchRow("Mute", on) { on = it } }
        compose.onNode(SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Switch)).assertTextEquals("Mute").performClick()
        compose.waitForIdle()
        assertEquals(true, on)
    }
}
