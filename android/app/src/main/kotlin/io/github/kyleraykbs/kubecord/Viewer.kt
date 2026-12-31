package io.github.kyleraykbs.kubecord

import android.content.res.Configuration
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

/** Not one that only its site plays. */
fun Picture.opensHere() = web == null && (!video || play != null)

/** A picture or video over everything; with others sent together with it,
 * those are a swipe away. */
@Composable
fun Viewer(picture: Picture, calls: CallModel, close: () -> Unit) {
    // The keyboard would cover half of it.
    val focus = LocalFocusManager.current
    LaunchedEffect(Unit) { focus.clearFocus() }
    if (picture.album.size > 1) return Album(picture, calls, close)
    if (picture.web != null) return WebVideoScreen(picture, picture.web, calls, close)
    if (picture.play != null) return VideoScreen(picture, picture.play, calls, picture.savable(), close)
    BackHandler(onBack = close)
    Arriving { arrived ->
        Large(picture, arrived, close)
        Row(Modifier.align(Alignment.TopEnd).statusBarsPadding().padding(4.dp)) { SaveButtons(picture.savable()) }
    }
}

@Composable
private fun Arriving(content: @Composable androidx.compose.foundation.layout.BoxScope.(() -> Float) -> Unit) {
    val arrive = remember { Animatable(0f) }
    LaunchedEffect(Unit) { arrive.animateTo(1f, Motion.quick()) }
    Box(
        Modifier.fillMaxSize().graphicsLayer { alpha = arrive.value.coerceIn(0f, 1f) }.background(Color.Black.copy(alpha = 0.94f)),
        Alignment.Center,
    ) { content { arrive.value } }
}

@Composable
private fun Album(opened: Picture, calls: CallModel, close: () -> Unit) {
    BackHandler(onBack = close)
    val album = opened.album
    val first = remember { album.indexOf(opened.copy(album = emptyList())).coerceAtLeast(0) }
    val pager = rememberPagerState(first) { album.size }
    val scope = rememberCoroutineScope()
    var zoomed by remember { mutableStateOf(false) }
    // The one tapped in the chat was uncovered there.
    var uncovered by remember { mutableStateOf(setOf(first)) }
    val here = album[pager.currentPage]
    val lying = LocalConfiguration.current.orientation == Configuration.ORIENTATION_LANDSCAPE
    Arriving { arrived ->
        Column(Modifier.fillMaxSize()) {
            // A video on a phone on its side has all of the screen.
            val strip = !(lying && here.play != null)
            HorizontalPager(
                pager,
                Modifier.weight(1f).fillMaxWidth().then(if (strip) Modifier.consumeWindowInsets(WindowInsets.navigationBars) else Modifier),
                pageSpacing = 16.dp, userScrollEnabled = !zoomed,
            ) { page ->
                val picture = album[page]
                when {
                    picture.spoiler && page !in uncovered -> Box(
                        Modifier.fillMaxSize().pointerInput(page) { detectTapGestures { uncovered = uncovered + page } }, Alignment.Center,
                    ) { Text("Spoiler", color = Color.White, fontWeight = FontWeight.SemiBold) }
                    // It starts once it is stopped at, not while it passes by.
                    picture.play != null && page == pager.settledPage -> VideoScreen(picture, picture.play, calls, picture.savable(), close)
                    picture.play != null -> RemotePicture(picture.url, null, Modifier.fillMaxSize(), ContentScale.Fit, still = true)
                    else -> Large(picture, arrived, close, there = page == pager.settledPage) { zoomed = it }
                }
            }
            if (strip) Strip(album, pager.currentPage, uncovered) { scope.launch { pager.animateScrollToPage(it) } }
        }
        val covered = here.spoiler && pager.currentPage !in uncovered
        // (A video has its own.)
        if (here.play == null && !covered)
            Row(Modifier.align(Alignment.TopEnd).statusBarsPadding().padding(4.dp)) { SaveButtons(here.savable()) }
    }
}

/** All of an album, small, the one in view framed. */
@Composable
private fun Strip(album: List<Picture>, at: Int, uncovered: Set<Int>, go: (Int) -> Unit) {
    val list = rememberLazyListState(at)
    var wide by remember { mutableIntStateOf(0) }
    LaunchedEffect(at) {
        // In the middle, where there are more than fit.
        val info = list.layoutInfo
        wide = info.visibleItemsInfo.firstOrNull()?.size ?: wide
        list.animateScrollToItem(at, -(info.viewportSize.width - wide) / 2 + info.beforeContentPadding)
    }
    LazyRow(
        Modifier.fillMaxWidth().navigationBarsPadding().padding(vertical = 10.dp), list, PaddingValues(horizontal = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
    ) {
        itemsIndexed(album) { n, picture ->
            val shape = RoundedCornerShape(8.dp)
            val here = n == at
            Box(
                Modifier.size(52.dp).semantics {
                    contentDescription = "${n + 1} of ${album.size}"
                    selected = here
                }.clip(shape).background(Color.White.copy(alpha = 0.12f)).pressable { go(n) }
                    .then(if (here) Modifier.border(2.dp, Color.White, shape) else Modifier),
                Alignment.Center,
            ) {
                if (!picture.spoiler || n in uncovered)
                    RemotePicture(picture.url, null, Modifier.fillMaxSize().graphicsLayer { alpha = if (here) 1f else 0.5f }, still = true)
                if (picture.video) Icon(
                    painterResource(R.drawable.play), null,
                    Modifier.size(22.dp).clip(CircleShape).background(Color.Black.copy(alpha = 0.6f)).padding(4.dp), Color.White,
                )
            }
        }
    }
}

/** A picture to pinch, and to move about once it is larger. A swipe over one
 * that is not goes to who is around it. */
@Composable
private fun Large(picture: Picture, arrived: () -> Float, close: () -> Unit, there: Boolean = true, zooms: (Boolean) -> Unit = {}) {
    var zoom by remember { mutableFloatStateOf(1f) }
    var moved by remember { mutableStateOf(Offset.Zero) }
    fun set(to: Float, at: Offset) {
        zoom = to
        moved = if (to == 1f) Offset.Zero else at
        zooms(to > 1f)
    }
    LaunchedEffect(there) { if (!there && zoom > 1f) set(1f, Offset.Zero) }
    val pinch = rememberTransformableState { by, pan, _ -> set((zoom * by).coerceIn(1f, 6f), moved + pan) }
    Box(
        Modifier.fillMaxSize()
            .pointerInput(Unit) {
                detectTapGestures(onDoubleTap = { set(if (zoom > 1f) 1f else 2.5f, Offset.Zero) }, onTap = { close() })
            }
            .transformable(pinch, canPan = { zoom > 1f }),
        Alignment.Center,
    ) {
        val shape = Modifier.fillMaxSize().graphicsLayer {
            val size = zoom * (0.9f + 0.1f * arrived())
            scaleX = size
            scaleY = size
            translationX = moved.x
            translationY = moved.y
        }
        // A GIF opened on purpose plays even when animations are off.
        if (picture.clip != null) {
            RemotePicture(picture.url, picture.alt, shape, ContentScale.Fit)
            Box(shape, Alignment.Center) { Clip(picture.clip, Modifier.aspectRatio(picture.width.toFloat() / picture.height)) }
        } else RemotePicture(picture.url, picture.moving ?: picture.full, picture.alt, shape, ContentScale.Fit, still = false, loading = 40.dp)
    }
}
