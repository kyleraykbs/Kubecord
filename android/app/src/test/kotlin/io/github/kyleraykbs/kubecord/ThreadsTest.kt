package io.github.kyleraykbs.kubecord

import android.graphics.Bitmap
import android.os.SystemClock
import androidx.compose.material3.Surface
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.isHeading
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import java.io.File
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.robolectric.RuntimeEnvironment

/** Forums, threads, and when someone was last seen, with a made-up Rust side. */
@OptIn(ExperimentalTestApi::class)
class ThreadsTest : ChatBench() {
    private val now = System.currentTimeMillis()

    private fun post(id: Int, name: String, more: String = "") = """{"id": "$id", "name": "$name", "author": "Ann", "color": 10181046,
        "millis": ${now - id * 3_600_000L}, "created": ${now - id * 86_400_000L}$more}"""

    /** The forum as the test has it: [open] and [closed] posts, by what was asked. */
    private var open = listOf(
        post(1, "Read this before you post", """, "pinned": true, "locked": true, "text": "Be kind, and say what you grow", "messages": 0"""),
        post(2, "Why are my leaves turning yellow?", """, "unread": true, "mentions": 2, "tags": ["70", "72"], "messages": 14, "unknown": true"""),
        post(3, "Best soil for cacti", """, "text": "I tried sand and it went badly, so what do you all use? It is for the window that has sun all day.",
            "tags": ["71"], "messages": 1, "picture": "$CACTUS""""),
    )
    private var closed = listOf(post(40, "When to plant garlic", """, "closed": true, "text": "October?", "messages": 5, "tags": ["71"]"""))
    private var more = ""

    private fun forum(ask: JSONObject): String {
        val known = ask.getJSONArray("closed").let { list -> List(list.length()) { list.getString(it) } }
        val found = ask.optJSONArray("found")?.let { list -> List(list.length()) { list.getString(it) } }
        val id = { post: String -> JSONObject(post).getString("id") }
        val all = open + closed
        val posts = if (found != null) all.filter { id(it) in found } else open
        val below = if (found != null) emptyList() else closed.filter { id(it) in known }
        return """{"title": "questions", "posted": true, "topic": [{"text": "Ask anything about plants. "}, {"text": "Search first", "style": 1},
            {"text": ": your question may have been answered. One plant for each post, and say where it stands, how much light it has and how often you water it. No selling here."}],
            "tags": [{"id": "70", "name": "Trees", "emoji": {"text": "🌳"}}, {"id": "71", "name": "Soil"}, {"id": "72", "name": "Solved", "emoji": {"text": "✅"}, "moderated": true}],
            "canPost": true, "canAttach": true, "uploadLimit": 2000, $more"open": ${posts.size}, "posts": [${posts.joinToString()}], "closed": [${below.joinToString()}]}"""
    }

    private fun changed(vararg what: String) = model.onEvent(JSONObject().put("type", "changed").put("what", JSONArray(what)).toString())

    private fun until(what: String? = null, done: () -> Boolean) = try {
        compose.waitUntil(60000) {
            compose.waitForIdle()
            done()
        }
    } catch (error: Throwable) {
        throw AssertionError("not: $what", error)
    }

    private fun text(text: String, part: Boolean = false) = compose.waitUntilAtLeastOneExists(hasText(text, part), 60000)

    private fun openForum() {
        // A file of the app stands in for the picture.
        val folder = RuntimeEnvironment.getApplication().cacheDir.resolve("uploads").apply { mkdirs() }.also(LocalFiles::allow)
        val green = Bitmap.createBitmap(192, 144, Bitmap.Config.ARGB_8888).apply { eraseColor(0xFF6A9F58.toInt()) }
        folder.resolve("cactus").outputStream().use { green.compress(Bitmap.CompressFormat.PNG, 100, it) }
        open = open.map { it.replace(CACTUS, "file://${folder.resolve("cactus").path}") }
        answers["forum"] = ::forum
        answers["closedThreads"] = { JSONObject("""{"threads": ["40"], "more": false}""") }
        make()
        compose.setContent { KubecordTheme { Surface { HomeScreen(model) } } }
        compose.runOnIdle {
            model.showServer(Server("5", "Garden Club"))
            model.showForum("15")
        }
        text("Best soil for cacti")
    }

    private val inSheet = hasAnyAncestor(isDialog())

    @Before fun clock() {
        // Robolectric's starts in 1970, and "an hour ago" is said by it.
        SystemClock.setCurrentTimeMillis(now)
    }

    @After fun light() {
        Prefs.look = Prefs.Look.SYSTEM
    }

    @Test
    fun aForumShowsItsPostsAndTheClosedOnesBelow() {
        openForum()
        assertEquals("15", wait("openForum").getString("channel"))
        text("When to plant garlic")
        text("Closed Posts")
        text("14 replies", part = true)
        text("No replies yet", part = true)
        assertEquals(0, asked("closedThreads").single().getInt("offset"))
        // Only the one that is not known yet, and only once.
        assertEquals("2", wait("postPreviews").getJSONArray("posts").join(",").trim('"'))
        changed("channels")
        compose.waitForIdle()
        assertEquals(1, asked("postPreviews").size)
        picture("forum-posts")
        compose.runOnIdle { Prefs.look = Prefs.Look.DARK }
        picture("forum-posts-dark")
        compose.onNodeWithText("Show Guidelines").performClick()
        text("Show Less")
        picture("forum-guidelines")
        // One closed by someone just now goes below.
        closed = listOf(open[2].replace("\"tags\"", "\"closed\": true, \"tags\"")) + closed
        open = open.take(2)
        changed("channels")
        text("Closed", part = true)
        until("in the closed ones") { asked("forum").last().getJSONArray("closed").toString().contains("\"3\"") }
        compose.onAllNodesWithText("Best soil for cacti").assertCountEquals(1)
        compose.onNodeWithText("Best soil for cacti").performClick()
        assertEquals("3", wait("openChannel").getString("channel"))
        compose.runOnIdle { model.showForum(null) }
        wait("closeForum")
    }

    @Test
    fun aForumIsSortedNarrowedAndSearched() {
        openForum()
        text("When to plant garlic")
        compose.onNodeWithText("Recently Active").performClick()
        text("Date Posted")
        compose.onNodeWithText("Date Posted").performClick()
        until("sorted") { asked("forum").last().getString("order") == "creation" }
        compose.onAllNodesWithText("Soil")[0].performClick()
        until("narrowed") { asked("closedThreads").last().getJSONArray("tags").toString() == "[\"71\"]" }
        assertEquals("[\"71\"]", asked("forum").last().getJSONArray("tags").toString())

        answers["findThreads"] = { JSONObject("""{"threads": ["40"]}""") }
        compose.onNode(hasSetTextAction()).performTextInput("garlic")
        compose.onNode(hasSetTextAction()).performImeAction()
        until("found") { compose.onAllNodesWithText("Read this before you post").fetchSemanticsNodes().isEmpty() }
        text("When to plant garlic")
        assertEquals("garlic", asked("findThreads").single().getString("name"))
        picture("forum-found")
        answers["findThreads"] = { JSONObject("""{"threads": []}""") }
        compose.onNode(hasSetTextAction()).performTextReplacement("tulips")
        compose.onNode(hasSetTextAction()).performImeAction()
        text("No posts with this in their name.")
        compose.onNodeWithContentDescription("Clear").performClick()
        text("Read this before you post")
    }

    @Test
    fun aPostIsWrittenKeptWhenItFailsAndOpened() {
        more = """"needsTag": true, "template": "Which plant?", """
        openForum()
        compose.onNodeWithContentDescription("New Post").performClick()
        text("Which plant?")
        // The moderated tag is not offered.
        compose.onAllNodes(hasText("Solved") and inSheet).assertCountEquals(0)
        compose.onNodeWithText("Post").assertIsNotEnabled()
        compose.onNodeWithText("Title").performTextInput("Brown tips")
        compose.onNodeWithText("Which plant?").performTextReplacement("My fern, since Monday")
        compose.onNodeWithText("Post").assertIsNotEnabled()
        compose.onNode(hasText("Trees") and inSheet).performClick()
        val leaf = File.createTempFile("leaf", ".txt").apply { writeText("leaf") }
        compose.runOnIdle { model.uploads["15"] = listOf(Upload(leaf, "leaf.txt", null, null)) }
        text("leaf.txt")
        picture("post-new")

        compose.onNodeWithText("Post").assertIsEnabled().performClick()
        val asked = wait("makePost")
        assertEquals("Brown tips", asked.getString("name"))
        assertEquals("[\"70\"]", asked.getJSONArray("tags").toString())
        assertEquals("leaf.txt", asked.getJSONArray("files").getJSONObject(0).getString("name"))
        until("on its way") { model.threads.writing("15", null).sending }
        refuse("The server's AutoMod blocked this.")
        text("The server's AutoMod blocked this.")
        // Put away and opened again, all of it is still there.
        compose.runOnIdle { model.people.closeSheet() }
        until("closed") { compose.onAllNodesWithText("New Post").fetchSemanticsNodes().isEmpty() }
        compose.runOnIdle { model.people.show(Sheet.NewThread("15")) }
        text("My fern, since Monday")
        text("leaf.txt")
        compose.runOnIdle { Prefs.look = Prefs.Look.DARK }
        picture("post-refused-dark")
        answers["makePost"] = { JSONObject("""{"thread": "77"}""") }
        compose.onNodeWithText("Post").performClick()
        until("opened") { model.channel == "77" }
        assertTrue(model.people.sheet == null && model.uploads["15"].isNullOrEmpty())
        assertEquals("", model.threads.writing("15", null).name)
    }

    /** Answers the last question with an error, as Discord would. */
    private fun refuse(why: String) {
        val ticket = asked("later").last().getLong("ticket")
        model.onEvent(JSONObject().put("type", "answer").put("ticket", ticket).put("error", why).toString())
    }

    @Test
    fun aThreadIsStartedFromAMessageAndOpenedFromIt() {
        chat = chat(MESSAGES, """"threads": true, "canThread": true, """)
        answers["forum"] = { """{"title": "general", "canPost": true, "canPrivate": true, "posts": [], "closed": []}""" }
        answers["threadName"] = { JSONObject.quote("Hello all") }
        open()
        compose.onNodeWithText("Hello all").performTouchInput { longClick() }
        text("Create Thread")
        compose.onNodeWithText("Create Thread").performClick()
        text("About a message in #general")
        text("Thread Name")
        until("named") { model.threads.writing("10", "1").name == "Hello all" }
        compose.onAllNodesWithText("Private Thread").assertCountEquals(0)
        picture("thread-new")
        answers["startThread"] = { JSONObject("""{"thread": "1", "failed": "Slowmode is on."}""") }
        compose.onNodeWithText("First Message (optional)").performTextInput("So, plans")
        compose.onNodeWithText("Create Thread").performClick()
        val asked = wait("startThread")
        assertEquals(listOf("1", "Hello all", "So, plans"), listOf("from", "name", "text").map(asked::getString))
        until("opened") { model.channel == "1" }
        assertEquals("what was not sent is in its message box", "So, plans", model.drafts["1"])

        // The message now leads to it.
        chat = chat("""{"id": "1", "key": "1", "name": "Ann", "avatar": "", "millis": 1766390000000, "thread": "1", "text": [{"text": "Hello all"}]},
            {"id": "5", "key": "5", "name": "Sam", "avatar": "", "millis": 1766390060000, "system": "Sam started a thread: Seeds", "thread": "50"}""", """"threads": true, "canThread": true, """)
        compose.runOnIdle { model.openChannel("10") }
        text("Sam started a thread: Seeds", part = true)
        picture("thread-links")
        compose.onNodeWithText("Hello all").performTouchInput { longClick() }
        until("the menu") { compose.onAllNodesWithText("Open Thread").fetchSemanticsNodes().size == 3 }
        compose.onAllNodesWithText("Create Thread").assertCountEquals(0)
        compose.runOnIdle { model.openChannel("10") }
        compose.onAllNodesWithText("Open Thread")[0].performClick()
        until("the other thread") { model.channel == "50" }
    }

    @Test
    fun aChannelsThreadsAreListedFromItsMenu() {
        chat = chat(MESSAGES, """"threads": true, "canThread": true, """)
        val list = listOf(post(1, "Spring plans", """, "messages": 3, "unread": true"""), post(2, "Seeds to swap", """, "messages": 1"""))
        answers["forum"] = { ask ->
            val old = post(60, "Last year", """, "closed": true, "messages": 50""").takeIf { ask.getJSONArray("closed").toString().contains("60") }
            """{"title": "general", "canPost": true, "canPrivate": true, "open": 2, "posts": [${list.joinToString()}], "closed": [${old.orEmpty()}]}"""
        }
        answers["closedThreads"] = { JSONObject("""{"threads": ["60"], "more": false}""") }
        open()
        compose.onNodeWithContentDescription("More").performClick()
        text("Threads")
        compose.onNodeWithText("Threads").performClick()
        text("Threads in #general")
        text("Last year")
        text("Closed Threads")
        picture("threads")
        assertTrue("threads have no previews to ask for", asked("postPreviews").isEmpty())
        compose.onNodeWithContentDescription("New Thread").performClick()
        text("Private Thread")
        compose.onNodeWithText("Thread Name").performTextInput("Secret plans")
        compose.onNodeWithText("Private Thread").assertExists()
        compose.onNode(isToggleable()).performClick()
        picture("thread-new-private")
        compose.onNodeWithText("Create Thread").performClick()
        assertTrue(wait("startThread").getBoolean("private"))
        compose.runOnIdle { model.people.closeSheet() }
        compose.onNodeWithText("Seeds to swap").performClick()
        until("opened, and the page gone") { model.channel == "2" && model.people.pages.isEmpty() }
    }

    private fun thread(state: String, more: String = "") = JSONObject(chat(MESSAGES, more)).put("title", "Best soil for cacti")
        .put("thread", JSONObject("""{"post": true, "place": "questions", $state}""")).toString()

    @Test
    fun aClosedPostSaysSoAndALockedOneHasNoMessageBox() {
        chat = thread(""""closed": true, "canOpen": true""")
        open()
        text("In questions")
        text("This post is closed. Writing in it opens it again.")
        compose.onNode(isHeading() and hasText("Best soil for cacti")).assertExists()
        text("Message Best soil for cacti")
        picture("post-closed")
        compose.onNodeWithText("Reopen").performClick()
        val asked = wait("setThread")
        assertEquals(listOf("10", "open", "header"), listOf("thread", "act", "place").map(asked::getString))

        chat = thread(""""closed": true, "locked": true""", """"canSend": false, """)
        changed("messages")
        text("This post is closed and locked. Only those who manage it can write here.")
        compose.onAllNodesWithText("Reopen").assertCountEquals(0)
        compose.onAllNodes(hasSetTextAction()).assertCountEquals(0)
        compose.runOnIdle { Prefs.look = Prefs.Look.DARK }
        picture("post-locked-dark")
    }

    @Test
    fun aPostsMenusOfferOnlyWhatIsAllowed() {
        chat = thread(""""joined": true, "canClose": true, "canLock": true, "canPin": true""")
        open()
        compose.onNodeWithContentDescription("More").performClick()
        for (name in listOf("Unfollow Post", "Close Post", "Lock Post", "Pin Post")) text(name)
        picture("post-menu")
        compose.onNodeWithText("Lock Post").performClick()
        assertEquals("lock", wait("setThread").getString("act"))

        answers["channelMenu"] = { """{"id": "51", "name": "Best soil for cacti", "server": "5", "me": "1", "roles": true, "manage": true, "thread": {"post": false, "place": "general"}}""" }
        compose.runOnIdle { model.people.show(Sheet.OfChannel("51")) }
        text("Follow Thread")
        text("In #general")
        text("Mute Thread")
        for (name in listOf("Close Thread", "Lock Thread", "Pin Post", "Edit Channel", "Permissions")) compose.onAllNodesWithText(name).assertCountEquals(0)
        picture("thread-hold")
        compose.onNodeWithText("Follow Thread").performClick()
        until("followed") { asked("setThread").last().let { it.getString("act") == "follow" && it.getString("place") == "list" } }
    }

    @Test
    fun whenSomeoneWasLastSeenIsSaidWhereTheirStatusIs() {
        chat = JSONObject(chat(MESSAGES)).put("title", "Ann").put("private", true).put("server", JSONObject.NULL).toString()
        var ago = "5 minutes"
        answers["partner"] = { JSONObject("""{"user": "2", "status": "offline", "lastSeen": "Last seen $ago ago"}""") }
        open()
        text("Last seen 5 minutes ago")
        compose.onNodeWithContentDescription("Offline", useUnmergedTree = true).assertExists()
        picture("dm-last-seen")
        // A minute later it is said anew, without anything being told.
        ago = "6 minutes"
        val before = asked("partner").size
        compose.mainClock.advanceTimeBy(61_000)
        text("Last seen 6 minutes ago")
        assertEquals(before + 1, asked("partner").size)
        compose.runOnIdle { model.showChat(false) }
        compose.waitForIdle()
        compose.mainClock.advanceTimeBy(200_000)
        compose.waitForIdle()
        assertEquals("not while it is out of sight", before + 1, asked("partner").size)

        answers["profile"] = { """{"id": "2", "username": "ann.g", "globalName": "Ann", "global": {"name": "Ann", "avatar": "", "full": ""}, "lastSeen": "Last seen 6 minutes ago"}""" }
        compose.runOnIdle { model.people.openProfile("2", null) }
        text("Offline · Last seen 6 minutes ago")
        text("As seen by this phone", part = true)
        picture("profile-last-seen")
        compose.runOnIdle { model.people.closeSheet() }
        answers["friends"] = { """{"friends": [{"id": "2", "name": "Ann", "username": "ann.g", "avatar": "", "lastSeen": "Last seen 6 minutes ago"},
            {"id": "3", "name": "Sam", "username": "sam", "avatar": ""}]}""" }
        compose.runOnIdle { model.people.open(Page.FriendList) }
        text("All")
        compose.onNodeWithText("All").performClick()
        text("Last seen 6 minutes ago")
        picture("friends-last-seen")
    }

    private companion object {
        const val CACTUS = "https://example.com/cactus.png"
    }
}
