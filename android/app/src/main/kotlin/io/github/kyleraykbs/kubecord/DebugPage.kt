package io.github.kyleraykbs.kubecord

import android.content.ClipData
import android.content.Context
import android.content.Intent
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable

@Serializable
data class LogText(val text: String, val cut: Boolean = false)

/** The logs, to be sent to somebody when something went wrong. */
@Composable
fun DebugPage(model: AppModel) {
    val context = LocalContext.current
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    var said by remember { mutableStateOf<String?>(null) }
    val copy = { last: Boolean ->
        scope.launch {
            val whose = if (last) "The last run's" else "This run's"
            val log = model.logText(last)
            if (log != null) clipboard.setClipEntry(ClipEntry(ClipData.newPlainText("Kubecord log", log.text)))
            said = when {
                log == null -> "$whose log is empty or was not kept."
                log.cut -> "$whose log is copied, its newest part only: Share Both has all of it."
                else -> "$whose log is copied."
            }
        }
        Unit
    }
    SettingsRow("Copy This Run's Log", "What was written since Kubecord started, as text") { TextButton({ copy(false) }) { Text("Copy") } }
    SettingsRow("Copy Last Run's Log", "The run before this one, as after a crash or a restart") { TextButton({ copy(true) }) { Text("Copy") } }
    SettingsRow("Share Both", "As one file, to send in a chat") {
        TextButton({
            scope.launch { said = if (share(context, model)) null else "Could not share the log." }
        }) { Text("Share") }
    }
    said?.let { Dim(it, Modifier.padding(horizontal = 20.dp, vertical = 8.dp)) }
}

private suspend fun share(context: Context, model: AppModel): Boolean {
    val file = Saver.fresh(context).resolve("Kubecord log.txt")
    if (!model.logFile(file.path)) return false
    val address = Saver.address(context, file)
    val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_STREAM, address)
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION).apply { clipData = ClipData.newRawUri(null, address) }
    return runCatching { context.startActivity(Intent.createChooser(send, null)) }.isSuccess
}
