package io.github.kyleraykbs.kubecord

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.foundation.lazy.LazyListItemInfo
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import kotlin.math.abs

/**
 * Holding a line of a list and dragging it onto another. Held and let go
 * where it was, it is a long press.
 */
class Dragging(val list: LazyListState) {
    /** The line in hand, by its key. */
    var held by mutableStateOf<String?>(null)
        internal set
    /** How far it was carried. */
    internal var carried by mutableFloatStateOf(0f)
    internal var finger by mutableFloatStateOf(0f)
    /** The line under it, and where on that line: 0 its top, 1 its bottom. */
    var over by mutableStateOf<Pair<String, Float>?>(null)
        internal set
    internal var moved by mutableStateOf(false)

    /** How far the list goes in a frame: faster nearer its end. */
    internal fun step(): Float {
        if (held == null || !moved) return 0f
        val room = list.layoutInfo.viewportSize.height
        val edge = room / 8f
        return when {
            finger < edge && list.canScrollBackward -> (finger - edge) / 8f
            finger > room - edge && list.canScrollForward -> (finger - room + edge) / 8f
            else -> 0f
        }
    }

    private val top get() = list.layoutInfo.viewportStartOffset

    internal fun at(y: Float): LazyListItemInfo? =
        list.layoutInfo.visibleItemsInfo.firstOrNull { y + top >= it.offset && y + top < it.offset + it.size }

    internal fun look(takes: (String, String) -> Boolean) {
        val held = held ?: return
        val item = at(finger)
        val key = item?.key as? String
        over = if (item == null || key == null || key == held || !takes(held, key)) null
        else key to (finger + top - item.offset) / item.size
    }
}

/**
 * [movable]: whether a line can be picked up at all (others only [hold]).
 * [takes]: whether the first can be dropped on the second.
 */
@Composable
fun rememberDragging(
    list: LazyListState,
    movable: (String) -> Boolean,
    takes: (String, String) -> Boolean,
    hold: (String) -> Unit = {},
    drop: (held: String, on: String, fraction: Float) -> Unit,
): Pair<Dragging, Modifier> {
    val dragging = remember(list) { Dragging(list) }
    val canMove by rememberUpdatedState(movable)
    val accepts by rememberUpdatedState(takes)
    val held by rememberUpdatedState(hold)
    val dropped by rememberUpdatedState(drop)
    val touch = LocalHapticFeedback.current
    val atEdge by remember(dragging) { derivedStateOf { dragging.step() != 0f } }
    if (atEdge) LaunchedEffect(dragging) {
        // Near an end, the list moves along.
        while (true) {
            withFrameNanos { }
            dragging.carried += list.scrollBy(dragging.step())
            dragging.look(accepts)
        }
    }
    // Looked at before the rows get it: once held, the finger is the list's
    // and no row is tapped or scrolled by it.
    val modifier = Modifier.pointerInput(dragging) {
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
            val gone = withTimeoutOrNull(viewConfiguration.longPressTimeoutMillis) {
                do {
                    val change = awaitPointerEvent(PointerEventPass.Initial).changes.firstOrNull { it.id == down.id }
                } while (change != null && change.pressed &&
                    (change.position - down.position).getDistance() < viewConfiguration.touchSlop
                )
                true
            }
            val key = if (gone == null) dragging.at(down.position.y)?.key as? String else null
            if (key == null) return@awaitEachGesture
            touch.performHapticFeedback(HapticFeedbackType.LongPress)
            dragging.moved = false
            dragging.carried = 0f
            dragging.finger = down.position.y
            dragging.held = key.takeIf(canMove)
            var last = down.position.y
            try {
                while (true) {
                    val event = awaitPointerEvent(PointerEventPass.Initial)
                    event.changes.forEach { it.consume() }
                    val change = event.changes.firstOrNull { it.id == down.id } ?: break
                    dragging.carried += change.position.y - last
                    dragging.finger = change.position.y
                    last = change.position.y
                    if (abs(change.position.y - down.position.y) > viewConfiguration.touchSlop) dragging.moved = true
                    if (dragging.moved) dragging.look(accepts)
                    if (change.pressed) continue
                    val on = dragging.over
                    if (!dragging.moved) held(key)
                    else if (dragging.held != null && on != null) dropped(key, on.first, on.second)
                    break
                }
            } finally {
                dragging.held = null
                dragging.over = null
            }
        }
    }
    return dragging to modifier
}

/**
 * A line of the list: carried when held, marked where the held one would go.
 * The held one follows the finger, not the list's own animation.
 */
fun LazyItemScope.dragged(dragging: Dragging, key: String, mark: Color, into: (Float) -> Boolean = { false }): Modifier =
    (if (dragging.held == key) Modifier else Modifier.animateItem()).zIndex(if (dragging.held == key) 1f else 0f)
        .graphicsLayer {
            if (dragging.held == key) {
                translationY = dragging.carried
                scaleX = 1.05f
                scaleY = 1.05f
            }
        }
        .drawWithContent {
            drawContent()
            val (on, fraction) = dragging.over ?: return@drawWithContent
            if (on != key) return@drawWithContent
            val line = 3.dp.toPx()
            if (into(fraction)) drawRoundRect(mark.copy(alpha = 0.3f), cornerRadius = CornerRadius(12.dp.toPx()))
            else drawRoundRect(
                mark, Offset(0f, if (fraction < 0.5f) -line / 2 else size.height - line / 2), Size(size.width, line), CornerRadius(line),
            )
        }
