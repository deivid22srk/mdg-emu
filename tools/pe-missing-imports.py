#!/usr/bin/env python3
"""Cruza as importações de PE(s) do guest com o HLE registrado no emulador.

Uso:
    tools/pe-missing-imports.py <dir-ou-arquivo.exe> [mais...] \
        [--hle <arquivo com a saída de `emu hle-list`>]

Sem `--hle`, roda `target/fastdev/emu hle-list` (ou `target/release/emu`).

A saída lista, por DLL, as funções importadas que o emulador NÃO registra.
`ord#N` aparece quando o import é por ordinal — é assim que o HLE expõe os
exports por ordinal (ex.: `wsock32.dll!ord#115`).
"""

import argparse
import struct
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def parse_imports(path: Path):
    d = path.read_bytes()
    if d[:2] != b"MZ":
        return {}
    pe = struct.unpack_from("<I", d, 0x3C)[0]
    if d[pe:pe + 4] != b"PE\0\0":
        return {}
    nsec = struct.unpack_from("<H", d, pe + 6)[0]
    optsz = struct.unpack_from("<H", d, pe + 20)[0]
    opt = pe + 24
    magic = struct.unpack_from("<H", d, opt)[0]
    ddoff = opt + (96 if magic == 0x10B else 112)
    so = opt + optsz
    secs = [struct.unpack_from("<IIII", d, so + i * 40 + 8) for i in range(nsec)]

    def r2o(rva):
        for vs, va, rs, ra in secs:
            if va <= rva < va + max(vs, rs):
                return ra + (rva - va)
        return None

    def cstr(o):
        e = d.index(b"\0", o)
        return d[o:e].decode(errors="replace")

    out = {}
    imp_rva = struct.unpack_from("<I", d, ddoff + 8)[0]
    o = r2o(imp_rva) if imp_rva else None
    while o:
        ilt, _ts, _fc, nr, iat = struct.unpack_from("<5I", d, o)
        if nr == 0:
            break
        dll = cstr(r2o(nr))
        t = r2o(ilt or iat)
        fns = out.setdefault(dll, [])
        while t:
            v = struct.unpack_from("<I", d, t)[0]
            if v == 0:
                break
            if v & 0x80000000:
                fns.append(f"ord#{v & 0xFFFF}")
            else:
                h = r2o(v & 0x7FFFFFFF)
                fns.append(cstr(h + 2))
            t += 4
        o += 20
    return out


def norm_dll(name: str) -> str:
    n = name.strip().lower().replace("/", "\\")
    n = n.rsplit("\\", 1)[-1]
    return n[:-4] if n.endswith(".dll") else n


def load_hle(explicit):
    if explicit:
        text = Path(explicit).read_text()
    else:
        for prof in ("fastdev", "release", "debug"):
            exe = ROOT / "target" / prof / "emu"
            if exe.is_file():
                text = subprocess.run([str(exe), "hle-list"], capture_output=True,
                                      text=True, check=True).stdout
                break
        else:
            sys.exit("erro: emu não encontrado em target/; rode cargo build -p emu-cli")
    hle = {}
    for line in text.splitlines():
        if "!" not in line:
            continue
        dll, fn = line.split("!", 1)
        hle.setdefault(norm_dll(dll), set()).add(fn.lower())
    return hle


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("targets", nargs="+", type=Path)
    ap.add_argument("--hle", default=None)
    args = ap.parse_args()
    hle = load_hle(args.hle)

    files = []
    # DLLs que existem como arquivo no diretório do jogo NÃO são HLE: o
    # loader carrega o PE do guest, então as importações entre elas resolvem
    # normalmente e não entram no relatório.
    local_dlls = set()
    for t in args.targets:
        if t.is_dir():
            local_dlls |= {p.name.lower() for p in t.iterdir() if p.suffix.lower() == ".dll"}
    for t in args.targets:
        if t.is_dir():
            files.extend(sorted(p for p in t.iterdir() if p.suffix.lower() in (".exe", ".dll")))
        else:
            files.append(t)

    missing_total = 0
    for f in files:
        imports = parse_imports(f)
        if not imports:
            continue
        rows = []
        for dll, fns in sorted(imports.items()):
            if dll.lower() in local_dlls:
                continue
            have = hle.get(norm_dll(dll), set())
            miss = [fn for fn in fns if fn.lower() not in have]
            if miss:
                rows.append((dll, miss))
                missing_total += len(miss)
        if rows:
            print(f"== {f.name}")
            for dll, miss in rows:
                print(f"  {dll}: {len(miss)} faltando")
                print("    " + " ".join(miss))
    print(f"\ntotal de imports não implementados: {missing_total}")


if __name__ == "__main__":
    main()
