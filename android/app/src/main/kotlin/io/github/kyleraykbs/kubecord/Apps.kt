package io.github.kyleraykbs.kubecord

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.OpenMultipleDocuments
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

/** An app's buttons, menus and layout. [talk]: none where they cannot be
 * used (a message found elsewhere). */
@Composable
fun Parts(row: MessageRow, parts: List<Part>, busy: List<String>, talk: ChatModel?, view: (Picture) -> Unit) {
    for (part in parts) PartView(row, part, busy, talk, view)
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PartView(row: MessageRow, part: Part, busy: List<String>, talk: ChatModel?, view: (Picture) -> Unit) {
    when (part.kind) {
        "row" -> FlowRow(Modifier.padding(top = 2.dp), Arrangement.spacedBy(8.dp), Arrangement.spacedBy(8.dp)) {
            Parts(row, part.parts, busy, talk, view)
        }
        "button" -> AppButton(row, part, "${row.id}:${part.id}" in busy, talk)
        "select" -> AppMenu(row, part, "${row.id}:${part.id}" in busy, talk)
        "text" -> RichText(part.text)
        "section" -> Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp)) {
            Column(Modifier.weight(1f), Arrangement.spacedBy(4.dp)) { Parts(row, part.parts, busy, talk, view) }
            part.accessory?.let { PartView(row, it, busy, talk, view) }
        }
        "thumbnail" -> part.url?.let { RemotePicture(it, part.label, Modifier.size(80.dp).clip(RoundedCornerShape(10.dp))) }
        "gallery", "file" -> {
            if (part.pictures.isNotEmpty()) Mosaic(part.pictures, part.height, view)
            for (file in part.files) FileCard(file, view)
        }
        "separator" -> {
            val gap = if (part.large) 12.dp else 4.dp
            if (part.line) HorizontalDivider(Modifier.padding(vertical = gap)) else Spacer(Modifier.height(gap * 2))
        }
        "container" -> Row(
            Modifier.fillMaxWidth().height(IntrinsicSize.Min).clip(RoundedCornerShape(10.dp)).background(MaterialTheme.colorScheme.surfaceContainerHigh),
        ) {
            part.color?.let { Box(Modifier.width(4.dp).fillMaxHeight().background(Color(0xFF000000 or it.toLong()))) }
            Column(Modifier.weight(1f).padding(12.dp), Arrangement.spacedBy(6.dp)) { Parts(row, part.parts, busy, talk, view) }
        }
    }
}

@Composable
private fun AppButton(row: MessageRow, part: Part, waiting: Boolean, talk: ChatModel?) {
    val context = LocalContext.current
    val colors = MaterialTheme.colorScheme
    val (fill, ink) = when (part.style) {
        "primary" -> colors.primary to colors.onPrimary
        "success" -> Color(0xFF248046) to Color.White
        "danger" -> Color(0xFFC9353C) to Color.White
        else -> colors.surfaceContainerHighest to colors.onSurface
    }
    val works = !part.disabled && !waiting && (part.style == "link" || talk != null)
    Row(
        Modifier.heightIn(min = 44.dp).pressable(works, sink = 0.94f) {
            if (part.style == "link") part.url?.let(context::open) else talk?.use(row, part)
        }.clip(RoundedCornerShape(10.dp)).background(fill).alpha(if (part.disabled || waiting) 0.5f else 1f).padding(horizontal = 16.dp),
        Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
    ) {
        if (waiting) CircularProgressIndicator(Modifier.size(16.dp), ink, 2.dp)
        part.emoji?.let { SmallEmojiPicture(it, 18) }
        part.label?.let { Text(it, color = ink, fontWeight = FontWeight.Medium) }
        if (part.style == "link") Text("↗", color = colors.onSurfaceVariant)
    }
}

