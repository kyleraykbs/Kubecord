package io.github.kyleraykbs.kubecord

import android.app.Application
import org.json.JSONObject
import java.util.TimeZone

/** Starts the Rust side with the process, before any screen. */
class KubecordApp : Application() {
    lateinit var model: AppModel
        private set

    /** The ringing and the call notifications, and the call's sound. */
    lateinit var calls: CallCenter
        private set

    override fun onCreate() {
        super.onCreate()
        Media.source = Core::media
        Media.cacheIn(cacheDir.resolve("media"))
        model = AppModel(TokenStore(this))
        calls = CallCenter(this, model)
        val config = JSONObject()
            .put("files", filesDir.path)
            .put("cache", cacheDir.path)
            .put("timezone", TimeZone.getDefault().id)
            // The build the phone tests run in never talks to Discord.
            .put("offline", packageName.endsWith(".calltest"))
        Core.start(config.toString(), model)
        model.resume()
    }
}
