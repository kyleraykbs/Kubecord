package io.github.kyleraykbs.kubecord

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration

class MainActivity : ComponentActivity() {
    private val model get() = (application as KubecordApp).model

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        setContent { KubecordTheme { Root(model) } }
        // Not again when Android brings the screen back later.
        if (savedInstanceState == null) follow(intent) else savedInstanceState.getString(PLACE)?.let(model::returnTo)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putString(PLACE, model.place)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        follow(intent)
    }

    /** A tapped notification or shortcut names its channel; other apps share
     * files and text. */
    private fun follow(intent: Intent) {
        if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return
        intent.received(packageName)?.let { return model.receive(it) }
        intent.data?.takeIf { it.scheme == "kubecord" }?.schemeSpecificPart?.let(model::openFromOutside)
    }

    // In front means the user is at the app, which Discord is told.
    override fun onStart() {
        super.onStart()
        model.setFocused(true)
        ConnectionService.start(this)
        Updates.lookIfDue()
    }

    override fun onResume() {
        super.onResume()
        Updates.inFront(true)
    }

    override fun onPause() {
        super.onPause()
        Updates.inFront(false)
    }

    override fun onStop() {
        super.onStop()
        if (!isChangingConfigurations) model.setFocused(false)
    }

    private companion object {
        const val PLACE = "place"
    }
}

@Composable
private fun Root(model: AppModel) {
    val height = LocalConfiguration.current.screenHeightDp
    LaunchedEffect(height) { model.setWindowHeight(height) }
    val notices = remember { SnackbarHostState() }
    LaunchedEffect(Unit) { model.notices.collect { notices.showSnackbar(it) } }

    Surface(Modifier.fillMaxSize()) {
        Box(Modifier.fillMaxSize()) {
            if (model.started) {
                val signedIn = model.session.signedIn && !model.session.signedOut
                AnimatedContent(
                    signedIn,
                    transitionSpec = {
                        (fadeIn() + scaleIn(Motion.quick(), initialScale = 0.94f)) togetherWith fadeOut()
                    },
                    label = "signed in",
                ) { if (it) HomeScreen(model) else LoginScreen(model) }
                AnimatedVisibility(
                    signedIn && model.settingsShown,
                    enter = fadeIn() + slideInHorizontally(Motion.quick()) { it / 6 },
                    exit = fadeOut() + slideOutHorizontally(Motion.quick()) { it / 6 },
                ) { SettingsScreen(model) { model.showSettings(false) } }
            }
            if (model.addingAccount) Surface(Modifier.fillMaxSize()) { LoginScreen(model) }
            SnackbarHost(
                notices,
                Modifier.align(Alignment.BottomCenter).navigationBarsPadding().imePadding(),
            )
            CallOverlay(model)
            UpdateDialog(inCall = model.calls.call != null)
            model.captcha?.let { CaptchaView(it, model::captchaAnswered) }
        }
    }
}
