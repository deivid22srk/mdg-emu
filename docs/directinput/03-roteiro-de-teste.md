# 03 — Roteiro de teste (aparelho) e evidência headless

## Headless (CI/local — sem aparelho) — já automatizado

```sh
# 1. compilar o emulador e o probe
cargo build -q -p emu-cli --profile fastdev
zig cc -target x86-windows-gnu -O2 -nostdlib -Wl,--entry=start \
  -Wl,--subsystem,console tests/src/dinput_probe.c -lkernel32 \
  -o tests/dinput_probe.exe

# 2. rodar o probe DENTRO do emulador com o roteiro do pad
EMU_PAD_SCRIPT=tests/dinput_probe_script.txt EMU_BUDGET=800000000 \
  ./target/fastdev/emu run tests/dinput_probe.exe
# exit 0 = A1..A7/A9 passaram; códigos 10..23 = critério quebrado
# (ver tabela no cabeçalho de tests/src/dinput_probe.c)

# 3. suíte de testes do núcleo
cargo test --workspace
```

O log `[pad-latency] amostras=N mediana_ms=X p99_ms=Y` no fim do run é a
evidência do A9 (falha acima de 16 ms / 40 ms). Tres runs locais:
mediana 0,001–0,002 ms, p99 0,95–1,28 ms.

## No aparelho (usuário — A6/A9/A10/A12/A14 de verdade)

1. **Instalar o APK** da rodada (`apk-latest`).
2. **Modo Gamepad (padrão)**: abrir Controles → "Modo de saída do
   gamepad" → Gamepad (DirectInput). Entrar num jogo com menu.
3. **Menu**: navegar com o D-pad do Virtual Gamepad. Se o jogo for
   dirigido a teclado (menu do Antz), usar o modo Teclado/Mouse para
   aquele jogo — é o caminho legítimo (A11), não a farsa antiga.
4. **Jogo com joystick**: conferir que cada botão (A/B/X/Y/L/R/Start/
   Select/L3/R3/LT/RT), cada direção do D-pad e os dois analógicos
   produzem a ação correta (A6).
5. **Zero teclado (A7)**: com o modo Gamepad, o teclado virtual deve
   ficar morto para ações do gamepad — nenhum texto/tecla aparece
   respondendo ao pad.
6. **Ciclo de vida (A10)**: pausar/retomar, girar o aparelho, jogar o app
   pro segundo plano e voltar, perder o foco (diálogo) — nenhum botão
   pode ficar preso.
7. **Hot-plug (A8)**: ligar/desligar o Virtual Gamepad nas configurações
   com o jogo aberto — o dispositivo deve sumir/reaparecer na
   re-enumeração do jogo (se o jogo não re-enumera, registrar o
   comportamento no relatório).
8. **Gamepad físico (A12)**: conectar um controle físico e repetir —
   o físico continua funcionando e não aparece dispositivo duplicado.
9. **Madagascar (A14)**: seção 04.

Logar tudo com `adb logcat | grep -i mdg` e anexar ao relatório da
rodada; o que não rodar fica `NÃO EXECUTADO` com motivo.
