package io.github.kyleraykbs.kubecord

import android.content.ClipData
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.ImageDecoder
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.drawable.BitmapDrawable
import android.net.Uri
import android.provider.OpenableColumns
import android.text.format.DateUtils
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.OpenDocument
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import java.io.File
import java.util.UUID
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonPrimitive
import org.json.JSONObject

private val AdminRow.on get() = value.jsonPrimitive.booleanOrNull == true
private val AdminRow.number get() = value.jsonPrimitive.intOrNull
private val AdminRow.text get() = value.jsonPrimitive.contentOrNull.orEmpty()

/** What is on one screen, read again as things change, and what is done on it. */
private class Desk(val model: AppModel, val place: JsonObject, val page: AdminPage, val act: (AdminRow, Any?) -> Unit) {
    val people get() = model.people

    fun go(row: AdminRow) {
        val to = row.open ?: return
        if (row.sheet) people.show(Sheet.Admin(to)) else people.open(Page.Admin(to))
    }
}

@Composable
private fun rememberPage(people: PeopleModel, place: JsonObject, query: String, gone: () -> Unit): AdminPage? {
    var page by remember(place) { mutableStateOf<AdminPage?>(null) }
    LaunchedEffect(place) { people.adminOpen(place) }
    LaunchedEffect(place, query, people.adminChanges) {
        val now = people.adminPage(place, query)
        if (now != null) page = now else gone()
    }
    return page
}

@Composable
fun AdminScreen(model: AppModel, place: JsonObject) {
    val people = model.people
    var query by remember { mutableStateOf("") }
    val page = rememberPage(people, place, query) { people.adminGone(place) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(query) {
        if (query.isBlank()) return@LaunchedEffect
        // Once typing pauses.
        delay(SEARCH_AFTER)
        people.adminSearch(place, query.trim())
    }
    val desk = page?.let { Desk(model, place, it) { row, value -> scope.launch { people.adminDo(place, row.id, value) } } }
    PageFrame(page?.title.orEmpty(), people::back, {
        val add = page?.add
        if (add != null) RowButton(desk!!, add)
    }) {
        if (page == null || desk == null) return@PageFrame Spinner()
        if (page.order) return@PageFrame OrderList(desk)
        if (page.search != null) OutlinedTextField(
            query, { query = it }, Modifier.fillMaxWidth().padding(16.dp, 8.dp),
            placeholder = { Text(page.search) }, singleLine = true,
        )
        if (page.submit != null) return@PageFrame Column(Modifier.imePadding()) {
            val form = remember { Filled() }
            LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = 24.dp)) { rows(desk, form) }
            BottomBar { SubmitButton(desk, form, Modifier.weight(1f)) {} }
        }
        LazyColumn(contentPadding = PaddingValues(bottom = 48.dp)) { rows(desk, null) }
    }
}

/** The same, sliding up from the bottom: for menus and short forms. */
@Composable
fun AdminSheet(model: AppModel, place: JsonObject) {
    val people = model.people
    val page = rememberPage(people, place, "") { people.closeSheet() } ?: return Spinner(Modifier.height(200.dp))
    val scope = rememberCoroutineScope()
    val desk = Desk(model, place, page) { row, value ->
        // A button is the last thing done in a menu; a form stays.
        if (row.kind == AdminKind.Button && page.submit == null && row.id != "profile") people.closeSheet()
        scope.launch { people.adminDo(place, row.id, value) }
    }
    val form = if (page.submit == null) null else remember { Filled() }
    Column(Modifier.imePadding()) {
        SheetTitle(page.title)
        if (page.detail != null) Dim(page.detail, Modifier.padding(start = 24.dp, end = 24.dp, bottom = 8.dp), 12)
        for (section in page.sections) {
            if (section.title != null) Heading(section.title, Modifier.padding(start = 8.dp))
            for (row in section.rows) RowView(desk, row, form)
            if (section.text != null) Dim(section.text, Modifier.padding(horizontal = 24.dp, vertical = 4.dp), 12)
        }
        if (form != null) SubmitButton(desk, form, Modifier.fillMaxWidth().padding(24.dp, 12.dp), people::closeSheet)
    }
}

private fun LazyListScope.rows(desk: Desk, form: Filled?) {
    val page = desk.page
    if (page.detail != null) item { Dim(page.detail, Modifier.padding(24.dp, 12.dp), 20) }
    if (page.loading) item { Spinner() }
    for (section in page.sections) {
        if (section.title != null) item { Heading(section.title, Modifier.padding(start = 8.dp)) }
        if (section.text != null) item { Dim(section.text, Modifier.padding(horizontal = 24.dp, vertical = 4.dp), 12) }
        items(section.rows, contentType = { it.kind }) { RowView(desk, it, form) }
    }
}

