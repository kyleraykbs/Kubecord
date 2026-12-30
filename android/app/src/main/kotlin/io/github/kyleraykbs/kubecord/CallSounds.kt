package io.github.kyleraykbs.kubecord

import android.media.MediaPlayer
import android.util.Log

/** The call's own short sounds, where its voices are heard. Main thread only. */
class CallSounds(private val choice: CallSoundChoice) {
    private val playing = mutableMapOf<MediaPlayer, () -> Unit>()
    private var ring: MediaPlayer? = null

    fun play(file: String) {
        start(file, false)
    }

    /** [done] when it has ended, or did not begin. */
    fun play(file: String, volume: Float, done: () -> Unit) {
        start(file, false, volume, done)
    }

    /** Over and over while the others are rung, until none. */
    fun ring(file: String?) {
        if ((file != null) == (ring != null)) return
        ring?.let(::end)
        ring = file?.let { start(it, true) }
    }

    private fun start(file: String, loop: Boolean, volume: Float = 1f, done: () -> Unit = {}): MediaPlayer? {
        // A telephone call has the sound.
        if (choice.held) {
            done()
            return null
        }
        val player = MediaPlayer()
        playing[player] = done
        try {
            val route = choice.route()
            player.setAudioAttributes(attributes(route.media))
            player.setDataSource(file)
            choice.find(route.play)?.let { player.preferredDevice = it }
            player.isLooping = loop
            player.setVolume(volume, volume)
            player.setOnPreparedListener { it.start() }
            player.setOnCompletionListener(::end)
            player.setOnErrorListener { _, _, _ ->
                end(player)
                true
            }
            player.prepareAsync()
        } catch (error: Exception) {
            Log.w("kubecord", "a call sound did not play: $error")
            end(player)
            return null
        }
        return player
    }

    private fun end(player: MediaPlayer) {
        val done = playing.remove(player) ?: return
        if (ring === player) ring = null
        player.release()
        done()
    }
}
