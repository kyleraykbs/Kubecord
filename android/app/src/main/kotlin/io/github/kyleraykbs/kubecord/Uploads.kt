package io.github.kyleraykbs.kubecord

import android.content.Context
import android.graphics.ImageDecoder
import android.net.Uri
import android.provider.OpenableColumns
import java.io.File
import java.io.FileInputStream
import java.net.URLConnection
import java.nio.channels.FileChannel
import java.util.UUID
import org.json.JSONObject

/** A file about to be sent: a copy only this app reads. */
class Upload(val file: File, val name: String, val width: Int?, val height: Int?) {
    val size get() = file.length()
    val url get() = "file://${file.path}"

    fun toJson(): JSONObject = JSONObject().put("path", file.path).put("name", name).put("size", size)
        .put("width", width ?: JSONObject.NULL).put("height", height ?: JSONObject.NULL)

    companion object {
        /** As many as one message carries. */
        const val MOST = 10

        private fun folder(context: Context) = context.cacheDir.resolve("uploads").also(LocalFiles::allow)

        /** A picture made here to be sent. */
        fun of(context: Context, bytes: ByteArray, name: String, width: Int, height: Int): Upload {
            val file = folder(context).apply { mkdirs() }.resolve(UUID.randomUUID().toString())
            file.writeBytes(bytes)
            return Upload(file, name, width, height)
        }

        /** A text sent as a file. */
        fun of(context: Context, text: String, name: String): Upload {
            val file = folder(context).apply { mkdirs() }.resolve(UUID.randomUUID().toString())
            file.writeText(text)
            return Upload(file, name, null, null)
        }

        /** Copies left by an app that was closed while sending. */
        fun clear(context: Context) {
            folder(context).deleteRecursively()
        }

        /** Copies what was picked; nothing when it is over [limit] bytes or
         * cannot be read. Slow. */
        fun copy(context: Context, uri: Uri, limit: Long): Result<Upload> = runCatching {
            val resolver = context.contentResolver
            var said = 0L
            val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use {
                if (!it.moveToFirst()) return@use null
                said = it.getColumnIndex(OpenableColumns.SIZE).let { at -> if (at < 0 || it.isNull(at)) 0 else it.getLong(at) }
                it.getColumnIndex(OpenableColumns.DISPLAY_NAME).let { at -> if (at < 0) null else it.getString(at) }
            }.orEmpty().ifBlank { uri.lastPathSegment.orEmpty() }.substringAfterLast('/').ifBlank { "file" }
            val file = folder(context).apply { mkdirs() }.resolve(UUID.randomUUID().toString())
            try {
                resolver.openInputStream(uri)!!.use { from ->
                    file.outputStream().use { to ->
                        val buffer = ByteArray(64 * 1024)
                        var total = 0L
                        while (true) {
                            val count = from.read(buffer)
                            if (count < 0) break
                            total += count
                            to.write(buffer, 0, count)
                            if (total > limit) {
                                val picture = isPicture(resolver.getType(uri), name)
                                to.flush()
                                val moves = picture && moves(file)
                                // The size is not always told: at least this.
                                throw TooLarge(name, maxOf(said, total), limit, uri, picture && !moves, moves)
                            }
                        }
                    }
                }
            } catch (error: Throwable) {
                file.delete()
                throw error
            }
            val size = if (isPicture(resolver.getType(uri), name)) pictureSize(file) else null
            Upload(file, name, size?.width, size?.height)
        }

        private fun moves(file: File) = Media.moves(ByteArray(32).also { head -> file.inputStream().use { it.read(head) } })

        private fun isPicture(type: String?, name: String): Boolean {
            val kind = type ?: URLConnection.guessContentTypeFromName(name)
            return kind?.startsWith("image/") == true
        }

        private fun pictureSize(file: File) = runCatching {
            var size: android.util.Size? = null
            ImageDecoder.decodeBitmap(pictureIn(file)) { decoder, info, _ ->
                size = info.size
                // Only the size is wanted.
                decoder.setTargetSampleSize(maxOf(1, maxOf(info.size.width, info.size.height) / 64))
            }
            size
        }.getOrNull()
    }
}

/** Mapped, not read: a photo can be large. */
fun pictureIn(file: File): ImageDecoder.Source =
    ImageDecoder.createSource(FileInputStream(file).use { it.channel.map(FileChannel.MapMode.READ_ONLY, 0, file.length()) })
