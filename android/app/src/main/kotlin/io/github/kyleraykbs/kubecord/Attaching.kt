package io.github.kyleraykbs.kubecord

import android.Manifest
import android.content.ActivityNotFoundException
import android.content.pm.PackageManager
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.OpenMultipleDocuments
import androidx.activity.result.contract.ActivityResultContracts.PickMultipleVisualMedia
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.activity.result.contract.ActivityResultContracts.TakePicture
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
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import java.time.LocalDateTime
import java.time.format.DateTimeFormatter

/** Picks pictures, videos or files to send, or takes a photo. Android's own
 * pickers: the app sees only what is chosen in them, so it needs no
 * permission. The phone's camera app takes the photo, but Android wants the
 * camera allowed for that too in an app that also uses it itself.
 * [files]: whether files may go to [channel], of [limit] bytes at most;
 * [chat]: the open one, where voice messages and polls are sent too. */
@Composable
fun AttachButton(model: AppModel, channel: String, limit: Long, files: Boolean, chat: Chat? = null) {
    val context = LocalContext.current
    var open by remember { mutableStateOf(false) }
    var polling by remember { mutableStateOf(false) }
    val attach = { picked: List<Uri> -> if (picked.isNotEmpty()) model.attach(context, picked, channel, limit) }
    val media = rememberLauncherForActivityResult(PickMultipleVisualMedia(Upload.MOST), attach)
    val documents = rememberLauncherForActivityResult(OpenMultipleDocuments(), attach)
    // Kept while the camera app is in front: turning the phone starts this
    // screen anew.
    var taking by rememberSaveable { mutableStateOf<String?>(null) }
    val photo = rememberLauncherForActivityResult(TakePicture()) { taken ->
        val uri = taking?.toUri()
        taking = null
        if (taken && uri != null) attach(listOf(uri))
    }
    val takePhoto = {
        val name = "photo-${LocalDateTime.now().format(DateTimeFormatter.ofPattern("yyyyMMdd-HHmmss"))}.jpg"
        val uri = Saver.address(context, Saver.fresh(context).resolve(name))
        taking = uri.toString()
        try {
            photo.launch(uri)
        } catch (_: ActivityNotFoundException) {
            taking = null
            model.say("There is no camera app on this phone.")
        }
    }
    val camera = rememberLauncherForActivityResult(RequestPermission()) { allowed ->
        if (allowed) takePhoto()
        else model.say("Taking a photo needs the camera. You can allow it for Kubecord in the phone's settings.")
    }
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
            if (files) DropdownMenuItem({ Text("Take Photo") }, {
                open = false
                if (context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) takePhoto()
                else camera.launch(Manifest.permission.CAMERA)
            }, leadingIcon = { Icon(painterResource(R.drawable.take_photo), null) })
            if (files) DropdownMenuItem({ Text("Photos & Videos") }, {
                open = false
                media.launch(PickVisualMediaRequest())
            }, leadingIcon = { Icon(painterResource(R.drawable.picture), null) })
            if (files) DropdownMenuItem({ Text("Files") }, {
                open = false
                documents.launch(arrayOf("*/*"))
            }, leadingIcon = { Icon(painterResource(R.drawable.file), null) })
            if (chat?.canVoice == true) DropdownMenuItem({ Text("Voice Message") }, {
                open = false
                when {
                    model.calls.call != null -> model.say("You can record once the call has ended.")
                    VoiceRecorder.allowed(context) -> model.record(context)
                    else -> microphone.launch(Manifest.permission.RECORD_AUDIO)
                }
            }, leadingIcon = { Icon(painterResource(R.drawable.mic), null) })
            if (chat?.canPoll == true) DropdownMenuItem({ Text("Poll") }, {
                open = false
                polling = true
            }, leadingIcon = { Icon(painterResource(R.drawable.poll), null) })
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
                Modifier.align(Alignment.TopEnd).size(44.dp).pressable { remove(upload) }.padding(14.dp, 4.dp, 4.dp, 14.dp).clip(CircleShape)
                    .background(Color.Black.copy(alpha = 0.6f)),
                Alignment.Center,
            ) { Icon(painterResource(R.drawable.close), "Remove ${upload.name}", Modifier.size(16.dp), Color.White) }
        }
    }
}
