package io.github.kyleraykbs.kubecord

import android.graphics.Bitmap
import android.graphics.Color
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.click
import androidx.compose.ui.test.doubleClick
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeLeft
import androidx.compose.ui.test.swipeRight
import java.io.ByteArrayOutputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Several pictures in one message, opened. */
class AlbumTest : ChatBench() {
    private fun one(n: Int, more: String = "") =
        """{"x": ${n * 90}, "y": 0, "width": 88, "height": 88, "url": "small$n", "full": "large$n", "alt": "Flower $n"$more}"""

    private fun start(vararg pictures: String) {
        Media.source = { url ->
            val color = when (url.last()) { '0' -> Color.RED; '1' -> Color.GREEN; '2' -> Color.BLUE; else -> Color.YELLOW }
            val bitmap = Bitmap.createBitmap(90, 120, Bitmap.Config.ARGB_8888).apply { eraseColor(color) }
            ByteArrayOutputStream().also { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
        }
        chat = chat("""{"id": "1", "key": "1", "name": "Ann", "avatar": "", "millis": 1766390000000, "text": [{"text": "Hello all"}],
            "pictures": [${pictures.joinToString()}], "picturesHeight": 88}""")
        open()
    }

    private fun at(n: Int, of: Int) {
        compose.waitForIdle()
        for (other in 1..of) compose.onNodeWithContentDescription("$other of $of").run { if (other == n) assertIsSelected() else assertIsNotSelected() }
    }

    private fun swipe(left: Boolean) = compose.onRoot().performTouchInput { if (left) swipeLeft() else swipeRight() }

    @Test
    fun theOthersAreASwipeOrATapAway() {
        start(one(0), one(1), one(2), one(3))
        compose.onNodeWithContentDescription("Flower 1").performClick()
        at(2, 4)
        picture("album")
        swipe(left = true)
        at(3, 4)
        swipe(left = false)
        swipe(left = false)
        at(1, 4)
        // There is none before the first, and the chat stays open.
        swipe(left = false)
        at(1, 4)
        assertEquals(true, model.chatShown)
        compose.onNodeWithContentDescription("4 of 4").performClick()
        at(4, 4)
        // A larger one is moved about, not left.
        compose.onRoot().performTouchInput { doubleClick(center) }
        compose.waitForIdle()
        swipe(left = false)
        at(4, 4)
        compose.onRoot().performTouchInput { doubleClick(center) }
        compose.waitForIdle()
        swipe(left = false)
        at(3, 4)
        compose.onRoot().performTouchInput { click(center) }
        compose.mainClock.advanceTimeBy(1000)
        compose.waitForIdle()
        assertNull(model.viewing)
    }

    @Test
    fun aSpoilerStaysCoveredUntilItIsTapped() {
        start(one(0), one(1, """, "spoiler": true"""))
        compose.onNodeWithContentDescription("Flower 0").performClick()
        at(1, 2)
        swipe(left = true)
        at(2, 2)
        picture("album-spoiler")
        // One in the chat behind, one here.
        assertEquals(2, compose.onAllNodesWithText("Spoiler").fetchSemanticsNodes().size)
        assertEquals("nothing to save yet", 0, compose.onAllNodesWithContentDescription("Save").fetchSemanticsNodes().size)
        compose.onRoot().performTouchInput { click(center) }
        compose.waitForIdle()
        assertEquals(1, compose.onAllNodesWithText("Spoiler").fetchSemanticsNodes().size)
        compose.onNodeWithContentDescription("Save").assertExists()
    }

    @Test
    fun aPictureAloneHasNoStrip() {
        start(one(0))
        compose.onNodeWithContentDescription("Flower 0").performClick()
        compose.waitForIdle()
        assertEquals(0, compose.onAllNodesWithContentDescription("1 of 1").fetchSemanticsNodes().size)
        compose.onNodeWithContentDescription("Save").assertExists()
    }
}
