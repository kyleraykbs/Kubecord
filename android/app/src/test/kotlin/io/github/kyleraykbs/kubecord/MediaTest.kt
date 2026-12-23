package io.github.kyleraykbs.kubecord

import android.app.Application
import java.util.Base64
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], application = Application::class)
class MediaTest {
    private val gif = Base64.getDecoder().decode("R0lGODlhIAAQAPcfMQAAACQAAEgAAGwAAJAAALQAANgAAPwAAAAkACQkAEgkAGwkAJAkALQkANgkAPwkAABIACRIAEhIAGxIAJBIALRIANhIAPxIAABsACRsAEhsAGxsAJBsALRsANhsAPxsAACQACSQAEiQAGyQAJCQALSQANiQAPyQAAC0ACS0AEi0AGy0AJC0ALS0ANi0APy0AADYACTYAEjYAGzYAJDYALTYANjYAPzYAAD8ACT8AEj8AGz8AJD8ALT8ANj8APz8AAAAVSQAVUgAVWwAVZAAVbQAVdgAVfwAVQAkVSQkVUgkVWwkVZAkVbQkVdgkVfwkVQBIVSRIVUhIVWxIVZBIVbRIVdhIVfxIVQBsVSRsVUhsVWxsVZBsVbRsVdhsVfxsVQCQVSSQVUiQVWyQVZCQVbSQVdiQVfyQVQC0VSS0VUi0VWy0VZC0VbS0Vdi0Vfy0VQDYVSTYVUjYVWzYVZDYVbTYVdjYVfzYVQD8VST8VUj8VWz8VZD8VbT8Vdj8Vfz8VQAAqiQAqkgAqmwAqpAAqrQAqtgAqvwAqgAkqiQkqkgkqmwkqpAkqrQkqtgkqvwkqgBIqiRIqkhIqmxIqpBIqrRIqthIqvxIqgBsqiRsqkhsqmxsqpBsqrRsqthsqvxsqgCQqiSQqkiQqmyQqpCQqrSQqtiQqvyQqgC0qiS0qki0qmy0qpC0qrS0qti0qvy0qgDYqiTYqkjYqmzYqpDYqrTYqtjYqvzYqgD8qiT8qkj8qmz8qpD8qrT8qtj8qvz8qgAA/yQA/0gA/2wA/5AA/7QA/9gA//wA/wAk/yQk/0gk/2wk/5Ak/7Qk/9gk//wk/wBI/yRI/0hI/2xI/5BI/7RI/9hI//xI/wBs/yRs/0hs/2xs/5Bs/7Rs/9hs//xs/wCQ/ySQ/0iQ/2yQ/5CQ/7SQ/9iQ//yQ/wC0/yS0/0i0/2y0/5C0/7S0/9i0//y0/wDY/yTY/0jY/2zY/5DY/7TY/9jY//zY/wD8/yT8/0j8/2z8/5D8/7T8/9j8//z8/yH/C05FVFNDQVBFMi4wAwEAAAAh+QQEFAAfACwAAAAAIAAQAAAI4wABCARwoOCBYwiPAVsI7IfDHzgi4jiAr+K/i/8GEiyIL6FChg8hSuSID2PGgSQ9Mmz4UOJEjiY1pky4MqRLgyUxyqzYkSbIliMNxkTJU+VPhzeF6iRa0ehCm0ELDhVIsanPp0AjGjwwlWDRqyyRRuW6lOpXhDWzvpRa1qtVtEdFRnyg9OLOtx+xitVa99+BBx9O3HDYg4eOHDjw4MFVER46bNCQBRNGzBjCQ4eOFAR84sUPHz12HE68mDE8cJCBTSZWzDJmzX8De/4RerRixvgcp17d+tjrIzI5Og0r96VFjAEBACH5BAUUAAEALAAABAAgAAsAAAh6AAMIHEiwYMEcAx8YXMiwocOHECNKnEjRoMKKDRFipHhgY7CHFws++HDixo8APXboyIEDTwBc+ALAS4cNGrJgy4gVOxbgUIAjCkeeePHDR8qVLV8GwAcPXE1gwYTpPHbs0JEjHYWaNMoDqUuYMp1Cgyq1mLGqPwMcCAgAIfkEBRQAAQAsAAAEACAACwAACIQAAwgcSLBgQRwDDxhcyLBhgAcOI0qcODEHxYsGFWJ0iFAgxI0gLwKLqLHghxM3fgTosUNHDhx4AuDCFwAeOGzRkAVbRszZsQCHjhxReOHkix8+ePDQgQOmTHz4bGJDBizYsGHFfh4SqPDByZQ+WLqEiQuXQKnQqgojVszYsaBHAhy4EBAAOw==")
    private val png = Base64.getDecoder().decode("iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAACXBIWXMAAAABAAAAAQBPJcTWAAAAEklEQVR4nGP8y4AdsOAQH6QSANErARssm0F5AAAAAElFTkSuQmCC")

    @Test
    fun onlyMovingPicturesArePlayed() = runBlocking {
        Media.source = { if (it.endsWith("gif")) gif else png }
        assertNotNull(Media.load("https://example.com/a.gif"))
        assertNotNull(Media.player("https://example.com/a.gif"))
        assertNull(Media.player("https://example.com/a.png"))
        assertTrue(Media.moves(gif))
        assertFalse(Media.moves(png))
        assertFalse(Media.moves(ByteArray(0)))
    }

    @Test
    fun aVideoIsReadInParts() {
        val whole = ByteArray(RemoteFile.PART.toInt() + 100) { (it % 251).toByte() }
        val asked = mutableListOf<Long>()
        RemoteFile.source = { _, start, end ->
            asked += start
            java.nio.ByteBuffer.allocate(8).putLong(whole.size.toLong()).array() +
                whole.copyOfRange(start.toInt(), minOf(end.toInt() + 1, whole.size))
        }
        val file = RemoteFile("https://example.com/v.mp4")
        assertEquals(whole.size.toLong(), file.size)
        val read = java.io.ByteArrayOutputStream()
        val buffer = ByteArray(70_000)
        while (true) {
            val count = file.readAt(read.size().toLong(), buffer, 0, buffer.size)
            if (count < 0) break
            read.write(buffer, 0, count)
        }
        assertTrue(whole.contentEquals(read.toByteArray()))
        assertEquals(listOf(0L, RemoteFile.PART), asked)
        assertEquals("1:05", playTime(65_400))
        assertEquals("1:02:05", playTime(3_725_000))
    }

    @Test
    fun aClipIsDownloadedOnce() = runBlocking {
        var downloads = 0
        Media.source = { downloads++; byteArrayOf(1, 2, 3) }
        val folder = RuntimeEnvironment.getApplication().cacheDir.resolve("clips").apply { mkdirs() }
        Media.cacheIn(folder)
        assertEquals(3L, Media.clip("https://example.com/b.mp4")?.length())
        assertNotNull(Media.clip("https://example.com/b.mp4"))
        assertEquals(1, downloads)
    }
}
