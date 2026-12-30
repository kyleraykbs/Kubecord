package io.github.kyleraykbs.kubecord

import android.graphics.Bitmap
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.TileMode
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Fill
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.painter.Painter
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.core.graphics.ColorUtils
import androidx.core.graphics.scale
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlin.math.ceil
import kotlin.math.hypot
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

// What Nitro does to a profile. All of it goes with the profile: nothing here
// moves or keeps memory while none is open.

/** A picture that plays while it is on screen, at the times [timing] says, if
 * any. [still] is there until it can. */
@Composable
fun Moving(url: String, still: String?, modifier: Modifier, scale: ContentScale = ContentScale.Crop, timing: ShopPicture? = null) {
    var shown by remember(url) { mutableStateOf<Painter?>(null) }
    val life = LocalLifecycleOwner.current
    LaunchedEffect(url, timing) {
        val mover = Media.mover(url) ?: return@LaunchedEffect
        life.lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            if (timing == null || timing.lasts == 0L) return@repeatOnLifecycle mover.play(null) { shown = it }
            delay(timing.start)
            while (true) {
                mover.play(timing.lasts) { shown = it }
                if (timing.again != 0L) shown = null
                delay(timing.again ?: return@repeatOnLifecycle)
            }
        }
    }
    shown?.let { Image(it, null, modifier, contentScale = scale) }
        ?: still?.let { RemotePicture(it, null, modifier, scale, still = true) }
}

/** What plays over a profile: as wide as it, from its top. */
@Composable
fun BoxScope.ProfileEffect(model: AppModel, sku: String?) {
    if (sku == null || !Prefs.profileEffects) return
    val moves = rememberMotionAllowed()
    LaunchedEffect(sku) { model.nitro.wantEffect(sku, !moves) }
    val pictures = model.nitro.effects[sku] ?: return
    Box(Modifier.matchParentSize().clipToBounds()) {
        for (picture in pictures) {
            val place = Modifier.fillMaxWidth().wrapContentHeight(Alignment.Top, unbounded = true).offset(picture.x.dp, picture.y.dp)
            if (moves) Moving(picture.url, null, place, ContentScale.FillWidth, picture)
            else RemotePicture(picture.url, null, place, ContentScale.FillWidth, still = true)
        }
    }
}

/** Where a piece of a frame goes: from the card's corner, all in pixels. */
data class Spot(val left: Float, val top: Float, val width: Float, val height: Float, val times: Int, val cut: Boolean)

/** As `kc-ui`'s `moving::placed`: none where Discord leaves it out. */
fun placed(piece: ShopPicture, frame: Frame, width: Float, height: Float, own: IntSize): Spot? {
    // These would meet in the middle.
    if (piece.onlyTall && width / height.coerceAtLeast(1f) >= 300f / 480f) return null
    val across = width * (1 + 2 * frame.beside)
    val down = own.height.coerceAtLeast(1) * across / own.width.coerceAtLeast(1)
    val top = when {
        piece.piece == "Border" -> 0f
        piece.piece == "Staple" && piece.at == "Top" -> -width * frame.above
        piece.piece == "Staple" && piece.at == "Bottom" -> height + width * frame.below - down
        piece.at == "Top" -> 0f
        piece.at == "Bottom" -> height - down
        else -> (height - down) / 2
    }
    val times = if (piece.piece == "Border") ceil(height / down.coerceAtLeast(1f)).toInt().coerceAtLeast(1) else 1
    return Spot(-width * frame.beside, top, across, down, times, piece.piece != "Staple")
}

/** [content] with [frame] behind and before it, and room for what sticks out. */
@Composable
fun Framed(frame: Frame?, content: @Composable () -> Unit) {
    if (frame == null || frame.empty) return content()
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val card = maxWidth / (1 + 2 * frame.beside)
        val side = card * frame.beside
        val above = if ((frame.behind + frame.before).any { it.piece == "Staple" && it.at == "Top" }) card * frame.above else 0.dp
        Box {
            Pieces(frame, frame.behind, side, above)
            Box(Modifier.padding(start = side, end = side, top = above)) { content() }
            Pieces(frame, frame.before, side, above)
        }
    }
}

@Composable
private fun BoxScope.Pieces(frame: Frame, pieces: List<ShopPicture>, side: Dp, above: Dp) {
    val pictures = remember(pieces) { mutableStateMapOf<String, ImageBitmap>() }
    LaunchedEffect(pieces) { for (piece in pieces) Media.load(piece.url)?.let { pictures[piece.url] = it } }
    Canvas(Modifier.matchParentSize()) {
        val (left, top) = side.toPx() to above.toPx()
        val (width, height) = size.width - 2 * left to size.height - top
        translate(left, top) {
            for (piece in pieces) {
                val picture = pictures[piece.url] ?: continue
                val at = placed(piece, frame, width, height, IntSize(picture.width, picture.height)) ?: continue
                clipRect(-left, if (at.cut) 0f else -top, width + left, height) {
                    val room = IntSize(ceil(at.width).toInt(), ceil(at.height).toInt())
                    repeat(at.times) {
                        drawImage(picture, dstOffset = IntOffset(at.left.toInt(), (at.top + it * at.height).toInt()), dstSize = room)
                    }
                }
            }
        }
    }
}

