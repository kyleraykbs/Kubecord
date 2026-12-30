package io.github.kyleraykbs.kubecord

import android.graphics.Bitmap
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.layer.GraphicsLayer
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.graphics.rememberGraphicsLayer
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.time.Instant
import java.time.ZoneId
import java.util.zip.CRC32
import java.util.zip.Deflater
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable

/** Messages drawn for a picture to share, not for the screen: nothing moves,
 * nothing is asked of Discord, and pictures are there at once. */
class Export(val times: Boolean) {
    /** What is still loading. */
    var waiting by mutableIntStateOf(0)

    /** Asks for the lines to be drawn again, and is told when they are. */
    var wanted by mutableStateOf<CompletableDeferred<Unit>?>(null)
}

val LocalExport = staticCompositionLocalOf<Export?> { null }

/** A picture to share waits until this is [here]. */
@Composable
fun Awaited(here: Boolean) {
    val export = LocalExport.current ?: return
    if (!here) DisposableEffect(export) {
        export.waiting++
        onDispose { export.waiting-- }
    }
}

/** A picture being drawn from the messages the Rust side holds ready. */
class Drawing(val count: Int, val options: ShareOptions, val place: (Int) -> File) {
    /** How many messages are in it so far. */
    var at by mutableIntStateOf(0)
    val done = CompletableDeferred<List<File>>()
}

/** One line of the picture. */
@Serializable
data class Shown(val row: MessageRow? = null, val skipped: String? = null, val redacted: List<Int>? = null)

/** As wide as a phone's chat, and in pixels as the desktop's pictures are. */
private const val WIDE = 400
private const val PIXELS = 760
/** Taller than this is drawn at 1×, and that again in parts. */
private const val TALLEST = 30_000
private const val TILE = 2048
/** The longest it waits for the pictures of a few messages. */
private const val PATIENCE = 5_000_000_000L

/**
 * Draws the picture, out of sight: a few messages are laid out at a time,
 * drawn in strips, and written away before the next, so its length costs no
 * memory.
 */
@Composable
fun SharePainter(drawing: Drawing, talk: ChatModel) {
    val export = remember(drawing) { Export(drawing.options.times) }
    var density by remember(drawing) { mutableFloatStateOf(PIXELS.toFloat() / WIDE * if (drawing.options.highResolution) 2 else 1) }
    var lines by remember(drawing) { mutableStateOf<Lines?>(null) }
    val whole = rememberGraphicsLayer()
    val strip = rememberGraphicsLayer()
    val back = MaterialTheme.colorScheme.surface

    Box(Modifier.size(1.dp).clipToBounds().clearAndSetSemantics { }) {
        CompositionLocalProvider(LocalDensity provides Density(density, 1f), LocalExport provides export, LocalHold provides null) {
            Column(
                Modifier.layout { content, _ ->
                    val wide = (WIDE * density).roundToInt()
                    val placed = content.measure(Constraints(minWidth = wide, maxWidth = wide))
                    layout(0, 0) { placed.place(0, 0) }
                }.drawWithContent {
                    val now = export.wanted
                    whole.record { this@drawWithContent.drawContent() }
                    now?.complete(Unit)
                },
            ) {
                lines?.let { now ->
                    now.list.forEachIndexed { index, line ->
                        key(now.from + index) {
                            Column(Modifier.onSizeChanged { now.heights[index] = it.height }) {
                                if (now.from + index == 0) Spacer(Modifier.height(10.dp))
                                Line(line, now.above(index), talk)
                                if (now.from + index == drawing.count - 1) Spacer(Modifier.height(16.dp))
                            }
                        }
                    }
                }
            }
        }
    }

    LaunchedEffect(drawing) {
        var parts: Parts? = null
        try {
            while (parts?.finished != true) {
                parts?.discard()
                val wide = (WIDE * density).roundToInt()
                val made = Parts(wide, drawing.place)
                parts = made
                var from = 0
                var last: MessageRow? = null
                while (from < drawing.count) {
                    val found = talk.read<List<Shown>>("shareRows", "from" to from, "width" to WIDE - 76, "scale" to density)
                        ?.ifEmpty { null } ?: throw IOException("the messages are gone")
                    val now = Lines(from, found, last)
                    lines = now
                    export.settle()
                    var top = 0
                    for (height in now.heights) {
                        made.room(height)
                        var left = height
                        while (left > 0) {
                            val tall = minOf(left, TILE)
                            val at = top.toFloat()
                            val pixels = withContext(Dispatchers.Main.immediate) {
                                strip.record(Density(1f), LayoutDirection.Ltr, IntSize(wide, tall)) {
                                    drawRect(back)
                                    translate(0f, -at) { drawLayer(whole) }
                                }
                                strip.pixels()
                            }
                            withContext(Dispatchers.IO) { made.write(pixels) }
                            pixels.recycle()
                            top += tall
                            left -= tall
                        }
                    }
                    if (drawing.options.highResolution && density * WIDE > PIXELS && made.total > TALLEST) break
                    from += found.size
                    last = found.last().row
                    drawing.at = from
                }
                if (from < drawing.count) {
                    // Too tall for 2×: all of it again, smaller.
                    density = PIXELS.toFloat() / WIDE
                    drawing.at = 0
                } else drawing.done.complete(withContext(Dispatchers.IO) { made.finish() })
            }
        } catch (cancelled: CancellationException) {
            parts?.discard()
            throw cancelled
        } catch (error: Throwable) {
            parts?.discard()
            drawing.done.completeExceptionally(Refused("Could not draw the picture: ${error.message ?: error.javaClass.simpleName}"))
        }
    }
}

