package io.github.kyleraykbs.kubecord

import android.media.MediaCodecInfo.CodecProfileLevel
import android.opengl.Matrix
import android.util.Range
import kotlin.math.roundToInt
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The parts of a call's video that need no camera, screen or codec. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], application = android.app.Application::class)
class CallVideoTest {
    @Test
    fun theCameraStaysUprightHoweverThePhoneIsHeld() {
        assertEquals(listOf(0, 90, 180, 270), listOf(0, 90, 180, 270).map { cameraTurn(false, it) })
        // It looks the other way, so the phone turns the other way for it.
        assertEquals(listOf(0, 270, 180, 90), listOf(0, 90, 180, 270).map { cameraTurn(true, it) })
    }

    @Test
    fun aPhoneIsTurnedOnlyWhenItClearlyIs() {
        assertEquals(0, quarter(50, 0))
        assertEquals(90, quarter(60, 0))
        assertEquals(90, quarter(40, 90))
        assertEquals(0, quarter(30, 90))
        assertEquals(0, quarter(350, 0))
        assertEquals(270, quarter(300, 0))
        // Flat on a table: as it was.
        assertEquals(180, quarter(-1, 180))
    }

    @Test
    fun aPictureIsPlacedMirroredThenTurned() {
        /** Where a corner of the arriving picture goes. */
        fun corner(x: Float, y: Float, turn: Int, mirrored: Boolean, size: Extent): Pair<Int, Int> {
            val place = FloatArray(16)
            Projector.placing(place, Extent(720, 1280), turn, mirrored, size)
            val out = FloatArray(4)
            Matrix.multiplyMV(out, 0, place, 0, floatArrayOf(x, y, 0f, 1f), 0)
            return out[0].roundToInt() to out[1].roundToInt()
        }
        val upright = Extent(720, 1280)
        val wide = Extent(1280, 720)
        assertEquals(-1 to 1, corner(-1f, 1f, 0, false, upright))
        assertEquals(1 to 1, corner(-1f, 1f, 0, true, upright))
        // The top left goes to the top right, clockwise.
        assertEquals(1 to 1, corner(-1f, 1f, 90, false, wide))
        assertEquals(-1 to -1, corner(-1f, 1f, 270, false, wide))
        assertEquals(1 to -1, corner(-1f, 1f, 180, false, upright))
    }

    @Test
    fun aScreenFitsTheQualityInItsOwnShape() {
        val bounds = Extent(1280, 720)
        assertEquals(Extent(576, 1280), Extent(1080, 2400).within(bounds))
        assertEquals(Extent(1280, 576), Extent(2400, 1080).within(bounds))
        assertEquals("never enlarged", Extent(640, 360), Extent(640, 361).within(bounds))
    }

    @Test
    fun theCameraIsAskedForWhatItHas() {
        val sizes = listOf(Extent(4000, 3000), Extent(1920, 1080), Extent(1280, 960), Extent(1280, 720), Extent(640, 480))
        assertEquals(Extent(1280, 720), cameraSize(sizes, Extent(1280, 720)))
        assertEquals("in its shape before a smaller one that is not", Extent(1280, 720), cameraSize(sizes, Extent(960, 540)))
        assertEquals(Extent(640, 480), cameraSize(listOf(Extent(640, 480)), Extent(1280, 720)))
        val rates = listOf(Range(15, 30), Range(30, 30), Range(60, 60))
        assertEquals(Range(30, 30), cameraRates(rates, 30))
        assertEquals(Range(60, 60), cameraRates(rates, 60))
        assertEquals("the most there is", Range(30, 30), cameraRates(rates.take(2), 60))
    }

    @Test
    fun theLevelCarriesThePicture() {
        assertEquals(CodecProfileLevel.AVCLevel3, h264Level(Extent(640, 360), 30))
        assertEquals(CodecProfileLevel.AVCLevel31, h264Level(Extent(1280, 720), 30))
        assertEquals(CodecProfileLevel.AVCLevel32, h264Level(Extent(720, 1280), 60))
        assertEquals(CodecProfileLevel.AVCLevel4, h264Level(Extent(1920, 1080), 30))
        assertEquals(CodecProfileLevel.AVCLevel42, h264Level(Extent(1920, 1080), 60))
    }

    @Test
    fun aKeyframeWithoutItsHeaderIsNoticed() {
        fun frame(vararg units: Int) = units.flatMap { listOf(0, 0, 0, 1, it, 0x42, 0) }.map(Int::toByte).toByteArray()
        assertTrue(startsWithHeader(frame(0x67, 0x68, 0x65)))
        assertTrue(startsWithHeader(frame(0x09, 0x67, 0x68, 0x65)))
        assertFalse(startsWithHeader(frame(0x65)))
        assertFalse(startsWithHeader(frame(0x09, 0x65)))
    }

    @Test
    fun tilesFillTheSpaceTheyHave() {
        assertEquals(1, columnsFor(1, 400f, 700f))
        assertEquals(1, columnsFor(2, 400f, 700f))
        assertEquals(2, columnsFor(4, 400f, 700f))
        // On its side: next to each other.
        assertEquals(2, columnsFor(2, 700f, 300f))
        assertEquals(3, columnsFor(6, 700f, 300f))
    }
}
