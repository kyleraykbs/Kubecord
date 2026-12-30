package io.github.kyleraykbs.kubecord

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.PorterDuff
import android.graphics.PorterDuffXfermode
import android.util.LruCache
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Box
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import com.airbnb.lottie.compose.LottieAnimation
import com.airbnb.lottie.compose.LottieCompositionSpec
import com.airbnb.lottie.compose.LottieConstants
import com.airbnb.lottie.compose.rememberLottieComposition
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.util.zip.CRC32
import kotlinx.coroutines.Dispatchers
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/** A sticker, moving if it can and [plays]; else at rest, halfway through. */
@Composable
fun StickerPicture(sticker: Sticker, modifier: Modifier, plays: Boolean = false) {
    val moves = plays && rememberMotionAllowed()
    when {
        sticker.url == null -> StickerName(sticker, modifier)
        sticker.kind == "lottie" -> Lottie(sticker, sticker.url, modifier, moves)
        sticker.kind == "apng" -> MovingPng(sticker, sticker.url, modifier, moves)
        else -> RemotePicture(sticker.url, sticker.name, modifier, ContentScale.Fit, still = !moves, loading = 24.dp)
    }
}

@Composable
private fun StickerName(sticker: Sticker, modifier: Modifier) = Box(modifier, Alignment.Center) {
    Text(
        sticker.name, style = MaterialTheme.typography.labelSmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center,
    )
}

@Composable
private fun Lottie(sticker: Sticker, url: String, modifier: Modifier, moves: Boolean) {
    val drawing by produceState<Result<String>?>(null, url) {
        value = runCatching { Media.bytes(url)!!.decodeToString() }
    }
    val text = drawing?.getOrNull()
    Awaited(drawing != null)
    if (drawing?.isFailure == true) return StickerName(sticker, modifier)
    val described = modifier.semantics { contentDescription = sticker.name }
    if (text == null) return Loading(described, 24.dp)
    val made = rememberLottieComposition(LottieCompositionSpec.JsonString(text), cacheKey = url)
    Awaited(made.isFailure || made.value != null)
    when {
        made.isFailure -> StickerName(sticker, modifier)
        moves -> LottieAnimation(made.value, described, iterations = LottieConstants.IterateForever)
        else -> LottieAnimation(made.value, { 0.5f }, described)
    }
}

@Composable
private fun MovingPng(sticker: Sticker, url: String, modifier: Modifier, moves: Boolean) {
    var shown by remember(url) { mutableStateOf(Apng.resting.get(url)) }
    var gone by remember(url) { mutableStateOf(false) }
    Awaited(shown != null)
    LaunchedEffect(url, moves) {
        if (!moves && shown != null) return@LaunchedEffect
        val file = Media.bytes(url)
        gone = file == null
        if (file == null) return@LaunchedEffect
        val png = withContext(Dispatchers.Default) { Apng.parse(file) }
        // An ordinary PNG after all.
        if (png == null) {
            shown = Media.load(url)
            gone = shown == null
            return@LaunchedEffect
        }
        val player = png.Player()
        if (!moves) {
            shown = withContext(Dispatchers.Default) { player.rest() }?.also { Apng.resting.put(url, it) }
            return@LaunchedEffect
        }
        var round = 0
        while (png.plays == 0 || round < png.plays) {
            for (index in png.frames.indices) {
                val began = System.nanoTime()
                shown = withContext(Dispatchers.Default) { player.draw(index) } ?: return@LaunchedEffect
                delay((png.frames[index].millis - (System.nanoTime() - began) / 1_000_000).coerceAtLeast(1))
            }
            round++
        }
    }
    shown?.let { Image(it, sticker.name, modifier, contentScale = ContentScale.Fit) }
        ?: modifier.semantics { contentDescription = sticker.name }.let { if (gone) Box(it) else Loading(it, 24.dp) }
}

/**
 * An animated PNG, which Android draws only the first picture of: each frame
 * is made a PNG of its own, and drawn over the last as it says.
 */
class Apng private constructor(val width: Int, val height: Int, val plays: Int, val frames: List<Frame>) {
    class Frame(val x: Int, val y: Int, val millis: Long, val dispose: Int, val blend: Int, val png: ByteArray)

    /** Draws the frames, in order. */
    inner class Player {
        private val canvas = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        // What is on screen is not drawn on.
        private val shown = List(3) { Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888) }
        private var turn = 0
        private val replace = Paint().apply { xfermode = PorterDuffXfermode(PorterDuff.Mode.SRC) }

