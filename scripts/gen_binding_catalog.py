#!/usr/bin/env python3
"""Fase 2 da missão do editor de controles: catálogo canônico de bindings.

Gera, a partir das tabelas AQUI (única verdade do script):
  1. crates/emu-input/bindings-catalog.json  — fonte única (E-14/E-18)
  2. crates/emu-input/src/dik_tables.rs      — tabela DIK↔VK↔set1 do Rust
  3. android/.../data/BindingCatalog.kt      — espelho Kotlin gerado

e aplica patches em crates/emu-input/src/lib.rs trocando os corpos de
`dik_to_vk`/`dik_set1_scancode` por lookup na tabela gerada (as 72
entradas existentes são preservadas VERBATIM — os testes de keystate e
os probes dependem delas).

Régua E-14: ≥ 94 teclas (Winlator Binding.java:11 @ dce5d3f, contagem do
Analista). E-15: ≥ 9 mouse. E-16: ≥ 24 gamepad.
"""
import json
import os
import re

REPO = "/home/z/my-project/mdg-emu"
CATALOG = f"{REPO}/crates/emu-input/bindings-catalog.json"
TABLES = f"{REPO}/crates/emu-input/src/dik_tables.rs"
LIBRS = f"{REPO}/crates/emu-input/src/lib.rs"
KOTLIN = f"{REPO}/android/app/src/main/java/com/mdgemu/data/BindingCatalog.kt"