/** What is filled in on a form, until it is sent whole. */
private class Filled {
    val filled = mutableStateMapOf<String, Any>()

    /** The rows' own values where nothing else was filled in. */
    fun value(row: AdminRow): Any? = filled[row.id] ?: when (row.kind) {
        AdminKind.Switch -> row.on
        AdminKind.Text -> row.text
        AdminKind.File -> null
        else -> row.number
    }

    fun ready(page: AdminPage) = page.sections.all { section ->
        section.rows.all { row ->
            val value = value(row)
            (!row.needed || value != null && value != false && (value as? String)?.isBlank() != true) &&
                (row.exactly == null || (value as? String)?.trim() == row.exactly)
        }
    }

    fun whole(page: AdminPage) = JSONObject().also {
        for (section in page.sections) for (row in section.rows) {
            if (row.kind != AdminKind.Button && row.kind != AdminKind.Plain) it.put(row.id, value(row) ?: JSONObject.NULL)
        }
    }
}

@Composable
private fun SubmitButton(desk: Desk, form: Filled, modifier: Modifier, sent: () -> Unit) {
    val scope = rememberCoroutineScope()
    val submit = desk.page.submit ?: return
    Button(
        {
            scope.launch {
                if (desk.people.adminDo(desk.place, "submit", form.whole(desk.page))) sent()
            }
        },
        modifier, enabled = form.ready(desk.page),
        colors = if (!submit.danger) ButtonDefaults.buttonColors() else ButtonDefaults.buttonColors(
            MaterialTheme.colorScheme.error, MaterialTheme.colorScheme.onError,
        ),
    ) { Text(submit.yes) }
}

/** The button beside a page's title. */
@Composable
private fun RowButton(desk: Desk, row: AdminRow) {
    val pick = rememberPicker(row) { desk.act(row, it) }
    IconButton({
        when {
            row.open != null -> desk.go(row)
            row.files != null -> pick()
            row.id.startsWith("invite:") -> desk.people.show(Sheet.Invite(row.id.substringAfter(':'), null))
            else -> desk.act(row, null)
        }
    }) { Icon(painterResource(if (row.id == "refresh") R.drawable.refresh else R.drawable.add), row.title) }
}

@Composable
private fun RowView(desk: Desk, row: AdminRow, form: Filled?) {
    // Drawn again, a control shows what Discord has: one refused goes back.
    val drawn = if (form == null) desk.page.drawn else 0
    val set = { value: Any -> if (form != null) form.filled[row.id] = value else desk.act(row, value) }
    val faded = if (row.off) Modifier.alpha(0.5f) else Modifier
    when (row.kind) {
        AdminKind.Plain -> PlainRow(desk, row, faded)
        AdminKind.Button -> {
            var asking by remember { mutableStateOf(false) }
            SheetRow(row.title, if (row.danger) MaterialTheme.colorScheme.error else Color.Unspecified, row.detail) {
                if (row.ask != null) asking = true
                else if (row.id == "profile") desk.people.openProfile(
                    desk.place["user"]!!.jsonPrimitive.content, desk.place["server"]?.jsonPrimitive?.contentOrNull,
                )
                else desk.act(row, null)
            }
            if (asking) AskFirst(row, { asking = false }) { desk.act(row, null) }
        }
        AdminKind.Switch -> Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            if (row.dot != null) Dot(row.dot, Modifier.padding(start = 24.dp))
            Box(faded.weight(1f)) {
                val now = if (form == null) row.on else form.value(row) == true
                androidx.compose.runtime.key(drawn) {
                    SwitchRow(row.title, now, row.detail, enabled = !row.off) { set(it) }
                }
            }
        }
        AdminKind.Choice -> Column(Modifier.padding(24.dp, 8.dp), Arrangement.spacedBy(4.dp)) {
            var at by remember(drawn, row.value) { mutableStateOf(row.number ?: -1) }
            Choose(row.title, row.choices, at) {
                if (it != at) {
                    at = it
                    set(it)
                }
            }
            if (row.detail != null) Dim(row.detail)
        }
        AdminKind.Text -> if (form != null) FormText(row, form) else {
            var asking by remember { mutableStateOf(false) }
            SheetRow(row.title, detail = row.text.ifEmpty { row.detail }) { asking = true }
            if (asking) AskText(
                row.title, row.text, row.hint.orEmpty(), "Save", row.most ?: 100, empty = !row.needed, close = { asking = false },
            ) { if (it != row.text) set(it) }
        }
        AdminKind.Number -> NumberRow(row, drawn) { set(it) }
        AdminKind.Color -> ColorRow(row, drawn) { set(it) }
        AdminKind.Tri -> TriRow(row, drawn) { set(it) }
        AdminKind.File -> {
            var name by remember { mutableStateOf<String?>(null) }
            val pick = rememberPicker(row) {
                name = it.getString("name")
                set(it)
            }
            Row(
                Modifier.fillMaxWidth().heightIn(min = 60.dp).pressable(sink = 0.98f, onClick = pick).padding(horizontal = 24.dp, vertical = 8.dp),
                Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
            ) {
                if (row.face) Face(row.picture, desk.model.server?.name.orEmpty(), Modifier.size(56.dp).clip(RoundedCornerShape(16.dp)), 20)
                Column(Modifier.weight(1f)) {
                    Text(row.title)
                    Dim(name ?: row.detail ?: "Tap to choose")
                }
                Acts(desk, row)
            }
        }
    }
}

