package io.github.kyleraykbs.kubecord

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.ImageDecoder
import android.graphics.Movie
import android.media.MediaMetadataRetriever
import android.os.Process
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.graphics.createBitmap
import androidx.core.graphics.scale
import com.googlecode.tesseract.android.TessBaseAPI
import java.io.Closeable
import java.io.File
import java.nio.ByteBuffer
import java.util.concurrent.Executors
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/** Makes something of the writing in a grey picture, a byte for each pixel. */
interface Reader : Closeable {
    fun read(grey: ByteArray, width: Int, height: Int): String
}

/** Tesseract, which works on the phone alone; its data comes with the app. */
private class Tesseract(context: Context) : Reader {
    private val api = TessBaseAPI()

    init {
        val home = context.noBackupFilesDir.resolve("ocr")
        val data = home.resolve("tessdata/eng.traineddata")
        if (!data.exists()) {
            data.parentFile!!.mkdirs()
            val part = data.resolveSibling("part")
            context.assets.open("eng.traineddata").use { from -> part.outputStream().use(from::copyTo) }
            check(part.renameTo(data))
        }
        check(api.init(home.path, "eng"))
        // Words anywhere, in no order.
        api.pageSegMode = TessBaseAPI.PageSegMode.PSM_SPARSE_TEXT
    }

    override fun read(grey: ByteArray, width: Int, height: Int): String {
        api.setImage(grey, width, height, 1, width)
        return api.utF8Text.orEmpty().also { api.clear() }
    }

    override fun close() = api.recycle()
}

/**
 * Reads the writing in favourite GIFs, so that searching them finds what they
 * say: as `kc-ui`'s `gif_captions.rs`, one at a time and behind all else,
 * only while the favourites are on screen, and each once.
 */
object Captions {
    /** Letters are read best about this wide a picture. */
    private const val WIDTH = 1000
    /** Some GIFs change what they say. */
    private const val FRAMES = 3
    /** As light as this in each colour is white. */
    private const val WHITE = 208
    private const val PAUSE = 60L

    /** Tests read without Tesseract. */
    var reader: (Context) -> Reader = ::Tesseract

    /** How many favourites are not read yet, of how many. */
    var left by mutableStateOf(0 to 0)
        private set
    /** Counts those read, to search again. */
    var read by mutableStateOf(0)
        private set

    private val behind by lazy {
        Executors.newSingleThreadExecutor { work ->
            Thread({
                Process.setThreadPriority(Process.THREAD_PRIORITY_LOWEST)
                work.run()
            }, "gif-captions").apply { isDaemon = true }
        }.asCoroutineDispatcher()
    }

    /** Goes on until all are read or it is stopped. */
    suspend fun run(context: Context, talk: ChatModel) {
        var reader: Reader? = null
        try {
            while (true) {
                val next = talk.unreadGif()
                left = next.left to next.all
                val gif = next.gif ?: return
                if (Prefs.captionsPaused) return
                // The file the picker plays.
                val file = Media.clip(gif.src.ifEmpty { gif.gifSrc })
                if (file == null) Log.w("kubecord", "a favorite did not come")
                val texts = file?.let {
                    withContext(behind) {
                        runCatching {
                            val with = reader ?: this@Captions.reader(context).also { reader = it }
                            pictures(it).flatMap(::ways).map { (grey, width, height) -> with.read(grey, width, height) }
                        }.onFailure { Log.w("kubecord", "a caption was not read", it) }.getOrNull()?.takeIf { it.isNotEmpty() }
                    }
                }
                talk.gifRead(gif, texts)
                read++
                // Room for everything else in between.
                delay(PAUSE)
            }
        } finally {
            withContext(kotlinx.coroutines.NonCancellable + behind) { reader?.close() }
        }
    }

    /** A few pictures of a video or a GIF, or the only one. */
    fun pictures(file: File): List<Bitmap> = moments(file).ifEmpty { listOfNotNull(film(file) ?: whole(file)).flatten() }.map {
        if (it.width == WIDTH) it else it.scale(WIDTH, (it.height * WIDTH / it.width).coerceAtLeast(1))
    }

    private fun moments(file: File): List<Bitmap> = runCatching {
        MediaMetadataRetriever().use { video ->
            video.setDataSource(file.path)
            val length = video.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull() ?: return emptyList()
            // As wide as it is read, and no higher than it is wide twice over.
            (0 until FRAMES).mapNotNull {
                video.getScaledFrameAtTime(length * 1000 * (2 * it + 1) / (2 * FRAMES), MediaMetadataRetriever.OPTION_CLOSEST, WIDTH, WIDTH * 2)
                    ?.copy(Bitmap.Config.ARGB_8888, false)
            }
        }
    }.getOrDefault(emptyList())

    /** A GIF's: nothing newer gives any but its first. */
    @Suppress("DEPRECATION")
    private fun film(file: File): List<Bitmap>? {
        val film = runCatching { Movie.decodeFile(file.path) }.getOrNull()?.takeIf { it.width() > 0 && it.duration() > 0 } ?: return null
        return (0 until FRAMES).map {
            createBitmap(film.width(), film.height()).also { bitmap ->
                film.setTime(film.duration() * (2 * it + 1) / (2 * FRAMES))
                film.draw(Canvas(bitmap), 0f, 0f)
            }
        }
    }

    private fun whole(file: File): List<Bitmap>? = runCatching {
        listOf(ImageDecoder.decodeBitmap(ImageDecoder.createSource(ByteBuffer.wrap(file.readBytes()))) { decoder, _, _ -> decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE })
    }.onFailure { Log.w("kubecord", "a picture was not opened", it) }.getOrNull()

    /** A caption is mostly white with a black edge over a busy picture, which
     * Tesseract makes nothing of: each is read with only what is white kept,
     * as black on white, and as it is. */
    fun ways(picture: Bitmap): List<Triple<ByteArray, Int, Int>> {
        val (width, height) = picture.width to picture.height
        val pixels = IntArray(width * height)
        picture.getPixels(pixels, 0, width, 0, 0, width, height)
        val grey = ByteArray(pixels.size)
        val white = ByteArray(pixels.size)
        var many = 0
        for (at in pixels.indices) {
            val red = pixels[at] shr 16 and 0xff
            val green = pixels[at] shr 8 and 0xff
            val blue = pixels[at] and 0xff
            grey[at] = (red * 77 + green * 151 + blue * 28 shr 8).toByte()
            if (minOf(red, green, blue) >= WHITE) many++ else white[at] = -1
        }
        // Next to nothing, or most of the picture, is no writing.
        val written = many * 1000L > pixels.size && many * 2L < pixels.size
        return listOfNotNull(Triple(white, width, height).takeIf { written }, Triple(grey, width, height))
    }
}
