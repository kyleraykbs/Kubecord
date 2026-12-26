package io.github.kyleraykbs.kubecord

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.OpenDocument
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.content.MediaType
import androidx.compose.foundation.content.consume
import androidx.compose.foundation.content.contentReceiver
import androidx.compose.foundation.content.hasMediaType
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Puts [shown] where [from]..[to] is, with the cursor after it. */
private fun TextFieldState.put(shown: String, from: Int, to: Int) = edit {
    val start = from.coerceIn(0, length)
    replace(start, to.coerceIn(start, length), shown)
    placeCursorBeforeCharAt(start + shown.length)
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun Composer(model: AppModel, chat: Chat?) {
    val channel = model.channel ?: return
    val talk = model.talk
    if (chat?.request != null) return RequestBar(model, chat)
    if (model.voice.channel == channel) return VoiceBar(model)
    val thread = chat?.thread
    if (thread?.locked == true && !chat.canSend) return LockedBar(thread)
    val editing = model.editing
    val uploads = if (editing != null) emptyList() else model.uploads[channel].orEmpty()
    val reply = model.replies[channel]
    val canSend = chat?.canSend != false
    val field = remember(channel, editing?.id) { TextFieldState(model.writing) }
    val text = field.text
    var picking by remember { mutableStateOf(false) }
    var pickedFor by remember { mutableStateOf<Suggestion?>(null) }
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    // The box and the model follow each other; what was last handed over
    // tells whose change it is.
    LaunchedEffect(field) {
        var known = field.text.toString()
        launch {
            snapshotFlow { model.writing }.collect {
                if (it == known) return@collect
                known = it
                field.setTextAndPlaceCursorAtEnd(it)
            }
        }
        snapshotFlow { field.text.toString() to field.selection }.collect { (typed, cursor) ->
            if (typed != known) {
                known = typed
                model.edited(typed)
            }
            talk.look(if (typed.isEmpty() || !cursor.collapsed) null else typed.take(cursor.start))
        }
    }

    // Answering or changing a message is writing: the keyboard comes by itself.
    val focus = remember { FocusRequester() }
    val window = LocalWindowInfo.current
    val keyboard = LocalSoftwareKeyboardController.current
    val about = reply?.id to editing?.id
    var known by remember(channel) { mutableStateOf(about) }
    LaunchedEffect(channel, about) {
        if (about == known) return@LaunchedEffect
        known = about
        if (reply == null && editing == null) return@LaunchedEffect
        // The menu it was picked in has the keys until it is gone.
        snapshotFlow { window.isWindowFocused }.first { it }
        focus.requestFocus()
        keyboard?.show()
    }

    fun take(found: Suggestion) {
        talk.note(model.tokenKey, found.display, found.raw)
        field.put(found.display + if (found.trail) " " else "", found.from, found.to)
    }
    val filePicker = rememberLauncherForActivityResult(OpenDocument()) { uri ->
        val wanted = pickedFor
        pickedFor = null
        if (uri == null || wanted?.file == null) return@rememberLauncherForActivityResult
        scope.launch {
            withContext(Dispatchers.IO) { Upload.copy(context.applicationContext, uri, chat?.uploadLimit ?: 0) }
                .onSuccess {
                    talk.commandFile(wanted.file, it)
                    field.put(it.name + " ", wanted.from, wanted.to)
                }
                .onFailure { model.say(it.message ?: "That file could not be read") }
        }
    }

    Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 10.dp, vertical = 6.dp)) {
            if (thread != null && (thread.closed || thread.locked)) ClosedThread(model, chat.id, thread)
            SuggestionList(if (canSend) talk.suggestions.items else emptyList()) {
                if (it.file == null) return@SuggestionList take(it)
                pickedFor = it
                filePicker.launch(arrayOf("*/*"))
            }
            AnimatedVisibility(model.typing.isNotEmpty(), enter = expandVertically(Motion.quick()) + fadeIn(), exit = shrinkVertically(Motion.quick()) + fadeOut()) {
                Text(
                    model.typing, Modifier.padding(horizontal = 12.dp, vertical = 2.dp),
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
            }
            AnimatedVisibility(editing != null, enter = expandVertically(Motion.quick()) + fadeIn(), exit = shrinkVertically(Motion.quick()) + fadeOut()) {
                Row(Modifier.fillMaxWidth().padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text("Editing Message", Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
                    IconButton({ model.edit(null) }) { Icon(painterResource(R.drawable.close), "Stop Editing", Modifier.size(20.dp)) }
                }
            }
            if (uploads.isNotEmpty()) UploadTray(uploads) { model.detach(it) }
            AnimatedVisibility(reply != null && editing == null, enter = expandVertically(Motion.quick()) + fadeIn(), exit = shrinkVertically(Motion.quick()) + fadeOut()) {
                Row(Modifier.fillMaxWidth().padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                    // Keeps the name while it closes.
                    var name by remember { mutableStateOf("") }
                    if (reply != null) name = reply.name
                    Text("Replying to $name", Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    if (reply?.mine != true) Text(
                        if (talk.ping) "@ On" else "@ Off",
                        Modifier.semantics {
                            contentDescription = "Mention $name"
                            role = Role.Switch
                            toggleableState = ToggleableState(talk.ping)
                        }.pressable(sink = 0.9f) { talk.ping = !talk.ping }.padding(12.dp),
                        color = if (talk.ping) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                        style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.Bold,
                    )
                    IconButton({ model.reply(null) }) { Icon(painterResource(R.drawable.close), "Stop Replying", Modifier.size(20.dp)) }
                }
            }
            val wait = if (editing == null) secondsUntil(chat?.slowUntil) else 0
            Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp), Alignment.Bottom) {
                if ((chat?.canAttach == true || chat?.canPoll == true || chat?.canVoice == true) && editing == null) AttachButton(
                    model, channel, chat.uploadLimit, chat.canAttach, chat,
                )
                Row(
                    Modifier.weight(1f).clip(RoundedCornerShape(24.dp)).background(MaterialTheme.colorScheme.surfaceContainerHighest)
                        .animateContentSize(Motion.quick()),
                    verticalAlignment = Alignment.Bottom,
                ) {
                    BasicTextField(
                        field,
                        Modifier.weight(1f).focusRequester(focus).contentReceiver { given ->
                            // A picture from the keyboard or the clipboard.
                            if (chat?.canAttach != true || !given.hasMediaType(MediaType.Image)) return@contentReceiver given
                            val pictures = mutableListOf<Uri>()
                            val rest = given.consume { item -> item.uri?.let(pictures::add) == true }
                            model.attach(context, pictures)
                            rest
                        }.padding(start = 16.dp, top = 13.dp, bottom = 13.dp),
                        enabled = canSend,
                        textStyle = LocalTextStyle.current.copy(color = MaterialTheme.colorScheme.onSurface, fontSize = 16.sp),
                        cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                        keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences),
                        lineLimits = TextFieldLineLimits.MultiLine(maxHeightInLines = 6),
                        decorator = { inner ->
                            if (text.isEmpty()) Text(
                                when {
                                    !canSend -> "You cannot send messages here"
                                    else -> "Message ${if (chat?.private == false && thread == null) "#" else ""}${chat?.title.orEmpty()}"
                                },
                                color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis,
                            )
                            inner()
                        },
                    )
                    if (canSend) Box(
                        Modifier.size(48.dp).pressable(sink = 0.85f) { picking = true }, Alignment.Center,
                    ) { Icon(painterResource(R.drawable.emoji), "Emoji, GIFs and Stickers", tint = MaterialTheme.colorScheme.onSurfaceVariant) }
                }
                AnimatedVisibility((text.isNotBlank() || uploads.isNotEmpty()) && canSend, enter = scaleIn(Motion.bouncy()) + fadeIn(), exit = scaleOut(Motion.quick()) + fadeOut()) {
                    Box(
                        Modifier.size(48.dp).pressable(wait == 0, sink = 0.85f, onClick = { model.send() }).clip(CircleShape)
                            .background(if (wait == 0) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceContainerHighest),
                        Alignment.Center,
                    ) {
                        if (wait == 0) Icon(painterResource(R.drawable.send), "Send", Modifier.size(22.dp), MaterialTheme.colorScheme.onPrimary)
                        else Text("$wait", style = MaterialTheme.typography.labelLarge)
                    }
                }
            }
            if (wait > 0) Text(
                "Slowmode: you can send again in $wait s", Modifier.padding(start = 12.dp, top = 4.dp),
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
    if (picking) PickerSheet(
        model, editing == null, close = { picking = false },
        emoji = {
            val shown = if (it.raw != null) ":${it.name}:" else it.key
            talk.note(model.tokenKey, shown, it.raw ?: it.key)
            field.put("$shown ", field.selection.min, field.selection.max)
        },
    )
}

/** Counts down to [until]; 0 once it is over. */
@Composable
private fun secondsUntil(until: Long?): Int {
    var now by remember(until) { mutableLongStateOf(System.currentTimeMillis()) }
    if (until == null || until <= now) return 0
    LaunchedEffect(until) {
        while (System.currentTimeMillis() < until) {
            delay(250)
            now = System.currentTimeMillis()
        }
    }
    return ((until - now + 999) / 1000).toInt()
}

/** What the word being typed could become, over the message box. */
@Composable
private fun SuggestionList(items: List<Suggestion>, take: (Suggestion) -> Unit) {
    AnimatedVisibility(items.isNotEmpty(), enter = expandVertically(Motion.quick()) + fadeIn(), exit = shrinkVertically(Motion.quick()) + fadeOut()) {
        // Keeps its rows while it closes.
        var shown by remember { mutableStateOf(items) }
        if (items.isNotEmpty()) shown = items
        LazyColumn(Modifier.fillMaxWidth().heightIn(max = 260.dp).padding(bottom = 6.dp)) {
            itemsIndexed(shown) { _, item ->
                Row(
                    Modifier.fillMaxWidth().pressable(sink = 0.98f) { take(item) }.padding(horizontal = 12.dp, vertical = 10.dp),
                    Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
                ) {
                    when {
                        item.glyph != null -> Text(item.glyph, fontSize = 22.sp)
                        item.icon != null -> RemotePicture(item.icon, null, Modifier.size(26.dp).clip(RoundedCornerShape(8.dp)))
                    }
                    Text(item.title, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(
                        item.detail, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis,
                        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}

/** In a locked thread: why there is no message box. */
@Composable
private fun LockedBar(thread: ThreadState) {
    val what = if (thread.post) "post" else "thread"
    Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
        Row(
            Modifier.fillMaxWidth().navigationBarsPadding().padding(20.dp, 16.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
        ) {
            Icon(painterResource(R.drawable.lock), null, Modifier.size(20.dp), MaterialTheme.colorScheme.onSurfaceVariant)
            Text("This $what is ${if (thread.closed) "closed and locked" else "locked"}. Only those who manage it can write here.", color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** In a message request: who it is from, in place of the message box. */
@Composable
private fun RequestBar(model: AppModel, chat: Chat) {
    var answered by remember(chat.id) { mutableStateOf(false) }
    Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(16.dp), Arrangement.spacedBy(8.dp)) {
            Text("${chat.title} wants to message you", style = MaterialTheme.typography.titleMedium)
            Text(
                if (chat.request == true) "Discord thinks this is spam. Accept only if you know them."
                else "Accept to reply. Ignoring removes the conversation; they won't be told.",
                style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp)) {
                val answer = { accept: Boolean ->
                    answered = true
                    model.talk.answerRequest(accept)
                    if (!accept) model.showChat(false)
                }
                OutlinedButton({ answer(false) }, Modifier.weight(1f), !answered) { Text("Ignore") }
                Button({ answer(true) }, Modifier.weight(1f), !answered) { Text("Accept") }
            }
        }
    }
}
