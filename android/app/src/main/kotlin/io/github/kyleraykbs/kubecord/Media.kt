package io.github.kyleraykbs.kubecord

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.graphics.drawable.AnimatedImageDrawable
import android.util.LruCache
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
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
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import java.io.File
import java.nio.ByteBuffer
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap

/**
 * Pictures, downloaded by the Rust side (so they look to Discord as the
 * desktop's do), kept in memory while there is room and on disk after that.
 */
object Media {
    private const val DISK_LIMIT = 150L * 1024 * 1024
    private const val LONGEST_SIDE = 2560
    private const val LONGEST_MOVING_SIDE = 1280

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val downloads = Semaphore(6)
    private val loading = HashMap<String, Deferred<ImageBitmap?>>()
    private var folder: File? = null

    /** Where pictures come from. */
    var source: (String) -> ByteArray? = { null }

    private val memory = object : LruCache<String, ImageBitmap>((Runtime.getRuntime().maxMemory() / 6).toInt()) {
        override fun sizeOf(key: String, value: ImageBitmap) = value.width * value.height * 4
    }

    fun cacheIn(folder: File) {
        this.folder = folder
        scope.async {
            folder.mkdirs()
            // The pictures used longest ago go first.
            val files = folder.listFiles().orEmpty().sortedByDescending { it.lastModified() }
            var total = 0L
            for (file in files) {
                total += file.length()
                if (total > DISK_LIMIT) file.delete()
            }
        }
    }

    /** What the pictures on disk take. */
    suspend fun keptBytes(): Long = withContext(Dispatchers.IO) { folder?.listFiles().orEmpty().sumOf { it.length() } }

    suspend fun clear() = withContext(Dispatchers.IO) {
        memory.evictAll()
        folder?.listFiles().orEmpty().forEach { it.delete() }
    }

    fun ready(url: String): ImageBitmap? = memory.get(url)

    /** The picture, or nothing if it could not be loaded. */
    suspend fun load(url: String): ImageBitmap? {
        memory.get(url)?.let { return it }
        val work = synchronized(loading) {
            loading.getOrPut(url) {
                scope.async {
                    try {
                        read(url)?.also { memory.put(url, it) }
                    } finally {
                        synchronized(loading) { loading.remove(url) }
                    }
                }
            }
        }
        return work.await()
    }

    private suspend fun read(url: String): ImageBitmap? {
        if (url.isEmpty()) return null
        // A picture being sent.
        if (url.startsWith("file://")) return LocalFiles.at(url)?.let(::local)
        val file = folder?.resolve(name(url))
        if (file != null && file.exists()) {
            file.setLastModified(System.currentTimeMillis())
            // It may be cleared from Settings at this moment.
            runCatching { file.readBytes() }.getOrNull()?.let { decode(url, it) }?.let { return it }
        }
        val bytes = downloads.withPermit { source(url) } ?: return null
        val picture = decode(url, bytes) ?: return null
        if (file != null) keep(bytes, file)
        return picture
    }

    /** A picture on this phone, turned the way its camera says. */
    private fun local(file: File): ImageBitmap? = runCatching {
        ImageDecoder.decodeBitmap(pictureIn(file)) { decoder, info, _ ->
            var sample = 1
            while (maxOf(info.size.width, info.size.height) / sample > LONGEST_MOVING_SIDE) sample *= 2
            decoder.setTargetSampleSize(sample)
        }.asImageBitmap()
    }.getOrNull()

    private fun keep(bytes: ByteArray, file: File) = runCatching {
        val part = File.createTempFile("part", null, file.parentFile)
        part.writeBytes(bytes)
        part.renameTo(file)
    }.getOrDefault(false)

    /** The pictures loaded so far that move. */
    private val moving: MutableSet<String> = ConcurrentHashMap.newKeySet()

    /** A player of the moving picture at [url]; nothing if it is a still. */
    suspend fun player(url: String): AnimatedImageDrawable? {
        load(url) ?: return null
        if (url !in moving) return null
        return withContext(Dispatchers.IO) {
            val bytes = folder?.resolve(name(url))?.let { runCatching { it.readBytes() }.getOrNull() }
                ?: downloads.withPermit { source(url) } ?: return@withContext null
            moving(bytes)
        }
    }

    /** What plays the picture at [url], an animated PNG too. A still is shown as it is. */
    suspend fun mover(url: String): Mover? {
        val file = bytes(url) ?: return null
        if (moves(file)) return withContext(Dispatchers.IO) { moving(file) }?.let(::Mover)
        return withContext(Dispatchers.Default) { Apng.parse(file) }?.let(::Mover) ?: load(url)?.let(::Mover)
    }

