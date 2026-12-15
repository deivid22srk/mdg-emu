#!/usr/bin/env python3
"""Extrai o `Bond2.exe` nativo embutido no launcher .NET do Nightfire.

O `Bond.exe` que vem na distribuição "preinstalled" do James Bond 007:
NightFire (Nightfire PC, comunidade) é um launcher **.NET** (VB.NET) que, em
runtime, escreve um segundo executável nativo (`Bond2.exe`, PE 32 bits) num
arquivo temporário e o executa com `Process.Start`. É o `Bond2.exe` que faz o
trabalho de verdade: `LoadLibrary("engine.dll")`, `Sys_EngineAPI(1, 0xb8,
&tabela)` e `LoadLibrary("RenderD3D.dll")`.

Como o mdg-emu não roda .NET, extraímos o PE embutido uma vez e rodamos ele
direto no emulador.

Uso:
    python3 tools/extract-bond2.py "<pasta do jogo com Bond.exe>" [saida.exe]

Por padrão grava `Bond2.exe` na pasta do jogo. O arquivo é localizado
procurando assinaturas `MZ` cujo `e_lfanew` aponte para `PE\\0\\0` dentro do
launcher. O tamanho é calculado pelos cabeçalhos de seção (não por heurística
de EOF), então o PE sai exatamente como o launcher o escreveria.
"""

import struct
import sys
from pathlib import Path


def find_embedded_pe(data: bytes):
    """Varre o arquivo por um PE completo (MZ + PE\0\0) e devolve (offset,
    tamanho) do primeiro que tiver cabeçalhos plausíveis."""
    pos = 1
    while True:
        off = data.find(b"MZ", pos)
        if off < 0:
            return None
        pos = off + 2
        if off + 0x40 > len(data):
            continue
        e_lfanew = struct.unpack_from("<I", data, off + 0x3C)[0]
        if not (0x40 <= e_lfanew <= 0x1000):
            continue
        pe = off + e_lfanew
        if pe + 0x18 > len(data) or data[pe:pe + 4] != b"PE\0\0":
            continue
        nsec = struct.unpack_from("<H", data, pe + 6)[0]
        optsz = struct.unpack_from("<H", data, pe + 20)[0]
        if not (1 <= nsec <= 96) or optsz < 0x60:
            continue
        opt = pe + 24
        if opt + optsz > len(data):
            continue
        magic = struct.unpack_from("<H", data, opt)[0]
        if magic not in (0x10B, 0x20B):
            continue
        so = opt + optsz
        end = struct.unpack_from("<I", data, opt + 60)[0]  # SizeOfHeaders
        ok = True
        for i in range(nsec):
            if so + i * 40 + 40 > len(data):
                ok = False
                break
            vs, va, rs, ra = struct.unpack_from("<IIII", data, so + i * 40 + 8)
            if rs and ra + rs > len(data):
                ok = False
                break
            end = max(end, ra + rs)
        if not ok or end <= 0:
            continue
        return off, end


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__)
        return 2
    game_dir = Path(sys.argv[1])
    bond = game_dir / "Bond.exe"
    if not bond.is_file():
        print(f"erro: {bond} não existe", file=sys.stderr)
        return 2
    out = Path(sys.argv[2]) if len(sys.argv) > 2 else game_dir / "Bond2.exe"
    data = bond.read_bytes()
    found = find_embedded_pe(data)
    if not found:
        print("erro: nenhum PE embutido encontrado no Bond.exe", file=sys.stderr)
        return 1
    off, size = found
    out.write_bytes(data[off:off + size])
    print(f"Bond2.exe extraído: {out} ({size} bytes, offset 0x{off:x})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