/** How high the faded picture is. */
private val FADED = 280.dp

/** The banner once more, blurred and fading, behind what the profile says. */
@Composable
fun Backdrop(banner: String?, modifier: Modifier) {
    if (banner == null || !Prefs.profileBackdrop) return
    val picture by produceState<ImageBitmap?>(null, banner) {
        val sharp = Media.load(banner) ?: return@produceState
        value = withContext(Dispatchers.Default) { runCatching { faded(sharp.asAndroidBitmap()) }.getOrNull() }
    }
    picture?.let { Image(it, null, modifier.fillMaxWidth().height(FADED), contentScale = ContentScale.FillBounds) }
}

/** [banner] small, half its colour, softer and fainter towards the end. */
fun faded(banner: Bitmap): ImageBitmap {
    val width = 160
    val height = 112
    // It ends where the banner does.
    val ends = (banner.height * width / banner.width).coerceIn(1, height)
    val small = banner.copy(Bitmap.Config.ARGB_8888, false).scale(width, ends)
    val pixels = IntArray(width * height)
    small.getPixels(pixels, 0, width, 0, 0, width, ends)
    for (y in ends until height) pixels.copyInto(pixels, y * width, (ends - 1) * width, ends * width)
    val sharp = FloatArray(pixels.size * 3)
    for (at in pixels.indices) for (part in 0..2) sharp[at * 3 + part] = (pixels[at] shr (16 - 8 * part) and 0xff).toFloat()
    var soft = sharp
    repeat(3) { soft = mean(mean(soft, width, height, 5, false), width, height, 5, true) }
    for (y in 0 until height) {
        val along = y.toFloat() / height
        val alpha = (255 * 0.3f * (1 - along)).toInt()
        val blurred = 0.5f + 0.5f * along
        for (x in 0 until width) {
            val at = (y * width + x) * 3
            fun part(n: Int) = sharp[at + n] * (1 - blurred) + soft[at + n] * blurred
            val grey = 0.2126f * part(0) + 0.7152f * part(1) + 0.0722f * part(2)
            fun half(n: Int) = ((part(n) + grey) / 2).toInt().coerceIn(0, 255)
            pixels[y * width + x] = (alpha shl 24) or (half(0) shl 16) or (half(1) shl 8) or half(2)
        }
    }
    return Bitmap.createBitmap(pixels, width, height, Bitmap.Config.ARGB_8888).asImageBitmap()
}

/** Every pixel as the mean of those up to [around] from it, along one side. */
private fun mean(from: FloatArray, width: Int, height: Int, around: Int, downwards: Boolean): FloatArray {
    val (lines, length) = if (downwards) width to height else height to width
    val to = FloatArray(from.size)
    for (line in 0 until lines) for (part in 0..2) {
        fun at(n: Int) = (if (downwards) n * width + line else line * width + n) * 3 + part
        fun near(n: Int) = from[at(n.coerceIn(0, length - 1))]
        var sum = 0f
        for (n in -around..around) sum += near(n)
        for (n in 0 until length) {
            to[at(n)] = sum / (2 * around + 1)
            sum += near(n + around + 1) - near(n - around)
        }
    }
    return to
}

/** The app's colours on a profile in its owner's. */
fun schemeOf(theme: ProfileTheme): ColorScheme {
    val card = ink(theme.card.first())
    val text = if (theme.light) Color.Black else Color.White
    val plate = Color.White.copy(alpha = if (theme.light) 0.72f else 0.08f).compositeOver(card)
    val button = ink(theme.button)
    val base = if (theme.light) lightColorScheme() else darkColorScheme()
    return base.copy(
        primary = button, onPrimary = if (button.luminance() > 0.4f) Color.Black else Color.White,
        secondaryContainer = text.copy(alpha = 0.14f).compositeOver(card), onSecondaryContainer = text,
        surface = card, onSurface = text, onSurfaceVariant = text.copy(alpha = 0.76f), surfaceContainerLow = card,
        surfaceContainer = card, surfaceContainerHigh = plate, surfaceContainerHighest = text.copy(alpha = 0.16f).compositeOver(card),
        outline = text.copy(alpha = 0.5f), outlineVariant = text.copy(alpha = 0.3f),
    )
}

// -- names -------------------------------------------------------------------

