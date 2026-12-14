package com.mdgemu.data

import android.view.KeyEvent
import android.view.MotionEvent
import com.mdgemu.EmuInput
import org.json.JSONObject

/**
 * Mapeamento do controle físico para as ações do guest (modelo Winlator:
 * configuração separada do overlay virtual, por botão e por eixo).
 *
 * - [buttons]: ação do guest ([EmuInput], ex. [EmuInput.BUTTON_A]) →
 *   tecla Android ([KeyEvent], ex. `KEYCODE_BUTTON_A`). Um botão físico só
 *   vincula a uma ação ([withButton] tira o mesmo keyCode de outra ação).
 * - [sticks]: analógico do guest ([EmuInput.STICK_LEFT]/[EmuInput.STICK_RIGHT])
 *   → par de eixos Android ([MotionEvent], ex. `AXIS_X`/`AXIS_Y`). Cada eixo
 *   do par é vinculado separadamente ([withStickAxis]).
 *
 * O padrão é o mapeamento de hoje ([GamepadInput.controlFor] + os eixos
 * fixos do `MainActivity`): nada muda para quem nunca abriu a tela de
 * controle físico. Os gatilhos analógicos (`AXIS_LTRIGGER`/`AXIS_RTRIGGER`
 * → ombros) continuam fixos, fora deste mapa — não há ação de guest para
 * "gatilho" separada de ombro.
 *
 * Persistido como JSON em DataStore (ver `SettingsRepository`):
 * `{"btn":{"5":96,...},"ax":{"0":[0,1],"1":[11,14]}}`. A decodificação
 * descarta entradas inválidas e volta ao padrão por seção quando não sobra
 * nada válido — um valor corrompido nunca deixa o usuário sem entrada.
 */
data class PhysicalGamepadMapping(
    val buttons: Map<Int, Int>,
    val sticks: Map<Int, Pair<Int, Int>>,
) {
    /** Ação do guest para [keyCode], ou `null` quando não vinculada. */
    fun controlFor(keyCode: Int): Int? =
        buttons.entries.firstOrNull { it.value == keyCode }?.key

    /** Tecla vinculada a [control], ou `null` quando não vinculada. */
    fun keyCodeFor(control: Int): Int? = buttons[control]

    /** Par de eixos do analógico [stick] (padrão quando não mapeado). */
    fun stickAxes(stick: Int): Pair<Int, Int> =
        sticks[stick] ?: defaultStickAxes(stick)

    /** Vincula [keyCode] a [control], removendo-o de qualquer outra ação. */
    fun withButton(control: Int, keyCode: Int): PhysicalGamepadMapping =
        copy(buttons = buttons.filterValues { it != keyCode } + (control to keyCode))

    /** Vincula o eixo [axis] ao [axisIndex] (0 = X, 1 = Y) do analógico [stick]. */
    fun withStickAxis(stick: Int, axisIndex: Int, axis: Int): PhysicalGamepadMapping {
        val (x, y) = stickAxes(stick)
        val next = if (axisIndex == 0) axis to y else x to axis
        return copy(sticks = sticks + (stick to next))
    }

    val isDefault: Boolean get() = this == default()

    companion object {
        /** Ações vinculáveis, na ordem em que a tela as lista. */
        val MAPPABLE_BUTTONS: List<Int> = listOf(
            EmuInput.DPAD_UP,
            EmuInput.DPAD_DOWN,
            EmuInput.DPAD_LEFT,
            EmuInput.DPAD_RIGHT,
            EmuInput.BUTTON_A,
            EmuInput.BUTTON_B,
            EmuInput.BUTTON_X,
            EmuInput.BUTTON_Y,
            EmuInput.SHOULDER_L,
            EmuInput.SHOULDER_R,
            EmuInput.START,
            EmuInput.SELECT,
        )

        /** Eixos vinculáveis: (analógico, índice) — 0 = X, 1 = Y. */
        val MAPPABLE_STICK_AXES: List<Pair<Int, Int>> = listOf(
            EmuInput.STICK_LEFT to 0,
            EmuInput.STICK_LEFT to 1,
            EmuInput.STICK_RIGHT to 0,
            EmuInput.STICK_RIGHT to 1,
        )

        /** Eixos dos analógicos no padrão de hoje (MainActivity). */
        fun defaultStickAxes(stick: Int): Pair<Int, Int> = when (stick) {
            EmuInput.STICK_LEFT -> MotionEvent.AXIS_X to MotionEvent.AXIS_Y
            EmuInput.STICK_RIGHT -> MotionEvent.AXIS_Z to MotionEvent.AXIS_RZ
            else -> MotionEvent.AXIS_X to MotionEvent.AXIS_Y
        }

        /** O mapeamento de hoje: a tabela do [GamepadInput.controlFor]. */
        fun default(): PhysicalGamepadMapping = PhysicalGamepadMapping(
            buttons = mapOf(
                EmuInput.DPAD_UP to KeyEvent.KEYCODE_DPAD_UP,
                EmuInput.DPAD_DOWN to KeyEvent.KEYCODE_DPAD_DOWN,
                EmuInput.DPAD_LEFT to KeyEvent.KEYCODE_DPAD_LEFT,
                EmuInput.DPAD_RIGHT to KeyEvent.KEYCODE_DPAD_RIGHT,
                EmuInput.BUTTON_A to KeyEvent.KEYCODE_BUTTON_A,
                EmuInput.BUTTON_B to KeyEvent.KEYCODE_BUTTON_B,
                EmuInput.BUTTON_X to KeyEvent.KEYCODE_BUTTON_X,
                EmuInput.BUTTON_Y to KeyEvent.KEYCODE_BUTTON_Y,
                EmuInput.START to KeyEvent.KEYCODE_BUTTON_START,
                EmuInput.SELECT to KeyEvent.KEYCODE_BUTTON_SELECT,
                EmuInput.SHOULDER_L to KeyEvent.KEYCODE_BUTTON_L1,
                EmuInput.SHOULDER_R to KeyEvent.KEYCODE_BUTTON_R1,
            ),
            sticks = mapOf(
                EmuInput.STICK_LEFT to defaultStickAxes(EmuInput.STICK_LEFT),
                EmuInput.STICK_RIGHT to defaultStickAxes(EmuInput.STICK_RIGHT),
            ),
        )
    }
}

