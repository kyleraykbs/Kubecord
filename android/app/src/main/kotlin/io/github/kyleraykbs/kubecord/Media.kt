package io.github.kyleraykbs.kubecord

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import java.io.File
import java.security.MessageDigest

/**
 * Pictures, downloaded by the Rust side (so they look to Discord as the
 * desktop's do), kept in memory while there is room and on disk after that.
 */
object Media {
    private const val DISK_LIMIT = 150L * 1024 * 1024
    private const val LONGEST_SIDE = 2560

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
        val file = folder?.resolve(name(url))
        if (file != null && file.exists()) {
            file.setLastModified(System.currentTimeMillis())
            decode(file.readBytes())?.let { return it }
        }
        val bytes = downloads.withPermit { source(url) } ?: return null
        val picture = decode(bytes) ?: return null
        if (file != null) runCatching {
            val part = File.createTempFile("part", null, file.parentFile)
            part.writeBytes(bytes)
            part.renameTo(file)
        }
        return picture
    }

    private fun decode(bytes: ByteArray): ImageBitmap? {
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

/** A picture from the network, fading in unless it was already loaded. */
@Composable
fun RemotePicture(
    url: String,
    description: String?,
    modifier: Modifier = Modifier,
    scale: ContentScale = ContentScale.Crop,
) {
    var picture by remember(url) { mutableStateOf(Media.ready(url)) }
    val shown = remember(url) { Animatable(if (picture != null) 1f else 0f) }
    LaunchedEffect(url) {
        if (picture == null) {
            picture = Media.load(url)
            shown.animateTo(1f, tween(160))
        }
    }
    picture?.let {
        Image(it, description, modifier.graphicsLayer { alpha = shown.value }, contentScale = scale)
    }
}
