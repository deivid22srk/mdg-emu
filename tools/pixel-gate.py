#!/usr/bin/env python3
"""Gate de pixels: regressão visual headless contra baseline versionado.

Motivo (2026-12-16): merges de viewport/render-target passaram com
contadores exatos e screenshot de um jogo só, mas quebraram os outros
(Antz 9,26% -> 3,93% de pixels não-pretos a 500M). Contador não pega
regressão de pixel; este gate pega.

Uso obrigatório antes de merge que toca vídeo (D3D8/GPU/viewport/
clear/present/shader): ver CONTRIBUTING.md.

  # jogos locais (arquivos do jogo NÃO estão no repo; aponte os .exe)
  PIXEL_GATE_ANTZ_EXE=.../antzextremeracing.exe \
  PIXEL_GATE_BATMAN_EXE=.../Batman.exe \
      python3 tools/pixel-gate.py --case antz --case batman

  # ou explícito, um caso por vez
  python3 tools/pixel-gate.py --case antz --exe caminho/antzextremeracing.exe

  # caso versionado (CI): gera tests/pixeltest.exe da fonte e roda
  python3 tools/pixel-gate.py --case pixeltest

  # conferir um PNG já capturado contra o baseline (sem rodar o jogo)
  python3 tools/pixel-gate.py --case antz --check-image screenshot.png

Exit: 0 = dentro da tolerância; 1 = regressão (desvio de pixels ou de
contadores, screenshot ausente); 2 = erro de uso/setup (exe faltando,
build falhou). Nunca "passa" por ausência de evidência: sem screenshot
é falha, não skip.

Baseline: tools/pixel-gate-baseline.json (versionado). Atualizar só
com mudança visual intencional e justificada no commit:
  python3 tools/pixel-gate.py --case antz --exe ... --update-baseline
"""

import argparse
import json
import os
import re
import struct
import subprocess
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BASELINE_PATH = ROOT / "tools" / "pixel-gate-baseline.json"
# Mesmo limiar do tools/validate-render.sh: pixel "não-preto" se algum
# canal RGB > 8.
NONBLACK_THRESHOLD = 8


# ---------------------------------------------------------------- PNG
def read_png_nonblack_pct(path):
    """% de pixels não-pretos de um PNG 8-bit sem interlace.

    Decoder mínimo só com stdlib (o screenshot do emu é RGBA8 filtro 0,
    crates/emu-platform/src/image.rs; os filtros 1-4 e os color types
    0/2/6 são suportados para PNGs externos via --check-image).
    Sem dependência de PIL: o CI não precisa instalar nada.
    """
    data = Path(path).read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"{path}: não é PNG")
    pos, idat, ihdr = 8, b"", None
    while pos + 8 <= len(data):
        (length,) = struct.unpack(">I", data[pos : pos + 4])
        ctype = data[pos + 4 : pos + 8]
        chunk = data[pos + 8 : pos + 8 + length]
        if ctype == b"IHDR":
            ihdr = struct.unpack(">IIBBBBB", chunk[:13])
        elif ctype == b"IDAT":
            idat += chunk
        pos += 12 + length
    if ihdr is None or not idat:
        raise ValueError(f"{path}: PNG sem IHDR/IDAT")
    width, height, bit_depth, color_type, _comp, _filt, interlace = ihdr
    channels = {0: 1, 2: 3, 4: 2, 6: 4}.get(color_type)
    if bit_depth != 8 or channels is None or interlace != 0:
        raise ValueError(
            f"{path}: PNG não suportado (bit_depth={bit_depth} "
            f"color_type={color_type} interlace={interlace})"
        )
    raw = zlib.decompress(idat)
    stride = width * channels
    if len(raw) < height * (stride + 1):
        raise ValueError(f"{path}: IDAT curto demais")
    nonblack = 0
    prev = bytearray(stride)
    off = 0
    for _y in range(height):
        ftype = raw[off]
        line = bytearray(raw[off + 1 : off + 1 + stride])
        off += stride + 1
        if ftype == 1:  # Sub
            for i in range(channels, stride):
                line[i] = (line[i] + line[i - channels]) & 0xFF
        elif ftype == 2:  # Up
            for i in range(stride):
                line[i] = (line[i] + prev[i]) & 0xFF
        elif ftype == 3:  # Average
            for i in range(stride):
                left = line[i - channels] if i >= channels else 0
                line[i] = (line[i] + ((left + prev[i]) >> 1)) & 0xFF
        elif ftype == 4:  # Paeth
            for i in range(stride):
                a = line[i - channels] if i >= channels else 0
                b = prev[i]
                c = prev[i - channels] if i >= channels else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pred = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                line[i] = (line[i] + pred) & 0xFF
        elif ftype != 0:
            raise ValueError(f"{path}: filtro PNG desconhecido {ftype}")
        # Canais de cor: gray=1, RGB/RGBA = 3 primeiros (alpha fora).
        color_channels = 1 if channels <= 2 else 3
        for x in range(width):
            base = x * channels
            if any(line[base + c] > NONBLACK_THRESHOLD for c in range(color_channels)):
                nonblack += 1
        prev = line
    return 100.0 * nonblack / (width * height), width, height


