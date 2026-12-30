package io.github.kyleraykbs.kubecord

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** What a conversation can do beyond text, from made-up answers. */
@OptIn(ExperimentalTestApi::class)
class ChatTest : ChatBench() {
    @Test
    fun aNameIsCompletedAndSentAsItsId() {
        open()
        box.performTextInput("Hi @an")
        compose.waitUntilAtLeastOneExists(hasText("Anders"), 60000)
        picture("chat-completion")
        compose.onNodeWithText("ann.g").performClick()
        compose.waitUntil { model.writing == "Hi @Ann " }
        compose.onNodeWithContentDescription("Send").performClick()
        val sent = wait("send")
        assertEquals("Hi @Ann", sent.getString("text").trim())
        assertEquals("""[["@Ann","<@2>"]]""", sent.getJSONArray("tokens").toString())
        assertTrue(sent.getBoolean("mention"))
        compose.waitUntil { model.writing.isEmpty() }
        assertTrue("the next message starts afresh", model.talk.tokens["10"].isNullOrEmpty())
    }

    @Test
    fun aCommandIsCompleted() {
        open()
        box.performTextInput("/ro")
        compose.waitUntilAtLeastOneExists(hasText("Roll some dice"), 60000)
        compose.onNodeWithText("Roll some dice").performClick()
        compose.waitUntil { model.writing == "/roll " }
    }

    @Test
    fun editingShowsNamesAndLeavesTheDraft() {
        open()
        box.performTextInput("a draft")
        compose.onNodeWithText("Mine to change").performTouchInput { longClick() }
        compose.waitUntilAtLeastOneExists(hasText("Edit"), 60000)
        compose.onNodeWithText("Edit").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Ask @Ann about it"), 60000)
        compose.onNodeWithContentDescription("Send").performClick()
        assertEquals("""[["@Ann","<@2>"]]""", wait("edit").getJSONArray("tokens").toString())
        compose.waitUntilAtLeastOneExists(hasText("a draft"), 60000)
    }

    @Test
    fun swipingAnswersWithoutAPing() {
        open()
        compose.onNodeWithText("Hello all").performTouchInput { swipe(centerRight, centerRight - Offset(500f, 0f), 300) }
        compose.waitUntilAtLeastOneExists(hasText("Replying to Ann"), 60000)
        compose.onNodeWithText("@ On").performClick()
        box.performTextInput("hi")
        picture("chat-reply")
        compose.onNodeWithContentDescription("Send").performClick()
        wait("send").run { assertTrue(getString("replyTo") == "1" && !getBoolean("mention")) }
        assertTrue("the next reply pings again", model.talk.ping)
    }

    @Test
    fun pollsAndButtonsWork() {
        open()
        picture("chat-parts")
        compose.onNodeWithText("Tulips").performClick()
        compose.onNodeWithText("Vote").performClick()
        wait("vote").run { assertTrue(getString("message") == "2" && getJSONArray("answers").toString() == "[1]") }
        compose.onNodeWithText("Water").performClick()
        wait("useComponent").run { assertTrue(getString("message") == "3" && getString("id") == "water" && getInt("component") == 2) }
    }

    @Test
    fun theMenuPinsForwardsAndRunsCommands() {
        open()
        val menu = {
            compose.onNodeWithText("Hello all").performTouchInput { longClick() }
            compose.waitUntilAtLeastOneExists(hasText("Forward"), 60000)
        }
        menu()
        compose.onNodeWithText("Pin").performClick()
        assertTrue(wait("pin").run { getBoolean("pinned") && getString("message") == "1" })
        menu()
        compose.waitUntilAtLeastOneExists(hasText("Apps"), 60000)
        compose.onNodeWithText("Apps").performClick()
        compose.onNodeWithText("Translate", substring = true).performClick()
        assertTrue(wait("runMessageCommand").run { getString("command") == "70" && getString("message") == "1" })
        menu()
        compose.onNodeWithText("Forward").performClick()
        compose.waitUntilAtLeastOneExists(hasText("#roses"), 60000)
        compose.onNodeWithText("#roses").performClick()
        compose.onAllNodesWithText("Forward").onFirst().performClick()
        assertEquals("""["11"]""", wait("forward").getJSONArray("to").toString())
    }

    @Test
    fun searchFindsAndGoesThere() {
        open()
        compose.onNodeWithContentDescription("Search Messages").performClick()
        val field = compose.onNode(hasSetTextAction() and hasText("Search This Server"))
        field.performTextInput("fr")
        compose.waitUntilAtLeastOneExists(hasText("from:"), 60000)
        picture("search-hints")
        compose.onNodeWithText("Who sent it").performClick()
        compose.onNode(hasSetTextAction() and hasText("from:")).performImeAction()
        assertEquals("from:", wait("search").getString("text"))
        compose.waitUntilAtLeastOneExists(hasText("1 result"), 60000)
        picture("search")
        compose.onNodeWithText("Water them at dawn").performClick()
        assertTrue(wait("jump").run { getString("channel") == "10" && getString("message") == "900" })
        compose.waitUntil { compose.onAllNodesWithText("1 result").fetchSemanticsNodes().isEmpty() }
        assertEquals(1, asked("search").size)
    }

