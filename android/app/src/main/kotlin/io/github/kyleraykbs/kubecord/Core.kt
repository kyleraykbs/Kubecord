package io.github.kyleraykbs.kubecord

import org.json.JSONObject

/**
 * The Rust side (`crates/kc-android`). Requests are JSON (`{"do": …}`) and
 * answered at once; what they lead to arrives as events.
 */
fun interface Bridge {
    fun call(request: String): String?

    /** [call] with a request put together from its fields. */
    fun ask(what: String, vararg fields: Pair<String, Any?>): String {
        val request = JSONObject().put("do", what)
        for ((name, value) in fields) request.put(name, value ?: JSONObject.NULL)
        return call(request.toString()) ?: "null"
    }
}

object Core : Bridge {
    fun interface Listener {
        /** Called from any thread. */
        fun onEvent(event: String)
    }

    init {
        System.loadLibrary("c++_shared")
        System.loadLibrary("kubecord")
    }

    @JvmStatic external fun start(config: String, listener: Listener)

    external override fun call(request: String): String?

    /** A picture's bytes; blocks until they are in. */
    @JvmStatic external fun media(url: String): ByteArray?

    /** Downloads a file to [path]; blocks. */
    @JvmStatic external fun save(url: String, path: String): Boolean

    /** Bytes [start]..[end] of a video, after its whole length (8 bytes); blocks. */
    @JvmStatic external fun mediaPart(url: String, start: Long, end: Long): ByteArray?
}