# ---------------------------------------------------------------- gate
def load_baseline():
    with open(BASELINE_PATH, encoding="utf-8") as fh:
        return json.load(fh)


def check_pct(case_name, case, pct):
    expected = case["nonblack_pct"]
    tol = case["tolerance_pp"]
    delta = pct - expected
    ok = abs(delta) <= tol
    print(
        f"[{'OK ' if ok else 'FAIL'}] {case_name}: não-pretos "
        f"{pct:.2f}% (baseline {expected:.2f}% ±{tol:.2f}pp, delta {delta:+.2f}pp)"
    )
    return ok


def parse_counters(log_text):
    """frames/draws da última linha [status] insn= (mesma regra do
    validate-render.sh: outras linhas [status] não têm contadores)."""
    last = None
    for line in log_text.splitlines():
        if "[status] insn=" in line:
            last = line
    if last is None:
        return {}
    out = {}
    for key in ("frames", "draws", "clear", "present", "begin"):
        m = re.search(rf"\b{key}=(\d+)", last)
        if m:
            out[key] = int(m.group(1))
    return out


def check_counters(case_name, case, counters):
    ok = True
    for key in ("frames", "draws"):
        if key in case:
            got = counters.get(key)
            good = got == case[key]
            ok = ok and good
            print(
                f"[{'OK ' if good else 'FAIL'}] {case_name}: {key}="
                f"{got} (baseline {case[key]})"
            )
    return ok


def build_emu():
    env = dict(os.environ)
    env.setdefault("CARGO_BUILD_JOBS", "2")
    env["PATH"] = f"{Path.home() / '.cargo' / 'bin'}:{env.get('PATH', '')}"
    print("== build emu-cli (fastdev) ==")
    r = subprocess.run(
        ["cargo", "build", "-q", "-p", "emu-cli", "--profile", "fastdev"],
        cwd=ROOT, env=env,
    )
    if r.returncode != 0:
        print("erro: build do emu-cli falhou", file=sys.stderr)
        sys.exit(2)
    return ROOT / "target" / "fastdev" / "emu"