# (dik, vk, scan, ext, label)
K = [
    # ---- 72 entradas EXISTENTES em lib.rs (preservadas verbatim) ----
    # Letras
    (0x10, 0x51, 0x10, False, "Q"), (0x11, 0x57, 0x11, False, "W"),
    (0x12, 0x45, 0x12, False, "E"), (0x13, 0x52, 0x13, False, "R"),
    (0x14, 0x54, 0x14, False, "T"), (0x15, 0x59, 0x15, False, "Y"),
    (0x16, 0x55, 0x16, False, "U"), (0x17, 0x49, 0x17, False, "I"),
    (0x18, 0x4F, 0x18, False, "O"), (0x19, 0x50, 0x19, False, "P"),
    (0x1E, 0x41, 0x1E, False, "A"), (0x1F, 0x53, 0x1F, False, "S"),
    (0x20, 0x44, 0x20, False, "D"), (0x21, 0x46, 0x21, False, "F"),
    (0x22, 0x47, 0x22, False, "G"), (0x23, 0x48, 0x23, False, "H"),
    (0x24, 0x4A, 0x24, False, "J"), (0x25, 0x4B, 0x25, False, "K"),
    (0x26, 0x4C, 0x26, False, "L"), (0x2C, 0x5A, 0x2C, False, "Z"),
    (0x2D, 0x58, 0x2D, False, "X"), (0x2E, 0x43, 0x2E, False, "C"),
    (0x2F, 0x56, 0x2F, False, "V"), (0x30, 0x42, 0x30, False, "B"),
    (0x31, 0x4E, 0x31, False, "N"), (0x32, 0x4D, 0x32, False, "M"),
    # Números
    (0x02, 0x31, 0x02, False, "1"), (0x03, 0x32, 0x03, False, "2"),
    (0x04, 0x33, 0x04, False, "3"), (0x05, 0x34, 0x05, False, "4"),
    (0x06, 0x35, 0x06, False, "5"), (0x07, 0x36, 0x07, False, "6"),
    (0x08, 0x37, 0x08, False, "7"), (0x09, 0x38, 0x09, False, "8"),
    (0x0A, 0x39, 0x0A, False, "9"), (0x0B, 0x30, 0x0B, False, "0"),
    # Controle de texto
    (0x01, 0x1B, 0x01, False, "ESC"), (0x0E, 0x08, 0x0E, False, "BACKSPACE"),
    (0x0F, 0x09, 0x0F, False, "TAB"), (0x1C, 0x0D, 0x1C, False, "ENTER"),
    (0x39, 0x20, 0x39, False, "SPACE"),
    # Modificadores
    (0x2A, 0xA0, 0x2A, False, "LSHIFT"), (0x36, 0xA1, 0x36, False, "RSHIFT"),
    (0x1D, 0xA2, 0x1D, False, "LCTRL"), (0x9D, 0xA3, 0x1D, True, "RCTRL"),
    (0x38, 0xA4, 0x38, False, "LALT"), (0xB8, 0xA5, 0x38, True, "RALT"),
    # Setas
    (0xC8, 0x26, 0x48, True, "UP"), (0xD0, 0x28, 0x50, True, "DOWN"),
    (0xCB, 0x25, 0x4B, True, "LEFT"), (0xCD, 0x27, 0x4D, True, "RIGHT"),
    # Cluster de edição
    (0xC7, 0x24, 0x47, True, "HOME"), (0xC9, 0x21, 0x49, True, "PGUP"),
    (0xD1, 0x22, 0x51, True, "PGDN"), (0xCF, 0x23, 0x4F, True, "END"),
    (0xD2, 0x2D, 0x52, True, "INSERT"), (0xD3, 0x2E, 0x53, True, "DELETE"),
    # Numpad 8/2/4/6 → VK de navegação (quirk existente, preservado)
    (0x48, 0x26, 0x48, False, "NUM8"), (0x50, 0x28, 0x50, False, "NUM2"),
    (0x4B, 0x25, 0x4B, False, "NUM4"), (0x4D, 0x27, 0x4D, False, "NUM6"),
    # Pontuação
    (0x0C, 0xBD, 0x0C, False, "-"), (0x0D, 0xBB, 0x0D, False, "="),
    (0x33, 0xBC, 0x33, False, ","), (0x34, 0xBE, 0x34, False, "."),
    (0x35, 0xBF, 0x35, False, "/"), (0x27, 0xBA, 0x27, False, ";"),
    (0x28, 0xDE, 0x28, False, "'"), (0x1A, 0xDB, 0x1A, False, "["),
    (0x1B, 0xDD, 0x1B, False, "]"), (0x29, 0xC0, 0x29, False, "`"),
    (0x2B, 0xDC, 0x2B, False, "\\"),
    # ---- 36 entradas NOVAS (dinput.h/winuser.h) ----
    (0x3B, 0x70, 0x3B, False, "F1"), (0x3C, 0x71, 0x3C, False, "F2"),
    (0x3D, 0x72, 0x3D, False, "F3"), (0x3E, 0x73, 0x3E, False, "F4"),
    (0x3F, 0x74, 0x3F, False, "F5"), (0x40, 0x75, 0x40, False, "F6"),
    (0x41, 0x76, 0x41, False, "F7"), (0x42, 0x77, 0x42, False, "F8"),
    (0x43, 0x78, 0x43, False, "F9"), (0x44, 0x79, 0x44, False, "F10"),
    (0x57, 0x7A, 0x57, False, "F11"), (0x58, 0x7B, 0x58, False, "F12"),
    (0x52, 0x60, 0x52, False, "NUM0"), (0x4F, 0x61, 0x4F, False, "NUM1"),
    (0x51, 0x63, 0x51, False, "NUM3"), (0x4C, 0x65, 0x4C, False, "NUM5"),
    (0x47, 0x67, 0x47, False, "NUM7"), (0x49, 0x69, 0x49, False, "NUM9"),
    (0x37, 0x6A, 0x37, False, "NUM*"), (0x4E, 0x6B, 0x4E, False, "NUM+"),
    (0x4A, 0x6D, 0x4A, False, "NUM-"), (0x53, 0x6E, 0x53, False, "NUM."),
    (0xB5, 0x6F, 0x35, True, "NUM/"), (0x9C, 0x0D, 0x1C, True, "NUMENTER"),
    (0x45, 0x90, 0x45, False, "NUMLOCK"), (0x46, 0x91, 0x46, False, "SCROLL"),
    (0x3A, 0x14, 0x3A, False, "CAPSLOCK"),
    (0xDB, 0x5B, 0xDB, True, "LWIN"), (0xDC, 0x5C, 0xDC, True, "RWIN"),
    (0xDD, 0x5D, 0xDD, True, "APPS"),
    (0xB7, 0x2C, 0x37, True, "PRTSCN"), (0xC5, 0x13, 0xC5, False, "PAUSE"),
    (0x56, 0xE2, 0x56, False, "OEM_102"), (0xB3, 0xBC, 0xB3, False, "NUM,"),
    (0xAE, 0xAE, 0xAE, False, "VOL-"), (0xB0, 0xAF, 0xB0, False, "VOL+"),
]

