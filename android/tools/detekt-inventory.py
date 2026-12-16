#!/usr/bin/env python3
"""Inventário detektDesign: mesmos regexes de config/detekt/detekt.yml.

Gera config/detekt/detektDesign-baseline.txt com as ocorrências atuais
(agrupadas por arquivo + trecho + contagem) e lista as ocorrências por
arquivo:linha para revisão. Uso único para criar a baseline; a verificação
em si vive em android/app/build.gradle.kts (task detektDesign).
"""
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent  # android/
SRC = ROOT / "app/src/main/java"

PATTERNS = {
    "dp": re.compile(r"\b\d+\.dp\b"),
    "sp": re.compile(r"\b\d+\.sp\b"),
    "color": re.compile(r"Color\(0x[0-9A-Fa-f]+\)"),
    "gradient": re.compile(
        r"Brush\.\w*Gradient\([^)]*(?:purple|pink|magenta|fuchsia|violet|indigo)",
        re.IGNORECASE,
    ),
    "filler": re.compile(
        r"(Lorem ipsum|Lightning fast|Blazing fast|Powered by AI|Built for the modern|"
        r"Get started in seconds|Beautiful and intuitive|Seamlessly integrate|Effortlessly|"
        r"The future of|Reimagined|Unleash the power of)",
        re.IGNORECASE,
    ),
    "cta": re.compile(r'"(Get Started|Learn More|Click Here|Submit)"'),
    "buzzword": re.compile(
        r'"[^"\n]*\b(clean|modern|professional|sleek|premium|beautiful|elegant)\b[^"\n]*"',
        re.IGNORECASE,
    ),
    "inter": re.compile(r'FontFamily\("Inter"\)'),
    "infinite": re.compile(r"rememberInfiniteTransition"),
}

counts: Counter = Counter()
detail: defaultdict = defaultdict(list)

for path in sorted(SRC.rglob("*.kt")):
    if "/ui/theme/" in str(path):
        continue
    rel = str(path.relative_to(ROOT))
    text = path.read_text(encoding="utf-8")
    for label, rx in PATTERNS.items():
        for m in rx.finditer(text):
            counts[(rel, m.group(0))] += 1
            line = text.count("\n", 0, m.start()) + 1
            detail[(rel, m.group(0))].append((line, label))

mode = sys.argv[1] if len(sys.argv) > 1 else "list"
if mode == "baseline":
    out = []
    out.append("# Baseline do detektDesign (ui-android) — gerada em 2026-12-16 (rodada 3).")
    out.append("# Cada linha: <arquivo relativo a android/> <TAB> <trecho> <TAB> <ocorrências permitidas>.")
    out.append("# Uma ocorrência nova (ou uma a mais do mesmo trecho no mesmo arquivo) quebra o `check`.")
    out.append("# Para remover uma entrada, corrija o código e regenere a baseline.")
    out.append("# Status por grupo (ver out/ui-reform-settings-REPORT.md):")
    out.append("#  - exceções documentadas em DESIGN_RULES.md (ícone 18/20/24dp, alvo 48dp,")
    out.append("#    elevação 1/6dp, borda 1/1.5dp, breakpoint 600/840dp, geometria de overlay);")
    out.append("#  - violações reais em arquivos de outras frentes (ControlEditor,")
    out.append("#    VirtualKeyboardOverlay, DetailsScreen) — corrigir na frente dona;")
    out.append("#  - 1 falso positivo: \"$clean.iso\" em IsoConverter.kt (o regex de buzzword")
    out.append("#    casa com o nome da variável dentro da string, não é copy).")
    for (rel, match), n in sorted(counts.items()):
        out.append(f"{rel}\t{match}\t{n}")
    print("\n".join(out))
else:
    for (rel, match), lines in sorted(detail.items()):
        for line, label in lines:
            print(f"{rel}:{line}  [{label}]  {match}")
    print(f"\nTOTAL: {sum(counts.values())} ocorrências em {len(counts)} grupos (arquivo+trecho)", file=sys.stderr)
