package io.github.kyleraykbs.kubecord

import android.graphics.SurfaceTexture
import android.opengl.EGL14
import android.opengl.EGLConfig
import android.opengl.EGLContext
import android.opengl.EGLExt
import android.opengl.EGLSurface
import android.opengl.GLES11Ext
import android.opengl.GLES20
import android.opengl.Matrix
import android.view.Surface
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** A picture's size. */
data class Extent(val width: Int, val height: Int) {
    fun turned(degrees: Int) = if (degrees % 180 == 0) this else Extent(height, width)

    /**
     * As large as fits in [bounds], which turn with it, keeping its shape;
     * never enlarged. Even, as video has to be.
     */
    fun within(bounds: Extent): Extent {
        val room = if ((width >= height) == (bounds.width >= bounds.height)) bounds else bounds.turned(90)
        val scale = minOf(1.0, room.width.toDouble() / width, room.height.toDouble() / height)
        fun even(size: Int) = ((size * scale / 2).toInt() * 2).coerceAtLeast(2)
        return Extent(even(width), even(height))
    }
}

/**
 * Draws what a camera or a screen gives ([input]) into an encoder's surface,
 * the right way up. All of it on one thread.
 */
class Projector {
    private val display = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY)
    private val config: EGLConfig
    private val context: EGLContext
    /** What is current while there is no encoder. */
    private val idle: EGLSurface
    private var target: EGLSurface = EGL14.EGL_NO_SURFACE
    private val program: Int
    private val texture: Int
    private val fromInput = FloatArray(16)
    private val place = FloatArray(16)

    val input: SurfaceTexture

    init {
        val version = IntArray(2)
        check(EGL14.eglInitialize(display, version, 0, version, 1)) { "no EGL" }
        val configs = arrayOfNulls<EGLConfig>(1)
        val count = IntArray(1)
        val wanted = intArrayOf(
            EGL14.EGL_RED_SIZE, 8, EGL14.EGL_GREEN_SIZE, 8, EGL14.EGL_BLUE_SIZE, 8,
            EGL14.EGL_RENDERABLE_TYPE, EGL14.EGL_OPENGL_ES2_BIT,
            EGL14.EGL_SURFACE_TYPE, EGL14.EGL_WINDOW_BIT or EGL14.EGL_PBUFFER_BIT,
            EGLExt.EGL_RECORDABLE_ANDROID, 1, EGL14.EGL_NONE,
        )
        check(EGL14.eglChooseConfig(display, wanted, 0, configs, 0, 1, count, 0) && count[0] > 0) { "no EGL configuration" }
        config = configs[0]!!
        context = EGL14.eglCreateContext(
            display, config, EGL14.EGL_NO_CONTEXT, intArrayOf(EGL14.EGL_CONTEXT_CLIENT_VERSION, 2, EGL14.EGL_NONE), 0,
        )
        idle = EGL14.eglCreatePbufferSurface(display, config, intArrayOf(EGL14.EGL_WIDTH, 1, EGL14.EGL_HEIGHT, 1, EGL14.EGL_NONE), 0)
        check(EGL14.eglMakeCurrent(display, idle, idle, context)) { "no OpenGL" }
        program = GLES20.glCreateProgram()
        for ((kind, source) in listOf(GLES20.GL_VERTEX_SHADER to VERTEX, GLES20.GL_FRAGMENT_SHADER to FRAGMENT)) {
            val shader = GLES20.glCreateShader(kind)
            GLES20.glShaderSource(shader, source)
            GLES20.glCompileShader(shader)
            GLES20.glAttachShader(program, shader)
        }
        GLES20.glBindAttribLocation(program, 0, "corner")
        GLES20.glLinkProgram(program)
        val linked = IntArray(1)
        GLES20.glGetProgramiv(program, GLES20.GL_LINK_STATUS, linked, 0)
        check(linked[0] != 0) { "shader: ${GLES20.glGetProgramInfoLog(program)}" }
        val names = IntArray(1)
        GLES20.glGenTextures(1, names, 0)
        texture = names[0]
        GLES20.glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, texture)
        for (filter in listOf(GLES20.GL_TEXTURE_MIN_FILTER, GLES20.GL_TEXTURE_MAG_FILTER)) {
            GLES20.glTexParameteri(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, filter, GLES20.GL_LINEAR)
        }
        input = SurfaceTexture(texture)
    }

    /** Draws into [surface] from now on. */
    fun aim(surface: Surface?) {
        EGL14.eglMakeCurrent(display, idle, idle, context)
        if (target != EGL14.EGL_NO_SURFACE) EGL14.eglDestroySurface(display, target)
        target = EGL14.EGL_NO_SURFACE
        if (surface == null) return
        target = EGL14.eglCreateWindowSurface(display, config, surface, intArrayOf(EGL14.EGL_NONE), 0)
        check(target != EGL14.EGL_NO_SURFACE && EGL14.eglMakeCurrent(display, target, target, context)) { "no encoder surface" }
    }

    /** Takes the newest picture of [input]. */
    fun take() {
        input.updateTexImage()
        input.getTransformMatrix(fromInput)
    }

    /**
     * Draws the picture taken last, which is [picture] large as it arrives
     * upright, turned clockwise by [turn] degrees, filling [size]. False when
     * the encoder is gone.
     */
    fun draw(picture: Extent, turn: Int, mirrored: Boolean, size: Extent, nanos: Long): Boolean {
        if (target == EGL14.EGL_NO_SURFACE) return false
        placing(place, picture, turn, mirrored, size)
        GLES20.glViewport(0, 0, size.width, size.height)
        GLES20.glClearColor(0f, 0f, 0f, 1f)
        GLES20.glClear(GLES20.GL_COLOR_BUFFER_BIT)
        GLES20.glUseProgram(program)
        GLES20.glUniformMatrix4fv(GLES20.glGetUniformLocation(program, "place"), 1, false, place, 0)
        GLES20.glUniformMatrix4fv(GLES20.glGetUniformLocation(program, "fromInput"), 1, false, fromInput, 0)
        GLES20.glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, texture)
        GLES20.glEnableVertexAttribArray(0)
        GLES20.glVertexAttribPointer(0, 2, GLES20.GL_FLOAT, false, 0, corners)
        GLES20.glDrawArrays(GLES20.GL_TRIANGLE_STRIP, 0, 4)
        EGLExt.eglPresentationTimeANDROID(display, target, nanos)
        return EGL14.eglSwapBuffers(display, target)
    }

    fun close() {
        aim(null)
        input.release()
        EGL14.eglMakeCurrent(display, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT)
        EGL14.eglDestroySurface(display, idle)
        EGL14.eglDestroyContext(display, context)
        EGL14.eglReleaseThread()
    }

    companion object {
        private val corners = ByteBuffer.allocateDirect(32).order(ByteOrder.nativeOrder()).asFloatBuffer()
            .apply { put(floatArrayOf(-1f, -1f, 1f, -1f, -1f, 1f, 1f, 1f)).position(0) }

        private const val VERTEX = """
            attribute vec4 corner;
            uniform mat4 place;
            uniform mat4 fromInput;
            varying vec2 at;
            void main() {
                gl_Position = place * corner;
                at = (fromInput * vec4(corner.xy * 0.5 + 0.5, 0.0, 1.0)).xy;
            }"""
        private const val FRAGMENT = """
            #extension GL_OES_EGL_image_external : require
            precision mediump float;
            uniform samplerExternalOES picture;
            varying vec2 at;
            void main() { gl_FragColor = texture2D(picture, at); }"""

        /** Where a picture's corners go (in -1..1, y up): mirrored, then turned clockwise, then cut to fill [size]. */
        fun placing(out: FloatArray, picture: Extent, turn: Int, mirrored: Boolean, size: Extent) {
            val turned = picture.turned(turn)
            val scale = maxOf(size.width.toFloat() / turned.width, size.height.toFloat() / turned.height)
            Matrix.setIdentityM(out, 0)
            Matrix.scaleM(out, 0, scale / size.width, scale / size.height, 1f)
            Matrix.rotateM(out, 0, -turn.toFloat(), 0f, 0f, 1f)
            Matrix.scaleM(out, 0, picture.width.toFloat() * if (mirrored) -1 else 1, picture.height.toFloat(), 1f)
        }
    }
}
