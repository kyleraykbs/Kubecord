package io.github.kyleraykbs.kubecord

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ImageDecoder
import android.graphics.Paint
import android.graphics.Rect
import android.net.Uri
import android.text.format.Formatter
import androidx.compose.foundation.Image
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import java.io.ByteArrayOutputStream
import kotlin.math.ln
import kotlin.math.roundToInt
import kotlin.math.sqrt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/** A picked file over the limit. [still]: a picture that can be made to fit. */
class TooLarge(val name: String, val size: Long, val limit: Long, val uri: Uri, val still: Boolean, gif: Boolean) :
    Exception("$name is over the ${limit / (1024 * 1024)} MB limit here" + if (gif) ". Animated GIFs cannot be compressed here." else "") {
    /** Whose message it was picked for. */
    var channel = ""
}

/** Makes a picture fit an upload limit, as the desktop does (kc-ui's
 * upload_compress.rs: the same steps and numbers). */
class Compressor(val width: Int, val height: Int, private val jpeg: (width: Int, height: Int, quality: Int) -> ByteArray) {
    class Encoded(val bytes: ByteArray, val width: Int, val height: Int)

    val longest = maxOf(width, height)

    fun encode(side: Int, quality: Int): Encoded {
        val scale = side.coerceIn(1, longest).toDouble() / longest
        val (w, h) = (width * scale).roundToInt().coerceAtLeast(1) to (height * scale).roundToInt().coerceAtLeast(1)
        return Encoded(jpeg(w, h, quality), w, h)
    }

    /** The JPEG that fits and gives up the least, a smaller picture weighed
     * against a lower quality; none when not even the smallest fits. */
    fun fit(limit: Long): Encoded? {
        var best: Pair<Double, Encoded>? = null
        for ((quality, cost) in QUALITIES) {
            // Nothing at this quality or below can beat what there is.
            if (best != null && best.first >= worth(longest) + cost) break
            val (side, encoded) = largestThatFits(quality, limit) ?: continue
            val score = worth(side) + cost
            if (best == null || score > best.first) best = score to encoded
        }
        return best?.second
    }

    private fun largestThatFits(quality: Int, limit: Long): Pair<Int, Encoded>? {
        val smallest = minOf(SMALLEST_SIDE, longest)
        var side = longest
        var tooBig: Int? = null
        var fit: Pair<Int, Encoded>? = null
        for (guess in 0 until 6) {
            val encoded = encode(side, quality)
            if (encoded.bytes.size <= limit) {
                fit = side to encoded
                break
            }
            tooBig = side
            if (side <= smallest) return null
            // A JPEG grows about with its pixel count.
            val ratio = sqrt(limit.toDouble() / encoded.bytes.size) * 0.96
            side = (side * ratio).toInt().coerceIn(smallest, side - 1)
        }
        var (low, encoded) = fit ?: return null
        var high = tooBig ?: return fit
        for (halving in 0 until 4) {
            if (high - low <= maxOf(high / 40, 1)) break
            val middle = low + (high - low) / 2
            val attempt = encode(middle, quality)
            if (attempt.bytes.size <= limit) {
                low = middle
                encoded = attempt
            } else high = middle
        }
        return low to encoded
    }

    companion object {
        /** JPEG qualities, best first, with what each costs. */
        private val QUALITIES = listOf(92 to 0.0, 85 to -0.2, 78 to -0.5, 70 to -1.0, 60 to -1.6, 50 to -2.4)
        private const val RESOLUTION_CAP = 2560
        private const val SMALLEST_SIDE = 320
        const val DEFAULT_QUALITY = 85
        val SIDES = listOf(3840, 2560, 1920, 1600, 1280, 1024, 800, 640)

        /** Halving the pixels costs 1; those past the cap are worth nothing. */
        fun worth(side: Int) = 2.0 * ln(minOf(side, RESOLUTION_CAP).toDouble()) / ln(2.0)

        fun jpegName(name: String): String {
            val stem = name.substringBeforeLast('.')
            return "${stem.ifEmpty { name }}.jpg"
        }

        /** Reads a picture, upright, at most as large as is offered. Slow. */
        fun of(context: Context, uri: Uri): Compressor {
            val picture = ImageDecoder.decodeBitmap(ImageDecoder.createSource(context.contentResolver, uri)) { decoder, info, _ ->
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                val longest = maxOf(info.size.width, info.size.height)
                if (longest > SIDES[0]) {
                    val scale = SIDES[0].toDouble() / longest
                    decoder.setTargetSize((info.size.width * scale).roundToInt().coerceAtLeast(1), (info.size.height * scale).roundToInt().coerceAtLeast(1))
                }
            }
            return Compressor(picture.width, picture.height) { width, height, quality -> jpeg(picture, width, height, quality) }
        }

        private fun jpeg(picture: Bitmap, width: Int, height: Int, quality: Int): ByteArray {
            val scaled = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
            Canvas(scaled).run {
                // JPEG has no transparency.
                drawColor(Color.WHITE)
                drawBitmap(picture, null, Rect(0, 0, width, height), Paint(Paint.FILTER_BITMAP_FLAG or Paint.DITHER_FLAG))
            }
            return ByteArrayOutputStream().also { scaled.compress(Bitmap.CompressFormat.JPEG, quality, it) }.toByteArray().also { scaled.recycle() }
        }
    }
}