def run_case(name, case, exe, emu, out_dir):
    out_dir.mkdir(parents=True, exist_ok=True)
    shot = out_dir / f"{name}.png"
    log = out_dir / f"{name}.log"
    shot.unlink(missing_ok=True)
    # Nenhum EMU_* herdado pode vazar para o run: qualquer um deles
    # (EMU_POKE, EMU_JIT, EMU_WINDOW, EMU_CMDLINE, ...) mudaria a
    # receita determinística. Só entram os que o gate define e os
    # que o próprio caso define no baseline.
    env = {k: v for k, v in os.environ.items() if not k.startswith("EMU_")}
    env.update(
        EMU_VULKAN="1",
        EMU_BUDGET=str(case["budget"]),
        EMU_SCREENSHOT=str(shot),
        EMU_STATUS_EVERY=str(case.get("status_every", 50_000_000)),
    )
    env.update(case.get("env", {}))
    print(f"== {name}: {exe} budget={case['budget']} env={case.get('env', {})} ==")
    with open(log, "wb") as fh:
        r = subprocess.run([str(emu), "run", str(exe)], cwd=ROOT, env=env,
                           stdout=fh, stderr=subprocess.STDOUT)
    print(f"emu exit={r.returncode} log={log}")
    if not shot.exists():
        print(f"[FAIL] {name}: screenshot ausente ({shot}) — sem GPU "
              "Vulkan (lavapipe) ou o jogo não apresentou frame; "
              "gate NÃO passa sem evidência de pixel")
        return None, {}
    pct, w, h = read_png_nonblack_pct(shot)
    print(f"screenshot: {shot} {w}x{h}")
    counters = parse_counters(log.read_text(errors="replace"))
    return pct, counters


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--case", action="append", required=True,
                    help="caso do baseline (repetível)")
    ap.add_argument("--exe", help="caminho do .exe (só com um --case; "
                    "senão PIXEL_GATE_<CASO>_EXE ou o exe do baseline)")
    ap.add_argument("--check-image", help="não roda o jogo: confere este "
                    "PNG contra o baseline do caso")
    ap.add_argument("--emu", help="binário emu já compilado (pula o build)")
    ap.add_argument("--out", default=str(ROOT / "out" / "pixel-gate"))
    ap.add_argument("--update-baseline", action="store_true",
                    help="grava o medido como novo baseline (mudança "
                    "visual intencional; justifique no commit)")
    args = ap.parse_args()

    baseline = load_baseline()
    cases = baseline["cases"]
    unknown = [c for c in args.case if c not in cases]
    if unknown:
        print(f"erro: caso(s) desconhecido(s): {unknown}; "
              f"conhecidos: {sorted(cases)}", file=sys.stderr)
        return 2
    if args.exe and len(args.case) > 1:
        print("erro: --exe só com um --case", file=sys.stderr)
        return 2
    if args.check_image and len(args.case) > 1:
        print("erro: --check-image só com um --case", file=sys.stderr)
        return 2
    if args.check_image and args.update_baseline:
        print("erro: --check-image não atualiza baseline; rode o caso",
              file=sys.stderr)
        return 2

    if args.check_image:
        name = args.case[0]
        try:
            pct, w, h = read_png_nonblack_pct(args.check_image)
        except (OSError, ValueError) as e:
            print(f"erro: {e}", file=sys.stderr)
            return 2
        print(f"imagem: {args.check_image} {w}x{h}")
        return 0 if check_pct(name, cases[name], pct) else 1

    emu = Path(args.emu) if args.emu else build_emu()
    if not emu.exists():
        print(f"erro: emu não encontrado: {emu}", file=sys.stderr)
        return 2

    all_ok = True
    pending_updates = []
    for name in args.case:
        case = cases[name]
        exe = (args.exe or os.environ.get(f"PIXEL_GATE_{name.upper()}_EXE")
               or case.get("exe"))
        if not exe:
            print(f"erro: {name}: informe --exe ou "
                  f"PIXEL_GATE_{name.upper()}_EXE (jogos não estão no repo)",
                  file=sys.stderr)
            return 2
        exe_path = Path(exe)
        if not exe_path.is_absolute():
            exe_path = ROOT / exe_path
        if not exe_path.exists():
            print(f"erro: {name}: exe não encontrado: {exe_path} "
                  "(para o caso versionado: tools/build-tests.sh)",
                  file=sys.stderr)
            return 2
        pct, counters = run_case(name, case, exe_path, emu, Path(args.out))
        if pct is None:
            all_ok = False
            continue
        if args.update_baseline:
            print(f"baseline {name}: {case['nonblack_pct']:.2f}% -> {pct:.2f}%"
                  + "".join(f", {k} {case.get(k)} -> {counters[k]}"
                            for k in ("frames", "draws") if k in counters))
            # Só aplica/grava no fim, se TODOS os casos mediram: um
            # caso sem screenshot não pode deixar baseline parcial
            # nem "atualizado" com sucesso.
            pending_updates.append((case, pct, counters))
            continue
        all_ok = check_pct(name, case, pct) and all_ok
        all_ok = check_counters(name, case, counters) and all_ok

    if args.update_baseline:
        if not all_ok:
            print("erro: --update-baseline abortado: caso(s) sem "
                  "screenshot; baseline NÃO foi alterado",
                  file=sys.stderr)
            return 1
        for case, pct, counters in pending_updates:
            case["nonblack_pct"] = round(pct, 2)
            for k in ("frames", "draws"):
                if k in counters:
                    case[k] = counters[k]
        with open(BASELINE_PATH, "w", encoding="utf-8") as fh:
            json.dump(baseline, fh, indent=2, ensure_ascii=False)
            fh.write("\n")
        print(f"baseline atualizado: {BASELINE_PATH} — revise o diff e "
              "justifique a mudança visual no commit")
        return 0
    print("PIXEL GATE: PASS" if all_ok else "PIXEL GATE: FAIL")
    return 0 if all_ok else 1


if __name__ == "__main__":
    sys.exit(main())