/** A menu: opens its choices in a sheet. One choice is sent at once. */
@Composable
private fun AppMenu(row: MessageRow, part: Part, waiting: Boolean, talk: ChatModel?) {
    var open by remember { mutableStateOf(false) }
    Row(
        Modifier.widthIn(max = 400.dp).fillMaxWidth().heightIn(min = 48.dp).pressable(!part.disabled && !waiting && talk != null) { open = true }
            .clip(RoundedCornerShape(10.dp)).background(MaterialTheme.colorScheme.surfaceContainerHighest)
            .alpha(if (part.disabled || waiting) 0.5f else 1f).padding(horizontal = 14.dp),
        Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
    ) {
        Text(part.label.orEmpty(), Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (waiting) CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
        else Icon(painterResource(R.drawable.chevron), null, Modifier.size(20.dp))
    }
    if (open) ChoiceSheet(part.choices, part.min, part.max, { open = false }) {
        open = false
        talk?.use(row, part, it)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ChoiceSheet(choices: List<Choice>, min: Int, max: Int, close: () -> Unit, choose: (List<String>) -> Unit) {
    ModalBottomSheet(close) { Choices(choices, min, max, choose) }
}

@Composable
fun Choices(choices: List<Choice>, min: Int, max: Int, choose: (List<String>) -> Unit) {
    var search by remember { mutableStateOf("") }
    var picked by remember { mutableStateOf(choices.filter { it.chosen }.map { it.value }) }
    val word = search.trim().lowercase()
    Column(Modifier.fillMaxWidth().padding(bottom = 16.dp)) {
        if (choices.size > 12) OutlinedTextField(
            search, { search = it }, Modifier.fillMaxWidth().padding(16.dp, 4.dp), placeholder = { Text("Search") }, singleLine = true,
        )
        LazyColumn(Modifier.weight(1f, fill = false)) {
            items(choices.filter { word in it.label.lowercase() || word in it.detail.lowercase() }, { it.value }) { choice ->
                val on = choice.value in picked
                Row(
                    Modifier.fillMaxWidth().pressable(sink = 0.98f) {
                        when {
                            max == 1 -> choose(listOf(choice.value))
                            on -> picked = picked - choice.value
                            picked.size < max -> picked = picked + choice.value
                        }
                    }.padding(horizontal = 20.dp, vertical = 12.dp),
                    Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
                ) {
                    choice.emoji?.let { SmallEmojiPicture(it, 22) }
                    Column(Modifier.weight(1f)) {
                        Text(choice.label)
                        if (choice.detail.isNotEmpty()) Text(choice.detail, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    if (max > 1) Checkbox(on, null) else if (on) Icon(painterResource(R.drawable.check), "Chosen")
                }
            }
        }
        if (max > 1) Button({ choose(picked) }, Modifier.fillMaxWidth().padding(20.dp, 8.dp), picked.size in min..max) {
            Text(if (picked.size < min) "Choose at Least $min" else "Done")
        }
    }
}

/** A form an app opened. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FormSheet(model: AppModel, form: AppForm) {
    ModalBottomSheet(model.talk::closeForm, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) { Form(model, form) }
}

@Composable
fun Form(model: AppModel, form: AppForm) {
    val texts = remember(form) { mutableStateMapOf<Int, String>().apply { form.fields.forEach { f -> f.field?.let { put(it, f.value) } } } }
    val picks = remember(form) { mutableStateMapOf<Int, List<String>>().apply { form.fields.forEach { f -> f.field?.let { put(it, f.choices.filter { c -> c.chosen }.map { c -> c.value }) } } } }
    val files = remember(form) { mutableStateMapOf<Int, List<Upload>>() }
    var choosing by remember(form) { mutableStateOf<FormField?>(null) }
    fun filled(field: FormField): Boolean {
        val at = field.field ?: return true
        val needed = if (field.required) maxOf(field.min, 1) else 0
        return when (field.kind) {
            "text" -> texts[at].orEmpty().length.let { (it > 0 || !field.required) && (it == 0 || it in field.min..field.max) }
            "select" -> picks[at].orEmpty().size >= needed
            else -> files[at].orEmpty().size >= needed
        }
    }
    Column(
        Modifier.fillMaxWidth().imePadding().verticalScroll(rememberScrollState()).padding(start = 20.dp, end = 20.dp, bottom = 24.dp),
        Arrangement.spacedBy(14.dp),
    ) {
        Column {
            Text(form.title, style = MaterialTheme.typography.titleLarge)
            if (form.app.isNotEmpty()) Text(form.app, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        if (form.text.isNotEmpty()) Text(form.text)
        for (field in form.fields) Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(6.dp)) {
            Text(field.label + if (field.required) " *" else "", style = MaterialTheme.typography.titleSmall)
            if (field.detail.isNotEmpty()) Text(field.detail, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            val at = field.field
            when {
                at == null -> Text("This field is not supported in Kubecord yet.", color = MaterialTheme.colorScheme.onSurfaceVariant)
                field.kind == "text" -> OutlinedTextField(
                    texts[at].orEmpty(), { texts[at] = it.take(field.max) }, Modifier.fillMaxWidth(),
                    placeholder = { Text(field.placeholder) }, singleLine = !field.long, minLines = if (field.long) 3 else 1,
                )
                field.kind == "select" -> OutlinedButton({ choosing = field }, Modifier.fillMaxWidth()) {
                    val chosen = field.choices.filter { it.value in picks[at].orEmpty() }.joinToString { it.label }
                    Text(chosen.ifEmpty { field.placeholder }, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                else -> FormFiles(model, field.max, files[at].orEmpty()) { files[at] = it }
            }
        }
        Button(
            {
                model.talk.submit(form.fields.mapNotNull { it.field }.sorted().map { at ->
                    JSONObject().put("text", texts[at].orEmpty()).put("values", JSONArray(picks[at].orEmpty()))
                        .put("files", JSONArray(files[at].orEmpty().map(Upload::toJson)))
                })
            },
            Modifier.fillMaxWidth(), form.fields.all(::filled),
        ) { Text("Submit") }
    }
    choosing?.let { field ->
        val at = field.field ?: return@let
        ChoiceSheet(field.choices.map { it.copy(chosen = it.value in picks[at].orEmpty()) }, if (field.required) field.min else 0, field.max, { choosing = null }) {
            picks[at] = it
            choosing = null
        }
    }
}

@Composable
private fun FormFiles(model: AppModel, most: Int, chosen: List<Upload>, change: (List<Upload>) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val picker = rememberLauncherForActivityResult(OpenMultipleDocuments()) { picked: List<Uri> ->
        scope.launch {
            val limit = model.chat?.uploadLimit ?: 0
            val copied = withContext(Dispatchers.IO) { picked.take(most).map { Upload.copy(context.applicationContext, it, limit) } }
            copied.firstNotNullOfOrNull { it.exceptionOrNull() }?.let { model.say(it.message ?: "That file could not be read") }
            change(copied.mapNotNull { it.getOrNull() })
        }
    }
    OutlinedButton({ picker.launch(arrayOf("*/*")) }, Modifier.fillMaxWidth()) {
        Text(chosen.joinToString { it.name }.ifEmpty { if (most > 1) "Choose Files…" else "Choose a File…" }, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}