/** How far along the parts of an effect are (`kc-ui`'s `fancy_name.rs`). */
data class Pose(val time: Float = 0f, val slid: Float = 0f, val down: Float = 0f, val under: Float = 0f, val dimmed: Boolean = false) {
    companion object {
        /** Every effect takes four seconds and rests in the second half. */
        fun at(effect: Int, time: Float): Pose {
            val along = time / 4 % 1
            return when (effect) {
                PRISM -> Pose(slid = time / 2 % 1)
                TOON -> Pose(slid = between(along, 0.05f to 0f, 0.55f to 1f))
                POP -> Pose(
                    slid = between(along, 0f to 0f, 0.5f to 1f),
                    down = between(along, 0f to 0f, 0.18f to -0.05f, 0.35f to 0.08f, 0.5f to 0f),
                    under = between(along, 0f to 0.08f, 0.18f to 0.13f, 0.35f to 0f, 0.5f to 0.08f),
                )
                NEON -> Pose(dimmed = listOf(0.16f, 0.22f, 0.28f).any { kotlin.math.abs(along - it) < 0.01f })
                GUMMY -> Pose(time = if (along < 0.8f) along else 0f)
                else -> Pose()
            }
        }
    }
}

const val GRADIENT = 2
const val NEON = 3
const val TOON = 4
const val POP = 5
const val GLOW = 6
const val PRISM = 7
const val GUMMY = 8

/** The value at [at] between points that each ease into the next. */
private fun between(at: Float, vararg points: Pair<Float, Float>): Float {
    for (n in 1 until points.size) {
        val (from, one) = points[n - 1]
        val (to, other) = points[n]
        if (at <= to) {
            val along = ((at - from) / (to - from)).coerceIn(0f, 1f)
            return one + (other - one) * along * along * (3 - 2 * along)
        }
    }
    return points.last().second
}

/** How wide and high a letter of a gummy name is. */
private fun squished(along: Float): Pair<Float, Float> {
    fun points(vararg values: Float) = between(along, *Array(values.size) { it * 0.07f to values[it] })
    return points(1f, 1.28f, 0.82f, 1.1f, 0.96f, 1f) to points(1f, 0.72f, 1.18f, 0.9f, 1.04f, 1f)
}

/** The shades of a colour that an effect uses. */
private class Shades(val main: Color) {
    private val parts = FloatArray(3).also { ColorUtils.colorToHSL(main.toArgb(), it) }
    private fun with(full: Float, light: Float) = Color(ColorUtils.HSLToColor(floatArrayOf(parts[0], full.coerceAtMost(1f), light.coerceAtMost(1f))))
    val light = with(parts[1], parts[2] * 1.2f)
    val lighter = with(parts[1], parts[2] * 1.6f)
    val darkest = with(parts[1], parts[2] * 0.2f)
    val toon = with(parts[1], (parts[2] * 0.4f).coerceAtLeast(0.12f))
    val neon = with(parts[1] * 1.2f, (parts[2] + 0.1f).coerceAtMost(0.6f))
    val flicker = with(parts[1] * (parts[1] * 1.1f + 0.1f), 0.85f)
}

/** A letter on its own, and the middle of where it stands. */
private class OwnLetter(val drawn: TextLayoutResult, val middle: Offset)

/** A name with its effect, moving while it is on screen; [at] holds it at so
 * many seconds. */
@Composable
fun FancyName(name: String, fancy: Fancy, modifier: Modifier = Modifier, style: TextStyle = LocalTextStyle.current, lines: Int = 2, at: Float? = null) {
    val colors = (if (onDark()) fancy.colors.dark else fancy.colors.light).map(::ink)
    val font = nameFont(fancy.font)
    val moves = rememberMotionAllowed() && at == null && fancy.effect in listOf(NEON, TOON, POP, PRISM, GUMMY)
    var pose by remember(fancy) { mutableStateOf(Pose.at(fancy.effect, at ?: 0f)) }
    if (moves) LaunchedEffect(fancy) {
        val began = withFrameNanos { it }
        // Drawn again only when it looks different.
        while (true) pose = forever { Pose.at(fancy.effect, (it - began) / 1e9f) }
    }
    val whole = style.copy(fontFamily = font?.family ?: style.fontFamily, letterSpacing = ((font?.spacing ?: 0) / 1000f).em)
    val measurer = rememberTextMeasurer()
    val digit = remember(whole) { measurer.measure("0", whole).size.width.toFloat() }
    var laid by remember { mutableStateOf<TextLayoutResult?>(null) }
    val letters = remember(laid, whole) {
        laid?.takeIf { fancy.effect == GUMMY && it.layoutInput.text.text == name }?.let { layout ->
            name.indices.filter { !name[it].isLowSurrogate() && !name[it].isWhitespace() }.map {
                val end = if (name[it].isHighSurrogate() && it + 1 < name.length) it + 2 else it + 1
                OwnLetter(measurer.measure(name.substring(it, end), whole), layout.getBoundingBox(it).center)
            }
        }
    }
    val size = with(LocalDensity.current) { style.fontSize.toPx() }
    val shades = remember(colors) { Shades(colors.first()) }
    // The text keeps the room and is what is read out; its effect is drawn.
    Text(
        name,
        modifier.drawBehind {
            val layout = laid ?: return@drawBehind
            if (letters != null) drawGummy(letters, colors, pose.time) else drawName(layout, fancy.effect, colors, shades, pose, size, digit)
        },
        Color.Transparent, style = whole, maxLines = lines, onTextLayout = { laid = it },
    )
}

