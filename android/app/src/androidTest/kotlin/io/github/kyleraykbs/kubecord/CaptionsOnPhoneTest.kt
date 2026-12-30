package io.github.kyleraykbs.kubecord

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Typeface
import android.os.SystemClock
import android.util.Log
import androidx.core.graphics.createBitmap
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/** What reads the writing in GIFs, with the library itself: that runs on a
 * phone alone. */
@RunWith(AndroidJUnit4::class)
class CaptionsOnPhoneTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    /** White letters with a black edge over a busy picture. */
    private fun meme(text: String): File {
        val bitmap = createBitmap(480, 360)
        val canvas = Canvas(bitmap)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG)
        for (x in 0 until 480 step 24) for (y in 0 until 360 step 24) {
            paint.color = Color.rgb(x * 200 / 480, y * 200 / 360, (x * 7 + y * 5) % 200)
            canvas.drawRect(x.toFloat(), y.toFloat(), x + 24f, y + 24f, paint)
        }
        paint.typeface = Typeface.DEFAULT_BOLD
        paint.textSize = 44f
        paint.textAlign = Paint.Align.CENTER
        for (edge in listOf(true, false)) {
            paint.style = if (edge) Paint.Style.STROKE else Paint.Style.FILL
            paint.strokeWidth = 8f
            paint.color = if (edge) Color.BLACK else Color.WHITE
            canvas.drawText(text, 240f, 330f, paint)
        }
        return File.createTempFile("caption", ".png", context.cacheDir).apply {
            outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
        }
    }

    @Test
    fun aCaptionIsRead() {
        val file = meme("WHEN IT WORKS")
        try {
            Captions.reader(context).use { reader ->
                val began = SystemClock.elapsedRealtime()
                val texts = Captions.pictures(file).flatMap(Captions::ways).map { (grey, width, height) -> reader.read(grey, width, height) }
                Log.i("kubecord", "read in ${SystemClock.elapsedRealtime() - began} ms: $texts")
                assertTrue("read $texts", texts.any { "WHEN IT WORKS" in it.replace(Regex("\\s+"), " ").uppercase() })
            }
        } finally {
            file.delete()
        }
    }
}