MOUSE = [
    (0, "button", "MOUSE_L"), (1, "button", "MOUSE_R"), (2, "button", "MOUSE_M"),
    (3, "button", "MOUSE_X1"), (4, "button", "MOUSE_X2"),
    (5, "wheel", "WHEEL_UP"), (6, "wheel", "WHEEL_DOWN"),
    (7, "move", "MOVE_UP"), (8, "move", "MOVE_DOWN"),
    (9, "move", "MOVE_LEFT"), (10, "move", "MOVE_RIGHT"),
]

# code = ID do EmuInput (botão) — GUIDE 17 é novo (BUTTON_COUNT=32 no Rust).
# kind=axis: stick + direção (dx,dy) — as 8 direções de polegar do Winlator.
GAMEPAD = [
    (1, "axis", "DPAD_UP", None), (2, "axis", "DPAD_DOWN", None),
    (3, "axis", "DPAD_LEFT", None), (4, "axis", "DPAD_RIGHT", None),
    (5, "button", "A", None), (6, "button", "B", None),
    (7, "button", "X", None), (8, "button", "Y", None),
    (9, "button", "START", None), (10, "button", "BACK", None),
    (17, "button", "GUIDE", None),
    (11, "button", "LB", None), (12, "button", "RB", None),
    (15, "button", "LT", None), (16, "button", "RT", None),
    (13, "button", "L3", None), (14, "button", "R3", None),
]


def gamepad_json():
    out = []
    for code, kind, label, _ in GAMEPAD:
        e = {"code": code, "kind": kind, "label": label}
        if code in (1, 2, 3, 4):
            e["kind"] = "axis"
            e["axis"] = "dpad"
        out.append(e)
    for stick, name in ((0, "L"), (1, "R")):
        for dx, dy, d in ((0, -1, "UP"), (0, 1, "DOWN"), (-1, 0, "LEFT"), (1, 0, "RIGHT")):
            out.append({
                "code": -1, "kind": "thumb", "label": f"THUMB{name}_{d}",
                "stick": stick, "dx": dx, "dy": dy,
            })
    return out


def write_catalog():
    cat = {
        "version": 1,
        "source": "fonte única do catálogo de bindings (E-14/E-18); gerado por scripts/gen_binding_catalog.py — não editar à mão",
        "keyboard": [
            {"dik": d, "vk": v, "scan": s, "ext": e, "label": l}
            for d, v, s, e, l in K
        ],
        "mouse": [{"code": c, "kind": k, "label": l} for c, k, l in MOUSE],
        "gamepad": gamepad_json(),
    }
    with open(CATALOG, "w") as f:
        json.dump(cat, f, indent=1, ensure_ascii=False)
        f.write("\n")
    assert len(cat["keyboard"]) >= 94, len(cat["keyboard"])
    diks = [e["dik"] for e in cat["keyboard"]]
    assert len(set(diks)) == len(diks), "DIKs duplicados"
    # TSV canônico (verificador cruzado sem dependências — E-18): Rust e
    # Kotlin lêm ESTE arquivo nos testes de paridade.
    tsv = f"{REPO}/crates/emu-input/bindings-catalog.tsv"
    with open(tsv, "w") as f:
        for d, v, s, e, l in K:
            f.write(f"key\t{d}\t{v}\t{s}\t{int(e)}\t{l}\n")
        for c, k, l in MOUSE:
            f.write(f"mouse\t{c}\t\t\t\t{l}\t{k}\n")
        for c, k, l, _ in GAMEPAD:
            f.write(f"pad\t{c}\t\t\t\t{l}\t{k}\n")
    print(f"catálogo: {len(cat['keyboard'])} teclas, {len(cat['mouse'])} mouse, {len(cat['gamepad'])} gamepad")


def write_rust_tables():
    rows = ",\n    ".join(
        f"(0x{d:02X}, 0x{v:02X}, 0x{s:02X}, {str(e).lower()}, b\"{l.replace(chr(92), chr(92)*2)}\")"
        for d, v, s, e, l in K
    )
    src = f"""//! GERADO por scripts/gen_binding_catalog.py a partir de
//! `crates/emu-input/bindings-catalog.json` — NÃO EDITAR À MÃO.
//! Regenerar: `python3 scripts/gen_binding_catalog.py`.

/// (dik, vk, scan set1, estendida, rótulo) ordenado por DIK.
pub static DIK_TABLE: [(u8, u8, u8, bool, &[u8]); {len(K)}] = [
    {rows},
];

/// Lookup binário: DIK → (vk, scan, ext). `None` = DIK sem tradução.
pub(crate) fn lookup_dik(dik: u8) -> Option<(u8, u8, bool)> {{
    DIK_TABLE
        .binary_search_by(|probe| probe.0.cmp(&dik))
        .ok()
        .map(|i| (DIK_TABLE[i].1, DIK_TABLE[i].2, DIK_TABLE[i].3))
}}
"""
    with open(TABLES, "w") as f:
        f.write(src)


