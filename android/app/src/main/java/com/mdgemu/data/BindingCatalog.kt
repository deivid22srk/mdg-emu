package com.mdgemu.data

/**
 * GERADO por scripts/gen_binding_catalog.py a partir de
 * `crates/emu-input/bindings-catalog.json` — NÃO EDITAR À MÃO.
 * Regenerar: `python3 scripts/gen_binding_catalog.py`.
 *
 * Fonte única do catálogo de bindings espelhada com o Rust (E-18): o
 * teste `BindingCatalogParityTest` lê o MESMO JSON e falha se este
 * arquivo divergir.
 */

/** Tecla de teclado: DIK + VK + scancode set 1 (+ bit de extensão). */
data class KbKey(val dik: Int, val vk: Int, val scan: Int, val ext: Boolean, val label: String)

/** Ligação de mouse: botão (nativeMouseButton), roda (nativeMouseWheel) ou movimento. */
data class MouseB(val code: Int, val kind: String, val label: String)

/** Ligação de gamepad: ID do [com.mdgemu.EmuInput] (botão) — as direções de polegar/D-pad saem por eixo. */
data class PadB(val code: Int, val kind: String, val label: String)

object BindingCatalog {
    val KEYBOARD: List<KbKey> = listOf(
        KbKey(1, 27, 1, false, "ESC"),
        KbKey(2, 49, 2, false, "1"),
        KbKey(3, 50, 3, false, "2"),
        KbKey(4, 51, 4, false, "3"),
        KbKey(5, 52, 5, false, "4"),
        KbKey(6, 53, 6, false, "5"),
        KbKey(7, 54, 7, false, "6"),
        KbKey(8, 55, 8, false, "7"),
        KbKey(9, 56, 9, false, "8"),
        KbKey(10, 57, 10, false, "9"),
        KbKey(11, 48, 11, false, "0"),
        KbKey(12, 189, 12, false, "-"),
        KbKey(13, 187, 13, false, "="),
        KbKey(14, 8, 14, false, "BACKSPACE"),
        KbKey(15, 9, 15, false, "TAB"),
        KbKey(16, 81, 16, false, "Q"),
        KbKey(17, 87, 17, false, "W"),
        KbKey(18, 69, 18, false, "E"),
        KbKey(19, 82, 19, false, "R"),
        KbKey(20, 84, 20, false, "T"),
        KbKey(21, 89, 21, false, "Y"),
        KbKey(22, 85, 22, false, "U"),
        KbKey(23, 73, 23, false, "I"),
        KbKey(24, 79, 24, false, "O"),
        KbKey(25, 80, 25, false, "P"),
        KbKey(26, 219, 26, false, "["),
        KbKey(27, 221, 27, false, "]"),
        KbKey(28, 13, 28, false, "ENTER"),
        KbKey(29, 162, 29, false, "LCTRL"),
        KbKey(30, 65, 30, false, "A"),
        KbKey(31, 83, 31, false, "S"),
        KbKey(32, 68, 32, false, "D"),
        KbKey(33, 70, 33, false, "F"),
        KbKey(34, 71, 34, false, "G"),
        KbKey(35, 72, 35, false, "H"),
        KbKey(36, 74, 36, false, "J"),
        KbKey(37, 75, 37, false, "K"),
        KbKey(38, 76, 38, false, "L"),
        KbKey(39, 186, 39, false, ";"),
        KbKey(40, 222, 40, false, "'"),
        KbKey(41, 192, 41, false, "`"),
        KbKey(42, 160, 42, false, "LSHIFT"),
        KbKey(43, 220, 43, false, "\\"),
        KbKey(44, 90, 44, false, "Z"),
        KbKey(45, 88, 45, false, "X"),
        KbKey(46, 67, 46, false, "C"),
        KbKey(47, 86, 47, false, "V"),
        KbKey(48, 66, 48, false, "B"),
        KbKey(49, 78, 49, false, "N"),
        KbKey(50, 77, 50, false, "M"),
        KbKey(51, 188, 51, false, ","),
        KbKey(52, 190, 52, false, "."),
        KbKey(53, 191, 53, false, "/"),
        KbKey(54, 161, 54, false, "RSHIFT"),
        KbKey(55, 106, 55, false, "NUM*"),
        KbKey(56, 164, 56, false, "LALT"),
        KbKey(57, 32, 57, false, "SPACE"),
        KbKey(58, 20, 58, false, "CAPSLOCK"),
        KbKey(59, 112, 59, false, "F1"),
        KbKey(60, 113, 60, false, "F2"),
        KbKey(61, 114, 61, false, "F3"),
        KbKey(62, 115, 62, false, "F4"),
        KbKey(63, 116, 63, false, "F5"),
        KbKey(64, 117, 64, false, "F6"),
        KbKey(65, 118, 65, false, "F7"),
        KbKey(66, 119, 66, false, "F8"),
        KbKey(67, 120, 67, false, "F9"),
        KbKey(68, 121, 68, false, "F10"),
        KbKey(69, 144, 69, false, "NUMLOCK"),
        KbKey(70, 145, 70, false, "SCROLL"),
        KbKey(71, 103, 71, false, "NUM7"),
        KbKey(72, 38, 72, false, "NUM8"),
        KbKey(73, 105, 73, false, "NUM9"),
        KbKey(74, 109, 74, false, "NUM-"),
        KbKey(75, 37, 75, false, "NUM4"),
        KbKey(76, 101, 76, false, "NUM5"),
        KbKey(77, 39, 77, false, "NUM6"),
        KbKey(78, 107, 78, false, "NUM+"),
        KbKey(79, 97, 79, false, "NUM1"),
        KbKey(80, 40, 80, false, "NUM2"),
        KbKey(81, 99, 81, false, "NUM3"),
        KbKey(82, 96, 82, false, "NUM0"),
        KbKey(83, 110, 83, false, "NUM."),
        KbKey(86, 226, 86, false, "OEM_102"),
        KbKey(87, 122, 87, false, "F11"),
        KbKey(88, 123, 88, false, "F12"),
        KbKey(156, 13, 28, true, "NUMENTER"),
        KbKey(157, 163, 29, true, "RCTRL"),
        KbKey(174, 174, 174, false, "VOL-"),
        KbKey(176, 175, 176, false, "VOL+"),
        KbKey(179, 188, 179, false, "NUM,"),
        KbKey(181, 111, 53, true, "NUM/"),
        KbKey(183, 44, 55, true, "PRTSCN"),
        KbKey(184, 165, 56, true, "RALT"),
        KbKey(197, 19, 197, false, "PAUSE"),
        KbKey(199, 36, 71, true, "HOME"),
        KbKey(200, 38, 72, true, "UP"),
        KbKey(201, 33, 73, true, "PGUP"),
        KbKey(203, 37, 75, true, "LEFT"),
        KbKey(205, 39, 77, true, "RIGHT"),
        KbKey(207, 35, 79, true, "END"),
        KbKey(208, 40, 80, true, "DOWN"),
        KbKey(209, 34, 81, true, "PGDN"),
        KbKey(210, 45, 82, true, "INSERT"),
        KbKey(211, 46, 83, true, "DELETE"),
        KbKey(219, 91, 219, true, "LWIN"),
        KbKey(220, 92, 220, true, "RWIN"),
        KbKey(221, 93, 221, true, "APPS"),
    )