        private fun step(index: Int, out: Bitmap?): Boolean {
            val frame = frames[index]
            if (index == 0) canvas.eraseColor(0)
            val picture = BitmapFactory.decodeByteArray(frame.png, 0, frame.png.size) ?: return false
            val before = if (frame.dispose == PREVIOUS && index > 0) canvas.copy(Bitmap.Config.ARGB_8888, false) else null
            val on = Canvas(canvas)
            on.drawBitmap(picture, frame.x.toFloat(), frame.y.toFloat(), if (frame.blend == 0) replace else null)
            if (out != null) Canvas(out).drawBitmap(canvas, 0f, 0f, replace)
            when {
                before != null -> on.drawBitmap(before, 0f, 0f, replace)
                frame.dispose != 0 -> {
                    on.clipRect(frame.x, frame.y, frame.x + picture.width, frame.y + picture.height)
                    on.drawColor(0, PorterDuff.Mode.CLEAR)
                }
            }
            return true
        }

        fun draw(index: Int): ImageBitmap? {
            turn = (turn + 1) % shown.size
            return if (step(index, shown[turn])) shown[turn].asImageBitmap() else null
        }

        /** The middle frame. */
        fun rest(): ImageBitmap? {
            val middle = frames.size / 2
            for (index in 0 until middle) if (!step(index, null)) return null
            return draw(middle)
        }
    }

    companion object {
        private const val PREVIOUS = 2
        private const val MOST_FRAMES = 1000
        private const val LONGEST_SIDE = 1024
        private val SIGNATURE = byteArrayOf(0x89.toByte(), 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a)

        /** Pictures at rest, for the picker. */
        val resting = object : LruCache<String, ImageBitmap>(16 * 1024 * 1024) {
            override fun sizeOf(key: String, value: ImageBitmap) = value.width * value.height * 4
        }

        /** Nothing when it is not an animated PNG, or a broken one. */
        fun parse(file: ByteArray): Apng? = runCatching { read(file) }.getOrNull()

        private fun read(file: ByteArray): Apng? {
            if (file.size < 33 || !file.copyOf(8).contentEquals(SIGNATURE)) return null
            var header: ByteArray? = null
            // The palette and the like, which every frame needs.
            val shared = ByteArrayOutputStream()
            var plays = -1
            val frames = mutableListOf<Frame>()
            var control: ByteBuffer? = null
            var data = ByteArrayOutputStream()
            fun finish() {
                val from = control ?: return
                if (data.size() == 0) return
                val head = header!!.copyOf()
                val (width, height) = from.getInt(4) to from.getInt(8)
                val (x, y) = from.getInt(12) to from.getInt(16)
                val whole = ByteBuffer.wrap(header!!)
                require(width > 0 && height > 0 && x >= 0 && y >= 0 && x + width <= whole.getInt(0) && y + height <= whole.getInt(4))
                ByteBuffer.wrap(head).putInt(width).putInt(height)
                val png = ByteArrayOutputStream().apply {
                    write(SIGNATURE)
                    chunk("IHDR", head)
                    write(shared.toByteArray())
                    chunk("IDAT", data.toByteArray())
                    chunk("IEND", ByteArray(0))
                }
                val per = from.getShort(22).toInt().and(0xffff).let { if (it == 0) 100 else it }
                val millis = from.getShort(20).toInt().and(0xffff) * 1000L / per
                // As browsers: too fast is a mistake.
                frames += Frame(x, y, if (millis <= 10) 100 else millis, from.get(24).toInt(), from.get(25).toInt(), png.toByteArray())
                data = ByteArrayOutputStream()
            }
            val chunks = ByteBuffer.wrap(file).apply { position(8) }
            while (chunks.remaining() >= 12) {
                val length = chunks.getInt()
                require(length in 0..chunks.remaining() - 8)
                val kind = ByteArray(4).also(chunks::get).decodeToString()
                val body = ByteArray(length).also(chunks::get)
                chunks.getInt()
                when (kind) {
                    "IHDR" -> header = body
                    "acTL" -> plays = ByteBuffer.wrap(body).getInt(4)
                    "fcTL" -> {
                        finish()
                        require(frames.size < MOST_FRAMES && body.size == 26)
                        control = ByteBuffer.wrap(body)
                    }
                    // Before the first control it is only for who cannot animate.
                    "IDAT" -> if (control != null) data.write(body)
                    "fdAT" -> data.write(body, 4, length - 4)
                    "IEND" -> break
                    "PLTE", "tRNS", "gAMA", "cHRM", "sRGB", "iCCP", "sBIT" -> shared.chunk(kind, body)
                }
            }
            finish()
            val size = ByteBuffer.wrap(header ?: return null)
            val (width, height) = size.getInt(0) to size.getInt(4)
            if (plays < 0 || frames.isEmpty() || width !in 1..LONGEST_SIDE || height !in 1..LONGEST_SIDE) return null
            return Apng(width, height, plays, frames)
        }

        private fun ByteArrayOutputStream.chunk(kind: String, body: ByteArray) {
            val name = kind.toByteArray()
            write(ByteBuffer.allocate(4).putInt(body.size).array())
            write(name)
            write(body)
            val sum = CRC32().apply {
                update(name)
                update(body)
            }
            write(ByteBuffer.allocate(4).putInt(sum.value.toInt()).array())
        }
    }
}
