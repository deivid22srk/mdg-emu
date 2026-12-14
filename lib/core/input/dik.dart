/// Scan-codes DirectInput (DIK) — espelho de `data/InputLayouts.kt Dik`.
/// O guest lê o estado de 256 bytes do `emu-input` pelo `GetDeviceState`.
abstract final class Dik {
  static const int escape = 0x01;
  static const int tab = 0x0F;
  static const int returnKey = 0x1C;
  static const int lcontrol = 0x1D;
  static const int lshift = 0x2A;
  static const int rshift = 0x36;
  static const int lalt = 0x38;
  static const int space = 0x39;
  static const int capital = 0x3A;
  static const int backspace = 0x0E;
  static const int delete = 0xD3;
  static const int insert = 0xD2;
  static const int home = 0xC7;
  static const int end = 0xCF;
  static const int pgup = 0xC9;
  static const int pgdn = 0xD1;
  static const int up = 0xC8;
  static const int down = 0xD0;
  static const int left = 0xCB;
  static const int right = 0xCD;
  static const int w = 0x11;
  static const int a = 0x1E;
  static const int s = 0x1F;
  static const int d = 0x20;
  static const int q = 0x10;
  static const int e = 0x12;
  static const int i = 0x17;
  static const int j = 0x24;
  static const int k = 0x25;
  static const int l = 0x26;

  static const Map<String, int> _letterDik = {
    'q': 0x10,
    'w': 0x11,
    'e': 0x12,
    'r': 0x13,
    't': 0x14,
    'y': 0x15,
    'u': 0x16,
    'i': 0x17,
    'o': 0x18,
    'p': 0x19,
    'a': 0x1E,
    's': 0x1F,
    'd': 0x20,
    'f': 0x21,
    'g': 0x22,
    'h': 0x23,
    'j': 0x24,
    'k': 0x25,
    'l': 0x26,
    'z': 0x2C,
    'x': 0x2D,
    'c': 0x2E,
    'v': 0x2F,
    'b': 0x30,
    'n': 0x31,
    'm': 0x32,
  };

  static const Map<String, (int, bool)> _symbols = {
    '1': (0x02, false),
    '!': (0x02, true),
    '2': (0x03, false),
    '@': (0x03, true),
    '3': (0x04, false),
    '#': (0x04, true),
    '4': (0x05, false),
    r'$': (0x05, true),
    '5': (0x06, false),
    '%': (0x06, true),
    '6': (0x07, false),
    '^': (0x07, true),
    '7': (0x08, false),
    '&': (0x08, true),
    '8': (0x09, false),
    '*': (0x09, true),
    '9': (0x0A, false),
    '(': (0x0A, true),
    '0': (0x0B, false),
    ')': (0x0B, true),
    '-': (0x0C, false),
    '_': (0x0C, true),
    '=': (0x0D, false),
    '+': (0x0D, true),
    '[': (0x1A, false),
    '{': (0x1A, true),
    ']': (0x1B, false),
    '}': (0x1B, true),
    ';': (0x27, false),
    ':': (0x27, true),
    "'": (0x28, false),
    '"': (0x28, true),
    '`': (0x29, false),
    '~': (0x29, true),
    r'\': (0x2B, false),
    '|': (0x2B, true),
    ',': (0x33, false),
    '<': (0x33, true),
    '.': (0x34, false),
    '>': (0x34, true),
    '/': (0x35, false),
    '?': (0x35, true),
    ' ': (space, false),
  };

  /// (DIK, shift?) para um caractere digitado no diálogo de nome.
  static (int, bool)? forChar(String c) {
    if (c.length != 1) return null;
    final lower = c.toLowerCase();
    if (_letterDik.containsKey(lower)) {
      return (_letterDik[lower]!, c != lower);
    }
    return _symbols[c];
  }
}

/// Uma tecla do catálogo do editor (rótulo curto + DIK).
class KeyDef {
  const KeyDef(this.dik, this.label, this.group);

  final int dik;
  final String label;
  final KeyGroup group;
}

enum KeyGroup { letters, digits, function, arrows, modifiers, system }

/// Catálogo de teclas que o editor oferece (espelho de KEY_CATALOG).
final List<KeyDef> keyCatalog = _buildCatalog();

