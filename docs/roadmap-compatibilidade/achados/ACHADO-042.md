# ACHADO-042: Hacks e compressões semânticas por jogo — TIMER_MIN_FRAMES_AFTER_CREATION=10 calibrado no Batman atrasa todos os timers, mmioOpenA sintetiza WAV silencioso em arquivo ausente, GetVolumeInformationA hardcode "BATMAN"/"BMAN"/CDFS para D:

**Categoria:** Win32
**Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** M
**Áreas de impacto:** compatibilidade / timing
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

- `timeSetEvent` (MSDN): dispara o callback após `uDelay` ms (period mínimo 1 ms + resolução de `timeBeginPeriod`) — sem gate por frames apresentados.
- `mmioOpen` (MSDN): devolve `HMMIO` NULL quando o arquivo não abre — **o jogo trata o erro**; sintetizar conteúdo é comportamento que o Windows não tem.
- `GetVolumeInformationA` (MSDN): devolve o volume label e o serial do disco real; CD-checks da era comparam esses valores (SafeDisc/SecuROM usam exatamente essa API) ou leem arquivos marcados do CD.

## Estado atual no código

- **Gate de timers por frames:** `crates/emu-core/src/lib.rs:2700-2707` — `TIMER_MIN_FRAMES_AFTER_CREATION: u64 = 10` com justificativa "Calibrado no Batman: o SND cria o timer no frame 2 (insn ~29,3M) e o callback quebra o boot se disparar no mesmo frame… N=10 atrasa o 1º disparo para ~frame 12". O gate em `fire_due_timers` (`crates/emu-core/src/lib.rs:4849`, condição em `4862-4871`) exige `frames >= created_frame + TIMER_MIN_FRAMES_AFTER_CREATION` — vale para **todos** os timers, de qualquer jogo.
- **mmioOpenA sintetizando WAV:** `crates/emu-core/src/lib.rs:550` (`mmio_open_a`) — para `.wav` não resolvido no overlay (`562-599`), escreve um RIFF/WAVE PCM de 1 s (22050 Hz, mono, 16 bits) no overlay e abre; contadores `MMIO_OPEN_SYNTH`/`MMIO_OPEN_HIT` (`59-69`) e dump `[mmio] open_hit/open_synth` via `mmio_open_stats` (`6684-6686`). Justificado no código/STATUS (Antz `CDAUDIO\*.WAV` ausente causava fault NULL no loader de som).
- **GetVolumeInformationA hardcode:** `crates/emu-win32-core/src/lib.rs:1936-1958` (`get_volume_information_a`) — raiz começando com `D`/`d` → volname `"BATMAN"`, fs `"CDFS"`, serial `0x424D414E` ("BMAN"); senão `"GAME"`/`"NTFS"`. Proveniência: commit `d14818b` ("Batman: Vengeance — PRIMEIRO RENDER (tela da Ubisoft)").

## O que está errado / faltando e por quê

1. Gate de frames é correção de **sintoma**: todo timer de multimídia atrasa ≥ 10 frames apresentados após a criação, independente do jogo — jogos de baixo FPS no boot atrasam todos os timers de áudio; a causa real (o relógio virtual dispara o timer de 10 ms após ~30 mil instruções, no meio do SND init) não é tratada.
2. `mmioOpenA` sintetizando silêncio mascara **instalação incompleta**: o usuário ouve silêncio sem saber que falta arquivo (o Windows devolveria NULL e o jogo trataria); é decisão de compatibilidade legítima, mas sem diagnóstico visível.
3. `GetVolumeInformationA` com label/serial de **um** jogo: qualquer outro jogo com CD-check por volume-label/serial recebe dados errados — o mesmo antipadrão do item 1 (hack calibrado num jogo, escondido em código genérico). O serial não é derivado do ISO montado (o PVD do ISO9660 já é parseado pelo emu-vfs — seria possível derivar determinístico).
4. Mesma família antipadrão confirmada pelo Crítico: `EMU_DUMP_READS` com path de host fixo dentro de `read_file` (`crates/emu-win32-core/src/lib.rs:3275-3282`) — hacks de diagnóstico/calibração morando no caminho de produção.

## Passo a passo de implementação