def patch_librs():
    src = open(LIBRS).read()
    if "mod dik_tables;" in src:
        print("lib.rs já patcheado")
        return
    start = src.index("pub fn dik_to_vk(dik: u8) -> Option<u32> {")
    end_marker = "_ => (dik, false),\n    }\n}"
    end = src.index(end_marker) + len(end_marker)
    new_fns = """pub fn dik_to_vk(dik: u8) -> Option<u32> {
    lookup_dik(dik).map(|(vk, _, _)| vk as u32)
}

/// DIK → (scancode set 1, tecla estendida) para o `lParam` das
/// mensagens de teclado. Vem da tabela gerada (`dik_tables.rs`); DIK
/// fora da tabela devolve (dik, false) — comportamento anterior
/// preservado para o cluster principal.
pub fn dik_set1_scancode(dik: u8) -> (u8, bool) {
    lookup_dik(dik).map_or((dik, false), |(_, scan, ext)| (scan, ext))
}"""
    src = src[:start] + new_fns + src[end:]
    anchor = "/// Tabela DIK↔VK↔scancode gerada" if False else None
    mod_block = (
        "/// Catálogo canônico de bindings (E-14/E-18): tabela DIK↔VK↔set1\n"
        "/// gerada por `scripts/gen_binding_catalog.py` a partir de\n"
        "/// `bindings-catalog.json` (fonte única espelhada no Kotlin). Não\n"
        "/// editar à mão — regenerar.\n"
        "mod dik_tables;\n"
        "use dik_tables::lookup_dik;\n\n"
        "/// DIK (scancode DirectInput) → VK (`winuser.h`)."
    )
    src = src.replace("/// DIK (scancode DirectInput) → VK (`winuser.h`).", mod_block, 1)
    open(LIBRS, "w").write(src)
    print("lib.rs patcheado")


def write_kotlin():
    kb = "\n".join(
        f'        KbKey({d}, {v}, {s}, {str(e).lower()}, "{l.replace(chr(92), chr(92)*2)}"),'
        for d, v, s, e, l in K
    )
    ms = "\n".join(
        f'        MouseB({c}, "{k}", "{l}"),' for c, k, l in MOUSE
    )
    gp = "\n".join(
        f'        PadB({c}, "{k}", "{l}"),'
        for c, k, l in [(g[0], g[1], g[2]) for g in GAMEPAD]
    )
    src = f'''package com.mdgemu.data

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

object BindingCatalog {{
    val KEYBOARD: List<KbKey> = listOf(
{kb}
    )

    val MOUSE: List<MouseB> = listOf(
{ms}
    )

    val GAMEPAD_BUTTONS: List<PadB> = listOf(
{gp}
    )

    /** Categorias do seletor de binding (E-17). */
    val KEYBOARD_BY_DIK: Map<Int, KbKey> = KEYBOARD.associateBy {{ it.dik }}
    val MOUSE_BY_CODE: Map<Int, MouseB> = MOUSE.associateBy {{ it.code }}
    val GAMEPAD_BY_CODE: Map<Int, PadB> = GAMEPAD_BUTTONS.associateBy {{ it.code }}

    fun keyboardLabel(dik: Int): String? = KEYBOARD_BY_DIK[dik]?.label
    fun mouseLabel(code: Int): String? = MOUSE_BY_CODE[code]?.label
    fun gamepadLabel(code: Int): String? = GAMEPAD_BY_CODE[code]?.label
}}
'''
    with open(KOTLIN, "w") as f:
        f.write(src)
    print("BindingCatalog.kt gerado")


def main():
    K.sort(key=lambda e: e[0])  # lookup_dik é busca binária — tabela DEVE ficar ordenada por DIK
    write_catalog()
    write_rust_tables()
    patch_librs()
    write_kotlin()


if __name__ == "__main__":
    main()