/** Asks what to do with a picture that is too large to send. */
@Composable
fun TooLargeDialog(model: AppModel, large: TooLarge) {
    val context = LocalContext.current
    var choosing by remember(large) { mutableStateOf(false) }
    var working by remember(large) { mutableStateOf(false) }
    val size = { bytes: Long -> Formatter.formatShortFileSize(context, bytes) }
    val add: suspend (Compressor.Encoded) -> Unit = { made ->
        val upload = withContext(Dispatchers.IO) { Upload.of(context.applicationContext, made.bytes, Compressor.jpegName(large.name), made.width, made.height) }
        model.answerTooLarge(large, upload)
        model.say("Compressed ${large.name}: ${size(large.size)} → ${size(upload.size)} (${made.width}×${made.height})")
    }
    if (choosing) return CompressSheet(large, add) { choosing = false }
    if (working) LaunchedEffect(Unit) {
        val made = withContext(Dispatchers.Default) { runCatching { Compressor.of(context, large.uri).fit(large.limit) }.getOrNull() }
        if (made != null) add(made)
        else {
            model.answerTooLarge(large)
            model.say("Could not compress ${large.name} under ${size(large.limit)}")
        }
    }
    AlertDialog(
        { if (!working) model.answerTooLarge(large) },
        title = { Text("File Too Large") },
        text = { Text("${large.name} is ${size(large.size)}, over the ${size(large.limit)} you can upload in this channel. It can be compressed to fit.") },
        confirmButton = {
            if (working) CircularProgressIndicator(Modifier.padding(8.dp))
            else Row {
                TextButton({ choosing = true }) { Text("Compress…") }
                TextButton({ working = true }) { Text("Auto Compress") }
            }
        },
        dismissButton = { TextButton({ model.answerTooLarge(large) }) { Text("Cancel") } },
    )
}

/** Picks the size and quality, and shows what comes out. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun CompressSheet(large: TooLarge, add: suspend (Compressor.Encoded) -> Unit, close: () -> Unit) {
    val context = LocalContext.current
    val source by produceState<Result<Compressor>?>(null) {
        value = withContext(Dispatchers.Default) { runCatching { Compressor.of(context, large.uri) } }
    }
    var side by remember { mutableIntStateOf(0) }
    var quality by remember { mutableFloatStateOf(Compressor.DEFAULT_QUALITY.toFloat()) }
    var adding by remember { mutableStateOf(false) }
    val made by produceState<Compressor.Encoded?>(null, source, side, quality.roundToInt()) {
        val from = source?.getOrNull() ?: return@produceState
        value = null
        // Not for every step of the slider.
        delay(150)
        value = withContext(Dispatchers.Default) { from.encode(if (side == 0) from.longest else side, quality.roundToInt()) }
    }
    ModalBottomSheet(close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 24.dp), Arrangement.spacedBy(10.dp)) {
            Text("Compress ${large.name}", style = MaterialTheme.typography.titleMedium, maxLines = 1)
            Box(Modifier.fillMaxWidth().height(240.dp), Alignment.Center) {
                val shown = remember(made) { made?.bytes?.let { BitmapFactory.decodeByteArray(it, 0, it.size)?.asImageBitmap() } }
                when {
                    source?.isFailure == true -> Text("This picture could not be read")
                    shown == null -> CircularProgressIndicator()
                    else -> Image(shown, "What will be sent", Modifier.fillMaxSize(), contentScale = ContentScale.Fit)
                }
            }
            val longest = source?.getOrNull()?.longest ?: 0
            Row(Modifier.horizontalScroll(rememberScrollState()), Arrangement.spacedBy(8.dp)) {
                FilterChip(side == 0, { side = 0 }, { Text("Full Size") })
                for (option in Compressor.SIDES) if (option < longest) FilterChip(side == option, { side = option }, { Text("$option px") })
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Quality ${quality.roundToInt()}")
                Slider(quality, { quality = it }, Modifier.weight(1f).padding(start = 12.dp), valueRange = 10f..100f)
            }
            val size = made?.bytes?.size?.toLong()
            val fits = size != null && size <= large.limit
            Text(
                if (size == null) "" else "${Formatter.formatShortFileSize(context, size)} of ${Formatter.formatShortFileSize(context, large.limit)}",
                color = if (fits || size == null) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.error,
            )
            Button({ adding = true }, Modifier.fillMaxWidth().padding(bottom = 16.dp), fits && !adding) { Text("Add to Message") }
        }
    }
    if (adding) LaunchedEffect(Unit) { made?.let { add(it) } }
}
