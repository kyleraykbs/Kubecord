package io.github.kyleraykbs.kubecord

import androidx.compose.runtime.Immutable
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

// As in `crates/kc-android/src/admin.rs`, which says what is on each screen.

@Immutable @Serializable
data class AdminPage(
    val title: String,
    val detail: String? = null,
    val search: String? = null,
    val add: AdminRow? = null,
    val submit: AdminSubmit? = null,
    val order: Boolean = false,
    val loading: Boolean = false,
    val sections: List<AdminSection> = emptyList(),
    val drawn: Long = 0,
)

@Immutable @Serializable
data class AdminSubmit(val yes: String, val danger: Boolean = false)

@Immutable @Serializable
data class AdminSection(val title: String? = null, val text: String? = null, val rows: List<AdminRow> = emptyList())

@Serializable
enum class AdminKind {
    @SerialName("plain") Plain,
    @SerialName("button") Button,
    @SerialName("switch") Switch,
    @SerialName("choice") Choice,
    @SerialName("text") Text,
    @SerialName("number") Number,
    @SerialName("color") Color,
    @SerialName("tri") Tri,
    @SerialName("file") File,
}

@Immutable @Serializable
data class AdminAsk(val title: String, val text: String, val yes: String)

@Immutable @Serializable
data class AdminRow(
    val kind: AdminKind = AdminKind.Plain,
    val id: String = "",
    val title: String,
    val detail: String? = null,
    val picture: String? = null,
    val face: Boolean = false,
    val dot: Int? = null,
    val value: JsonElement = JsonNull,
    val choices: List<String> = emptyList(),
    val colors: List<Int> = emptyList(),
    val hint: String? = null,
    val files: String? = null,
    val most: Int? = null,
    val needed: Boolean = false,
    val exactly: String? = null,
    val off: Boolean = false,
    val danger: Boolean = false,
    val ask: AdminAsk? = null,
    val open: JsonObject? = null,
    val sheet: Boolean = false,
    val copy: String? = null,
    val at: Long? = null,
    val allowed: Boolean? = null,
    val acts: List<AdminRow> = emptyList(),
)

/** Discord's two-factor question. */
@Immutable @Serializable
data class MfaQuestion(val text: String, val methods: List<MfaMethod>)

@Immutable @Serializable
data class MfaMethod(val id: String, val name: String)

/** A screen of [AdminPage]: `Place` in Rust. Those without a value are left out. */
fun place(at: String, vararg about: Pair<String, String?>): JsonObject = buildJsonObject {
    put("at", at)
    for ((name, value) in about) if (value != null) put(name, value)
}
