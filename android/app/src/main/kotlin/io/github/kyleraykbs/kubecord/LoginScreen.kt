package io.github.kyleraykbs.kubecord

import android.annotation.SuppressLint
import android.webkit.JavascriptInterface
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.autofill.ContentType
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentType
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView

private enum class Form { Password, Token, Code }

@Composable
fun LoginScreen(model: AppModel) {
    val state = model.login
    var useToken by remember { mutableStateOf(false) }
    val form = when {
        state.code -> Form.Code
        useToken -> Form.Token
        else -> Form.Password
    }
    // Discord's login page "opens" once the password form shows.
    LaunchedEffect(form) { if (form == Form.Password) model.openLogin() }
    BackHandler(form != Form.Password || model.addingAccount) {
        if (form == Form.Password) return@BackHandler model.addAccount(false)
        useToken = false
        model.cancelLogin()
    }

    Box(
        Modifier.fillMaxSize().systemBarsPadding().imePadding().verticalScroll(rememberScrollState()),
        Alignment.Center,
    ) {
        Column(
            Modifier.widthIn(max = 440.dp).fillMaxWidth().padding(24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Image(painterResource(R.drawable.icon_art), null, Modifier.size(96.dp))
            Spacer(Modifier.height(12.dp))
            Text("Kubecord", style = MaterialTheme.typography.headlineMedium)
            Spacer(Modifier.height(28.dp))
            if (model.session.signedOut) {
                Problem("Discord signed this account out. Log in again to use it.")
            }
            AnimatedContent(
                form,
                transitionSpec = {
                    val way = if (targetState.ordinal > initialState.ordinal) 1 else -1
                    (fadeIn() + slideInHorizontally(Motion.quick()) { way * it / 4 }) togetherWith
                        (fadeOut() + slideOutHorizontally(Motion.quick()) { -way * it / 4 })
                },
                label = "form",
            ) { shown ->
                Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp)) {
                    when (shown) {
                        Form.Password -> PasswordForm(model, state) { useToken = true }
                        Form.Token -> TokenForm(model, state) {
                            useToken = false
                            model.cancelLogin()
                        }
                        Form.Code -> CodeForm(model, state)
                    }
                }
            }
        }
    }
}

@Composable
private fun PasswordForm(model: AppModel, state: LoginState, toToken: () -> Unit) {
    var name by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    val submit = {
        model.logIn(name, password)
        // Emptied once read; a failed attempt asks again.
        if (name.isNotBlank()) password = ""
    }
    Entry(
        name, { name = it }, "Email or Phone Number", state.loginError, state.busy,
        KeyboardOptions(keyboardType = KeyboardType.Email, imeAction = ImeAction.Next),
        type = ContentType.Username + ContentType.EmailAddress,
    )
    Entry(
        password, { password = it }, "Password", state.passwordError, state.busy,
        KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Go),
        secret = true, type = ContentType.Password, submit = submit,
    )
    Problem(state.error)
    Submit("Log In", state.busy, submit)
    TextButton(toToken, Modifier.fillMaxWidth(), enabled = !state.busy) { Text("Use a Token Instead") }
}

@Composable
private fun TokenForm(model: AppModel, state: LoginState, toPassword: () -> Unit) {
    var token by remember { mutableStateOf("") }
    val submit = {
        model.logInWithToken(token)
        token = ""
    }
    Entry(
        token, { token = it }, "Token", null, state.busy,
        KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Go, autoCorrectEnabled = false),
        secret = true, submit = submit,
    )
    Problem(state.error)
    Submit("Log In", state.busy, submit)
    TextButton(toPassword, Modifier.fillMaxWidth()) { Text("Use a Password Instead") }
}

@Composable
private fun CodeForm(model: AppModel, state: LoginState) {
    var code by remember { mutableStateOf("") }
    val submit = {
        model.submitCode(code)
        code = ""
    }
    Text(state.prompt.orEmpty(), Modifier.fillMaxWidth(), textAlign = TextAlign.Center)
    Entry(
        code, { code = it }, "Code", state.codeError, state.busy,
        // Not a number pad: backup codes have letters.
        KeyboardOptions(keyboardType = KeyboardType.Ascii, imeAction = ImeAction.Go, autoCorrectEnabled = false),
        type = ContentType.SmsOtpCode, submit = submit,
    )
    Problem(state.error)
    Submit("Continue", state.busy, submit)
    if (state.canText) {
        TextButton(model::textCode, Modifier.fillMaxWidth(), enabled = !state.busy) { Text("Text Me a Code") }
    }
    TextButton(model::cancelLogin, Modifier.fillMaxWidth()) { Text("Start Over") }
}

