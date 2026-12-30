package io.github.kyleraykbs.kubecord

import android.graphics.Typeface
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.TileMode
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.isSpecified
import androidx.compose.ui.unit.sp
import java.io.File
import java.text.NumberFormat
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable

// How people with Nitro look: `crates/kc-android/src/looks.rs` and
// `src/app/nitro.rs`, field for field, and what draws it.

/** A name's colours, readable on a dark and on a light page. */
@Immutable @Serializable
data class NameColors(val dark: List<Int> = emptyList(), val light: List<Int> = emptyList(), val every: Int? = null)

@Immutable @Serializable
data class Tag(val server: String, val text: String, val badge: String? = null)

@Immutable @Serializable
data class Looks(val font: Int? = null, val colors: NameColors? = null, val around: String? = null, val tag: Tag? = null, val role: RoleIcon? = null)

/** The picture or emoji of someone's highest role that has one. */
@Immutable @Serializable
data class RoleIcon(val name: String = "", val picture: String? = null, val emoji: String? = null)

/** A name with an effect that moves, in the profile. */
@Immutable @Serializable
data class Fancy(val font: Int? = null, val effect: Int = 0, val colors: NameColors = NameColors())

@Immutable @Serializable
data class ProfileTheme(val light: Boolean = false, val card: List<Int>, val button: Int)

/** A picture of an effect or a frame. Times in milliseconds. */
@Immutable @Serializable
data class ShopPicture(
    val url: String,
    val x: Float = 0f,
    val y: Float = 0f,
    val piece: String? = null,
    val at: String? = null,
    val onlyTall: Boolean = false,
    val start: Long = 0,
    /** None: it stays. */
    val lasts: Long = 0,
    /** Plays again after this long. */
    val again: Long? = null,
)

@Serializable
private data class Effect(val pictures: List<ShopPicture> = emptyList())

/** Wider than the profile by [beside] on each side and higher by [above], for
 * each unit of its width. */
@Immutable @Serializable
data class Frame(
    val behind: List<ShopPicture> = emptyList(),
    val before: List<ShopPicture> = emptyList(),
    val beside: Float = 0f,
    val above: Float = 0f,
    val below: Float = 0f,
) {
    val empty get() = behind.isEmpty() && before.isEmpty()
}

@Serializable
private data class FontFile(val file: String, val weight: Int = 400, val spacing: Int = 0)

@Immutable @Serializable
data class ServerCard(
    val name: String = "",
    val icon: String? = null,
    val online: Int = 0,
    val members: Int = 0,
    val about: String = "",
    val joined: Boolean = false,
    /** It shows no profile. */
    val missing: Boolean = false,
)

/** A font of names; [spacing] is in thousandths of its size. */
class NameFont(val family: FontFamily, val spacing: Int)

/** What comes from Discord's shop, and the fonts of names. Each is asked for
 * when something on screen first needs it. */
class NitroModel(private val scope: CoroutineScope, private val order: CoroutineDispatcher, private val bridge: Bridge) {
    var fonts by mutableStateOf<Map<Int, NameFont>>(emptyMap())
        private set
    val effects = mutableStateMapOf<String, List<ShopPicture>>()
    val frames = mutableStateMapOf<String, Frame>()
    val servers = mutableStateMapOf<String, ServerCard>()

    private var fontsAsked = 0L
    /** What is on its way, asked for again when something came. */
    private val waiting = mutableMapOf<String, () -> Unit>()

    fun changed(what: String) {
        if (what == "fonts") readFonts()
        if (what == "shop") waiting.values.toList().forEach { it() }
    }

    fun wantFonts() {
        // Those not to be had are not asked for with every name.
        val now = System.nanoTime() / 1_000_000_000
        if (fontsAsked != 0L && now - fontsAsked < 60) return
        fontsAsked = now
        readFonts()
    }

    private fun readFonts() {
        scope.launch {
            val files = withContext(order) { json.decodeFromString<Map<String, FontFile>?>(bridge.ask("nameFonts")) }.orEmpty()
            val more = files.filterKeys { it.toInt() !in fonts }
            if (more.isEmpty()) return@launch
            fonts = fonts + withContext(Dispatchers.IO) {
                more.mapNotNull { (id, font) ->
                    val face = runCatching { Typeface.Builder(File(font.file)).build() }.getOrNull() ?: return@mapNotNull null
                    id.toInt() to NameFont(FontFamily(face), font.spacing)
                }
            }
        }
    }

    fun wantEffect(sku: String, still: Boolean) = want(sku, "profileEffect", effects.containsKey(sku), "sku" to sku, "still" to still) {
        val pictures = json.decodeFromString<Effect?>(it)?.pictures ?: return@want false
        effects[sku] = pictures
        true
    }

    fun wantFrame(sku: String) = want(sku, "profileFrame", frames.containsKey(sku), "sku" to sku) {
        frames[sku] = json.decodeFromString<Frame?>(it) ?: return@want false
        true
    }

