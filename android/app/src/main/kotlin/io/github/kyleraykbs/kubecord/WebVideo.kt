package io.github.kyleraykbs.kubecord

import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.ActivityInfo
import android.graphics.Bitmap
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.webkit.ConsoleMessage
import android.webkit.CookieManager
import android.webkit.JavascriptInterface
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebStorage
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.graphics.createBitmap
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.compose.LifecycleStartEffect
import java.io.File
import kotlin.concurrent.thread
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import org.json.JSONObject

/** The page a video plays in, and what its site is called. */
@Serializable
data class WebPage(val page: String, val site: String, val address: String)

/**
 * A website's video in the site's own embedded player, as the desktop shows
 * it. Which sites, and the page around the player, are Rust's
 * (`kc-app/src/web_video.rs`).
 *
 * The site gets the video's address, and Discord's as the page it is on. The
 * web view starts with nothing from the video before and leaves nothing
 * behind. What cannot be kept from the site: the web view names this app in
 * every request (`X-Requested-With`); Android has no way to stop it.
 */
private class WebPlayer(private val video: WebVideo, private val link: String) {
    /** The player answered: it is no longer only loading. */
    var there by mutableStateOf(false)
        private set
    var title by mutableStateOf<String?>(null)
        private set
    /** The site plays it only on its own page. */
    var refused by mutableStateOf(false)
        private set
    /** It did not load, or the web view is gone. */
    var failed by mutableStateOf(false)
    /** The site's picture over the whole screen, while its player wants that. */
    var full by mutableStateOf<View?>(null)
        private set
    private var fullOver: WebChromeClient.CustomViewCallback? = null
    private var view: WebView? = null

    fun told(what: JsonElement?) {
        if (what == null) return
        when ((what as? JsonPrimitive)?.contentOrNull) {
            "refused" -> refused = true
            // The player says on its own picture what is wrong.
            "state", "error" -> there = true
        }
        (what as? JsonObject)?.get("title")?.let { title = (it as JsonPrimitive).contentOrNull }
    }

    /** None: this phone has no web view, or it is being updated. */
    @SuppressLint("SetJavaScriptEnabled", "ClickableViewAccessibility")
    fun open(context: Context, page: WebPage, hear: (String) -> Unit): WebView? {
        val view = runCatching { WebView(context) }.getOrNull() ?: return null
        this.view = view
        forgetWebViews(view)
        view.settings.run {
            javaScriptEnabled = true
            domStorageEnabled = true
            // The tap was on our own play button.
            mediaPlaybackRequiresUserGesture = false
            allowFileAccess = false
            allowContentAccess = false
            userAgentString = plainAgent(userAgentString)
        }
        CookieManager.getInstance().setAcceptThirdPartyCookies(view, false)
        view.setBackgroundColor(android.graphics.Color.BLACK)
        view.webViewClient = object : WebViewClient() {
            // Everything but the player opens outside, and only when tapped.
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                if (!request.isForMainFrame) return false
                if (request.hasGesture()) {
                    pause()
                    context.open(if (request.url.scheme in listOf("https", "http")) request.url.toString() else link)
                }
                return true
            }

            override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                if (request.url.toString() == video.player) failed = true
            }

