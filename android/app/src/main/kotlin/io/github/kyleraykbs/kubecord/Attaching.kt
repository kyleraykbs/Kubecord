package io.github.kyleraykbs.kubecord

import android.Manifest
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.OpenMultipleDocuments
import androidx.activity.result.contract.ActivityResultContracts.PickMultipleVisualMedia
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** Picks pictures, videos or files to send. Android's own pickers: the app
 * sees only what is chosen in them, so it needs no permission. */
@Composable
fun AttachButton(model: AppModel) {
    val context = LocalContext.current
    var open by remember { mutableStateOf(false) }
    var polling by remember { mutableStateOf(false) }
    val chat = model.chat
    val attach = { picked: List<Uri> -> if (picked.isNotEmpty()) model.attach(context, picked) }
    val media = rememberLauncherForActivityResult(PickMultipleVisualMedia(Upload.MOST), attach)
    val files = rememberLauncherForActivityResult(OpenMultipleDocuments(), attach)
    val microphone = rememberLauncherForActivityResult(RequestPermission()) { allowed ->
        if (allowed) model.record(context)
        else model.say("Recording needs the microphone. You can allow it for Kubecord in the phone's settings.")
    }
    Box {
        Box(
            Modifier.size(48.dp).pressable(sink = 0.85f) { open = true }.clip(CircleShape)
                .background(MaterialTheme.colorScheme.surfaceContainerHighest),
            Alignment.Center,
        ) { Icon(painterResource(R.drawable.add), "Attach") }
        DropdownMenu(open, { open = false }) {
            if (chat?.canAttach == true) DropdownMenuItem({ Text("Photos & Videos") }, {
                open = false
                media.launch(PickVisualMediaRequest())
            })
            if (chat?.canAttach == true) DropdownMenuItem({ Text("Files") }, {
                open = false
                files.launch(arrayOf("*/*"))
            })
            if (chat?.canVoice == true) DropdownMenuItem({ Text("Voice Message") }, {
                open = false
                when {
                    model.calls.call != null -> model.say("You can record once the call has ended.")
                    VoiceRecorder.allowed(context) -> model.record(context)
                    else -> microphone.launch(Manifest.permission.RECORD_AUDIO)
                }
            })
            if (chat?.canPoll == true) DropdownMenuItem({ Text("Poll") }, {
                open = false
                polling = true
            })
        }
    }
    if (polling) NewPollSheet(model) { polling = false }
}

/** What goes with the message; tap one's cross to leave it out. */
@Composable
fun UploadTray(uploads: List<Upload>, remove: (Upload) -> Unit) {
    Row(
        Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(vertical = 6.dp),
        Arrangement.spacedBy(8.dp),
    ) {
        for (upload in uploads) Box(
            Modifier.size(88.dp).clip(RoundedCornerShape(12.dp)).background(MaterialTheme.colorScheme.surfaceContainerHighest),
            Alignment.Center,
        ) {
            if (upload.width != null) RemotePicture(upload.url, upload.name, Modifier.fillMaxSize())
            else Text(
                upload.name, Modifier.padding(8.dp),
                style = MaterialTheme.typography.labelSmall, maxLines = 3, overflow = TextOverflow.Ellipsis,
            )
            Box(
                Modifier.align(Alignment.TopEnd).padding(4.dp).size(26.dp).pressable { remove(upload) }.clip(CircleShape)
                    .background(Color.Black.copy(alpha = 0.6f)),
                Alignment.Center,
            ) { Icon(painterResource(R.drawable.close), "Remove ${upload.name}", Modifier.size(16.dp), Color.White) }
        }
    }
}
