package io.github.kyleraykbs.kubecord

import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isHeading
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.unit.dp
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** How the other person of a DM is, beside their name in the top bar. */
@OptIn(ExperimentalTestApi::class)
class PartnerTest : ChatBench() {
    private var partner: String? = """{"user": "2", "status": "online"}"""

    private fun openDm(title: String = "Ann") {
        chat = JSONObject(chat(MESSAGES)).put("title", title).put("private", true).put("server", JSONObject.NULL).toString()
        answers["partner"] = { partner?.let(::JSONObject) }
        open()
    }

    private fun changed(what: String) = model.onEvent("""{"type": "changed", "what": ["$what"]}""")

    /** The top bar as it is read out: its texts, and what the dot says. */
    private fun header(title: String): Pair<List<String>, List<String>> {
        val config = compose.onNode(isHeading() and hasText(title)).fetchSemanticsNode().config
        return config.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text } to
            config.getOrNull(SemanticsProperties.ContentDescription).orEmpty()
    }

    private fun says(title: String, dot: String) = compose.waitUntil(60000) {
        compose.waitForIdle()
        header(title).second == listOf(dot)
    }

    @Test
    fun theStatusIsBesideTheNameAndChangesWhileTheChatIsOpen() {
        openDm()
        says("Ann", "Online")
        picture("dm-online")
        for ((status, name) in listOf("idle" to "Idle", "dnd" to "Do Not Disturb", "online-mobile" to "Online on Mobile", "offline" to "Offline")) {
            partner = """{"user": "2", "status": "$status"}"""
            changed("partner")
            says("Ann", name)
            picture("dm-$status")
        }
        partner = """{"user": "2", "status": "online", "line": {"text": "in the garden", "emoji": "🌷"}}"""
        changed("partner")
        says("Ann", "Online")
        assertEquals(listOf("Ann", "🌷 in the garden"), header("Ann").first)
        picture("dm-status-line")
    }

    @Test
    fun aLongNameLeavesRoomForTheStatus() {
        val name = "Annabelle of the Very Long Garden Path by the River"
        openDm(name)
        says(name, "Online")
        picture("dm-long-name")
        val dot = compose.onNode(hasContentDescription("Online") and hasAnyAncestor(isHeading()), useUnmergedTree = true)
            .getUnclippedBoundsInRoot()
        assertTrue("$dot", dot.right - dot.left >= 13.9.dp)
        val back = compose.onNodeWithContentDescription("Back").getUnclippedBoundsInRoot()
        assertTrue("$dot", dot.left > back.right && dot.right < 412.dp)
    }

    @Test
    fun groupsAndServersHaveNone() {
        partner = null
        openDm("Book Club")
        assertEquals(listOf("Book Club") to emptyList<String>(), header("Book Club"))
        assertEquals("10", wait("partner").getString("channel"))
    }

    @Test
    fun withoutAConnectionTheChatSaysSo() {
        openDm()
        says("Ann", "Online")
        answers["session"] = { """{"signedIn": true, "ready": false, "connection": "Reconnecting…", "name": "Robin"}""" }
        changed("session")
        compose.waitUntilAtLeastOneExists(hasText("Reconnecting…"), 60000)
        assertEquals(listOf("Ann", "Reconnecting…"), header("Ann").first)
        picture("dm-reconnecting")
        // They left in the meantime.
        partner = """{"user": "2", "status": "offline"}"""
        answers.remove("session")
        model.onEvent("""{"type": "changed", "what": ["session", "partner"]}""")
        says("Ann", "Offline")
        assertEquals(listOf("Ann"), header("Ann").first)
    }
}
