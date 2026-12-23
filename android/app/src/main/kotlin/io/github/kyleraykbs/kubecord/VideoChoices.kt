package io.github.kyleraykbs.kubecord

import android.content.Context
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.core.content.edit
import org.json.JSONObject

/** A video's quality: its lines, and frames each second. */
@Immutable
data class VideoQuality(val height: Int = 720, val fps: Int = 30) {
    fun asked(): JSONObject = JSONObject().put("height", height).put("fps", fps)

    companion object {
        /** What the desktop offers. */
        val HEIGHTS = listOf(360, 540, 720, 1080)
        val RATES = listOf(15, 24, 30, 60)
    }
}

/** What the camera and a shared screen are sent at, kept on the phone. */
class VideoChoices(context: Context) {
    private val kept = context.getSharedPreferences("video", Context.MODE_PRIVATE)

    private fun quality(of: String) = VideoQuality(kept.getInt("$of-height", 720), kept.getInt("$of-fps", 30))
    private fun keep(of: String, quality: VideoQuality) = kept.edit {
        putInt("$of-height", quality.height)
        putInt("$of-fps", quality.fps)
    }

    private var cameraNow by mutableStateOf(quality("camera"))
    private var shareNow by mutableStateOf(quality("share"))
    private var soundNow by mutableStateOf(kept.getBoolean("share-sound", true))
    private var frontNow by mutableStateOf(kept.getBoolean("front", true))

    /** The camera's, from the next time it is turned on. */
    var camera: VideoQuality
        get() = cameraNow
        set(value) {
            cameraNow = value
            keep("camera", value)
        }

    var share: VideoQuality
        get() = shareNow
        set(value) {
            shareNow = value
            keep("share", value)
        }

    /** Whether the apps' sound goes with the screen. */
    var shareSound: Boolean
        get() = soundNow
        set(value) {
            soundNow = value
            kept.edit { putBoolean("share-sound", value) }
        }

    /** Which camera. */
    var front: Boolean
        get() = frontNow
        set(value) {
            frontNow = value
            kept.edit { putBoolean("front", value) }
        }
}

/** The video part of a settings page: what the camera and a shared screen are sent at. */
@Composable
fun VideoQualitySettings(modifier: Modifier = Modifier) {
    val capture = CallCenter.instance?.capture ?: return
    Column(modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp)) {
        QualityChoice("Camera", capture.choices.camera) { capture.choices.camera = it }
        ShareChoice(capture)
    }
}

/** How the screen is shared; also changes a share going on. */
@Composable
fun ShareChoice(capture: CallCapture) {
    val choices = capture.choices
    Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp)) {
        QualityChoice("Screen Share", choices.share) {
            choices.share = it
            capture.tuneShare()
        }
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text("Share App Sound", Modifier.weight(1f))
            Switch(choices.shareSound, {
                choices.shareSound = it
                capture.tuneShare()
            })
        }
    }
}

@Composable
private fun QualityChoice(title: String, quality: VideoQuality, choose: (VideoQuality) -> Unit) {
    Text(title, Modifier.padding(top = 4.dp), style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary)
    Segments(VideoQuality.HEIGHTS, quality.height, { "${it}p" }) { choose(quality.copy(height = it)) }
    Segments(VideoQuality.RATES, quality.fps, { "$it fps" }) { choose(quality.copy(fps = it)) }
}

@Composable
private fun Segments(choices: List<Int>, chosen: Int, name: (Int) -> String, choose: (Int) -> Unit) {
    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
        for ((index, choice) in choices.withIndex()) {
            SegmentedButton(choice == chosen, { choose(choice) }, SegmentedButtonDefaults.itemShape(index, choices.size), icon = {}) {
                Text(name(choice), style = MaterialTheme.typography.labelLarge, maxLines = 1)
            }
        }
    }
}