    /** Asked anew each time, as people come and go. */
    fun wantServer(id: String) = want(id, "serverCard", false, "server" to id) {
        val card = json.decodeFromString<ServerCard?>(it)?.takeIf { it.missing || it.name.isNotEmpty() } ?: return@want false
        servers[id] = card
        true
    }

    private fun want(id: String, what: String, here: Boolean, vararg fields: Pair<String, Any?>, take: (String) -> Boolean) {
        if (here) return
        val ask: () -> Unit = {
            scope.launch {
                val answer = withContext(order) { bridge.ask(what, *fields) }
                if (take(answer)) waiting.remove("$what $id")
            }
        }
        waiting["$what $id"] = ask
        ask()
    }
}

/** The moving picture behind [still], if it has one, as the web client asks
 * for it (`kc_http::cdn::moving`). */
fun movingPicture(still: String, pixels: Int): String? {
    val path = still.substringBefore("?size=", "").removeSuffix(".png")
    if (path.isEmpty() || !still.startsWith("$path.png") || !path.substringAfterLast('/').startsWith("a_")) return null
    return "$path.webp?size=$pixels&animated=true"
}

/** The page behind is dark. */
@Composable
fun onDark() = MaterialTheme.colorScheme.surface.luminance() < 0.5f

/** Someone's face with what is around it. It moves only with [moves]: in a
 * profile, and while they talk. */
@Composable
fun WornFace(url: String?, name: String, looks: Looks?, modifier: Modifier = Modifier, letters: Int = 14, moves: Boolean = false, rim: Modifier = Modifier) {
    val around = looks?.around?.takeIf { Prefs.avatarDecorations }
    val moving = if (moves && url != null && Prefs.movingAvatars && rememberMotionAllowed()) movingPicture(url, 160) else null
    if (around == null && moving == null) return Face(url, name, modifier.clip(CircleShape).then(rim), letters)
    Box(modifier) {
        Face(url, name, Modifier.fillMaxSize().clip(CircleShape).then(rim), letters)
        if (moving != null) Moving(moving, null, Modifier.fillMaxSize().then(rim).clip(CircleShape))
        if (around != null) {
            // Discord draws it a fifth larger than the face.
            val over = Modifier.fillMaxSize().graphicsLayer(1.2f, 1.2f)
            if (moves && rememberMotionAllowed()) Moving(around.removeSuffix("static") + "animated", around, over, ContentScale.Fit)
            else RemotePicture(around, null, over, ContentScale.Fit, still = true)
        }
    }
}

/** A name in its font and colours. It does not move: a list has many. */
@Composable
fun PersonName(
    name: String,
    looks: Looks?,
    modifier: Modifier = Modifier,
    color: Color = Color.Unspecified,
    weight: FontWeight = FontWeight.Medium,
    style: TextStyle = LocalTextStyle.current,
    lines: Int = 1,
) {
    val font = nameFont(looks?.font)
    val colors = looks?.colors?.takeIf { Prefs.nameEffects }
    if (font == null && colors == null) {
        return Text(name, modifier, color, fontWeight = weight, style = style, maxLines = lines, overflow = TextOverflow.Ellipsis)
    }
    val dark = onDark()
    val size = with(LocalDensity.current) { (if (style.fontSize.isSpecified) style.fontSize else 16.sp).toPx() }
    val ink = LocalContentColor.current
    val shown = remember(name, colors, dark, size, font, ink) {
        buildAnnotatedString {
            val brush = colors?.let { brushOf(if (dark) it.dark else it.light, it.every, size) }
            withStyle(if (brush != null) SpanStyle(brush) else SpanStyle()) { append(name) }
            // Nothing follows the last letter.
            if (font != null && font.spacing != 0 && name.length > 1) addStyle(SpanStyle(letterSpacing = (font.spacing / 1000f).em), 0, name.length - 1)
        }
    }
    Text(
        shown, modifier, color, fontWeight = weight, fontFamily = font?.family, style = style, maxLines = lines, overflow = TextOverflow.Ellipsis,
    )
}

/** [colors] over the whole name, or starting over every so many letters. */
private fun brushOf(colors: List<Int>, every: Int?, size: Float): Brush? {
    val inks = colors.map(::ink)
    return when {
        inks.isEmpty() -> null
        inks.size == 1 -> Brush.linearGradient(listOf(inks[0], inks[0]))
        every != null -> Brush.linearGradient(inks, Offset.Zero, Offset(size * 0.55f * every, 0f), TileMode.Repeated)
        else -> Brush.horizontalGradient(inks)
    }
}

fun ink(color: Int) = Color(0xFF000000 or color.toLong())

/** The font with this number once it is here; asked for when it is not. */
@Composable
fun nameFont(id: Int?): NameFont? {
    if (id == null || id == 0 || !Prefs.nameFonts) return null
    val nitro = LocalModel.current?.nitro ?: return null
    val font = nitro.fonts[id]
    if (font == null) LaunchedEffect(nitro, id) { nitro.wantFonts() }
    return font
}