    val MOUSE: List<MouseB> = listOf(
        MouseB(0, "button", "MOUSE_L"),
        MouseB(1, "button", "MOUSE_R"),
        MouseB(2, "button", "MOUSE_M"),
        MouseB(3, "button", "MOUSE_X1"),
        MouseB(4, "button", "MOUSE_X2"),
        MouseB(5, "wheel", "WHEEL_UP"),
        MouseB(6, "wheel", "WHEEL_DOWN"),
        MouseB(7, "move", "MOVE_UP"),
        MouseB(8, "move", "MOVE_DOWN"),
        MouseB(9, "move", "MOVE_LEFT"),
        MouseB(10, "move", "MOVE_RIGHT"),
    )

    val GAMEPAD_BUTTONS: List<PadB> = listOf(
        PadB(1, "axis", "DPAD_UP"),
        PadB(2, "axis", "DPAD_DOWN"),
        PadB(3, "axis", "DPAD_LEFT"),
        PadB(4, "axis", "DPAD_RIGHT"),
        PadB(5, "button", "A"),
        PadB(6, "button", "B"),
        PadB(7, "button", "X"),
        PadB(8, "button", "Y"),
        PadB(9, "button", "START"),
        PadB(10, "button", "BACK"),
        PadB(17, "button", "GUIDE"),
        PadB(11, "button", "LB"),
        PadB(12, "button", "RB"),
        PadB(15, "button", "LT"),
        PadB(16, "button", "RT"),
        PadB(13, "button", "L3"),
        PadB(14, "button", "R3"),
    )

    /** Categorias do seletor de binding (E-17). */
    val KEYBOARD_BY_DIK: Map<Int, KbKey> = KEYBOARD.associateBy { it.dik }
    val MOUSE_BY_CODE: Map<Int, MouseB> = MOUSE.associateBy { it.code }
    val GAMEPAD_BY_CODE: Map<Int, PadB> = GAMEPAD_BUTTONS.associateBy { it.code }

    fun keyboardLabel(dik: Int): String? = KEYBOARD_BY_DIK[dik]?.label
    fun mouseLabel(code: Int): String? = MOUSE_BY_CODE[code]?.label
    fun gamepadLabel(code: Int): String? = GAMEPAD_BY_CODE[code]?.label
}
