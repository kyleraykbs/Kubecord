package io.github.kyleraykbs.kubecord

import android.content.Intent
import android.content.pm.ActivityInfo
import android.net.Uri
import android.os.Looper
import android.view.View
import android.view.ViewGroup
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebView
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.lifecycle.Lifecycle
import java.lang.reflect.Method
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf

/** A website's video over the chat. Robolectric's web view loads nothing: what
 * it was given and told is looked at. */
@OptIn(ExperimentalTestApi::class)
class WebVideoTest : ChatBench() {
    private fun until(done: () -> Boolean) = compose.waitUntil(60000) {
        shadowOf(Looper.getMainLooper()).idle()
        compose.waitForIdle()
        done()
    }

    private fun find(view: View): WebView? = when (view) {
        is WebView -> view
        is ViewGroup -> (0 until view.childCount).firstNotNullOfOrNull { find(view.getChildAt(it)) }
        else -> null
    }

    private val web get() = windows().firstNotNullOfOrNull(::find)

    /** The chat with a YouTube preview, and its video tapped. */
    private fun play(): WebView {
        chat = chat("""{"id": "1", "key": "1", "name": "Ann", "avatar": "", "millis": 1766390000000, "text": [{"text": "Hello all"}],
            "cards": [{"site": "YouTube", "title": "Ferns", "picture": {"x": 0, "y": 0, "width": 320, "height": 180, "url": "t", "full": "$LINK", "video": true,
            "web": {"player": "$PLAYER", "origin": "https://www.youtube.com", "tall": false}}}]}""")
        answers["webPage"] = { JSONObject("""{"page": "<p>the page</p>", "site": "YouTube", "address": "https://discord.com/"}""") }
        answers["webTold"] = {
            when (val text = it.getString("text")) {
                "title:Ferns at Dawn" -> JSONObject("""{"title": "Ferns at Dawn"}""")
                "error:150" -> "\"refused\""
                else -> if (text.startsWith("state:")) "\"state\"" else "null"
            }
        }
        open()
        assertNull("nothing is loaded before the tap", web)
        assertTrue(asked("webPage").isEmpty())
        compose.onNodeWithContentDescription("Video").performClick()
        until { web != null }
        return web!!
    }

    private fun WebView.says(text: String) {
        val ear = shadowOf(this).getJavascriptInterface("kubecordVideo")
        val tell: Method = ear.javaClass.getMethod("tell", String::class.java).apply { isAccessible = true }
        tell.invoke(ear, text)
    }

    private fun started() = shadowOf(RuntimeEnvironment.getApplication()).nextStartedActivity

    @Test
    fun itPlaysInTheAppAndIsGoneWhenClosed() {
        val web = play()
        val shadow = shadowOf(web)
        assertNull("no other app opens", started())
        assertEquals(PLAYER, asked("webPage").single().getJSONObject("video").getString("player"))
        shadow.lastLoadDataWithBaseURL.run {
            assertEquals("https://discord.com/", baseUrl)
            assertEquals("<p>the page</p>", data)
            assertNull(historyUrl)
        }
        web.settings.run { assertFalse(allowFileAccess || allowContentAccess || mediaPlaybackRequiresUserGesture) }
        web.says("state:1 0")
        web.says("title:Ferns at Dawn")
        compose.waitUntilAtLeastOneExists(hasText("Ferns at Dawn"), 60000)
        picture("web-video")
        // The chat under it stays where it is.
        assertTrue(model.chatShown)
        compose.onNodeWithContentDescription("Close").performClick()
        until { shadow.wasDestroyCalled() }
        assertNull(model.viewing)
        assertTrue(model.chatShown)
    }

    @Test
    fun aRefusedVideoOpensOnItsSite() {
        val web = play()
        web.says("error:150")
        compose.waitUntilAtLeastOneExists(hasText("This video plays only on YouTube itself."), 60000)
        until { shadowOf(web).wasDestroyCalled() || web.parent == null }
        picture("web-video-refused")
        compose.onNodeWithText("Open in YouTube").performClick()
        assertEquals(LINK, started().run { assertEquals(Intent.ACTION_VIEW, action); dataString })
    }