1. **Gate de timers → critério de fase:** substituir o gate por frames por "timer ativo só após o entry point concluir / após os `DllMain`s" (flag de fase da machine, já existe contabilidade de módulos carregados); como mitigação de relógio, tornar o início do relógio virtual menos agressivo (escalonar `now_micros` nos primeiros frames); manter o gate atual apenas atrás de flag de compatibilidade por jogo (`compat.timer_frame_gate`).
2. **mmioOpenA:** manter a síntese, mas torná-la observável — log de aviso no app (lista de WAV sintetizados via `mmio_open_stats`, já existe o par (hit, synth)); opção de política (`EMU_MMIO_SYNTH=off`) para diagnóstico; contar por caminho (não só total).
3. **GetVolumeInformationA:** derivar label/serial do `IsoImage` montado (PVD do ISO9660: Volume Identifier; serial sintético determinístico por hash do volume descriptor); mover o caso Batman para override por-jogo (o projeto já tem mecanismo de overrides/seeds); fallback `"GAME"`/`"NTFS"` para discos sem ISO.
4. **Categoria de hacks:** consolidar esses casos numa camada de compatibilidade por jogo (ex.: `compat_overrides`) em vez de constantes/hardcodes espalhados — mesma recomendação do Crítico para o antipadrão.

## Dependências

- Nenhum achado bloqueia; interage com ACHADO-034 (fila de timers do user32 — o gate atual é só de winmm/timeSetEvent; não espalhar o gate para o novo caminho).
- Item 3 depende de acesso ao `IsoImage` montado pela `FileTable` (emu-vfs já parseia o PVD).

## Critérios de aceite

- `cargo test -p emu-core` (estende `crates/emu-core/tests/win32_timers.rs`): timer de 10 ms criado no frame 0 de um boot sintético sem a flag de compat dispara **antes** de 10 frames apresentados (gate de fase); com a flag Batman, o comportamento atual é preservado (10 frames).
- `mmio_open_stats`: abrir `.wav` ausente → `synth` incrementa e um aviso é logado; com `EMU_MMIO_SYNTH=off` → `mmioOpenA` devolve 0 (NULL) e o caminho de erro do jogo é exercido.
- `cargo test -p emu-core` (novo teste de volume): ISO sintética com PVD label "MEUGAME" → `GetVolumeInformationA("D:\\")` devolve `"MEUGAME"`, fs `CDFS` e serial determinístico (estável entre runs); disco `C:` → não-BATMAN.
- Batman continua bootando (flag de compat ativa); Antz continua tocando silêncio nos `CDAUDIO` ausentes (política default) com o contador visível.

## Como testar

- `cargo test -p emu-core` (estende `win32_timers.rs`; novo `win32_volume.rs`).
- Cenário sintético 1 (fase): machine com timer criado antes do entry point concluir → callback só após a fase de boot; medir `created_frame` vs frame do 1º disparo.
- Cenário sintético 2 (mmio): `mmioOpenA("C:\\CDAUDIO\\FALTA.WAV")` → verificar sintetização (open_synth) e conteúdo RIFF válido; depois de fechar, segunda abertura é `open_hit` (overlay tem o arquivo).
- Cenário sintético 3 (volume): ISO 9660 mínima com label conhecido montada no VFS; `GetVolumeInformationA` compara label/fs/serial; repetir com ISO de label diferente → serial muda de forma determinística (mesma ISO → mesmo serial).
- Regressão: Batman (boot completo com SND), Antz (sons do menu via mmio), Madagascar (drain de load) — boots de 3 bi de instruções com `EMU_TRACE` e `EMU_PROF` (dump `mio]`).

## Riscos e armadilhas

- Remover o gate de frames sem o critério de fase reabre o crash do boot do Batman (SND init: "SND sem estado → NULL+3" documentado em `fire_due_timers`) — os dois passos precisam pousar juntos, com flag de compat para rollback.
- Derivar serial do PVD: ISOs relabeladas (regrabadas) mudam o serial — CD-checks que pinam serial original podem falhar; o override por jogo cobre os casos conhecidos.
- A síntese mmio é intencional (STATUS documenta a decisão): não removê-la sem política; o objetivo é torná-la diagnosticável, não eliminá-la.
- `GetVolumeInformationA` sem ISO montada (jogo instalado no HD virtual): devolver o fallback `"GAME"`/`"NTFS"` — não herdar o label do último CD montado.

## Referências

- MSDN `timeSetEvent`, `timeBeginPeriod`.
- MSDN `mmioOpen`, formato RIFF/WAVE.
- MSDN `GetVolumeInformationA`, estrutura de volume ISO 9660 (Primary Volume Descriptor, Volume Identifier).

## Fontes internas

- `analysis/investigador-win32.md` — ACHADO-W32-25, W32-26.
- `analysis/investigador-transversal.md` — ACHADO-RQ-22 (hardcode BATMAN/BMAN), §Omissões/reforço do Crítico sobre antipadrão.
- `analysis/critico-win32.md` — vereditos W32-25/26 (CONFIRMADO) + Omissão 5 (`GetVolumeInformationA` como mesmo antipadrão) e nota de correção do range.
- Código: `crates/emu-core/src/lib.rs:59-69, 550, 562-599, 2700-2707, 4849-4871, 6684-6686`; `crates/emu-win32-core/src/lib.rs:1936-1958, 3265-3282`; proveniência `git log d14818b`.
