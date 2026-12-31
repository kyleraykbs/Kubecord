package io.github.kyleraykbs.kubecord

import android.content.ContentResolver
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.content.IntentCompat

/** What another app shared to Kubecord. */
data class Received(val files: List<Uri>, val text: String)

/** What this intent shares, if it does. Only files that the other app hands
 * out: an address in this app's own files ([own], its package) or a bare path
 * would have it send the user's own data. */
fun Intent.received(own: String): Received? {
    val stream = Intent.EXTRA_STREAM
    val files = when (action) {
        Intent.ACTION_SEND -> listOfNotNull(IntentCompat.getParcelableExtra(this, stream, Uri::class.java))
        Intent.ACTION_SEND_MULTIPLE -> IntentCompat.getParcelableArrayListExtra(this, stream, Uri::class.java).orEmpty()
        else -> return null
    }.filter { it.scheme == ContentResolver.SCHEME_CONTENT && it.authority?.substringAfter('@')?.startsWith(own) == false }
    val text = getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString().orEmpty().trim()
    return Received(files, text).takeIf { files.isNotEmpty() || text.isNotEmpty() }
}

/** Where what was shared goes. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ReceivedSheet(model: AppModel, shared: Received, close: () -> Unit) {
    RestingSheet(close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) { ReceivedPlaces(model, shared) }
}

@Composable
fun ReceivedPlaces(model: AppModel, shared: Received) {
    val context = LocalContext.current
    var search by remember { mutableStateOf("") }
    // Again as the account arrives: the app may have been started for this.
    val places by produceState(emptyList<Destination>(), search, model.dms, model.servers) { value = model.talk.destinations(search) }
    Column(Modifier.fillMaxWidth().imePadding().padding(bottom = 16.dp)) {
        val what = when {
            shared.files.isEmpty() -> "Share Text To"
            shared.files.size == 1 -> "Share 1 File To"
            else -> "Share ${shared.files.size} Files To"
        }
        Text(what, Modifier.padding(horizontal = 20.dp), style = MaterialTheme.typography.titleLarge)
        OutlinedTextField(search, { search = it }, Modifier.fillMaxWidth().padding(16.dp, 8.dp), placeholder = { Text("Search") }, singleLine = true)
        if (places.isEmpty() && search.isEmpty()) Spinner(Modifier.height(160.dp))
        LazyColumn(Modifier.weight(1f, fill = false)) {
            items(places, { it.id }) { place -> SheetRow(place.title, detail = place.place) { model.placeReceived(context, shared, place.id) } }
        }
    }
}