    private fun moving(bytes: ByteArray) = runCatching {
        ImageDecoder.decodeDrawable(ImageDecoder.createSource(ByteBuffer.wrap(bytes))) { decoder, info, _ ->
            var sample = 1
            while (maxOf(info.size.width, info.size.height) / sample > LONGEST_MOVING_SIDE) sample *= 2
            decoder.setTargetSampleSize(sample)
        } as? AnimatedImageDrawable
    }.getOrNull()

    /** A video GIF, in the disk cache. */
    suspend fun clip(url: String): File? = withContext(Dispatchers.IO) {
        val file = folder?.resolve(name(url)) ?: return@withContext null
        if (file.exists()) {
            file.setLastModified(System.currentTimeMillis())
            return@withContext file
        }
        val bytes = downloads.withPermit { source(url) } ?: return@withContext null
        file.takeIf { keep(bytes, it) }
    }

    /** A small file's bytes, through the disk cache. */
    suspend fun bytes(url: String): ByteArray? = withContext(Dispatchers.IO) {
        clip(url)?.let { runCatching { it.readBytes() }.getOrNull() } ?: downloads.withPermit { source(url) }
    }

    /** Whether these are the bytes of a GIF or an animated WebP. */
    fun moves(bytes: ByteArray): Boolean {
        fun at(start: Int, text: String) =
            bytes.size >= start + text.length && text.indices.all { bytes[start + it] == text[it].code.toByte() }
        return at(0, "GIF8") || (at(0, "RIFF") && at(8, "WEBPVP8X") && bytes.size > 20 && bytes[20].toInt() and 2 != 0)
    }

    private fun decode(url: String, bytes: ByteArray): ImageBitmap? {
        if (moves(bytes)) moving += url
        val size = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, size)
        var sample = 1
        while (maxOf(size.outWidth, size.outHeight) / sample > LONGEST_SIDE) sample *= 2
        val options = BitmapFactory.Options().apply {
            inSampleSize = sample
            inPreferredConfig = Bitmap.Config.HARDWARE
        }
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)?.asImageBitmap()
    }

    /** Addresses carry signatures: only their hash names the file. */
    private fun name(url: String) =
        MessageDigest.getInstance("SHA-256").digest(url.toByteArray()).joinToString("") { "%02x".format(it) }
}

/** Turns while something loads, in the middle of [modifier]'s room; only
 * after a moment, so that what loads at once shows none. */
@Composable
fun Loading(modifier: Modifier, size: Dp = 28.dp) {
    // A picture drawn of the chat waits for what loads.
    if (LocalExport.current != null) return Box(modifier)
    val late by produceState(false) {
        delay(300)
        value = true
    }
    Box(modifier, Alignment.Center) {
        if (late) CircularProgressIndicator(Modifier.size(size), strokeWidth = 3.dp)
    }
}

/** A picture from the network, fading in unless it was already loaded, and
 * playing if it moves, unless [still]. With [loading], a ring that size
 * turns until it is in. */
@Composable
fun RemotePicture(
    url: String,
    description: String?,
    modifier: Modifier = Modifier,
    scale: ContentScale = ContentScale.Crop,
    still: Boolean = !rememberMotionAllowed(),
    loading: Dp? = null,
    onShown: () -> Unit = {},
) {
    var picture by remember(url) { mutableStateOf(Media.ready(url)) }
    val shown = remember(url) { Animatable(if (picture != null) 1f else 0f) }
    var gone by remember(url) { mutableStateOf(false) }
    Awaited(picture != null || gone)
    val export = LocalExport.current != null
    LaunchedEffect(url) {
        if (picture == null) {
            picture = Media.load(url)
            gone = picture == null
            shown.animateTo(1f, tween(160))
        }
        if (picture != null) onShown()
    }
    if (picture == null && !gone && loading != null && url.isNotEmpty()) Loading(modifier, loading)
    picture?.let {
        val playing = if (still) null else rememberPlayer(url)
        val shape = modifier.graphicsLayer { alpha = if (export) 1f else shown.value }
        if (playing != null) Image(playing, description, shape, contentScale = scale)
        else Image(it, description, shape, contentScale = scale)
    }
}

/** The picture at [url], with the one at [first] in its place until it is in.
 * Not under it: that would show through where the picture is transparent. */
@Composable
fun RemotePicture(
    first: String,
    url: String,
    description: String?,
    modifier: Modifier = Modifier,
    scale: ContentScale = ContentScale.Crop,
    still: Boolean = !rememberMotionAllowed(),
    loading: Dp? = null,
) {
    var arrived by remember(url) { mutableStateOf(Media.ready(url) != null) }
    if (!arrived) RemotePicture(first, description, modifier, scale, still = true, loading = loading)
    RemotePicture(url, description.takeIf { arrived }, modifier, scale, still) { arrived = true }
}