@Composable
private fun PlainRow(desk: Desk, row: AdminRow, modifier: Modifier) {
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    val click: (() -> Unit)? = when {
        row.open != null -> ({ desk.go(row) })
        row.copy != null -> ({
            scope.launch { clipboard.setClipEntry(ClipEntry(ClipData.newPlainText("Link", row.copy))) }
            Unit
        })
        else -> null
    }
    Row(
        modifier.fillMaxWidth().heightIn(min = 56.dp)
            .then(if (click == null) Modifier else Modifier.pressable(sink = 0.98f, onClick = click))
            .padding(start = 24.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
        Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
    ) {
        if (row.allowed != null) Icon(
            painterResource(if (row.allowed) R.drawable.check else R.drawable.close), if (row.allowed) "Allowed" else "Denied",
            Modifier.size(20.dp), if (row.allowed) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.error,
        )
        if (row.dot != null) Dot(row.dot)
        if (row.face) Face(row.picture, row.title, Modifier.size(40.dp).clip(CircleShape))
        else if (row.picture != null) RemotePicture(row.picture, null, Modifier.size(36.dp))
        Column(Modifier.weight(1f)) {
            Text(row.title, color = if (row.danger) MaterialTheme.colorScheme.error else Color.Unspecified)
            val time = row.at?.let { DateUtils.getRelativeTimeSpanString(it).toString() }
            val detail = row.detail ?: time ?: if (row.copy != null) "Tap to copy" else null
            if (detail != null) Dim(detail, lines = 6)
        }
        Acts(desk, row)
    }
}

/** What else can be done with a row, behind its button. */
@Composable
private fun Acts(desk: Desk, row: AdminRow) {
    if (row.acts.isEmpty()) return
    var open by remember { mutableStateOf(false) }
    var chosen by remember { mutableStateOf<AdminRow?>(null) }
    Box {
        IconButton({ open = true }) { Icon(painterResource(R.drawable.more), "More for ${row.title}") }
        DropdownMenu(open, { open = false }) {
            for (act in row.acts) DropdownMenuItem(
                { Text(act.title, color = if (act.danger) MaterialTheme.colorScheme.error else Color.Unspecified) },
                {
                    open = false
                    if (act.ask != null || act.kind == AdminKind.Text) chosen = act else desk.act(act, null)
                },
            )
        }
    }
    val act = chosen ?: return
    if (act.kind == AdminKind.Text) AskText(
        act.title, act.text, act.hint.orEmpty(), "Save", act.most ?: 100, empty = !act.needed, close = { chosen = null },
    ) { if (it != act.text) desk.act(act, it) }
    else AskFirst(act, { chosen = null }) { desk.act(act, null) }
}

@Composable
private fun AskFirst(row: AdminRow, close: () -> Unit, act: () -> Unit) {
    val ask = row.ask ?: return
    Confirm(ask.title, ask.text, ask.yes, row.danger, close, act)
}

@Composable
private fun Dot(color: Int, modifier: Modifier = Modifier) {
    val shown = if (color == 0) MaterialTheme.colorScheme.outline else Color(0xFF000000 or color.toLong())
    Box(modifier.size(14.dp).clip(CircleShape).background(shown))
}

@Composable
private fun FormText(row: AdminRow, form: Filled) {
    val value = form.value(row) as String
    OutlinedTextField(
        value, { form.filled[row.id] = it.take(row.most ?: 100) }, Modifier.fillMaxWidth().padding(24.dp, 6.dp),
        label = { Text(row.title) }, placeholder = row.hint?.let { { Text(it) } }, singleLine = true,
        supportingText = row.detail?.let { { Text(it) } },
    )
}

@Composable
private fun NumberRow(row: AdminRow, drawn: Long, set: (Int) -> Unit) {
    var now by remember(drawn, row.value) { mutableStateOf((row.number ?: 0).toFloat()) }
    val most = (row.most ?: 100).toFloat()
    Column(Modifier.padding(24.dp, 8.dp)) {
        Row {
            Text(row.title, Modifier.weight(1f))
            Text("${now.roundToInt()}")
        }
        // Sent when it is let go, not on every step.
        Slider(
            now, { now = it }, Modifier.semantics { contentDescription = row.title },
            valueRange = 0f..most, onValueChangeFinished = { set(now.roundToInt()) },
        )
        if (row.detail != null) Dim(row.detail)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ColorRow(row: AdminRow, drawn: Long, set: (Int) -> Unit) {
    var now by remember(drawn, row.value) { mutableStateOf(row.number ?: 0) }
    var typing by remember { mutableStateOf(false) }
    val pick = { color: Int ->
        now = color
        set(color)
    }
    Column(Modifier.padding(24.dp, 8.dp), Arrangement.spacedBy(8.dp)) {
        Text(row.title)
        if (row.detail != null) Dim(row.detail)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            // One chosen elsewhere is shown among them.
            for (color in (row.colors + now).distinct()) {
                val chosen = color == now
                Box(
                    Modifier.size(44.dp).pressable { pick(color) }
                        .semantics { contentDescription = if (color == 0) "No Color" else "#%06x".format(color) }
                        .then(if (chosen) Modifier.border(2.dp, MaterialTheme.colorScheme.onSurface, CircleShape) else Modifier)
                        .padding(5.dp).clip(CircleShape)
                        .background(if (color == 0) MaterialTheme.colorScheme.surfaceContainerHighest else Color(0xFF000000 or color.toLong())),
                    Alignment.Center,
                ) { if (color == 0) Icon(painterResource(R.drawable.close), null, Modifier.size(18.dp)) }
            }
            // A folder has Discord's choices only.
            if (0 in row.colors) Box(
                Modifier.size(44.dp).pressable { typing = true }.padding(5.dp).clip(CircleShape)
                    .background(MaterialTheme.colorScheme.surfaceContainerHighest),
                Alignment.Center,
            ) { Icon(painterResource(R.drawable.add), "Another Color", Modifier.size(18.dp)) }
        }
    }
    if (typing) AskText(row.title, if (now == 0) "" else "%06x".format(now), "3498db", "Save", 7, empty = false, close = { typing = false }) {
        it.removePrefix("#").toIntOrNull(16)?.let(pick)
    }
}

@Composable
private fun TriRow(row: AdminRow, drawn: Long, set: (Int) -> Unit) {
    var now by remember(drawn, row.value) { mutableStateOf(row.number ?: 0) }
    Column(Modifier.padding(24.dp, 8.dp).alpha(if (row.off) 0.5f else 1f), Arrangement.spacedBy(6.dp)) {
        Text(row.title)
        if (row.detail != null) Dim(row.detail)
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
            for ((index, choice) in TRI.withIndex()) SegmentedButton(
                now == choice.first,
                {
                    if (now != choice.first) {
                        now = choice.first
                        set(choice.first)
                    }
                },
                SegmentedButtonDefaults.itemShape(index, TRI.size), enabled = !row.off,
            ) { Text(choice.second) }
        }
    }
}

private val TRI = listOf(-1 to "Deny", 0 to "Inherit", 1 to "Allow")

/** Channels and categories, held and dragged into order. */
@Composable
private fun OrderList(desk: Desk) {
    val list = rememberLazyListState()
    val rows = desk.page.sections.flatMap { it.rows }
    val category = { id: String -> id.startsWith("category:") }
    val (dragging, drag) = rememberDragging(
        list, movable = { ':' in it }, takes = { held, on -> !category(held) || category(on) },
    ) { held, on, fraction -> desk.people.moveChannel(desk.place["server"]!!.jsonPrimitive.content, held, on, fraction) }
    if (desk.page.detail != null) Dim(desk.page.detail, Modifier.padding(24.dp, 12.dp))
    val mark = MaterialTheme.colorScheme.primary
    LazyColumn(drag, list, PaddingValues(8.dp, 0.dp, 8.dp, 48.dp)) {
        items(rows, { it.id }) { row ->
            val into = { _: Float -> category(row.id) && dragging.held?.let(category) == false }
            Row(
                dragged(dragging, row.id, mark, into).fillMaxWidth().height(48.dp)
                    .clip(RoundedCornerShape(12.dp)).background(MaterialTheme.colorScheme.surface)
                    .padding(start = if (category(row.id)) 12.dp else 28.dp, end = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    row.title, Modifier.weight(1f), maxLines = 1,
                    style = if (category(row.id)) MaterialTheme.typography.labelLarge else MaterialTheme.typography.bodyLarge,
                )
            }
        }
    }
}

/** Discord wants to know it is really them. The code is not kept. */
@Composable
fun MfaSheet(people: PeopleModel, asked: MfaQuestion) {
    var method by remember { mutableStateOf(0) }
    var code by remember { mutableStateOf("") }
    val chosen = asked.methods.getOrNull(method) ?: return
    BottomSheet({ people.answerMfa(null, null) }) {
        SheetTitle("Confirm It's You")
        Column(Modifier.imePadding().padding(horizontal = 24.dp), Arrangement.spacedBy(12.dp)) {
            Dim(asked.text)
            if (asked.methods.size > 1) Choose("How", asked.methods.map { it.name }, method) {
                method = it
                code = ""
            }
            OutlinedTextField(
                code, { code = it }, Modifier.fillMaxWidth(), label = { Text(chosen.name) }, singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(
                    keyboardType = if (chosen.id == "totp") KeyboardType.NumberPassword else KeyboardType.Password,
                ),
            )
            Button({ people.answerMfa(chosen.id, code) }, Modifier.align(Alignment.End), enabled = code.isNotBlank()) { Text("Confirm") }
        }
    }
}

// -- files

/** Opens Android's own picker, and hands over a copy only this app can read. */
@Composable
private fun rememberPicker(row: AdminRow, picked: (JSONObject) -> Unit): () -> Unit {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val launcher = rememberLauncherForActivityResult(OpenDocument()) { uri ->
        if (uri != null) scope.launch {
            withContext(Dispatchers.IO) { runCatching { copyOf(context, uri, row.files == "emoji") }.getOrNull() }?.let(picked)
        }
    }
    val types = when (row.files) {
        "sound" -> arrayOf("audio/mpeg", "audio/ogg", "application/ogg")
        "sticker" -> arrayOf("image/png", "image/apng", "image/gif", "application/json")
        else -> arrayOf("image/png", "image/jpeg", "image/gif", "image/webp")
    }
    return { launcher.launch(types) }
}

private fun copyOf(context: Context, uri: Uri, emoji: Boolean): JSONObject {
    val name = context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
        if (it.moveToFirst()) it.getString(0) else null
    } ?: "file"
    val folder = File(context.cacheDir, "uploads").apply { mkdirs() }
    val file = File(folder, UUID.randomUUID().toString())
    context.contentResolver.openInputStream(uri)!!.use { from -> file.outputStream().use(from::copyTo) }
    val told = JSONObject().put("path", file.path).put("name", name)
    if (emoji) emojiPicture(file)?.let {
        val ready = File(folder, "${file.name}.png")
        ready.outputStream().use { to -> it.compress(Bitmap.CompressFormat.PNG, 100, to) }
        told.put("ready", ready.path)
    }
    return told
}

/** A still picture fitted into the 128x128 square an emoji is sent as; none for one that moves. */
fun emojiPicture(file: File): Bitmap? {
    val still = runCatching {
        ImageDecoder.decodeDrawable(ImageDecoder.createSource(file)) { decoder, _, _ ->
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
        }
    }.getOrNull() as? BitmapDrawable ?: return null
    return fitted(still.bitmap)
}

fun fitted(from: Bitmap, side: Int = 128): Bitmap {
    val scale = side.toFloat() / maxOf(from.width, from.height)
    val width = (from.width * scale).roundToInt().coerceIn(1, side)
    val height = (from.height * scale).roundToInt().coerceIn(1, side)
    val left = ((side - width) / 2).toFloat()
    val top = ((side - height) / 2).toFloat()
    return Bitmap.createBitmap(side, side, Bitmap.Config.ARGB_8888).also {
        Canvas(it).drawBitmap(from, null, RectF(left, top, left + width, top + height), Paint(Paint.FILTER_BITMAP_FLAG))
    }
}

private const val SEARCH_AFTER = 400L
