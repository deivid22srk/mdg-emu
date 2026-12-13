#!/usr/bin/env python3
"""Decompõe um log de run perf4 por intervalos de [status].

Uso: decompose.py <log> [intervalo_insn]
  - Extrai todas as linhas `[status] insn=...` e imprime os deltas dos
    contadores entre amostras consecutivas (default: uma amostra por
    100M de instruções, i.e. agrupa pelo insn arredondado).
  - Ao fim, repete as linhas de diagnóstico finais ([memmix], [ldrmix],
    [labshist], [labsaddrs], [memcnt*], [blockhist*]).

Os contadores são determinísticos; wall sob QEMU é ruído e não é usado.
"""
import re
import sys
from collections import defaultdict

KV = re.compile(r"([A-Za-z0-9_]+)=([0-9]+)")


def parse_status(line):
    d = {}
    for k, v in KV.findall(line):
        try:
            d[k] = int(v)
        except ValueError:
            pass
    return d


def main():
    log = sys.argv[1]
    step = int(sys.argv[2]) if len(sys.argv) > 2 else 100_000_000
    samples = []
    diag = []
    current = None
    with open(log, errors="replace") as f:
        for line in f:
            if "[status] insn=" in line:
                current = parse_status(line)
                samples.append(current)
            elif line.startswith(("[status] jit ", "[status] jit-dispatch",
                               "[status] jit-fast")):
                # Contadores do JIT (dispatches/resolves/fast_*/slow_...)
                # vivem nestas linhas, logo após o [status] insn= do
                # mesmo intervalo.
                if current is not None:
                    current.update(parse_status(line))
            elif line.startswith(
                ("[memmix]", "[ldrmix]", "[labshist]", "[labsaddrs]",
                 "[memcnt]", "[blockhist]", "[status] jit-dispatch",
                 "[status] jit-fast")
            ):
                diag.append(line.rstrip())
    if not samples:
        print("sem linhas [status] insn= no log")
        return
    # Uma amostra por múltiplo de `step` (a última amostra de cada faixa).
    buckets = {}
    for s in samples:
        b = (s.get("insn", 0) // step) * step
        buckets[b] = s
    keys = sorted(buckets)
    # Contadores de interesse (ordem de impressão); o resto vai no fim.
    want = [
        "insn", "frames", "clear", "present", "begin", "draws",
        "dispatches", "blocks", "resolves", "rfast", "slow",
        "fast_dyn", "fast_refuse", "fast_regalloc",
        "dynexit", "nocache", "refuse_ee", "res_refuse_fk", "res_slow_regalloc", "res_slow_collide", "res_slow_first",
        "word_setup", "patches", "retpatch",
    ]
    prev = None
    print(f"{'faixa':>22} " + " ".join(f"{k:>10}" for k in want))
    for k in keys:
        s = buckets[k]
        if prev is None:
            row = {c: s.get(c, 0) for c in want}
            label = f"0..{k}"
        else:
            row = {c: s.get(c, 0) - prev.get(c, 0) for c in want}
            label = f"{keys[keys.index(k)-1]}..{k}"
        print(f"{label:>22} " + " ".join(f"{row[c]:>10}" for c in want))
        prev = s
    last = buckets[keys[-1]]
    print(f"\nTOTAl {last.get('insn', '?')} insn: " +
          " ".join(f"{c}={last.get(c, '?')}" for c in want))
    # Outros contadores que mudaram (top por delta total).
    allk = set()
    for s in samples:
        allk.update(s.keys())
    extra = sorted(allk - set(want) - {"thread", "eip", "esp", "trap"})
    if extra:
        print("\noutros contadores (última amostra):")
        print("  " + " ".join(f"{c}={last.get(c, 0)}" for c in extra))
    if diag:
        print("\ndiagnóstico final:")
        for line in diag:
            print(f"  {line}")


if __name__ == "__main__":
    main()