    @Test
    fun aDeadWebViewDoesNotEndTheApp() {
        val web = play()
        web.says("state:1 0")
        compose.runOnIdle { assertTrue(shadowOf(web).webViewClient.onRenderProcessGone(web, null)) }
        compose.waitUntilAtLeastOneExists(hasText("The video did not load."), 60000)
    }

    @Test
    fun onlyTappedLinksOpenAndOutside() {
        val web = play()
        val client = shadowOf(web).webViewClient
        fun goes(to: String, main: Boolean, tapped: Boolean) = client.shouldOverrideUrlLoading(web, object : WebResourceRequest {
            override fun getUrl() = Uri.parse(to)
            override fun isForMainFrame() = main
            override fun isRedirect() = false
            override fun hasGesture() = tapped
            override fun getMethod() = "GET"
            override fun getRequestHeaders() = emptyMap<String, String>()
        })
        compose.runOnIdle {
            assertFalse("the player's own frame", goes(PLAYER, main = false, tapped = false))
            assertTrue(goes("https://example.com/advert", main = true, tapped = false))
            assertNull(started())
            assertTrue(goes("https://www.youtube.com/@ann", main = true, tapped = true))
            assertEquals("https://www.youtube.com/@ann", started().dataString)
            // To YouTube's app, by its own scheme.
            assertTrue(goes("vnd.youtube:abc", main = true, tapped = true))
            assertEquals(LINK, started().dataString)
        }
    }

    @Test
    fun aCallAndLeavingTheAppPauseIt() {
        val web = play()
        val shadow = shadowOf(web)
        web.says("state:1 0")
        until { asked("webTold").isNotEmpty() }
        assertNull(shadow.lastEvaluatedJavascript)
        model.onEvent("""{"type": "ring", "channel": "30", "name": "Sam"}""")
        until { shadow.lastEvaluatedJavascript == "pause()" }
        compose.activityRule.scenario.moveToState(Lifecycle.State.CREATED)
        until { shadow.wasOnPauseCalled() }
        compose.activityRule.scenario.moveToState(Lifecycle.State.RESUMED)
        until { shadow.wasOnResumeCalled() }
    }

    @Test
    fun fullScreenTurnsThePhoneAndBackLeavesItFirst() {
        val web = play()
        web.says("state:1 0")
        val chrome = shadowOf(web).webChromeClient
        val before = compose.activity.requestedOrientation
        var left = 0
        compose.runOnIdle {
            chrome.onShowCustomView(View(compose.activity), WebChromeClient.CustomViewCallback { left++ })
        }
        until { compose.activity.requestedOrientation == ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE }
        compose.runOnIdle { compose.activity.onBackPressedDispatcher.onBackPressed() }
        until { compose.activity.requestedOrientation == before }
        assertEquals(1, left)
        assertTrue("the video is still there", model.viewing != null)
        compose.runOnIdle { compose.activity.onBackPressedDispatcher.onBackPressed() }
        until { model.viewing == null }
        assertTrue("and then the chat", model.chatShown)
        until { shadowOf(web).wasDestroyCalled() }
    }

    @Test
    fun anotherChatFromOutsideTakesItAway() {
        val web = play()
        // A tapped notification.
        compose.runOnIdle { model.openChannel("11") }
        until { shadowOf(web).wasDestroyCalled() }
        assertNull(model.viewing)
    }

    @Test
    fun sitesAreNotToldThePhone() {
        assertEquals(
            "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Mobile Safari/537.36",
            plainAgent("Mozilla/5.0 (Linux; Android 16; Pixel 7 Build/BP2A.250805.005; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/143.0.0.0 Mobile Safari/537.36"),
        )
    }

    private companion object {
        const val LINK = "https://www.youtube.com/watch?v=abc"
        const val PLAYER = "https://www.youtube.com/embed/abc?autoplay=1"
    }
}
