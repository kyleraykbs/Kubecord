package io.github.kyleraykbs.kubecord

import android.app.Activity
import android.os.Build
import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.Density
import androidx.core.view.WindowCompat

private val Accent = Color(0xFF7C8CFF)

/** The phone's own colours where it has them (Android 12). */
@Composable
fun KubecordTheme(content: @Composable () -> Unit) {
    val dark = when (Prefs.look) {
        Prefs.Look.SYSTEM -> isSystemInDarkTheme()
        Prefs.Look.LIGHT -> false
        Prefs.Look.DARK -> true
    }
    val context = LocalContext.current
    val colors = when {
        Build.VERSION.SDK_INT >= 31 && Prefs.phoneColors -> if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        dark -> darkColorScheme(primary = Accent)
        else -> lightColorScheme(primary = Color(0xFF4B5BD6))
    }
    // Dark symbols in the status bar over a light page, and the reverse.
    val window = (LocalView.current.context as? Activity)?.window
    if (window != null) SideEffect {
        WindowCompat.getInsetsController(window, window.decorView).run {
            isAppearanceLightStatusBars = !dark
            isAppearanceLightNavigationBars = !dark
        }
    }
    val density = LocalDensity.current
    CompositionLocalProvider(LocalDensity provides Density(density.density, density.fontScale * Prefs.textSize)) {
        MaterialTheme(colorScheme = colors, content = content)
    }
}

/**
 * How things move: springs that answer at once and settle fast, with a
 * little bounce. The system's "remove animations" setting stills them all.
 */
object Motion {
    fun <T> quick(): FiniteAnimationSpec<T> = spring(dampingRatio = 0.86f, stiffness = 700f)
    fun <T> bouncy(): FiniteAnimationSpec<T> = spring(dampingRatio = 0.6f, stiffness = 650f)
}

/** Keeps to the part of the screen that is not under the camera or the
 * navigation bar, which are at the sides when the phone is on its side. */
@Composable
fun Modifier.sides() = windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))

/** What holding something does when it says nothing itself: inside a message,
 * the message's menu. */
val LocalHold = compositionLocalOf<(() -> Unit)?> { null }

/** Clickable, and gives under the finger. */
fun Modifier.pressable(
    enabled: Boolean = true,
    onLongClick: (() -> Unit)? = null,
    sink: Float = 0.96f,
    onClick: () -> Unit,
): Modifier = composed {
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val size by animateFloatAsState(if (pressed) sink else 1f, Motion.bouncy(), label = "press")
    val base = graphicsLayer {
        scaleX = size
        scaleY = size
    }
    val hold = onLongClick ?: LocalHold.current
    if (hold == null) {
        base.clickable(source, ripple(), enabled, onClick = onClick)
    } else {
        base.combinedClickable(source, ripple(), enabled, onLongClickLabel = "More Options", onLongClick = hold, onClick = onClick)
    }
}

/** A role's colour, moved towards the text colour where it would not be readable. */
@Composable
fun roleColor(rgb: Int?): Color {
    if (rgb == null || rgb == 0) return LocalContentColor.current
    val color = Color(0xFF000000 or rgb.toLong())
    val background = MaterialTheme.colorScheme.surface.luminance()
    val light = color.luminance()
    val contrast = (maxOf(light, background) + 0.05f) / (minOf(light, background) + 0.05f)
    if (contrast >= 3f) return color
    return androidx.compose.ui.graphics.lerp(color, LocalContentColor.current, 0.5f)
}