/** A few lines of the picture, and how tall each came out. */
private class Lines(val from: Int, val list: List<Shown>, private val before: MessageRow?) {
    val heights = IntArray(list.size)
    fun above(index: Int) = if (index == 0) before else list[index - 1].row
}

private suspend fun Export.settle() {
    repeat(2) { withFrameNanos { } }
    val began = System.nanoTime()
    while (waiting > 0 && System.nanoTime() - began < PATIENCE) withFrameNanos { }
    // What came is laid out, and then drawn, which the window does in its own time.
    withFrameNanos { }
    val drawn = CompletableDeferred<Unit>()
    wanted = drawn
    // Posted, so what follows is not run in the middle of drawing.
    withContext(Dispatchers.Main) { drawn.await() }
}

private suspend fun GraphicsLayer.pixels(): Bitmap = toImageBitmap().asAndroidBitmap().let {
    if (it.config == Bitmap.Config.ARGB_8888) it else it.copy(Bitmap.Config.ARGB_8888, false).also { _ -> it.recycle() }
}

@Composable
private fun Line(line: Shown, above: MessageRow?, talk: ChatModel) {
    if (line.row != null) {
        val day = { row: MessageRow -> Instant.ofEpochMilli(row.millis).atZone(ZoneId.systemDefault()).toLocalDate() }
        val continued = line.row.continued && above != null && day(above) == day(line.row)
        return Message(line.row, continued, talk, emptyList(), {}, {}) {}
    }
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    if (line.skipped != null) return Row(
        Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 12.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically,
    ) {
        HorizontalDivider(Modifier.weight(1f))
        Text(line.skipped, style = MaterialTheme.typography.labelMedium, color = dim)
        HorizontalDivider(Modifier.weight(1f))
    }
    // All there is of it: about how long it was.
    Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, top = 14.dp, bottom = 4.dp), Arrangement.spacedBy(12.dp)) {
        val fill = MaterialTheme.colorScheme.surfaceContainerHighest
        Box(Modifier.size(40.dp).clip(CircleShape).background(fill))
        Column(Modifier, Arrangement.spacedBy(6.dp)) {
            Text("Redacted", style = MaterialTheme.typography.bodySmall, color = dim, fontStyle = FontStyle.Italic)
            for (wide in line.redacted.orEmpty()) Box(Modifier.size(wide.dp, 12.dp).clip(RoundedCornerShape(4.dp)).background(fill))
        }
    }
}

