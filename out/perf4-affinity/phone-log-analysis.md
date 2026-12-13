# Análise do log do celular — onde o JIT roda? (frente perf4-affinity)

## Arquivos examinados

| arquivo | linhas | o que é |
|---|---|---|
| `~/workspace/user/files/ppp12_12-18-56-36_227_1_0ub0.txt` | 51.545 | logcat da corrida do vídeo V2 (APK 72e4f83), FPS 28–38 → 13–16 |
| `07_12-06-06-23_500_6_4lxy.txt` | 133 | log anterior |
| `07_12-06-59-35_439_10_uwzk.txt` | 259 | log anterior |
| `08_12-12-30-14_557_5_hrwa.txt` | 2.315 | log anterior |
| `08_12-13-34-11_597_1_8b0q.txt` | 3.529 | log anterior |
| `09_12-07-55-43_233_6_wnhs.txt` | 4.385 | log anterior |

## O que o ppp12 contém (contagem por tag)

| tag | linhas | conteúdo |
|---|---|---|
| qdgralloc / AdrenoUtils | 13.728 cada | `GetGpuPixelFormat: No map for format: 0x38` + falha de validação de layout — o problema conhecido do gralloc 4×4 |
| GraphicBufferAllocator / Gralloc4 / AHardwareBuffer | 6.864 cada | alocações gralloc falhando (mesma causa) |
| BufferQueueProducer | 1.722 | disconnects da SurfaceView |
| Surface | 1.719 | |
| VRI[MainActivity] | 26 | layout da janela |
| AdrenoVK-0 | 9 | driver Vulkan |
| vulkan | 3 | |
| AudioTrack | 3 | |
| OpenGLRenderer | 2 | `Unable to match the desired swap behavior` |
| om.mdgemu.debug | 1 | aviso de finalizer do GC |
| Choreographer | 1 | `Skipped 34 frames!` (última linha) |

Janela de tempo: 1797112599.818 → 1797112680.743 ≈ 81 s. Cabeçalho
confirma o aparelho: `motorola edge 30 fusion`, `tundra`, SDK 34.

## O que o ppp12 NÃO contém — e por quê

Buscas com zero ocorrências em todos os 6 logs: `cpu`, `sched`,
`migrat`, `affinity`, `thermal`, `freq`, `cpufreq`, `temperature`,
`battery`, `EMU_`, `JIT`, `sched_getcpu`, `CpuStat`, `jit_cpu`,
`Present`, `draws`, `ticks`, `instr`, `rust`, `mdg-emu`.

Duas razões independentes, ambas verificadas:

1. **O APK 72e4f83 é anterior à instrumentação.** `git merge-base
   --is-ancestor 72e4f83 d3ca95c` = sim: a amostragem de CPU
   (`CpuStat`/`sample_cpu`, commit d3ca95c "diag(perf3)") entrou 32
   commits DEPOIS do APK do vídeo V2. Nenhuma linha de CPU poderia
   existir nesse log.
2. **O canal de saída nunca foi o logcat.** O `LogStore` do app
   (`android/app/src/main/java/com/mdgemu/data/LogStore.kt`) é
   em-memória (400 linhas, tela "Sobre" + exportação) e nunca escreve
   no logcat; o `eprintln` do Rust também não chega ao logcat no
   Android. O arquivo ppp12 é uma captura de logcat — por construção,
   ele não pode conter o resumo de CPU nem o `present_status`.

## Conclusão (o que os logs provam e o que não provam)

- **Não provam** onde a thread do JIT roda (X1/A78/A55), nem migração,
  nem frequência, nem temperatura: o dado simplesmente não existe em
  nenhum log enviado.
- **Não provam** throttling nem o contrário, pelo mesmo motivo.
- O que provam é só o que já se sabia: gralloc 4×4 falhando em massa
  (6.864 alocações) e disconnects de SurfaceView — problemas de
  apresentação, não de placement de CPU.

O experimento que decide é o próximo APK com a instrumentação desta
frente (CpuStat com `migr:` + clusters + `nativeCpuStatus` no stop, e
a afinidade opt-in): uma corrida sem afinidade e uma com
`EMU_AFFINITY=prime` (ou `nativeSetAffinity("prime")`), comparando
FPS + o resumo de CPU do log exportado do app.
