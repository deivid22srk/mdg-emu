# 03 — Schema do perfil de controles v2

JSON persistido em prefs (`SettingsRepository`), usado também no
import/export SAF. `version` ausente = v1 (migrar).

```json
{
  "version": 2,
  "id": "uuid",
  "name": "Meu perfil",
  "mode": "GAMEPAD|KEYBOARD|KEYBOARD_AS_GAMEPAD|TOUCH_MOUSE",
  "cursorSpeed": 1.0,
  "elements": [
    {
      "id": "uuid",
      "type": "button|dpad|stick|range_button|trackpad|trigger",
      "shape": "circle|round_rect|square|rect",
      "x": 0.12, "y": 0.80,
      "scale": 1.0,
      "opacity": 0.8,
      "label": "A",
      "icon": null,
      "toggle": false,
      "holdMs": 0,
      "haptic": true,
      "visible": true,
      "bindings": [
        {"target": "keyboard|mouse|gamepad", "code": 42, "label": "SPACE"}
      ],
      "options": {
        "dpad8": false,
        "deadzone": 0.12,
        "saturation": 1.0,
        "curve": 1.0,
        "floating": false,
        "digital": false,
        "digitalThreshold": 0.5,
        "sensitivity": 1.0,
        "tapClick": true,
        "twoFingerRightClick": true,
        "analogLevel": 1.0,
        "axis": 0
      }
    }
  ]
}
```

Regras de validação (import/export): `version ∈ {1,2}`; `x,y ∈ [0,1]`;
`scale ∈ [0.4,4]`; `opacity ∈ [0.1,1]`; `bindings` ≤ 8 por elemento (combo
E-11 exige ≥4 possíveis, o editor permite até 8); tipo/shape/target
desconhecidos degradam (tipo→button, shape→circle, target→keyboard) sem
crash; listas limitadas (100 elementos); tamanho ≤ 256 KiB; nenhum campo de
path/exec.

Códigos: `keyboard` = DIK (catálogo `bindings-catalog.json`); `mouse` =
0..8 conforme catálogo (0=left,1=right,2=middle,3=x1,4=x2,5=wheel↑,6=wheel↓,
7=move,8=raw-move); `gamepad` = IDs `EmuInput` (1..31, BUTTON_COUNT=32 no
Rust — espelho Kotlin estendido até 31 com 24 semânticos do catálogo).

Modelo Kotlin de referência: `data/ControlProfiles.kt`; engine:
`ui/controls/ControlsEngine.kt`; renderer único: `ui/controls/ControlElementsLayer.kt`.