/** Serialização (org.json, mesmo estilo de [encodeGamepadLayout]). */
fun encodePhysicalGamepadMapping(mapping: PhysicalGamepadMapping): String =
    JSONObject().apply {
        put("btn", JSONObject().apply {
            mapping.buttons.forEach { (control, keyCode) ->
                put(control.toString(), keyCode)
            }
        })
        put("ax", JSONObject().apply {
            mapping.sticks.forEach { (stick, axes) ->
                put(stick.toString(), org.json.JSONArray().apply {
                    put(axes.first)
                    put(axes.second)
                })
            }
        })
    }.toString()

fun decodePhysicalGamepadMapping(raw: String?): PhysicalGamepadMapping {
    if (raw.isNullOrBlank()) return PhysicalGamepadMapping.default()
    return runCatching {
        val root = JSONObject(raw)
        val buttons = buildMap {
            val obj = root.optJSONObject("btn") ?: return@buildMap
            val usedKeyCodes = mutableSetOf<Int>()
            val keys = obj.keys()
            while (keys.hasNext()) {
                val key = keys.next()
                val control = key.toIntOrNull() ?: continue
                if (control !in PhysicalGamepadMapping.MAPPABLE_BUTTONS) continue
                val keyCode = obj.optInt(key, -1)
                if (keyCode <= 0 || !usedKeyCodes.add(keyCode)) continue
                putIfAbsent(control, keyCode)
            }
        }
        val sticks = buildMap {
            val obj = root.optJSONObject("ax") ?: return@buildMap
            val keys = obj.keys()
            while (keys.hasNext()) {
                val key = keys.next()
                val stick = key.toIntOrNull() ?: continue
                if (stick != EmuInput.STICK_LEFT && stick != EmuInput.STICK_RIGHT) continue
                val pair = obj.optJSONArray(key) ?: continue
                val x = pair.optInt(0, -1)
                val y = pair.optInt(1, -1)
                if (x < 0 || y < 0) continue
                put(stick, x to y)
            }
        }
        val defaults = PhysicalGamepadMapping.default()
        PhysicalGamepadMapping(
            buttons = buttons.ifEmpty { defaults.buttons },
            sticks = sticks.ifEmpty { defaults.sticks },
        )
    }.getOrDefault(PhysicalGamepadMapping.default())
}
