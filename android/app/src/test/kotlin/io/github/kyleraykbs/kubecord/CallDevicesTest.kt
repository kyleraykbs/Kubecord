package io.github.kyleraykbs.kubecord

import android.media.AudioDeviceInfo as Info
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** What the pickers list, and where the sound then goes. */
class CallDevicesTest {
    private val phone = listOf(
        Port(1, Info.TYPE_BUILTIN_EARPIECE, "Pixel", false),
        Port(2, Info.TYPE_BUILTIN_SPEAKER, "Pixel", false),
        Port(3, Info.TYPE_TELEPHONY, "Pixel", false),
        Port(4, Info.TYPE_BUILTIN_MIC, "Pixel", true),
        Port(5, Info.TYPE_BUILTIN_MIC, "Pixel", true),
        Port(6, Info.TYPE_TELEPHONY, "Pixel", true),
    )
    private val buds = listOf(
        Port(10, Info.TYPE_BLUETOOTH_A2DP, "Buds", false),
        Port(11, Info.TYPE_BLUETOOTH_SCO, "Buds", false),
        Port(12, Info.TYPE_BLUETOOTH_SCO, "Buds", true),
    )

    private fun route(ports: List<Port>, input: String? = null, output: String? = null) = CallDevices.route(
        CallDevices.input(CallDevices.inputs(ports), input), CallDevices.output(CallDevices.outputs(ports), output),
    )

    @Test
    fun theListsNameEachThingOnce() {
        val all = phone + buds
        assertEquals(listOf("Phone", "Buds"), CallDevices.inputs(all).map { it.name })
        assertEquals(listOf("Speaker", "Earpiece", "Buds"), CallDevices.outputs(all).map { it.name })
    }

    @Test
    fun theBarePhoneUsesItsSpeaker() {
        val route = route(phone)
        assertEquals(4, route.record?.id)
        assertEquals(2, route.play?.id)
        assertEquals(2, route.call?.id)
        assertFalse(route.media)
    }

    @Test
    fun aHeadsetPlaysWellWithThePhonesMicrophone() {
        for (output in listOf(null, "Bluetooth:Buds")) {
            val route = route(phone + buds, output = output)
            assertEquals(4, route.record?.id)
            assertEquals(10, route.play?.id)
            assertNull("the headset must not go into call mode", route.call)
            assertTrue(route.media)
        }
    }

    @Test
    fun onlyItsOwnMicrophonePutsAHeadsetInCallMode() {
        val both = route(phone + buds, "Bluetooth:Buds")
        assertEquals(Info.TYPE_BLUETOOTH_SCO, both.call?.type)
        assertEquals(12, both.record?.id)
        assertEquals(11, both.play?.id)
        val speaker = route(phone + buds, "Bluetooth:Buds", "Speaker")
        assertEquals(Info.TYPE_BLUETOOTH_SCO, speaker.call?.type)
        assertEquals(2, speaker.play?.id)
    }

    @Test
    fun aChosenDeviceThatGoesGivesWayToDefaultAndComesBack() {
        assertEquals(2, route(phone, "Bluetooth:Buds", "Bluetooth:Buds").play?.id)
        assertEquals(12, route(phone + buds, "Bluetooth:Buds").record?.id)
        val wired = phone + Port(20, Info.TYPE_WIRED_HEADSET, "h", true) + Port(21, Info.TYPE_WIRED_HEADSET, "h", false)
        assertEquals(20, route(wired).record?.id)
        assertEquals(21, route(wired).play?.id)
        assertEquals(1, route(wired, "Phone", "Earpiece").play?.id)
    }
}