List<KeyDef> _buildCatalog() {
  final defs = <KeyDef>[];
  const letters = <(String, int)>[
    ('Q', 0x10),
    ('W', 0x11),
    ('E', 0x12),
    ('R', 0x13),
    ('T', 0x14),
    ('Y', 0x15),
    ('U', 0x16),
    ('I', 0x17),
    ('O', 0x18),
    ('P', 0x19),
    ('A', 0x1E),
    ('S', 0x1F),
    ('D', 0x20),
    ('F', 0x21),
    ('G', 0x22),
    ('H', 0x23),
    ('J', 0x24),
    ('K', 0x25),
    ('L', 0x26),
    ('Z', 0x2C),
    ('X', 0x2D),
    ('C', 0x2E),
    ('V', 0x2F),
    ('B', 0x30),
    ('N', 0x31),
    ('M', 0x32),
  ];
  for (final (label, dik) in letters) {
    defs.add(KeyDef(dik, label, KeyGroup.letters));
  }
  const digits = <(String, int)>[
    ('1', 0x02),
    ('2', 0x03),
    ('3', 0x04),
    ('4', 0x05),
    ('5', 0x06),
    ('6', 0x07),
    ('7', 0x08),
    ('8', 0x09),
    ('9', 0x0A),
    ('0', 0x0B),
  ];
  for (final (label, dik) in digits) {
    defs.add(KeyDef(dik, label, KeyGroup.digits));
  }
  for (var n = 1; n <= 12; n++) {
    defs.add(KeyDef(0x3A + n, 'F$n', KeyGroup.function));
  }
  defs
    ..add(const KeyDef(Dik.up, '↑', KeyGroup.arrows))
    ..add(const KeyDef(Dik.down, '↓', KeyGroup.arrows))
    ..add(const KeyDef(Dik.left, '←', KeyGroup.arrows))
    ..add(const KeyDef(Dik.right, '→', KeyGroup.arrows))
    ..add(const KeyDef(Dik.home, 'Home', KeyGroup.arrows))
    ..add(const KeyDef(Dik.end, 'End', KeyGroup.arrows))
    ..add(const KeyDef(Dik.pgup, 'PgUp', KeyGroup.arrows))
    ..add(const KeyDef(Dik.pgdn, 'PgDn', KeyGroup.arrows))
    ..add(const KeyDef(Dik.lshift, 'Shift', KeyGroup.modifiers))
    ..add(const KeyDef(Dik.rshift, 'Shift R', KeyGroup.modifiers))
    ..add(const KeyDef(Dik.lcontrol, 'Ctrl', KeyGroup.modifiers))
    ..add(const KeyDef(0x9D, 'Ctrl R', KeyGroup.modifiers))
    ..add(const KeyDef(Dik.lalt, 'Alt', KeyGroup.modifiers))
    ..add(const KeyDef(0xB8, 'Alt R', KeyGroup.modifiers))
    ..add(const KeyDef(Dik.capital, 'Caps', KeyGroup.modifiers))
    ..add(const KeyDef(Dik.escape, 'ESC', KeyGroup.system))
    ..add(const KeyDef(Dik.tab, 'TAB', KeyGroup.system))
    ..add(const KeyDef(Dik.returnKey, 'ENTER', KeyGroup.system))
    ..add(const KeyDef(Dik.space, 'SPACE', KeyGroup.system))
    ..add(const KeyDef(Dik.backspace, 'BKSP', KeyGroup.system))
    ..add(const KeyDef(Dik.delete, 'DEL', KeyGroup.system))
    ..add(const KeyDef(Dik.insert, 'INS', KeyGroup.system));
  return defs;
}

/// Uma tecla posicionável dos overlays (espelho de ControlButton).
class ControlButtonData {
  const ControlButtonData({
    required this.id,
    required this.kind,
    required this.code,
    required this.label,
    required this.x,
    required this.y,
    this.size = 1,
  });

  final String id;
  final String kind;
  final int code;
  final String label;
  final double x;
  final double y;
  final double size;

  factory ControlButtonData.fromJson(dynamic raw) {
    final map = raw as Map<String, dynamic>;
    double dbl(String key, [double fallback = 1]) =>
        map[key] is num ? (map[key] as num).toDouble() : fallback;
    return ControlButtonData(
      id: map['id'] as String,
      kind: map['k'] as String,
      code: map['c'] is num ? (map['c'] as num).toInt() : 0,
      label: map['l'] as String,
      x: dbl('x', 0),
      y: dbl('y', 0),
      size: dbl('s'),
    );
  }

  Map<String, dynamic> toJson() => {
    'id': id,
    'k': kind,
    'c': code,
    'l': label,
    'x': x,
    'y': y,
    's': size,
  };
}