private suspend fun <T> forever(at: (Long) -> T): T = androidx.compose.animation.core.withInfiniteAnimationFrameNanos(at)

private fun DrawScope.drawGummy(letters: List<OwnLetter>, colors: List<Color>, time: Float) = letters.forEachIndexed { n, letter ->
    // Each a twentieth of a second after the one before.
    val (wide, high) = squished((time - n * 0.0125f).coerceAtLeast(0f))
    val size = letter.drawn.size
    withTransform({ scale(wide, high, letter.middle) }) {
        drawText(letter.drawn, colors[n % colors.size], letter.middle - Offset(size.width / 2f, size.height / 2f))
    }
}

private fun DrawScope.drawName(layout: TextLayoutResult, effect: Int, colors: List<Color>, shades: Shades, pose: Pose, size: Float, digit: Float) {
    val width = layout.size.width.toFloat().coerceAtLeast(1f)
    val height = layout.size.height.toFloat().coerceAtLeast(1f)
    val first = colors.first()
    fun outline(color: Color, thick: Float) =
        drawText(layout, color, shadow = Shadow.None, drawStyle = Stroke(thick * density + 0.04f * size, join = StrokeJoin.Round))
    when (effect) {
        GRADIENT, GLOW -> {
            val last = (colors.size - 1).coerceAtLeast(1)
            val stops = colors.mapIndexed { n, color -> 0.1f + 0.8f * n / last to color }.let { if (it.size == 1) it + (1f to first) else it }
            // From corner to corner, across the other two.
            val length = hypot(width, height)
            val half = width * height / length
            val way = Offset(height / length * half, width / length * half)
            val middle = Offset(width / 2, height / 2)
            fill(layout, Brush.linearGradient(*stops.toTypedArray(), start = middle - way, end = middle + way))
        }
        PRISM -> {
            val round = colors + first
            val cycle = (layout.layoutInput.text.length * digit).coerceAtLeast(38 * density)
            val start = -pose.slid * cycle
            fill(layout, Brush.linearGradient(round, Offset(start, 0f), Offset(start + cycle, 0f), TileMode.Repeated))
        }
        NEON -> {
            drawText(layout, shades.main, drawStyle = Fill, shadow = Shadow(shades.main, blurRadius = 7 * density + 0.2f * size))
            outline(shades.neon, 1f)
            fill(layout, if (pose.dimmed) shades.flicker else Color.White)
        }
        TOON -> {
            outline(shades.toon, 1.6f)
            val top = -pose.slid * 3 * height
            fill(
                layout,
                Brush.linearGradient(
                    0f to Color.White, 0.08f to shades.lighter, 0.15f to shades.light, 0.25f to shades.main, 0.45f to shades.lighter,
                    0.55f to shades.main, 0.75f to Color.White, 0.83f to shades.lighter, 0.9f to shades.light, 1f to shades.main,
                    start = Offset(0f, top), end = Offset(0f, top + 4 * height),
                ),
            )
        }
        POP -> {
            val left = -(1 - pose.slid) * width
            val top = -pose.slid * height
            val fill = Brush.linearGradient(
                0f to shades.light, 0.06f to shades.light, 0.2f to shades.main, 0.5f to shades.main, 0.56f to shades.light,
                0.7f to shades.main, 1f to shades.main,
                start = Offset(left + 2 * width, top), end = Offset(left, top + 2 * height),
            )
            translate(0f, pose.under * size) { fill(layout, fill) }
            translate(0f, pose.down * size) {
                outline(shades.darkest, 1.2f)
                fill(layout, Color.White)
            }
        }
        else -> fill(layout, first)
    }
}

// All of it said each time: what is left out stays as it was drawn last.
private fun DrawScope.fill(layout: TextLayoutResult, brush: Brush) = drawText(layout, brush, alpha = 1f, shadow = Shadow.None, drawStyle = Fill)
private fun DrawScope.fill(layout: TextLayoutResult, color: Color) = drawText(layout, color, shadow = Shadow.None, drawStyle = Fill)