/** The tag of the server someone represents. With [opens], a tap shows it. */
@Composable
fun ServerTag(looks: Looks?, opens: Boolean = false) {
    val tag = looks?.tag?.takeIf { Prefs.serverTags && it.text.isNotEmpty() } ?: return
    var open by remember(tag.server) { mutableStateOf(false) }
    val shape = RoundedCornerShape(5.dp)
    Row(
        (if (opens) Modifier.pressable(sink = 0.9f) { open = true } else Modifier)
            .border(1.dp, MaterialTheme.colorScheme.outlineVariant, shape).padding(horizontal = 4.dp),
        Arrangement.spacedBy(3.dp), Alignment.CenterVertically,
    ) {
        if (tag.badge != null) RemotePicture(tag.badge, null, Modifier.size(12.dp), ContentScale.Fit, still = true)
        Text(tag.text, fontSize = 11.sp, lineHeight = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
    }
    val model = LocalModel.current
    if (open && model != null) BottomSheet({ open = false }) { ServerCardView(model, tag.server) { open = false } }
}

/** After a name in chat, as on the desktop. */
@Composable
fun RoleMark(looks: Looks?) {
    val role = looks?.role?.takeIf { Prefs.roleIcons } ?: return
    val described = Modifier.semantics { contentDescription = role.name }
    if (role.picture != null) RemotePicture(role.picture, role.name, Modifier.size(18.dp), ContentScale.Fit, still = true)
    else if (role.emoji != null) Text(role.emoji, described, fontSize = 14.sp, lineHeight = 18.sp)
}

/** The server behind a tag. */
@Composable
fun ColumnScope.ServerCardView(model: AppModel, server: String, close: () -> Unit) {
    LaunchedEffect(server) { model.nitro.wantServer(server) }
    val card = model.nitro.servers[server] ?: return Spinner()
    Column(Modifier.fillMaxWidth().padding(horizontal = 24.dp), Arrangement.spacedBy(14.dp)) {
        if (card.missing) return@Column Dim("This server does not show its profile.")
        Row(Modifier, Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
            Face(card.icon, card.name, Modifier.size(56.dp).clip(RoundedCornerShape(16.dp)), 18)
            Column {
                Text(card.name, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                val number = NumberFormat.getIntegerInstance()
                Dim("${number.format(card.online)} online · ${number.format(card.members)} member${if (card.members == 1) "" else "s"}")
            }
        }
        if (card.about.isNotEmpty()) Text(card.about)
        if (card.joined) Button({
            close()
            model.goToServer(server)
        }, Modifier.fillMaxWidth()) { Text("Go to Server") }
    }
}

@Composable
fun NitroPage() {
    Dim("How people with Nitro look in Kubecord. You do not need Nitro yourself to see any of it.", Modifier.padding(horizontal = 24.dp, vertical = 4.dp), lines = 4)
    Heading("Profiles")
    SwitchRow("Profile Colors", "Profiles in the two colors their owner picked, the Message button too", Prefs.profileColors) { Prefs.profileColors = it }
    SwitchRow("Profile Effects", "What plays over a profile when it opens, and goes on while it is open", Prefs.profileEffects) { Prefs.profileEffects = it }
    SwitchRow("Profile Frames", "The frame around a profile, which can stick out of it", Prefs.profileFrames) { Prefs.profileFrames = it }
    SwitchRow("Profile Banners", "The picture across the top of a profile. Off, there is a plain color", Prefs.profileBanners) { Prefs.profileBanners = it }
    SwitchRow("Animated Banners", "Banners that move. Off, they show their first picture", Prefs.movingBanners) { Prefs.movingBanners = it }
    SwitchRow("Profile Background Image", "The faded picture behind the profile, made from their banner", Prefs.profileBackdrop) { Prefs.profileBackdrop = it }
    Heading("Avatars")
    SwitchRow("Animated Avatars", "Avatars that move do so in the profile and while someone talks", Prefs.movingAvatars) { Prefs.movingAvatars = it }
    SwitchRow("Avatar Decorations", "The frames and ornaments around avatars", Prefs.avatarDecorations) { Prefs.avatarDecorations = it }
    Heading("Names")
    SwitchRow(
        "Name Fonts",
        "Names in the font their owner picked with Nitro. The fonts are fetched once from discord.com's public web app (no account details are sent)",
        Prefs.nameFonts,
    ) { Prefs.nameFonts = it }
    SwitchRow(
        "Name Colors and Effects",
        "Names that go through several colors. In a server they are the role's; the full effect plays in the profile",
        Prefs.nameEffects,
    ) { Prefs.nameEffects = it }
    SwitchRow("Server Tags", "The tag of the server someone represents, after their name. Tap one to see the server", Prefs.serverTags) { Prefs.serverTags = it }
    SwitchRow("Role Icons", "The picture or emoji of someone's highest role that has one, after their name in chat", Prefs.roleIcons) { Prefs.roleIcons = it }
}