            // Without this, Android ends the whole app.
            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail?): Boolean {
                leaveFull()
                failed = true
                return true
            }
        }
        view.webChromeClient = object : WebChromeClient() {
            override fun onShowCustomView(shown: View, callback: CustomViewCallback) {
                full?.let { callback.onCustomViewHidden() } ?: run {
                    full = shown
                    fullOver = callback
                }
            }

            override fun onHideCustomView() {
                full = null
                fullOver = null
            }

            // Not Android's grey triangle while the picture is on its way.
            override fun getDefaultVideoPoster(): Bitmap = createBitmap(1, 1)
            override fun onConsoleMessage(message: ConsoleMessage) = true
        }
        // A finger on the player is the player's: seeking must not drag the
        // chat away.
        view.setOnTouchListener { touched, event ->
            if (event.actionMasked == MotionEvent.ACTION_DOWN) touched.parent?.requestDisallowInterceptTouchEvent(true)
            false
        }
        view.addJavascriptInterface(
            object {
                @JavascriptInterface
                fun tell(text: String) {
                    view.post { hear(text) }
                }
            },
            EAR,
        )
        view.loadDataWithBaseURL(page.address, page.page, "text/html", "utf-8", null)
        return view
    }

    fun pause() {
        view?.evaluateJavascript("pause()", null)
    }

    /** Not seen: nothing in it runs on. */
    fun hidden(hidden: Boolean) {
        if (hidden) {
            pause()
            view?.onPause()
        } else view?.onResume()
    }

    fun leaveFull() {
        // Answers with onHideCustomView.
        fullOver?.onCustomViewHidden()
        full = null
        fullOver = null
    }

    fun close() {
        leaveFull()
        val gone = view ?: return
        view = null
        gone.stopLoading()
        forgetWebViews(gone)
        gone.destroy()
    }

    companion object {
        /** What the page's script calls us by. */
        private const val EAR = "kubecordVideo"
        const val TELL = "(text) => $EAR.tell(String(text))"

        /** Chrome's own words, without the phone's model and "WebView". */
        fun plainAgent(own: String) = own.replace(Regex("""\(Linux; Android [^)]*\)"""), "(Linux; Android 10; K)").replace(" Version/4.0", "")
    }
}

/** For its test: what sites are told the browser is. */
fun plainAgent(own: String) = WebPlayer.plainAgent(own)

/** Forgets what sites left in this app's web views. */
fun forgetWebViews(view: WebView) {
    CookieManager.getInstance().removeAllCookies(null)
    WebStorage.getInstance().deleteAllData()
    view.clearCache(true)
}

/** The same from the files, for a run that ended without saying so. Only
 * before the first web view is made. */
fun forgetWebViews(context: Context) {
    val gone = context.cacheDir.resolve("gone").apply { mkdirs() }
    // Out of the way at once; deleting takes its time.
    for (folder in listOf(context.dataDir.resolve("app_webview"), context.cacheDir.resolve("WebView"))) {
        if (folder.exists()) folder.renameTo(File(gone, "${folder.name}-${System.nanoTime()}"))
    }
    thread(name = "web leftovers") { gone.deleteRecursively() }
}

