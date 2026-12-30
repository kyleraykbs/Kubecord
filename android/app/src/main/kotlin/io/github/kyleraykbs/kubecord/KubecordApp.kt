package io.github.kyleraykbs.kubecord

import android.app.ActivityManager
import android.app.Application
import android.content.Context
import android.os.Build
import org.json.JSONObject
import java.util.TimeZone

val Context.kubecord get() = applicationContext as KubecordApp

/** Starts the Rust side with the process, whether for a screen or without one. */
open class KubecordApp : Application() {
    /** The Rust side; tests put something else in its place. */
    protected open val bridge: Bridge get() = Core

    protected open fun startCore(config: String) {
        Media.source = Core::media
        RemoteFile.source = Core::mediaPart
        Saver.source = Core::save
        LivePictures.source = CallVideo::next
        CallVideo.use(calls.capture)
        Core.start(config, ::onEvent)
        logEnds()
    }

    /** Puts why the last run ended, and what ends this one, in the log. */
    private fun logEnds() {
        if (Build.VERSION.SDK_INT >= 30) runCatching {
            getSystemService(ActivityManager::class.java).getHistoricalProcessExitReasons(packageName, 0, 1).firstOrNull()?.let {
                Core.ask("log", "text" to "the last run ended: reason ${it.reason}, status ${it.status}, ${it.description.orEmpty()}")
            }
        }
        val usual = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, error ->
            runCatching { Core.ask("log", "text" to "${thread.name} failed: ${error.stackTraceToString().take(8000)}") }
            usual?.uncaughtException(thread, error)
        }
    }

    lateinit var tokens: TokenStore
        private set
    lateinit var model: AppModel
        private set
    lateinit var connection: Connection
        private set
    lateinit var notifications: Notifications
        private set

    /** The ringing and the call notifications, and the call's sound. */
    lateinit var calls: CallCenter
        private set

    override fun onCreate() {
        super.onCreate()
        Prefs.load(this)
        // What the message log kept of deleted messages (kc-app's logger).
        LocalFiles.allow(filesDir.resolve("kubecord/logger/media"))
        Upload.clear(this)
        Saver.clear(this)
        VoiceRecorder.clear(this)
        forgetWebViews(this)
        Media.cacheIn(cacheDir.resolve("media"))
        tokens = TokenStore(this)
        notifications = Notifications(this, bridge, tokens)
        connection = Connection(this, bridge).apply { onState = notifications::showConnected }
        model = AppModel(tokens, inFront = false, bridge = bridge, onLogOut = {
            ConnectionService.stop(this)
            connection.rest()
            notifications.clear()
        })
        calls = CallCenter(this, model)
        val config = JSONObject()
            .put("files", filesDir.path)
            .put("cache", cacheDir.path)
            .put("timezone", TimeZone.getDefault().id)
            // The build the phone tests run in never talks to Discord.
            .put("offline", packageName.endsWith(".calltest"))
            .put("focused", false)
        startCore(config.toString())
        connection.watchNetwork()
        Updates.watch(this, bridge)
        Updates.inCall = { model.calls.call != null || model.calls.ring != null }
        model.resume()
    }

    /** Each event to whom it concerns, whether or not a screen is up. */
    protected fun onEvent(text: String) {
        val event = json.decodeFromString<Event>(text)
        if (Updates.onEvent(this, event.type, text)) return
        when (event.type) {
            "due", "quiet" -> connection.onEvent(event)
            "link" -> {
                connection.onEvent(event)
                if (event.state == "signedOut") ConnectionService.stop(this)
            }
            "message", "missed", "read", "deleted", "unsent", "synced", "removal", "tokenRefused" -> notifications.onEvent(event)
            else -> {
                if (event.type == "ring") calls.stayAwake()
                if (event.type == "loggedOut") notifications.clear(event.account)
                model.onEvent(text)
            }
        }
        if (event.type == "signedIn") ConnectionService.start(this)
    }
}
