#!/usr/bin/env python3
"""Gera o ícone do launcher do MDG Emu a partir de uma imagem quadrada.

Uso:
    python3 generate_launcher_icon.py <imagem-fonte> [<raiz-do-app>]

A imagem-fonte é a taça de vidro azul com o logo do Windows sobre fundo
preto. O fundo preto é mantido como fundo do ícone (é fiel à imagem e
o launcher mascara os cantos de qualquer jeito).

Saídas (todas com a taça centralizada, cabendo na safe zone):
  - res/mipmap-<densidade>/ic_launcher.png e ic_launcher_round.png:
    canvas preto SxS com a imagem a 86% (a taça cabe inteira até no
    recorte circular do ícone redondo).
  - res/drawable-xxxhdpi/ic_launcher_foreground.png: 432x432 (108dp)
    com fundo transparente e a taça dimensionada para a safe zone
    central de 72dp; o fundo do adaptive icon é preto sólido
    (ver ic_launcher_background.xml).

Requer Pillow (pip install pillow).
"""
import sys
from pathlib import Path

from PIL import Image

# Densidades do launcher legado: (qualificador, px do ícone).
MIPMAP_SIZES = [
    ("mdpi", 48),
    ("hdpi", 72),
    ("xhdpi", 96),
    ("xxhdpi", 144),
    ("xxxhdpi", 192),
]

# Escala da imagem dentro do canvas do ícone legado.
LEGACY_SCALE = 0.86
# Canvas do foreground adaptativo (108dp em xxxhdpi) e a safe zone (72dp).
FG_CANVAS = 432
FG_SAFE_ZONE = 288


def goblet_bbox(img: Image.Image) -> tuple[int, int, int, int]:
    """Retângulo dos pixels não-pretos (a taça); limiar 14 ignora o ruído
    da compressão JPEG no fundo preto."""
    gray = img.convert("L")
    px = gray.load()
    w, h = gray.size
    minx, miny, maxx, maxy = w, h, -1, -1
    for y in range(0, h, 2):
        for x in range(0, w, 2):
            if px[x, y] > 14:
                minx = min(minx, x)
                maxx = max(maxx, x)
                miny = min(miny, y)
                maxy = max(maxy, y)
    return minx, miny, maxx, maxy


def main() -> None:
    if len(sys.argv) < 2:
        print(__doc__)
        sys.exit(1)
    source = Path(sys.argv[1])
    app_root = Path(sys.argv[2]) if len(sys.argv) > 2 else Path(__file__).resolve().parents[1]
    res = app_root / "src/main/res"

    img = Image.open(source).convert("RGB")
    if img.width != img.height:
        raise SystemExit("a imagem-fonte precisa ser quadrada")
    minx, miny, maxx, maxy = goblet_bbox(img)
    goblet_h = maxy - miny + 1
    print(f"fonte {img.width}x{img.height}; taça {maxx - minx + 1}x{goblet_h}")

    # --- Ícones legados: canvas preto + imagem a 86% ----------------------
    for qualifier, size in MIPMAP_SIZES:
        scaled = img.resize(
            (round(size * LEGACY_SCALE), round(size * LEGACY_SCALE)),
            Image.LANCZOS,
        )
        for name in ("ic_launcher.png", "ic_launcher_round.png"):
            canvas = Image.new("RGB", (size, size), (0, 0, 0))
            canvas.paste(scaled, ((size - scaled.width) // 2, (size - scaled.height) // 2))
            out = res / f"mipmap-{qualifier}" / name
            canvas.save(out, optimize=True)
            print(f"  {out.relative_to(app_root)} ({size}x{size})")

    # --- Foreground adaptativo: taça na safe zone, fundo transparente -----
    # A altura da taça na fonte vira FG_SAFE_ZONE px no canvas.
    fg_scale = FG_SAFE_ZONE / goblet_h
    fg_size = round(img.width * fg_scale)
    scaled = img.resize((fg_size, fg_size), Image.LANCZOS)
    # Recorta o preto ao redor da taça e cola com transparência no centro:
    # os pixels pretos da fonte viram transparentes (o fundo do adaptive
    # icon já é preto sólido), preservando só a arte da taça.
    rgba = scaled.convert("RGBA")
    data = rgba.getdata()
    transparent = [
        (r, g, b, 0) if r <= 14 and g <= 14 and b <= 14 else (r, g, b, a)
        for r, g, b, a in data
    ]
    rgba.putdata(transparent)
    canvas = Image.new("RGBA", (FG_CANVAS, FG_CANVAS), (0, 0, 0, 0))
    canvas.paste(rgba, ((FG_CANVAS - fg_size) // 2, (FG_CANVAS - fg_size) // 2), rgba)
    out = res / "drawable-xxxhdpi" / "ic_launcher_foreground.png"
    out.parent.mkdir(parents=True, exist_ok=True)
    canvas.save(out, optimize=True)
    print(f"  {out.relative_to(app_root)} ({FG_CANVAS}x{FG_CANVAS}, taça {FG_SAFE_ZONE}px)")


if __name__ == "__main__":
    main()
