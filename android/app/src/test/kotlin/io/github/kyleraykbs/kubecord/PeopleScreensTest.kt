package io.github.kyleraykbs.kubecord

import android.app.Application
import android.graphics.Bitmap
import android.graphics.Canvas
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** The screens about people, servers and the inbox, from made-up answers. */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], application = Application::class, qualifiers = "w412dp-h892dp-420dpi")
class PeopleScreensTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val asked = CopyOnWriteArrayList<JSONObject>()

    /** What the next requests of a kind answer instead. */
    private val answers = mutableMapOf<String, String>()

    private val model by lazy {
        AppModel(TokenStore(RuntimeEnvironment.getApplication()), bridge = { request ->
            val request = JSONObject(request)
            asked += request
            val what = request.getString("do")
            answers[what] ?: PEOPLE[what] ?: "null"
        })
    }

    private fun changed(vararg what: String) =
        model.onEvent("""{"type": "changed", "what": [${what.joinToString { "\"$it\"" }}]}""")

    private fun home() {
        changed("session", "servers", "dms", "people")
        compose.setContent { KubecordTheme { HomeScreen(model) } }
        compose.waitUntilAtLeastOneExists(hasText("Ann"))
    }

    /** What a sheet holds, drawn without the sheet: that is another window. */
    private fun sheet(content: @Composable () -> Unit) {
        changed("session", "servers", "dms", "people")
        compose.setContent {
            KubecordTheme {
                Surface(Modifier.fillMaxSize()) { Column(Modifier.verticalScroll(rememberScrollState())) { content() } }
            }
        }
    }

    private fun picture(name: String) {
        compose.waitForIdle()
        val file = File("build/screens/$name.png").apply { parentFile!!.mkdirs() }
        file.outputStream().use {
            // A dialog is a window of its own, over the others.
            val global = Class.forName("android.view.WindowManagerGlobal")
            val views = global.getDeclaredField("mViews").apply { isAccessible = true }.get(global.getMethod("getInstance").invoke(null)) as List<*>
            val view = views.last() as android.view.View
            val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
            compose.runOnUiThread { view.draw(Canvas(bitmap)) }
            bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)
        }
    }

    private fun wait(what: String): JSONObject {
        compose.waitUntil(what) { asked.any { it.getString("do") == what } }
        return asked.last { it.getString("do") == what }
    }

    @Test
    fun friends() {
        home()
        picture("people-home")
        compose.onNodeWithText("Friends").performClick()
        compose.waitUntilAtLeastOneExists(hasText("repotting", substring = true))
        picture("people-friends")
        compose.onNodeWithText("Pending · 1").performClick()
        compose.onNodeWithContentDescription("Accept kim").performClick()
        val accepted = wait("befriend")
        assertEquals("4 friends", accepted.getString("user") + " " + accepted.getString("place"))
        picture("people-pending")
        // The safety limits ask first; yes sends it again.
        answers["addFriend"] = """{"ask": {"title": "Send Another Friend Request?", "text": "That is a lot of requests."}}"""
        compose.onNodeWithContentDescription("Add Friend").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Send Request"))
        compose.onNodeWithText("Username").performTextInput("zed")
        compose.onNodeWithText("Send Request").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Do It Anyway"))
        answers.remove("addFriend")
        compose.onNodeWithText("Do It Anyway").performClick()
        compose.waitUntil { asked.last { it.getString("do") == "addFriend" }.optBoolean("anyway") }
    }

    @Test
    fun aProfile() {
        sheet { ProfileView(model) }
        compose.runOnIdle { model.people.openProfile("2", "5") }
        compose.waitUntilAtLeastOneExists(hasText("Annie"))
        picture("people-profile")
        compose.onNodeWithText("Main Profile").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Ann"))
        compose.onNodeWithText("Message").performClick()
        assertEquals("2", wait("message").getString("user"))
        compose.onNodeWithContentDescription("More").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Block"))
        compose.onNodeWithText("Block").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Block Annie?"))
        assertTrue("blocking asks first", asked.none { it.getString("do") == "block" })
        compose.onNodeWithText("Block").performClick()
        assertEquals("2", wait("block").getString("user"))
    }

    @Test
    fun theBoardWhatTheyDoAndDid() {
        assertEquals(listOf("0:07", "4:05", "26:03:09"), listOf(7L, 245L, 93_789L).map { running(1_000, 1_000 + it * 1000) })
        val since = System.currentTimeMillis() - 3_723_000
        answers["profile"] = """{"id": "2", "username": "ann", "globalName": "Ann", "global": {"name": "Ann", $LOOK}, "status": "online", "line": {"text": "Playing Celeste"},
            "relation": "friend", "created": 1500000000000, "friends": [{"id": "3", "name": "sam", "status": "idle"}], "servers": [],
            "board": [{"title": "Favorite game", "lines": true, "games": [{"name": "Risk of Rain 2", "comment": "A thousand hours and still not bored of it.", "tags": ["Obsessed", "Open to teach"]}]},
                {"title": "Games I like", "games": [{"name": "Deadlock", "cover": "icon", "small": true}, {"name": "Chess", "made": "Somebody · 1475", "about": "Two armies on sixty-four squares.", "themes": "War, Board"}, {"name": "A Game With a Very Long Name Indeed"}, {"name": "Go"}]}],
            "doing": [{"title": "Celeste", "subtitle": "Chapter 7", "badges": [{"sign": "game", "text": "Playing"}], "since": $since}],
            "recent": [{"title": "Pay & Display", "subtitle": "Lovejoy", "badges": [{"sign": "music", "text": "3h ago"}]},
                {"title": "Risk of Rain 2", "badges": [{"sign": "game", "text": "2d ago"}, {"sign": "streak", "text": "6x Streak"}]},
                {"title": "Island Beekeeper", "badges": [{"sign": "game", "text": "7d ago"}, {"sign": "newPlayer", "text": "New Player"}, {"sign": "trending", "text": "Trending"}, {"sign": "marathon", "text": "4h Marathon"}]},
                {"title": "Overgeared", "subtitle": "Comrades in the Guild", "badges": [{"sign": "screen", "text": "1d ago"}, {"sign": "episode", "text": "S1 E9"}]},
                {"title": "Deadlock", "badges": [{"sign": "trophy", "text": "39h this week"}]}]}"""
        sheet { ProfileView(model) }
        compose.runOnIdle { model.people.openProfile("2", null) }
        // It opens on what they say of themselves; the Board waits further on.
        compose.waitUntilAtLeastOneExists(hasText("Member Since"))
        compose.onNodeWithText("Games I like").assertDoesNotExist()
        val left = listOf("Profile", "Mutual Friends", "Mutual Servers", "Board", "Activity")
            .map { compose.onNodeWithText(it).fetchSemanticsNode().positionInRoot.x }
        assertEquals(left.sorted(), left)
        picture("profile-info")
        compose.onNodeWithText("Board").performScrollTo().performClick()
        compose.waitUntilAtLeastOneExists(hasText("Games I like"))
        compose.onNodeWithContentDescription("Go").performScrollTo()
        picture("profile-board")
        compose.onNodeWithContentDescription("Chess").performClick()
        compose.onNodeWithText("Two armies on sixty-four squares.").assertExists()
        picture("board-game")
        compose.onNodeWithText("Close").performClick()
        compose.onNodeWithText("Activity").performScrollTo().performClick()
        compose.waitUntilAtLeastOneExists(hasText("1:02:0", substring = true))
        compose.onNodeWithText("39h this week").performScrollTo()
        picture("profile-activity")
        compose.onNodeWithText("Mutual Servers").performScrollTo().performClick()
        compose.waitUntilAtLeastOneExists(hasText("No mutual servers"))
        compose.onNodeWithText("Mutual Friends").performScrollTo().performClick()
        compose.waitUntilAtLeastOneExists(hasText("sam"))
    }

    @Test
    fun addingABotsApp() {
        val app = AddingApp("Beekeeper", "Add it to a server, or to your apps to use its commands anywhere.", listOf(Named("5", "Garden"), Named("6", "Pond")), 1, true)
        sheet { AddAppView(model.people, app) }
        picture("add-app")
        compose.onNodeWithText("Add to Server").performClick()
        assertEquals("6", wait("installApp").getString("server"))
        compose.onNodeWithText("Add to My Apps").performClick()
        compose.waitUntil { asked.last { it.getString("do") == "installApp" }.isNull("server") }
    }

    @Test
    fun membersOfAServer() {
        home()
        compose.runOnIdle { model.people.open(Page.MemberList("20")) }
        compose.waitUntilAtLeastOneExists(hasText("GARDENERS — 1"))
        picture("people-members")
        compose.onNodeWithContentDescription("Back").performClick()
        wait("membersClosed")
        compose.waitUntil { model.people.pages.isEmpty() }
    }

    @Test
    fun aDmsMenu() {
        home()
        compose.onNodeWithText("Ann").performTouchInput { longClick() }
        compose.waitUntilAtLeastOneExists(hasText("Close Conversation"))
        compose.onNodeWithText("Pin").performClick()
        assertEquals("10", wait("pinDm").getString("channel"))
        compose.waitUntil { model.people.sheet == null }
        compose.onNodeWithText("Book Club").performTouchInput { longClick() }
        compose.waitUntilAtLeastOneExists(hasText("Leave Group"))
        compose.onNodeWithText("Leave Group").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Leave Book Club?"))
        assertTrue("leaving asks first", asked.none { it.getString("do") == "closeDm" })
    }

    @Test
    fun pickingFriendsForAGroup() {
        home()
        compose.onNodeWithContentDescription("New Message").performClick()
        compose.waitUntilAtLeastOneExists(hasText("9 more can be added"))
        compose.onNodeWithText("sam.g").performClick()
        compose.onNodeWithText("lee77").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Create Group"))
        picture("people-pick")
        compose.onNodeWithText("Create Group").performClick()
        assertEquals("""["3","6"]""", wait("gather").getJSONArray("people").toString())
    }

    @Test
    fun ownStatusAndProfile() {
        sheet { YouView(model) }
        compose.waitUntilAtLeastOneExists(hasText("in the shed"))
        compose.waitUntilAtLeastOneExists(hasText("Sky"))
        picture("people-you")
        compose.onNodeWithText("Do Not Disturb").performClick()
        assertEquals("dnd", wait("setStatus").getString("status"))
        compose.onNodeWithText("Clear").performClick()
        assertEquals("", wait("setCustomStatus").getString("text"))
        compose.onNodeWithText("Sky").performClick()
        assertEquals("60", wait("switchAccount").getString("account"))
        compose.onNodeWithContentDescription("Log Out of Robin").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Log out of Robin?"))
        assertTrue("logging out asks first", asked.none { it.getString("do") == "logOut" })
    }

    /** A tapped notification of the other account: it is switched to, and its conversation opens. */
    @Test
    fun aNotificationOfTheOtherAccount() {
        home()
        compose.runOnIdle { model.openFromOutside("60/77") }
        assertEquals("60", wait("switchAccount").getString("account"))
        compose.waitForIdle()
        assertTrue("not in this account", asked.none { it.getString("do") == "openChannel" })
        answers["session"] = PEOPLE.getValue("session").replace("\"main\"", "\"60\"")
        answers["chat"] = """{"id": "77", "title": "Pat"}"""
        model.onEvent("""{"type": "switched", "account": "60"}""")
        changed("session", "servers")
        compose.waitUntilAtLeastOneExists(hasText("#Pat"))
        assertEquals("77", wait("openChannel").getString("channel"))
    }

    @Test
    fun editingTheProfile() {
        home()
        compose.runOnIdle { model.people.open(Page.EditProfile()) }
        compose.waitUntilAtLeastOneExists(hasText("Display Name"))
        model.onEvent("""{"type": "myBio", "text": "I dig."}""")
        compose.waitUntilAtLeastOneExists(hasText("I dig."))
        compose.onNodeWithText("they/them").performTextInput("!")
        picture("people-edit")
        compose.onNodeWithText("Save").performClick()
        val saved = wait("saveProfile")
        assertTrue("only what changed", saved.isNull("name") && saved.isNull("bio") && saved.isNull("avatar") && !saved.isNull("pronouns"))
    }

    @Test
    fun theInbox() {
        home()
        compose.onNodeWithContentDescription("Inbox").performClick()
        compose.waitUntilAtLeastOneExists(hasText("#general · Garden"))
        picture("inbox-unreads")
        compose.onNodeWithText("Show Messages").performClick()
        assertEquals("21", wait("showUnread").getString("channel"))
        compose.onNodeWithText("Mentions").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Sunday", substring = true))
        picture("inbox-mentions")
        assertTrue(wait("inboxTab").has("mentions"))
        compose.onNodeWithContentDescription("Remove Mention").performClick()
        assertEquals("900", wait("removeMention").getString("message"))
        // Tapped, it opens at the message.
        answers["chat"] = """{"id": "20", "title": "general"}"""
        compose.onNodeWithText("Sunday", substring = true).performClick()
        compose.waitForIdle()
        assertEquals("20", wait("openChannel").getString("channel"))
        assertEquals("900", wait("jump").getString("message"))
        assertTrue(model.people.pages.isEmpty())
    }

    @Test
    fun aServersMenus() {
        var shown = 0
        sheet { if (shown == 0) ServerMenuView(model) else ServerNotificationsView(model.people) }
        compose.runOnIdle { model.people.show(Sheet.OfServer("5")) }
        compose.waitUntilAtLeastOneExists(hasText("Leave Server"))
        picture("server-menu")
        compose.onNodeWithText("Mute Server").performClick()
        compose.waitUntilAtLeastOneExists(hasText("For 3 Hours"))
        picture("server-mute")
        compose.onNodeWithText("For 1 Hour").performClick()
        val set = wait("muteFor")
        assertEquals("5 3600", set.getString("server") + " " + set.getInt("seconds"))
        answers["serverMenu"] = """{"id": "5", "name": "Garden", "muted": true, "mutedUntil": 1766390000000}"""
        changed("servers")
        compose.waitUntilAtLeastOneExists(hasText("Muted until", substring = true))
        compose.onNodeWithText("Unmute Server").performClick()
        compose.waitUntil { asked.last { it.getString("do") == "muteFor" }.isNull("seconds") }
        compose.onNodeWithText("Leave Server").performClick()
        compose.waitUntilAtLeastOneExists(hasText("Leave Garden?"))
        assertTrue("leaving asks first", asked.none { it.getString("do") == "leaveServer" })
    }

    @Test
    fun notificationSettings() {
        sheet {
            ServerNotificationsView(model.people)
            ChannelMenuView(model)
        }
        compose.runOnIdle {
            model.people.show(Sheet.ServerNotifications("5"))
            model.people.show(Sheet.OfChannel("20"))
        }
        compose.waitUntilAtLeastOneExists(hasText("Use Server Default"))
        compose.waitUntilAtLeastOneExists(hasText("Hide Muted Channels"))
        picture("server-notifications")
        // The server's own, and under it the channel's.
        compose.onAllNodesWithText("Only @mentions").assertCountEquals(2)
        compose.onAllNodesWithText("Only @mentions")[0].performClick()
        assertEquals("5 1", wait("serverLevel").let { it.getString("server") + " " + it.getInt("level") })
        compose.onAllNodesWithText("Only @mentions")[1].performScrollTo().performClick()
        assertEquals(1, wait("channelLevel").getInt("level"))
    }

    @Test
    fun invites() {
        val sheet = Sheet.Invite("5", "20")
        sheet { InviteView(model.people, sheet) }
        compose.waitUntilAtLeastOneExists(hasText("Create Link"))
        compose.onNodeWithText("Create Link").performClick()
        val made = wait("createInvite")
        assertEquals("20 5 0", "${made.getString("channel")} ${made.getInt("age")} ${made.getInt("uses")}")
        model.onEvent("""{"type": "invite", "link": "https://discord.gg/roses"}""")
        compose.waitUntilAtLeastOneExists(hasText("https://discord.gg/roses"))
        picture("server-invite")
    }

    @Test
    fun joiningAServer() {
        sheet { AddServerView(model.people) }
        compose.onNodeWithText("Invite Link").performTextInput("discord.gg/roses")
        compose.onNodeWithText("Look Up").performClick()
        wait("lookUpInvite")
        model.onEvent("""{"type": "invited", "server": "6", "name": "Rose Club", "members": 12, "online": 3, "joined": false}""")
        compose.waitUntilAtLeastOneExists(hasText("Rose Club"))
        picture("server-join")
        compose.onNodeWithText("Join").performClick()
        wait("joinServer")
        // It opens once it is in the list.
        model.onEvent("""{"type": "openServer", "server": "5"}""")
        compose.waitUntil { model.server?.id == "5" }
    }

    private companion object {
        const val ANN = """{"id": "2", "name": "Ann", "username": "ann", "avatar": "", "status": "online-mobile", "line": {"text": "repotting", "emoji": "🌱"}}"""
        const val SAM = """{"id": "3", "name": "sam", "username": "sam.g", "avatar": "", "status": "idle"}"""
        const val LEE = """{"id": "6", "name": "lee", "username": "lee77", "avatar": "", "status": "offline"}"""
        const val LOOK = """"avatar": "", "full": "", "color": 3066993"""
        val PEOPLE = mapOf(
            "accounts" to """[{"key": "main", "front": true, "name": "Robin", "username": "robin.b"}, {"key": "60", "name": "Sky", "username": "sky", "mentions": 3}]""",
            "session" to """{"signedIn": true, "account": "main", "ready": true, "connection": "Connected", "name": "Robin", "id": "1", "username": "robin.b",
                "status": "online", "line": {"text": "in the shed", "emoji": "🐝"}, "emoji": "🐝"}""",
            "servers" to """[{"servers": [{"id": "5", "name": "Garden", "unread": true}]}]""",
            "dms" to """[{"id": "10", "name": "Ann", "line": {"text": "Playing Celeste"}, "status": "online-mobile", "user": "2", "unread": true, "mentions": 1},
                {"id": "11", "name": "Book Club", "people": 3, "pinned": true}, {"id": "12", "name": "sam", "status": "idle", "user": "3", "muted": true}]""",
            "friends" to """{"friends": [$ANN, $SAM, $LEE], "incoming": [{"id": "4", "name": "kim", "username": "kim", "avatar": ""}],
                "outgoing": [{"id": "7", "name": "pat", "username": "pat", "avatar": ""}], "blocked": [], "requests": 2}""",
            "pickFriends" to """{"members": 1, "most": 10, "friends": [$ANN, $SAM, $LEE]}""",
            "members" to """{"title": "Garden", "server": "5", "total": 40, "online": 7, "rows": [{"header": "GARDENERS — 1"},
                {"id": "2", "name": "Annie", "color": 3066993, "status": "online-mobile", "line": {"text": "repotting", "emoji": "🌱"}},
                {"header": "ONLINE — 2"}, {"id": "9", "name": "zed", "status": "idle", "bot": true}, {"id": "3", "name": "sam", "status": "dnd"},
                {"header": "OFFLINE — 1"}, {"id": "6", "name": "lee", "status": "offline"}]}""",
            "profile" to """{"id": "2", "username": "ann", "globalName": "Ann", "server": {"name": "Annie", $LOOK, "bio": [{"text": "Mostly "}, {"text": "roses", "style": 1}], "pronouns": "she/her"},
                "serverId": "5", "serverName": "Garden", "global": {"name": "Ann", $LOOK}, "status": "online-mobile", "devices": ["Mobile"],
                "line": {"text": "repotting", "emoji": "🌱"}, "relation": "friend", "created": 1500000000000, "joined": 1700000000000, "friendsSince": 1710000000000,
                "roles": [{"name": "Gardeners", "color": 3066993}, {"name": "Early Birds", "color": 0}], "note": "from the market",
                "doing": [{"title": "A Song", "subtitle": "A Band", "badges": [{"sign": "music", "text": "Listening to Spotify"}]}], "recent": [],
                "connections": [{"service": "GitHub", "name": "annx", "url": "https://github.com/annx", "verified": true}],
                "friends": [{"id": "3", "name": "sam", "status": "idle"}], "servers": [{"id": "5", "name": "Garden", "detail": "Annie"}],
                "groups": [{"id": "11", "name": "Book Club"}]}""",
            "myProfile" to """{"username": "robin.b", "globalName": "Robin", "name": "Robin", "avatar": "", "pronouns": "they/them"}""",
            "inboxTab" to "false",
            "unreads" to """[{"channel": "20", "place": "#general · Garden", "mentions": 2, "earlier": 7, "messages": [
                {"id": "1", "name": "Annie", "color": 3066993, "avatar": "", "millis": 1700000000000, "text": [{"text": "The beans are up!"}]},
                {"id": "2", "name": "sam", "avatar": "", "millis": 1700000060000, "text": [{"text": "Look"}], "attached": true}]},
                {"channel": "21", "place": "#seeds · Garden", "messages": []}]""",
            "mentions" to """{"mentions": [{"channel": "20", "place": "#general · Garden", "message": {"id": "900", "name": "Annie", "avatar": "",
                "millis": 1700000000000, "text": [{"text": "@Robin", "mention": 0}, {"text": " are you there on Sunday?"}]}}], "loading": false}""",
            "serverMenu" to """{"id": "5", "name": "Garden", "canInvite": true, "unread": true}""",
            "channelMenu" to """{"id": "20", "name": "general", "unread": true, "canInvite": true, "server": "5"}""",
            "inviteChoices" to """{"channels": [{"id": "20", "name": "general"}, {"id": "21", "name": "seeds"}],
                "ages": ["30 minutes", "1 hour", "6 hours", "12 hours", "1 day", "7 days", "30 days", "Never"], "age": 5, "uses": ["No limit", "1 use"]}""",
        )
    }
}
