package io.github.kyleraykbs.kubecord

import android.text.format.DateUtils
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.InlineTextContent
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.Placeholder
import androidx.compose.ui.text.PlaceholderVerticalAlign
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

private enum class Block { Text, Quote, Code }

private fun blockOf(span: Span) = when {
    span.has(Span.CODE_BLOCK) -> Block.Code
    span.has(Span.QUOTE) -> Block.Quote
    else -> Block.Text
}

/** Message text: the pieces `kc-app`'s parser made, drawn. */
@Composable
fun RichText(spans: List<Span>, jumbo: Boolean = false, edited: Boolean = false) {
    var revealed by remember(spans) { mutableStateOf(false) }
    val blocks = remember(spans) {
        val blocks = mutableListOf<Pair<Block, MutableList<Span>>>()
        for (span in spans) {
            val kind = blockOf(span)
            if (blocks.lastOrNull()?.first == kind) blocks.last().second += span else blocks += kind to mutableListOf(span)
        }
        blocks
    }
    Column {
        for ((index, block) in blocks.withIndex()) {
            val (kind, inside) = block
            // The line breaks around a block are the block's own edges.
            val trimmed = remember(inside) { trim(inside, index > 0, index < blocks.lastIndex) }
            if (trimmed.isEmpty()) continue
            when (kind) {
                Block.Code -> CodeBlock(trimmed.joinToString("") { it.text }, trimmed.firstNotNullOfOrNull { it.language })
                Block.Quote -> Row(Modifier.height(IntrinsicSize.Min)) {
                    Box(Modifier.width(4.dp).fillMaxHeight().clip(CircleShape).background(MaterialTheme.colorScheme.outlineVariant))
                    Styled(trimmed, false, revealed, false, Modifier.padding(start = 10.dp)) { revealed = true }
                }
                Block.Text -> Styled(trimmed, jumbo, revealed, edited && index == blocks.lastIndex) { revealed = true }
            }
        }
        if (edited && blocks.lastOrNull()?.first != Block.Text) {
            Text("(edited)", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** Code, plain until its colours are here. */
@Composable
private fun CodeBlock(code: String, language: String?) {
    val talk = LocalModel.current?.talk
    val dark = MaterialTheme.colorScheme.surface.luminance() < 0.5f
    var runs by remember(code, language, dark) { mutableStateOf(language?.let { talk?.knownColors(code, it, dark) }) }
    Awaited(talk == null || language == null || runs != null)
    if (talk != null && language != null && runs == null) LaunchedEffect(code, language, dark) { runs = talk.colors(code, language, dark) }
    val text = remember(code, runs) {
        val colored = runs ?: return@remember AnnotatedString(code)
        buildAnnotatedString {
            for (run in colored) withStyle(
                SpanStyle(
                    Color(0xFF000000 or run.color.toLong()), fontWeight = if (run.bold) FontWeight.Bold else null,
                    fontStyle = if (run.italic) FontStyle.Italic else null,
                ),
            ) { append(run.text) }
        }
    }
    Column(
        Modifier.padding(vertical = 3.dp).fillMaxWidth().clip(RoundedCornerShape(8.dp))
            .background(MaterialTheme.colorScheme.surfaceContainerHighest).padding(10.dp),
    ) {
        if (language != null) Text(
            language, Modifier.padding(bottom = 4.dp), fontSize = 11.sp, lineHeight = 14.sp, color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Text(text, Modifier.horizontalScroll(rememberScrollState()), fontFamily = FontFamily.Monospace, fontSize = 13.sp, softWrap = false)
    }
}

private fun trim(spans: List<Span>, start: Boolean, end: Boolean): List<Span> {
    val trimmed = spans.toMutableList()
    if (start) trimmed[0] = trimmed[0].let { it.copy(text = it.text.removePrefix("\n")) }
    if (end) trimmed[trimmed.lastIndex] = trimmed.last().let { it.copy(text = it.text.removeSuffix("\n")) }
    return trimmed.filter { it.text.isNotEmpty() || it.time != null }
}

@Composable
private fun Styled(
    spans: List<Span>,
    jumbo: Boolean,
    revealed: Boolean,
    edited: Boolean,
    modifier: Modifier = Modifier,
    reveal: () -> Unit,
) {
    val context = LocalContext.current
    val colors = MaterialTheme.colorScheme
    val text = remember(spans, revealed, edited, colors) {
        buildAnnotatedString {
            for (span in spans) {
                val hidden = span.has(Span.SPOILER) && !revealed
                val piece: AnnotatedString.Builder.() -> Unit = {
                    withStyle(styleOf(span, hidden, colors.primary, colors.surfaceContainerHighest, colors.onSurfaceVariant)) {
                        when {
                            span.time != null -> append(moment(span.time, span.format))
                            span.emoji != null -> appendInlineContent(span.emoji, span.text)
                            else -> append(span.text)
                        }
                    }
                }
                val link = span.link
                when {
                    hidden -> withLink(LinkAnnotation.Clickable("spoiler") { reveal() }) { piece() }
                    link != null -> withLink(LinkAnnotation.Url(link) { context.open(link) }) { piece() }
                    else -> piece()
                }
            }
            if (edited) withStyle(SpanStyle(colors.onSurfaceVariant, 11.sp)) { append(" (edited)") }
        }
    }
    val emoji = remember(spans, jumbo) {
        val size = if (jumbo) 1.15.em else 1.4.em
        spans.mapNotNull { it.emoji }.distinct().associateWith { url ->
            InlineTextContent(Placeholder(size, size, PlaceholderVerticalAlign.TextCenter)) { name ->
                RemotePicture(url, name, Modifier.fillMaxSize(), ContentScale.Fit)
            }
        }
    }
    if (jumbo) Text(text, modifier, fontSize = 40.sp, lineHeight = 50.sp, inlineContent = emoji)
    else Text(text, modifier, inlineContent = emoji)
}

private fun styleOf(span: Span, hidden: Boolean, link: Color, fill: Color, dim: Color): SpanStyle {
    val lines = buildList {
        if (span.has(Span.UNDERLINE)) add(TextDecoration.Underline)
        if (span.has(Span.STRIKE)) add(TextDecoration.LineThrough)
    }
    val mention = span.mention?.let { if (it == 0) link else Color(0xFF000000 or it.toLong()) }
    return SpanStyle(
        color = when {
            hidden -> Color.Transparent
            mention != null -> mention
            span.link != null -> link
            span.has(Span.SUBTEXT) -> dim
            else -> Color.Unspecified
        },
        fontSize = when {
            span.heading == 1 -> 24.sp
            span.heading == 2 -> 20.sp
            span.heading == 3 -> 17.sp
            span.has(Span.SUBTEXT) -> 12.sp
            span.has(Span.CODE) -> 14.sp
            else -> androidx.compose.ui.unit.TextUnit.Unspecified
        },
        fontWeight = if (span.has(Span.BOLD) || span.heading > 0 || mention != null) FontWeight.SemiBold else null,
        fontStyle = if (span.has(Span.ITALIC)) FontStyle.Italic else null,
        fontFamily = if (span.has(Span.CODE)) FontFamily.Monospace else null,
        background = when {
            hidden -> dim
            mention != null -> mention.copy(alpha = 0.16f)
            span.has(Span.CODE) || span.has(Span.SPOILER) || span.time != null -> fill
            else -> Color.Unspecified
        },
        textDecoration = if (lines.isEmpty()) null else TextDecoration.combine(lines),
    )
}

/** `<t:…>` in the phone's own format; the letters are Discord's. */
fun moment(seconds: Long, format: String?): String = runCatching {
    if (format == "R") return DateUtils.getRelativeTimeSpanString(seconds * 1000).toString()
    val formatter = when (format) {
        "t" -> DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT)
        "T" -> DateTimeFormatter.ofLocalizedTime(FormatStyle.MEDIUM)
        "d" -> DateTimeFormatter.ofLocalizedDate(FormatStyle.SHORT)
        "D" -> DateTimeFormatter.ofLocalizedDate(FormatStyle.LONG)
        "F" -> DateTimeFormatter.ofLocalizedDateTime(FormatStyle.FULL, FormatStyle.SHORT)
        else -> DateTimeFormatter.ofLocalizedDateTime(FormatStyle.LONG, FormatStyle.SHORT)
    }
    formatter.format(Instant.ofEpochSecond(seconds).atZone(ZoneId.systemDefault()))
}.getOrDefault("Unknown date")

fun plainText(spans: List<Span>) = spans.joinToString("") { it.time?.let { time -> moment(time, it.format) } ?: it.text }