    @Test
    fun theUnreadLineIsWhereReadingStopped() {
        chat = chat(MESSAGES, """"unreadAfter": "1", """)
        open()
        compose.waitUntilAtLeastOneExists(hasText("NEW"), 60000)
        compose.onNodeWithText("since", substring = true).assertExists()
        picture("chat-unread")
        compose.onNodeWithText("Mark As Read").performClick()
        assertEquals("10", wait("readNew").getString("channel"))
    }

    @Test
    fun aForumListsItsPosts() {
        make()
        compose.setContent { KubecordTheme { HomeScreen(model) } }
        compose.runOnIdle { model.showServer(Server("5", "Garden Club")) }
        compose.waitUntilAtLeastOneExists(hasText("questions"), 60000)
        compose.onNodeWithText("questions").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Best soil for cacti"), 60000)
        picture("forum")
        assertTrue("a forum is no channel to open", asked("openChannel").isEmpty())
        compose.onNodeWithText("Best soil for cacti").performClick()
        assertEquals("51", wait("openChannel").getString("channel"))
    }

    @Test
    fun aRequestIsAnsweredInPlaceOfWriting() {
        chat = chat(MESSAGES, """"request": true, "private": true, """)
        open()
        picture("chat-request")
        compose.onNodeWithText("Accept").performClick()
        assertTrue(wait("answerRequest").getBoolean("accept"))
        compose.onNodeWithText("Ignore").assertIsNotEnabled()
    }

    @Test
    fun slowmodeHoldsSending() {
        chat = chat(MESSAGES, """"slowmode": 60, "slowUntil": ${System.currentTimeMillis() + 60_000}, """)
        open()
        box.performTextInput("too soon")
        compose.waitUntilAtLeastOneExists(hasText("Slowmode", substring = true), 60000)
        picture("chat-slowmode")
        assertTrue(compose.onAllNodesWithContentDescription("Send").fetchSemanticsNodes().isEmpty())
    }

    @Test
    fun gifsAreFoundStarredAndSent() {
        var closed = 0
        sheet { Pickers(model, 1, { closed++ }) {} }
        compose.waitUntilAtLeastOneExists(hasContentDescription("Add to Favorites"), 60000)
        picture("gifs")
        compose.onAllNodesWithContentDescription("Add to Favorites").onFirst().performClick()
        assertTrue(wait("favoriteGif").run { getBoolean("favorite") && getJSONObject("gif").getString("id") == "1" })
        compose.waitUntilAtLeastOneExists(hasContentDescription("Remove from Favorites"), 60000)
        assertTrue("a star sends nothing", asked("sendGif").isEmpty())
        compose.onAllNodesWithContentDescription("GIF").onFirst().performClick()
        assertEquals("10", wait("sendGif").getString("channel"))
        assertEquals(1, closed)
    }

    @Test
    fun aStickerIsSent() {
        sheet { Pickers(model, 2, {}) {} }
        compose.waitUntilAtLeastOneExists(hasText("Waving Bee"), 60000)
        picture("stickers")
        compose.onNodeWithText("Waving Bee").performClick()
        assertEquals("80", wait("sendSticker").getString("sticker"))
    }

    @Test
    fun pinsAreListed() {
        sheet { Pins(model) {} }
        compose.waitUntilAtLeastOneExists(hasText("Water them at dawn"), 60000)
        picture("pins")
        compose.onNodeWithText("Water them at dawn").performClick()
        assertEquals("900", wait("jump").getString("message"))
    }

    @Test
    fun aPollIsMade() {
        sheet { NewPoll(model) {} }
        compose.onNodeWithText("Post Poll").assertIsNotEnabled()
        compose.onNodeWithText("Question").performTextInput("When do we plant?")
        compose.onNodeWithText("Answer 1").performTextInput("Saturday")
        compose.onNodeWithText("3 Days").performClick()
        picture("poll-new")
        compose.onNodeWithText("Post Poll").performClick()
        wait("createPoll").run {
            assertEquals("When do we plant?", getString("question"))
            assertEquals(72, getInt("hours"))
            assertEquals(1, getJSONArray("answers").length())
        }
    }

    @Test
    fun anAppsFormIsFilledIn() {
        val form = json.decodeFromString(AppForm.serializer(), """{"title": "New Plant", "app": "Garden Bot", "text": "Tell us about it.", "fields": [
            {"kind": "text", "label": "Name", "required": true, "field": 0, "placeholder": "A plant", "min": 2, "max": 40},
            {"kind": "select", "label": "Place", "field": 1, "placeholder": "Choose one", "min": 0, "max": 1, "choices": [{"label": "Shade", "value": "s"}]},
            {"kind": "files", "label": "A Photo", "field": 2, "max": 1}]}""")
        sheet { Form(model, form) }
        compose.onNodeWithText("Submit").assertIsNotEnabled()
        compose.onNodeWithText("A plant").performTextInput("Fern")
        picture("app-form")
        compose.onNodeWithText("Submit").performClick()
        val fields = wait("submitForm").getJSONArray("fields")
        assertEquals(3, fields.length())
        assertEquals("Fern", fields.getJSONObject(0).getString("text"))
    }
}
