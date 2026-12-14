package com.mdgemu

import android.view.InputDevice

/**
 * Detecção de gamepads físicos conectados (para a UI, não para o guest).
 *
 * O escaneamento é síncrono e barato ([InputDevice.getDeviceIds]); quem
 * precisa reagir a conectar/desconectar observa
 * [AppViewModel.connectedGamepads], que o [MainActivity] atualiza via
 * `InputManager.InputDeviceListener` — sem polling e sem piscar: o fluxo
 * só muda quando um dispositivo entra ou sai de verdade.
 *
 * A lista carrega o id do dispositivo, não só o nome: dois controles
 * iguais têm o mesmo nome, e dedupar por nome (como o [scan] antigo
 * fazia) escondia o segundo controle — a seleção do controle ativo e a
 * contagem de "dois controles" precisam do id.
 */
object PhysicalGamepad {

    /** Um controle físico: [id] é o `InputDevice.getId()` (único por conexão). */
    data class Info(val id: Int, val name: String)

    /** Controles conectados no momento, na ordem do sistema. */
    fun scanDevices(): List<Info> = runCatching {
        InputDevice.getDeviceIds().toList().mapNotNull { id ->
            val device = InputDevice.getDevice(id) ?: return@mapNotNull null
            val sources = device.sources
            val hasGamepad =
                (sources and InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD ||
                    (sources and InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK
            if (hasGamepad) Info(id, device.name) else null
        }
    }.getOrDefault(emptyList())

    /** Nomes dos gamepads/joysticks conectados no momento (sem duplicar). */
    fun scan(): List<String> = scanDevices().map { it.name }.distinct()

    /** `true` quando há pelo menos um gamepad físico conectado. */
    fun isConnected(): Boolean = scanDevices().isNotEmpty()
}