@Composable
private fun Entry(
    value: String,
    change: (String) -> Unit,
    label: String,
    problem: String?,
    busy: Boolean,
    keyboard: KeyboardOptions,
    secret: Boolean = false,
    type: ContentType? = null,
    submit: (() -> Unit)? = null,
) {
    OutlinedTextField(
        value,
        change,
        Modifier.fillMaxWidth().semantics { if (type != null) contentType = type },
        enabled = !busy,
        singleLine = true,
        label = { Text(label) },
        isError = problem != null,
        supportingText = problem?.let { { Text(it) } },
        visualTransformation = if (secret) PasswordVisualTransformation() else androidx.compose.ui.text.input.VisualTransformation.None,
        keyboardOptions = keyboard,
        keyboardActions = KeyboardActions(onGo = { submit?.invoke() }),
        shape = MaterialTheme.shapes.large,
    )
}

@Composable
private fun Submit(text: String, busy: Boolean, submit: () -> Unit) {
    Button(submit, Modifier.fillMaxWidth().height(52.dp), enabled = !busy) {
        if (busy) CircularProgressIndicator(Modifier.size(22.dp), LocalContentColor.current, 2.5.dp) else Text(text)
    }
}

@Composable
private fun Problem(text: String?) {
    AnimatedVisibility(text != null) {
        Text(
            text.orEmpty(),
            Modifier.fillMaxWidth().padding(bottom = 4.dp),
            color = MaterialTheme.colorScheme.error,
            textAlign = TextAlign.Center,
        )
    }
}

private const val BRIDGE = "KubecordBridge"

/** Gives the desktop's captcha page the message handler WebKit would. */
private const val HANDLER =
    "<script>window.webkit = { messageHandlers: { kubecord: { postMessage: m => $BRIDGE.post(String(m)) } } };</script>"

/** Discord's captcha, over everything. Closing it gives up on the attempt. */
@SuppressLint("SetJavaScriptEnabled")
@Composable
fun CaptchaView(captcha: Captcha, answered: (String?) -> Unit) {
    var problem by remember(captcha) { mutableStateOf<String?>(null) }
    BackHandler { answered(null) }
    Surface(Modifier.fillMaxSize()) {
        Column(Modifier.systemBarsPadding().imePadding()) {
            Row(Modifier.fillMaxWidth().padding(4.dp), verticalAlignment = Alignment.CenterVertically) {
                IconButton({ answered(null) }) { Icon(painterResource(R.drawable.close), "Close") }
                Text("Discord wants to make sure you're human.", Modifier.padding(horizontal = 8.dp))
            }
            Problem(problem)
            AndroidView(
                modifier = Modifier.fillMaxSize(),
                factory = { context ->
                    WebView(context).apply {
                        settings.javaScriptEnabled = true
                        settings.domStorageEnabled = true
                        settings.userAgentString = captcha.userAgent
                        setBackgroundColor(android.graphics.Color.TRANSPARENT)
                        // Only the captcha's own frames load; links go nowhere.
                        webViewClient = object : WebViewClient() {
                            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) =
                                request.isForMainFrame

                            // Else Android ends the whole app.
                            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail?): Boolean {
                                answered(null)
                                return true
                            }
                        }
                        val view = this
                        addJavascriptInterface(
                            object {
                                @JavascriptInterface
                                fun post(message: String) {
                                    view.post {
                                        when {
                                            message.startsWith("token:") -> answered(message.removePrefix("token:"))
                                            message == "expired" -> problem = "The captcha expired. Solve it again."
                                            else -> problem = "The captcha did not load. Close it and try again."
                                        }
                                    }
                                }
                            },
                            BRIDGE,
                        )
                        val page = captcha.page.replaceFirst("<script>", "$HANDLER<script>")
                        loadDataWithBaseURL("https://discord.com/", page, "text/html", "utf-8", null)
                    }
                },
                // Nothing of it is kept.
                onRelease = {
                    forgetWebViews(it)
                    it.destroy()
                },
            )
        }
    }
}