/** The pictures, each at most so tall, cut between messages. */
private class Parts(private val wide: Int, private val place: (Int) -> File) {
    private val files = mutableListOf<File>()
    private var png: Png? = null
    var total = 0
        private set
    var finished = false
        private set

    /** Something this tall comes next, and is not cut if it need not be. */
    fun room(height: Int) {
        val now = png ?: return
        if (now.height + height > TALLEST) next()
    }

    private fun next() {
        png?.finish()
        png = null
    }

    fun write(pixels: Bitmap) {
        val row = IntArray(wide)
        for (y in 0 until pixels.height) {
            if (png?.height == TALLEST) next()
            val to = png ?: Png(place(files.size).also { files += it }, wide).also { png = it }
            pixels.getPixels(row, 0, wide, 0, y, wide, 1)
            to.row(row)
        }
        total += pixels.height
    }

    fun finish(): List<File> {
        next()
        finished = true
        return files
    }

    fun discard() {
        runCatching { png?.close() }
        png = null
        files.forEach { it.parentFile?.deleteRecursively() }
    }
}

/** A PNG written row by row: Android's own writer wants the whole picture at
 * once. Nothing is in it but the pixels. */
class Png(file: File, private val wide: Int) {
    private val out = RandomAccessFile(file, "rw")
    private val squeeze = Deflater(6)
    private val packed = ByteArray(1 shl 16)
    private var above = ByteArray(wide * 3)
    private var here = ByteArray(wide * 3)
    private val sideways = ByteArray(wide * 3 + 1).also { it[0] = 1 }
    private val down = ByteArray(wide * 3 + 1).also { it[0] = 2 }
    var height = 0
        private set

    init {
        out.write(byteArrayOf(0x89.toByte(), 'P'.code.toByte(), 'N'.code.toByte(), 'G'.code.toByte(), 13, 10, 26, 10))
        header()
    }

    /** Its height is known, and written over this, at the end. */
    private fun header() = chunk("IHDR", ByteBuffer.allocate(13).putInt(wide).putInt(height).put(byteArrayOf(8, 2, 0, 0, 0)).array(), 13)

    private fun chunk(name: String, data: ByteArray, size: Int) {
        val sum = CRC32().apply {
            update(name.toByteArray())
            update(data, 0, size)
        }
        out.writeInt(size)
        out.write(name.toByteArray())
        out.write(data, 0, size)
        out.writeInt(sum.value.toInt())
    }

    fun row(pixels: IntArray) {
        for (x in 0 until wide) {
            val pixel = pixels[x]
            here[x * 3] = (pixel shr 16).toByte()
            here[x * 3 + 1] = (pixel shr 8).toByte()
            here[x * 3 + 2] = pixel.toByte()
        }
        // As differences from the left or from above, whichever are smaller.
        var left = 0L
        var up = 0L
        for (i in here.indices) {
            val a = here[i] - if (i >= 3) here[i - 3] else 0
            val b = here[i] - above[i]
            sideways[i + 1] = a.toByte()
            down[i + 1] = b.toByte()
            left += abs(a.toByte().toInt())
            up += abs(b.toByte().toInt())
        }
        squeeze.setInput(if (up <= left) down else sideways)
        drain()
        above = here.also { here = above }
        height++
    }

    private fun drain() {
        while (true) {
            val size = squeeze.deflate(packed)
            if (size == 0) return
            chunk("IDAT", packed, size)
        }
    }

    fun finish() {
        squeeze.finish()
        drain()
        chunk("IEND", ByteArray(0), 0)
        out.seek(8)
        header()
        close()
    }

    fun close() {
        squeeze.end()
        out.close()
    }
}
