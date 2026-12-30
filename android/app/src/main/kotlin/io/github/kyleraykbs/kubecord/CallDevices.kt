package io.github.kyleraykbs.kubecord

import android.media.AudioDeviceInfo as Info

/** One of Android's audio devices, as far as choosing needs it. */
data class Port(val id: Int, val type: Int, val name: String, val input: Boolean)

enum class SoundKind { Phone, Speaker, Earpiece, Headset, Usb, Bluetooth, Other }

/**
 * A microphone or an output to choose. A Bluetooth headset is one of these
 * and several [ports]: music quality, and call mode.
 */
data class SoundDevice(val key: String, val name: String, val kind: SoundKind, val ports: List<Port>)

/** Where a call's sound goes. */
data class SoundRoute(
    val record: Port?,
    val play: Port?,
    /** The device Android itself should treat as the call's, if any. */
    val call: Port?,
    /** Played like music, not like a call: Bluetooth in its good quality. */
    val media: Boolean,
)

/**
 * Which devices there are and what a choice means. No Android calls, so it is
 * tested without a phone.
 *
 * A Bluetooth headset is only put into call mode (telephone quality, both
 * ways) when its own microphone is chosen; "Default" never does.
 */
object CallDevices {
    private fun kind(port: Port) = when (port.type) {
        Info.TYPE_BUILTIN_MIC -> SoundKind.Phone
        Info.TYPE_BUILTIN_SPEAKER -> SoundKind.Speaker
        Info.TYPE_BUILTIN_EARPIECE -> SoundKind.Earpiece
        Info.TYPE_WIRED_HEADSET, Info.TYPE_WIRED_HEADPHONES, Info.TYPE_LINE_ANALOG -> SoundKind.Headset
        Info.TYPE_USB_HEADSET, Info.TYPE_USB_DEVICE, Info.TYPE_USB_ACCESSORY -> SoundKind.Usb
        Info.TYPE_BLUETOOTH_A2DP, Info.TYPE_BLUETOOTH_SCO, Info.TYPE_BLE_HEADSET, Info.TYPE_BLE_SPEAKER,
        Info.TYPE_HEARING_AID -> SoundKind.Bluetooth
        Info.TYPE_HDMI, Info.TYPE_DOCK -> SoundKind.Other
        // Telephone lines, other programs' sound, and so on: no one's choice.
        else -> null
    }

    private fun devices(ports: List<Port>): List<SoundDevice> =
        ports.mapNotNull { port -> kind(port)?.let { it to port } }
            .groupBy { (kind, port) ->
                when (kind) {
                    SoundKind.Usb, SoundKind.Bluetooth, SoundKind.Other -> "$kind:${port.name}"
                    else -> "$kind"
                }
            }
            .map { (key, group) ->
                val kind = group[0].first
                val name = when (kind) {
                    SoundKind.Phone -> "Phone"
                    SoundKind.Speaker -> "Speaker"
                    SoundKind.Earpiece -> "Earpiece"
                    SoundKind.Headset -> "Headset"
                    else -> group[0].second.name.ifBlank { kind.name }
                }
                SoundDevice(key, name, kind, group.map { it.second })
            }
            .sortedBy { it.kind }

    fun inputs(ports: List<Port>) = devices(ports.filter { it.input })
    fun outputs(ports: List<Port>) = devices(ports.filter { !it.input })

    /** The chosen device, or what "Default" is now (also when the chosen one is gone). */
    fun input(devices: List<SoundDevice>, chosen: String?): SoundDevice? =
        devices.find { it.key == chosen }
            ?: devices.find { it.kind == SoundKind.Headset } ?: devices.find { it.kind == SoundKind.Usb }
            ?: devices.find { it.kind == SoundKind.Phone }

    fun output(devices: List<SoundDevice>, chosen: String?): SoundDevice? =
        devices.find { it.key == chosen }
            ?: listOf(SoundKind.Bluetooth, SoundKind.Usb, SoundKind.Headset, SoundKind.Speaker, SoundKind.Earpiece)
                .firstNotNullOfOrNull { kind -> devices.find { it.kind == kind } }

    private val callMode = listOf(Info.TYPE_BLE_HEADSET, Info.TYPE_BLUETOOTH_SCO, Info.TYPE_HEARING_AID)
    private val goodQuality = listOf(Info.TYPE_BLE_HEADSET, Info.TYPE_BLUETOOTH_A2DP, Info.TYPE_BLE_SPEAKER, Info.TYPE_HEARING_AID)

    private fun SoundDevice.port(types: List<Int>) = types.firstNotNullOfOrNull { type -> ports.find { it.type == type } }

    fun route(input: SoundDevice?, output: SoundDevice?): SoundRoute {
        val record = input?.ports?.firstOrNull()
        if (input?.kind == SoundKind.Bluetooth) {
            val headset = input.port(callMode) ?: record
            val play = if (output?.kind == SoundKind.Bluetooth) output.port(callMode) ?: output.ports.first() else output?.ports?.firstOrNull()
            return SoundRoute(headset, play, headset, false)
        }
        if (output?.kind == SoundKind.Bluetooth) {
            output.port(goodQuality)?.let { return SoundRoute(record, it, null, true) }
        }
        val play = output?.ports?.firstOrNull()
        return SoundRoute(record, play, play, false)
    }
}
