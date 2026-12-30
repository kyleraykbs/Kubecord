package io.github.kyleraykbs.kubecord

import android.content.ClipData
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Environment
import android.provider.MediaStore
import android.webkit.MimeTypeMap
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.core.content.FileProvider
import java.io.File
import java.io.IOException
import java.util.UUID
import java.util.concurrent.CopyOnWriteArraySet
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** The app's model, for what is drawn deep inside a message; none in tests
 * of single pieces. */
val LocalModel = staticCompositionLocalOf<AppModel?> { null }

/** Files on this phone that messages may show: pictures being sent, and
 * what the message log kept. A message naming any other file gets nothing. */
object LocalFiles {
    private val folders = CopyOnWriteArraySet<File>()

    fun allow(folder: File) {
        folders += folder.canonicalFile
    }

    /** The file a `file://` address names, if it may be read. */
    fun at(url: String): File? {
        if (!url.startsWith("file://")) return null
        val file = File(url.removePrefix("file://")).canonicalFile
        return file.takeIf { folders.any { folder -> it.startsWith(folder) } }
    }
}

/** Something in a message that can be saved or shared. */
data class Savable(val url: String, val name: String)

/** What a message holds that can be saved, each once. */
fun MessageRow.savable(): List<Savable> =
    (pictures.map(Picture::savable) + files.map { Savable(it.url, it.name) } + media.map { Savable(it.url, it.name) }).distinctBy { it.url }

fun Picture.savable(): Savable {
    // A GIF from a search is a video under its picture's address.
    val url = play ?: clip ?: full
    return Savable(url, url.substringBefore('?').substringBefore('#').substringAfterLast('/').ifBlank { "picture" })
}

/** On a picture or video over everything: keep it, or hand it on. */
@Composable
fun SaveButtons(thing: Savable) {
    val saver = LocalModel.current?.saver ?: return
    val context = LocalContext.current
    IconButton({ saver.save(context, listOf(thing)) }) { Icon(painterResource(R.drawable.download), "Save", tint = Color.White) }
    IconButton({ saver.share(context, listOf(thing)) }) { Icon(painterResource(R.drawable.share), "Share", tint = Color.White) }
}

/** Puts pictures and files in the phone's own folders, or hands them to
 * another app. */
class Saver(private val scope: CoroutineScope, private val tell: (String) -> Unit) {
    fun save(context: Context, things: List<Savable>) = work(things, "save") {
        tell("Saving…")
        var place = ""
        for (thing in things) place = store(context, fetch(context, thing))
        tell(if (things.size == 1) "Saved to $place" else "Saved ${things.size} files")
    }

    fun share(context: Context, things: List<Savable>) = work(things, "share") {
        send(context, things.map { fetch(context, it) })
    }

    /** Puts files made here in the phone's own folders; where that is. */
    suspend fun keep(context: Context, files: List<File>): String = withContext(Dispatchers.IO) { files.map { store(context, it) }.last() }

    /** Hands files made here to another app. */
    suspend fun send(context: Context, files: List<File>) {
        val uris = ArrayList(files.map { address(context, it) })
        val types = files.map { typeOf(it.name) }.distinct()
        val send = if (uris.size == 1) Intent(Intent.ACTION_SEND).putExtra(Intent.EXTRA_STREAM, uris[0])
        else Intent(Intent.ACTION_SEND_MULTIPLE).putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris)
        send.type = types.singleOrNull() ?: "*/*"
        // The other app may read these, and only these.
        send.clipData = ClipData.newRawUri(null, uris[0]).apply { uris.drop(1).forEach { addItem(ClipData.Item(it)) } }
        send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        withContext(Dispatchers.Main) { context.startActivity(Intent.createChooser(send, null)) }
    }

    private fun work(things: List<Savable>, what: String, run: suspend () -> Unit) {
        if (things.isEmpty()) return
        scope.launch(Dispatchers.IO) {
            runCatching { run() }.onFailure { tell("Could not $what ${if (things.size == 1) things[0].name else "these files"}") }
        }
    }

    /** A copy of its own, named as it should be. */
    private fun fetch(context: Context, thing: Savable): File {
        val file = fresh(context).resolve("file")
        if (thing.url.startsWith("file://")) (LocalFiles.at(thing.url) ?: throw IOException("not ours")).copyTo(file)
        else if (!source(thing.url, file.path)) throw IOException("no answer")
        val named = file.resolveSibling(nameOf(thing.name, file))
        if (!file.renameTo(named)) throw IOException("no name")
        return named
    }

    /** Copies a file where the phone keeps its kind; where that is. */
    private fun store(context: Context, file: File): String {
        val type = typeOf(file.name)
        val (table, place) = when (type.substringBefore('/')) {
            "image" -> MediaStore.Images.Media.EXTERNAL_CONTENT_URI to Environment.DIRECTORY_PICTURES
            "video" -> MediaStore.Video.Media.EXTERNAL_CONTENT_URI to Environment.DIRECTORY_MOVIES
            else -> MediaStore.Downloads.EXTERNAL_CONTENT_URI to Environment.DIRECTORY_DOWNLOADS
        }
        val resolver = context.contentResolver
        val values = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, file.name)
            put(MediaStore.MediaColumns.MIME_TYPE, type)
            put(MediaStore.MediaColumns.RELATIVE_PATH, "$place/Kubecord")
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
        val uri: Uri = resolver.insert(table, values) ?: throw IOException("no place")
        try {
            resolver.openOutputStream(uri)!!.use { to -> file.inputStream().use { it.copyTo(to) } }
            resolver.update(uri, ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }, null, null)
        } catch (error: Throwable) {
            resolver.delete(uri, null, null)
            throw error
        } finally {
            file.parentFile?.deleteRecursively()
        }
        return "$place/Kubecord"
    }

    companion object {
        /** Downloads an address to a file; whether it worked. */
        var source: (String, String) -> Boolean = { _, _ -> false }

        private fun folder(context: Context) = context.cacheDir.resolve("shared")

        /** A new folder for one file that another app may be given. */
        fun fresh(context: Context): File = folder(context).resolve(UUID.randomUUID().toString()).apply { mkdirs() }

        fun address(context: Context, file: File): Uri = FileProvider.getUriForFile(context, "${context.packageName}.files", file)

        /** Copies made for other apps the last time. */
        fun clear(context: Context) {
            folder(context).deleteRecursively()
        }

        private fun typeOf(name: String) =
            MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase()) ?: "application/octet-stream"

        /** A safe name, ending as what is in the file does when the address
         * did not say. */
        fun nameOf(name: String, file: File): String {
            val safe = name.map { if (it.isISOControl() || it in "/\\:*?\"<>|") '_' else it }.joinToString("").trimStart('.').takeLast(120).ifBlank { "file" }
            if (safe.substringAfterLast('.', "").length in 2..5) return safe
            val head = ByteArray(12).also { bytes -> file.inputStream().use { it.read(bytes) } }.toString(Charsets.ISO_8859_1)
            val ending = when {
                head.startsWith("\u0089PNG") -> "png"
                head.startsWith("\u00ff\u00d8") -> "jpg"
                head.startsWith("GIF8") -> "gif"
                head.startsWith("RIFF") && head.endsWith("WEBP") -> "webp"
                head.startsWith("ftyp", 4) -> "mp4"
                else -> return safe
            }
            return "$safe.$ending"
        }
    }
}