/** A website's video over everything. */
@Composable
fun WebVideoScreen(picture: Picture, video: WebVideo, calls: CallModel, close: () -> Unit) {
    val model = LocalModel.current
    val context = LocalContext.current
    val player = remember(video) { WebPlayer(video, picture.full) }
    BackHandler { if (player.full != null) player.leaveFull() else close() }
    DisposableEffect(player) { onDispose(player::close) }
    LifecycleStartEffect(player) {
        player.hidden(false)
        onStopOrDispose { player.hidden(true) }
    }
    // For a call, and for one ringing; started during one it may play on.
    LaunchedEffect(calls.call != null, calls.ring != null, calls.sound.held) {
        if (calls.call != null || calls.ring != null || calls.sound.held) player.pause()
    }
    val page by produceState<WebPage?>(null, video) {
        val asked = JSONObject(json.encodeToString(WebVideo.serializer(), video))
        value = model?.talk?.read<WebPage>("webPage", "video" to asked, "tell" to WebPlayer.TELL)
        // A site that says nothing at all.
        delay(PATIENCE)
        if (!player.there) player.failed = true
    }
    val scope = rememberCoroutineScope()
    val hear = { said: String ->
        scope.launch { player.told(model?.talk?.read<JsonElement>("webTold", "text" to said)) }
        Unit
    }

    val site = page?.site ?: "the Browser"
    val outside = {
        player.pause()
        context.open(picture.full)
    }
    val wide = LocalConfiguration.current.run { screenWidthDp > screenHeightDp }
    HideBars(wide || player.full != null)
    Box(
        // Taps beside the player are not for the chat under it.
        Modifier.fillMaxSize().background(Color.Black).pointerInput(Unit) { detectTapGestures {} },
        Alignment.Center,
    ) {
        BoxWithConstraints(Modifier.fillMaxSize().displayCutoutPadding(), Alignment.Center) {
            val shape = if (video.tall) 9f / 16 else picture.width.toFloat() / picture.height
            val fits = Modifier.aspectRatio(shape, matchHeightConstraintsFirst = maxWidth / maxHeight > shape)
            if (!player.there) RemotePicture(picture.url, null, fits)
            val ready = page
            if (ready != null && !player.failed && !player.refused) AndroidView(
                {
                    val holder = FrameLayout(it)
                    val view = player.open(it, ready, hear)
                    // Nothing to show it with.
                    if (view == null) holder.post {
                        outside()
                        close()
                    } else holder.addView(view, MATCH, MATCH)
                    holder
                },
                fits,
                onRelease = { it.removeAllViews() },
            )
        }
        if (!player.there && !player.failed && !player.refused) CircularProgressIndicator(color = Color.White)
        if (player.failed || player.refused) Column(
            Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.7f)).padding(32.dp),
            Arrangement.Center, Alignment.CenterHorizontally,
        ) {
            Text(
                if (player.refused) "This video plays only on $site itself." else "The video did not load.",
                color = Color.White, textAlign = TextAlign.Center,
            )
            Button(outside, Modifier.padding(top = 12.dp)) { Text("Open in $site") }
        }
        // On its side there is only room beside the picture.
        if (wide) IconButton(close, Modifier.align(Alignment.TopStart).displayCutoutPadding().padding(4.dp)) {
            Icon(painterResource(R.drawable.close), "Close", tint = Color.White)
        } else Row(
            Modifier.align(Alignment.TopCenter).fillMaxWidth().background(Color.Black.copy(alpha = 0.5f)).statusBarsPadding()
                .displayCutoutPadding().padding(4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(close) { Icon(painterResource(R.drawable.close), "Close", tint = Color.White) }
            Text(player.title ?: picture.alt.orEmpty(), Modifier.weight(1f), color = Color.White, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (!player.failed && !player.refused) TextButton(outside) { Text("Open in $site", color = Color.White, maxLines = 1) }
        }
        player.full?.let { WholeScreen(it, video.tall) }
    }
}

/** The site's full screen, turned to the video's shape however the phone is
 * set to turn. */
@Composable
private fun WholeScreen(view: View, tall: Boolean) {
    val activity = LocalActivity.current
    DisposableEffect(activity, tall) {
        if (activity == null) return@DisposableEffect onDispose {}
        val before = activity.requestedOrientation
        activity.requestedOrientation =
            if (tall) ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT else ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        onDispose { activity.requestedOrientation = before }
    }
    AndroidView(
        { context ->
            FrameLayout(context).apply {
                setBackgroundColor(android.graphics.Color.BLACK)
                keepScreenOn = true
                (view.parent as? ViewGroup)?.removeView(view)
                addView(view, MATCH, MATCH)
            }
        },
        Modifier.fillMaxSize(),
        onRelease = { it.removeAllViews() },
    )
}

/** Takes the clock and the navigation bar away while [hide]; a swipe from
 * the edge brings them back for a moment. */
@Composable
fun HideBars(hide: Boolean) {
    val window = LocalActivity.current?.window ?: return
    if (hide) DisposableEffect(window) {
        val bars = WindowCompat.getInsetsController(window, window.decorView)
        bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        bars.hide(WindowInsetsCompat.Type.systemBars())
        onDispose { bars.show(WindowInsetsCompat.Type.systemBars()) }
    }
}

private const val MATCH = ViewGroup.LayoutParams.MATCH_PARENT
private const val PATIENCE = 20_000L
