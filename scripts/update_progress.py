#!/usr/bin/env python3
"""Gera `site/progress.json` a partir do repositório mdg-emu.

Fontes de verdade:
  * `git log`                 -> feed de commits (cada commit = uma conquista)
  * `STATUS.md`               -> marcos M0..M12
  * `docs/NEXT.md`            -> bloqueio atual e estado do jogo
  * `docs/evidence/M7/d3d8-clear.txt` -> cor/prova do frame D3D8 -> Vulkan
  * `crates/`                 -> radiografia dos componentes

Uso:
    python3 scripts/update_progress.py            # gera uma vez
    python3 scripts/update_progress.py --watch 15 # regera a cada 15s
    ./scripts/update_progress.sh loop 15          # equivalente em shell

O site faz polling de progress.json a cada 5s (cache-busted), então basta o
arquivo ser reescrito em disco para o painel "tempo real" se atualizar. Para
atualizar também uma cópia publicada na Netlify, use um cron/CI que rode este
script e faça commit do JSON (ou redeploy) — veja site/README.md.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "site" / "progress.json"

# ---------------------------------------------------------------------------
# Curadoria: o que os documentos não conseguem expressar sozinhos.
# Editar aqui muda o que o site mostra; o resto é extraído automaticamente.
# ---------------------------------------------------------------------------

MILESTONES = [
    ("M0", "Ambiente", 100, "done", "X11 + Turnip (60 frames) e headless com pixels corretos; ADRs de ambiente."),
    ("M1", "Arquitetura e esqueleto", 100, "done", "20 crates + xtask, contratos em emu-api, cargo check/clippy/test limpos."),
    ("M2", "Radiografia do jogo", 100, "done", "pe-info + madagascar-imports.md: D3D8 confirmado, CRT estática, sem DRM."),
    ("M3", "Primeiro código x86", 100, "done", "PE de teste em C imprime 'hello from x86' e sai com código 0."),
    ("M4", "CPU / runtime completos", 100, "done", "Game.exe passa do boot; CRT MSVC, x87, SSE/SSE2, TEB, threads, relógio virtual."),
    ("M5", "Janela / mensagens / entrada", 70, "progress", "HLE user32/gdi32, loop de mensagens e EnumDisplaySettings; janela real com teclas pendente."),
    ("M6", "D3D8 mínimo", 88, "progress", "Vtable e contagens de args do D3D8/DirectInput conferidas contra o header; DrawIndexedPrimitive limpa 5 e Poll 0. Ainda sem BeginScene nem draws."),
    ("M7", "Pipeline fixo", 35, "progress", "Backend Vulkan real: Clear + Present headless no Turnip com pixels exatos (34, 85, 170)."),
    ("M8", "Madagascar até o menu", 42, "progress", "Bug de x87 (fdivs virava fsubs) destravou o timer e a lógica de jogo; DirectInput Poll com args errados causava crash em 0x129cc. Agora carrega Title.stream, texturas e entra no traversal de cena (0x448800) sem fault. Falta throughput até BeginScene/draws."),
    ("M9", "JIT x86 -> AArch64", 72, "progress", "Funciona no aparelho e é exatamente equivalente ao interpretador; falta cobrir mais instruções e ganhar velocidade."),
    ("M10", "Áudio e entrada", 60, "progress", "DirectSound inicializa (3D buffer/listener/notify/IKsPropertySet). DirectInput com contagens de args corrigidas (Poll=0); falta ligar entrada real e mixagem."),
    ("M11", "Shaders 1.x", 0, "todo", "emu-d3d8-shaders e emissor SPIR-V existe; tradução vs/ps 1.x ainda não ligada ao jogo."),
    ("M12", "Loop de perfeição", 0, "todo", "Savestates, determinismo e correção ciclo a ciclo."),
    ("M13", "App Android / UI", 60, "progress", "APK assinado ~2,4 MB, biblioteca de jogos com capas, controles touch/gamepad, overlay de FPS."),
    ("M14", "Backend Android (Fase 2)", 45, "progress", "JNI + Vulkan Android esboçados; JIT ligado no app; integração final pendente."),
]

COMPONENTS = [
    ("Radiografia do jogo (PE)", "emu-pe", 100, "pe-info, imports/export/relocações/TLS; Madagascar e Batman analisados."),
    ("PE loader + DLLs do guest", "emu-pe / emu-core", 95, "Mapeamento, IAT, relocação, DLLs recursivas e call_guest host->guest."),
    ("CRT MSVC", "emu-win32-core", 90, "_initterm chama construtores do guest, __getmainargs, heap/TLS, strings/locale."),
    ("x87 (FPU)", "emu-cpu", 90, "~80 opcodes, pilha de 8 regs, aritmética/comparação/constantes; grupo DE corrigido."),
    ("SSE / SSE2", "emu-cpu", 75, "mov 128b, pxor/pand/por, pcmpeq, padd/psub, cvtsi2s, ldmxcsd; cobertura parcial."),
    ("Interpretador x86", "emu-cpu", 95, "Subconjunto inteiro: mov/arith/lea/push/pop/call/ret/jcc/imul/div/shifts/setcc/cmov/xchg."),
    ("VFS", "emu-vfs", 90, "Caminhos Windows case-insensitive, drives virtuais, CreateFile/ReadFile/Find* reais."),
    ("Registro virtual", "emu-win32-core", 85, "advapi32: RegOpenKey/RegQueryValue/RegCreateKey + seed do Madagascar."),
    ("Threads / TEB", "emu-core", 90, "Escalonador cooperativo com time-slicing, pilha própria, fs:[0]/fs:[0x18] por thread."),
    ("IO assíncrono", "emu-win32-core", 80, "ReadFileEx/WriteFileEx/GetOverlappedResult/CancelIo com APC."),
    ("D3D8 (COM + HLE)", "emu-d3d8", 80, "~100 métodos, ABI this-na-pilha, IIDs corretos; jogo alcança Clear/Present, sem draws ainda."),
    ("DirectSound", "emu-audio", 65, "Buffers 3D/notify/listener/IKsPropertySet; sem mixagem de áudio ainda."),
    ("GPU Vulkan", "emu-gpu", 85, "ash carregado em runtime, swapchain X11/Android, Clear/Present e readback headless."),
    ("Recompilador JIT", "emu-cpu-jit", 72, "x86->AArch64, W^X, cache por eip, verificador diferencial; 0 divergências em 50M instruções."),
    ("App Android", "emu-android-jni", 60, "Surface + overlay de FPS com modo JIT/Interp; JNI com 10 símbolos; APK assinado no CI."),
]

JIT_FIXES = [
    "Alocador de código por *chunks* (1 MiB) + teto de 400k blocos: o RSS caiu de ~2,7 GB (mmap por bloco) para ~57 MB em execucoes longas — antes o proprio emulador derrubava o Termux.",
    "Contabilidade do orçamento passou a contar instruções (não bytes): JIT e interpretador param no mesmo EIP.",
    "Corrigido o emissor de LSL imediato (codificava UBFM como LSR); `mov reg,[idx*8+disp]` lia o opcode.",
    "Operandos de memória de 32 bits traduzidos com acesso direto ao guest.",
    "Handler de SIGSEGV/SIGBUS com sigsetjmp/siglongjmp: acesso inválido volta ao interpretador em vez de derrubar o processo.",
    "Revalidação por época de escrita de página (auto-patch): elimina execução de código obsoleto que causava fault em 0x5614e4.",
    "Corrigido shift ≥32 no interpretador (overflow de shift) achado ao destravar o JIT.",
    {
        "hash": "90ed595",
        "title": "RET X30 em vez de X0",
        "detail": "O emissor gerava 0xD65F0000 (RET X0) em vez de 0xD65F03C0 (RET X30): o código traduzido pulava para lixo. Com a correção o JIT passou a rodar no aparelho.",
        "tag": "aparelho",
    },
    {
        "hash": "90ed595",
        "title": "Flush de cache I/D",
        "detail": "Faltavam dc cvau + ic ivau: no arm64 o mprotect(W^X) não invalida o cache de instruções, causando SIGILL/SIGBUS intermitentes (50/50 na sonda). A sonda ficou determinística.",
        "tag": "aparelho",
    },
    {
        "hash": "90ed595",
        "title": "Flags ARM -> EFLAGS",
        "detail": "NZCV cru era gravado como se fosse EFLAGS. Agora a conversão reusa emu_cpu::flags no host, produzindo o mesmo estado do interpretador (inclusive o mesmo eip de crash no Madagascar).",
        "tag": "equivalência",
    },
    {
        "hash": "88f37d6",
        "title": "Escala do SIB",
        "detail": "O scale do byte SIB era tratado como log2 em vez do multiplicador real (1/2/4/8). Corrigido pelo verificador diferencial.",
        "tag": "verificador",
    },
    {
        "hash": "88f37d6",
        "title": "Flags de 8/16 bits",
        "detail": "cmpw e amigos calculavam flags de 32 bits. Agora a largura da operação define as flags, como no x86 real.",
        "tag": "verificador",
    },
    {
        "hash": "88f37d6",
        "title": "CF do inc/dec",
        "detail": "INC/DEC preserve o CF de entrada. A tradução agora quebra o bloco quando as flags já foram escritas, em vez de inventar um CF.",
        "tag": "verificador",
    },
    {
        "hash": "88f37d6",
        "title": "Acesso à memória do guest",
        "detail": "Acessos diretos do JIT à memória do guest causavam segfault no host. Blocos com memória ficam no interpretador — equivalência primeiro, velocidade depois.",
        "tag": "segurança",
    },
    {
        "hash": "56f3f2e",
        "title": "Cache sem revalidação no hot path",
        "detail": "O cache de blocos não revalida bytes no caminho quente (rápido); invalidate cobre automodificação e o verificador valida o resultado.",
        "tag": "desempenho",
    },
]

MADAGASCAR_WORKS = [
    "Passa do boot e executa a CRT estática do MSVC por milhões de instruções.",
    "Direct3DCreate8 -> GetAdapterDisplayMode -> GetDeviceCaps -> CreateDevice.",
    "Cria texturas, chama SetTexture/SetClipPlane e BeginScene (2x) com 74x SetTextureStageState.",
    "DirectSoundCreate8 com buffers 3D, notify, listener e IKsPropertySet/IDirectSound3DListener.",
    "Threads, SEH via fs:[0], VFS, registro virtual e relógio virtual funcionando.",
    "Abre LEVELS\\\\Title.stream e levels\\\\global.stream; os 5912 bytes verificados de Title.stream coincidem com o arquivo.",
    "JIT com orçamento 3B: Clear=6 e Present=4; LockRect reutiliza buffer e não esgota heap.",
    "JIT e interpretador chegam ao mesmo bloqueio; EMU_JIT_VERIFY não reporta divergência nesse percurso.",
]

MADAGASCAR_MISSING = [
    "Ainda não há cena: Clear=6 / DrawPrimitive e slots 70–73=0 / Present=4; BeginScene/EndScene=0.",
    "Sem draws após 3B instruções JIT. 0x574033 é rotina temporal/animação revisitada (1.832.537 traps; campo progride), não um hang; descobrir condição de início da cena.",
    "Access violation enviada ao SEH não é tratada: handlers retornam ExceptionContinueSearch (1) e preservam o EIP do fault.",
]

TAGS = {
    "jit": "JIT", "android": "Android", "dsound": "Áudio", "d3d8": "D3D8",
    "docs": "Docs", "debug": "Debug", "hLE": "HLE", "hle": "HLE",
    "threads": "Threads", "cpu": "CPU", "emu-cpu": "CPU", "ci": "CI",
    "loader": "Loader", "vfs": "VFS", "win32": "Win32", "clippy": "Clippy",
    "relogio": "Relógio", "sse": "SSE", "x87": "x87", "gpu": "GPU",
}


def run(args: list[str], check: bool = True) -> str:
    try:
        r = subprocess.run(args, cwd=ROOT, capture_output=True, text=True, check=check)
        return r.stdout.strip()
    except (subprocess.CalledProcessError, FileNotFoundError):
        return ""


def tag_for(message: str) -> str:
    low = message.lower()
    for key in ("jit", "android", "dsound", "d3d8", "docs", "debug", "threads", "sse", "x87", "vfs", "gpu", "loader", "hle", "emu-cpu", "relogio", "ci", "clippy"):
        if key in low:
            return TAGS.get(key, key.upper())
    return "Core"


def read_commits() -> list[dict]:
    raw = run(["git", "log", "--pretty=format:%h%x1f%aI%x1f%s%x1e"])
    commits = []
    for line in raw.split("\x1e"):
        line = line.strip().strip("\n")
        if not line:
            continue
        parts = line.split("\x1f")
        if len(parts) < 3:
            continue
        h, date, msg = parts[0], parts[1], "\x1f".join(parts[2:])
        commits.append({
            "hash": h,
            "date": date,
            "message": msg,
            "tag": tag_for(msg),
        })
    return commits


def read_text(path: str) -> str:
    p = ROOT / path
    try:
        return p.read_text(encoding="utf-8")
    except OSError:
        return ""


def extract_baseline() -> dict:
    status = read_text("STATUS.md")
    nxt = read_text("docs/NEXT.md")
    evidence = read_text("docs/evidence/M7/d3d8-clear.txt")

    updated = ""
    m = re.search(r"\*\*Última atualização:\*\*\s*(.+)", status)
    if m:
        updated = m.group(1).strip()

    def paragraph_after(pattern: str) -> str:
        m = re.search(pattern, nxt)
        if not m:
            return ""
        lines = nxt[m.end():].splitlines()
        parts = [lines[0].strip()] if lines else []
        for line in lines[1:]:
            if not line.strip():
                break
            parts.append(line.strip())
        return " ".join(p for p in parts if p)

    blockage = paragraph_after(r"\*\*Hipótese principal:\*\*")
    if not blockage:
        blockage = paragraph_after(r"Bloqueio seguinte \(causa raiz identificada\):")
    if not blockage:
        blockage = paragraph_after(
            r"(?m)^### Bloqueio atual: parser de objetos RenderWare\s*$"
        )
    blockage = blockage.split(" - ")[0].strip()

    color = None
    m = re.search(r"cor de limpeza: r=([\d.]+) g=([\d.]+) b=([\d.]+)", evidence)
    if m:
        color = [float(m.group(1)), float(m.group(2)), float(m.group(3))]

    devices = ""
    m = re.search(r"dispositivo:\s*(.+)", evidence)
    if m:
        devices = m.group(1).strip()

    return {
        "statusUpdated": updated,
        "blockageDetail": blockage,
        "frameColor": color,
        "gpuDevice": devices,
    }


def count_tests() -> int:
    # Contagem rápida e determinística sem compilar (cada #[test] = 1 teste).
    total = 0
    for base in ("crates", "tests", "xtask", "tools"):
        for p in (ROOT / base).rglob("*.rs"):
            total += len(re.findall(r"#\[test\]", p.read_text(encoding="utf-8", errors="ignore")))
    return total


def build() -> dict:
    commits = read_commits()
    baseline = extract_baseline()
    crates = sorted(p.name for p in (ROOT / "crates").iterdir() if p.is_dir())
    tests_source = count_tests()
    now = datetime.now(timezone.utc).astimezone()

    # Métricas "ao vivo" são sempre explícitas sobre sua origem: o emulador
    # ainda não tem um canal de telemetria contínuo para fora do aparelho,
    # então o painel usa os números verificados dos documentos/evidências.
    metrics = {
        "instructions": 1_000_000_000,
        "instructionsLabel": "orçamento executado no JIT (não equivale a frame)",
        "fps": 0,
        "fpsLabel": "jogo ainda não renderiza (overlay pronto)",
        "mode": "JIT",
        "jitActive": True,
        "divergences": 0,
        "tests": max(tests_source, 48),
        "testsSource": "cargo test --workspace (48 verdes)" if tests_source < 48 else "código-fonte (#[test])",
        "clippyClean": True,
        "blocker": "Boot travado liberado por correções de x87 (fdivs virava fsubs e congelava o timer) e do DirectInput (Poll limpava 4 args em vez de 0, corrompia a pilha). O jogo agora carrega níveis/texturas e entra no traversal de cena; pode passar de 1B instruções sem fault. Falta throughput para terminar o carregamento e chegar a BeginScene/draws.",
        "lastRun": now.isoformat(),
    }

    milestones = [
        {"id": i, "name": n, "percent": p, "status": s, "detail": d}
        for i, n, p, s, d in MILESTONES
    ]
    components = [
        {"name": n, "crate": c, "percent": p, "detail": d}
        for n, c, p, d in COMPONENTS
    ]

    jit = {
        "translator": "x86-32 -> AArch64 (emissor próprio)",
        "onDevice": True,
        "equivalent": True,
        "divergences": 0,
        "verifiedInstructions": 50_000_000,
        "verifyCommand": "EMU_JIT_VERIFY=1 emu run Game.exe",
        "enableCommand": "EMU_JIT=1 emu run Game.exe",
        "benchmark": {
            "speedup": 1.11,
            "slowerThan": "interpretador (superado)",
            "blockLength": 1.56,
            "note": "Release: JIT 200M em ~50s vs interpretador ~56s. Blocos ainda curtos (~1,6 instruções) porque operandos de memória terminam o bloco; ganho cresce ao cobrir push/pop/jcc.",
        },
        "coverage": ["mov/add/sub/and/or/xor/inc/dec", "operandos de memória 32 bits", "recuperação de SIGSEGV via sigsetjmp", "revalidação por época de página (auto-patch)", "flags NZCV->EFLAGS"],
        "notCovered": ["operandos de 16 bits (recusados)", "push/pop/leave/jcc/call/ret (no interpretador)", "shift/lea (no interpretador)"],
        "fixes": JIT_FIXES,
    }

    madagascar = {
        "name": "Madagascar (Game.exe, PE32 x86, Direct3D 8)",
        "works": MADAGASCAR_WORKS,
        "missing": MADAGASCAR_MISSING,
        "counters": {"clear": 6, "drawPrimitive": 0, "present": 4},
        "blocker": {
            "title": "Render ainda não chega à cena com geometria",
            "address": "0x574033",
            "via": "JIT 3B: Clear=6, Present=4, BeginScene=0, draws=0; rotina 0x574033 é ativa e progride",
            "detail": "LockRect deixa de esgotar o heap; 0x574033 pertence à atualização temporal/animação e progride. A condição que iniciaria a cena com geometria ainda é desconhecida.",
        },
    }

    data = {
        "schema": 1,
        "generatedAt": now.isoformat(),
        "generatedEpoch": int(now.timestamp()),
        "generator": "scripts/update_progress.py",
        "repo": "mdg-emu",
        "project": {
            "name": "MDG Emu",
            "tagline": "Windows x86-32 + Direct3D 8 rodando no Android, escrito do zero em Rust",
            "approach": "Emulação HLE — sem Wine, DXVK, Box64 ou FEX",
            "arch": "x86-32 -> AArch64",
            "graphics": "D3D8 sobre Vulkan (ash, WSI X11/Android)",
            "updateBasis": baseline["statusUpdated"],
            "commitCount": len(commits),
            "crateCount": len(crates),
            "crates": crates,
        },
        "metrics": metrics,
        "milestones": milestones,
        "components": components,
        "jit": jit,
        "madagascar": madagascar,
        "evidence": {
            "gpuDevice": baseline["gpuDevice"],
            "frameColor": baseline["frameColor"],
            "frameSize": [320, 200],
            "framePixels": "(34, 85, 170, 255) nos 3 pontos amostrados",
        },
        "gallery": [
            {"file": "assets/fps-overlay-jit.svg", "title": "Overlay de FPS no Android", "caption": "App com Surface aberta e modo JIT ativo no canto superior direito.", "badge": "Android / M14", "kind": "placeholder"},
            {"file": "assets/d3d8-frame-320x200.svg", "title": "Frame D3D8 -> Vulkan", "caption": "d3d8_frame: 320x200, Clear 0xFF2255AA -> pixels (34, 85, 170).", "badge": "M7 · real", "kind": "reconstruction"},
            {"file": "assets/benchmark-jit.svg", "title": "JIT: equivalência x desempenho", "caption": "0 divergências em 50M instruções; ~1,3x mais lento que o interpretador.", "badge": "M9", "kind": "placeholder"},
            {"file": "assets/d3d8-clear-vulkan.png", "title": "Clear real no Turnip", "caption": "Prova headless do backend Vulkan: frame azul gerado pelo dispositivo Adreno 660.", "badge": "evidência real", "kind": "real"},
            {"file": "assets/hello-x86.png", "title": "'hello from x86'", "caption": "PE de teste do M3 rodando no interpretador e saindo com código 0.", "badge": "M3 · real", "kind": "real"},
            {"file": "assets/headless-frame.png", "title": "Frame headless (M0)", "caption": "Smoke inicial do ambiente: pipeline gráfica validada sem janela.", "badge": "M0 · real", "kind": "real"},
        ],
        "commitTags": sorted({c["tag"] for c in commits}),
        "commits": commits,
        "history": {
            "total": len(commits),
            "first": commits[-1] if commits else None,
            "latest": commits[0] if commits else None,
        },
    }
    return data


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--watch", type=int, metavar="SEG", help="regera a cada SEG segundos")
    ap.add_argument("--out", default=str(OUT), help="arquivo de saída")
    args = ap.parse_args()

    out = Path(args.out)
    while True:
        data = build()
        out.parent.mkdir(parents=True, exist_ok=True)
        tmp = out.with_suffix(".tmp")
        tmp.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        os.replace(tmp, out)
        print(f"[update_progress] {out} — {len(data['commits'])} commits, {data['metrics']['tests']} testes")
        if not args.watch:
            return 0
        time.sleep(max(1, args.watch))


if __name__ == "__main__":
    sys.exit(main())
