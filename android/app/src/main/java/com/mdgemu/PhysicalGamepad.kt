package com.mdgemu

import android.view.InputDevice

/**
 * Detecção de gamepads físicos conectados (para a UI, não para o guest).
 *
 * O escaneamento é síncrono e barato ([InputDevice.getDeviceIds]); quem
 * precisa reagir a conectar/desconectar observa
 * [AppViewModel.connectedGamepadNames], que o [MainActivity] atualiza via
 * `InputManager.InputDeviceListener` — sem polling e sem piscar: o fluxo
 * só muda quando um dispositivo entra ou sai de verdade.
 */
object PhysicalGamepad {

    /** Nomes dos gamepads/joysticks conectados no momento (sem duplicar). */
    fun scan(): List<String> = runCatching {
        InputDevice.getDeviceIds().toList().mapNotNull { id ->
            val device = InputDevice.getDevice(id) ?: return@mapNotNull null
            val sources = device.sources
            val hasGamepad =
                (sources and InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD ||
                    (sources and InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK
            if (hasGamepad) device.name else null
        }.distinct()
    }.getOrDefault(emptyList())

    /** `true` quando há pelo menos um gamepad físico conectado. */
    fun isConnected(): Boolean = scan().isNotEmpty()
}
