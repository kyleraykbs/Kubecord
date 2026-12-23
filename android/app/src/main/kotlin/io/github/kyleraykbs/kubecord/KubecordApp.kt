package io.github.kyleraykbs.kubecord

import android.app.Application
import org.json.JSONObject
import java.util.TimeZone

/** Starts the Rust side with the process, before any screen. */
class KubecordApp : Application() {
    lateinit var model: AppModel
        private set

    override fun onCreate() {
        super.onCreate()
        Media.source = Core::media
        RemoteFile.source = Core::mediaPart
        Upload.clear(this)
        Media.cacheIn(cacheDir.resolve("media"))
        model = AppModel(TokenStore(this))
        val config = JSONObject()
            .put("files", filesDir.path)
            .put("cache", cacheDir.path)
            .put("timezone", TimeZone.getDefault().id)
        Core.start(config.toString(), model)
        model.resume()
    }
}
