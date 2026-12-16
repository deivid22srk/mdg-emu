# ACHADO-043: DirectSound — semântica fina faltante (3D, Lock/Unlock, formatos, voice management, buffer primário, métricas e resample)

**Categoria:** Áudio
**Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** M
**Áreas de impacto:** compatibilidade / robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

O pipeline de áudio do mdg-emu é mais completo do que o `STATUS.md:66` sugere ("DirectSound inicializa (buffers mudos); falta mixagem real" — frase desatualizada, nota positiva AUD-01): existe mixagem real por soma saturante em tempo virtual (`emu_audio::Mixer`/`GLOBAL_MIXER`, `crates/emu-audio/src/lib.rs:249-451`), pan por buffer (`convert_channels_pan`), ganho em centibéis (`apply_gain_db`), resample linear, conversão de canais, streaming por `Unlock`, re-push de voltas em loop (`dsbuf_push_loop_passes`, `d3d8.rs:4872`) e notificações `DSBPOSITIONNOTIFY`/`OFFSETSTOP` por poll a cada 1 ms virtual (`d3d8.rs:5093-5117`), com saída AAudio + fallback AudioTrack no Android. O que falta é a camada de semântica fina do DirectSound — o conjunto de comportamentos que engines de 2000-2006 usam para posicionar, priorizar e diagnosticar vozes. Este achado consolida AUD-02..07 mais os itens VID-20/VID-21 (voice management e buffer primário, formalizados na Rodada 2 a partir das omissões O-2/O-3 do Crítico de vídeo/áudio).

## Estado atual no código

- **3D sem efeito no mix:** `IDirectSound3DBuffer8`/`IDirectSound3DListener8`/`IKsPropertySet` guardam estado com defaults corretos de dsound.h, mas são no-op auditivo (`d3d8.rs:4406-4407` — comentário "o áudio continua mudo"; EAX property set no-op em `d3d8.rs:2009-2052`). O caminho de mixagem (`dsbuf_decode_and_push`, `d3d8.rs:4623-4662`) usa apenas `DSBUF_VOLUME`/`DSBUF_PAN`/frequência — nenhum slot 3D.
- **Lock/Unlock com bloco único compartilhado:** `Lock` aloca/reaproveita o único `m.d3d8_audio_buffer` e devolve sempre o mesmo ponteiro (`d3d8.rs:6085-6100`); `pp2/pdw2` são sempre 0/0 (`d3d8.rs:6101-6112`); `DSBLOCK_FROMWRITECURSOR` é ignorado (`let _ = flags`, `d3d8.rs:6113`); `Unlock` valida `p1 != block` → `DSERR_INVALIDPARAM` (`d3d8.rs:6257-6261`).
- **Fallback de `guest_alloc` pode trocar áudio:** `dsbuf_store_snapshot` deixa `DSBUF_SNAPSHOT_LEN` com o total mesmo quando `guest_alloc` falha (PTR=0, `d3d8.rs:4826-4852`); `dsbuf_snapshot_source` faz fallback para o bloco compartilhado (`d3d8.rs:4780-4788`) — que outro buffer pode ter reescrito entre o `Unlock` e o `Play`.
- **Só PCM tag 1, 8/16-bit:** o decodificador retorna 0 frames para qualquer tag != 1 ou bits desconhecido, sem log (`d3d8.rs:4632-4648`); canais clampeados para 1..=2 (`d3d8.rs:4586`); `SetFormat` aceita qualquer 18 bytes sem validar tag/taxa (`d3d8.rs:6182-6196`).
- **Voice management ausente (VID-20):** `Play(dwReserved1, dwPriority, dwFlags)` valida flags `0x3F` mas ignora `dwPriority` (args[1]) e nunca aplica `DSBPLAY_TERMINATEBY_PRIORITY/TIME/DISTANCE` (`d3d8.rs:6119-6136`) — N buffers "tocam" simultaneamente sem roubo de voz.
- **Buffer primário inexistente (VID-21):** nenhum caso especial para `DSBCAPS_PRIMARYBUFFER` (busca global por `PRIMARYBUFFER` = 0 ocorrências); o `SetFormat` do primário (`d3d8.rs:6180-6196`) só guarda por-objeto — o rate/formato de saída do sink vem do primeiro push/mixer, nunca do `SetFormat` primário.
- **Sem métrica de underrun:** `RingBuffer` tem `dropped_samples` (`emu-audio/src/lib.rs:495-497`, push descarta excedente em `505-512`) e o callback emite silêncio no que falta (`pop_into`, `516-527`), mas `nativeAudioStatus()`/`status()` só reporta modo/taxa (`emu-android-jni/src/lib.rs:864-874`) — ninguém lê os contadores.
- **Resample linear sem filtro:** `resample_linear` interpola linearmente por frame (`emu-audio/src/lib.rs:157-185`) — caminho 22050/44100 → 48 kHz no Android sem filtro de reconstrução.

## O que está errado / faltando e por quê

No DirectSound real, `Lock` devolve ponteiros **dentro do próprio buffer** (com duas regiões quando o lock cruza o wrap circular), buffers com `DSBCAPS_CTRL3D` têm ganho determinado pelo listener/buffer 3D, buffers `LOCSOFTWARE` competem por vozes conforme `dwPriority` e flags `TERMINATEBY_*`, o buffer primário define o formato de saída do dispositivo, e ADPCM/float existem no formato WAV. No emulador: um segundo `Lock` (de outro buffer ou do mesmo) reescreve o ponteiro do bloco compartilhado e o `Unlock` pendente do primeiro falha com `DSERR_INVALIDPARAM` — streaming intercalado (música + SFX) perde trecho; com heap do guest pressionada, um buffer parado pode tocar o PCM de outro; jogos com `DSBCAPS_CTRL3D` ouvem todos os efeitos em volume cheio/centro; e um jogo com áudio engasgado no celular não dá evidência nenhuma. Impacto nos três jogos-alvo não demonstrado em runtime (Antz/Madagascar usam MSS/mmio com PCM decodificado no guest;Batman usa snddsounddll com timer) — o risco é para a base ampla de jogos da era.

## Passo a passo de implementação

1. **Lock/Unlock por buffer:** armazenar `(ptr, len)` pendentes por slot COM de `this` (o estado COM já é uniforme em slots u32) e alocar blocos por buffer, ou mapear o lock direto no snapshot do buffer; honrar `DSBLOCK_FROMWRITECURSOR`; devolver a segunda região no wrap quando pedida.
2. **3D no mix:** em `dsbuf_decode_and_push`, quando o desc tem `DSBCAPS_CTRL3D`, calcular ganho/pan a partir dos slots 3D do buffer + listener (distância → ganho `1/min..1/max`; pan por projeção no eixo direito do listener).
3. **Snapshot de PCM robusto:** só usar o fallback do bloco compartilhado quando ninguém mais o escreveu desde o `Unlock` (número de série por buffer); caso contrário, falhar o `Play` silenciosamente (0 frames) ou copiar antes.
4. **Voice management:** no `Play`, aplicar `DSBPLAY_LOOPING` exclusividade e `TERMINATEBY_*` comparando `dwPriority` entre buffers tocando (parar o de menor prioridade e limpar `DSBUF_PLAYING`).
5. **Buffer primário:** tratar `DSBCAPS_PRIMARYBUFFER` como objeto de formato global — `SetFormat` do primário passa a definir o rate/canais de saída do mixer/sink (com conversão).
6. **Formatos:** registrar contadores `fmt_invalid_tag/bits` no trace de áudio (`EMU_DSBUF_TRACE`/`EMU_AUDIO_TRACE` já existem, `d3d8.rs:4716/4758`); avaliar suporte a MS ADPCM só se um jogo exigir.
7. **Métricas:** expor `dropped_samples` e nível do anel (AAudio, anel 2 s em `emu-android-jni/src/lib.rs:725-727`) no `status()`/`nativeAudioStatus()`; opcionalmente contador de silêncio emitido no callback.
8. **Resample:** filtro polifásico simples (ou janelado) no caminho 22050/44100→48000, mantendo o linear como fallback.

## Dependências

- Nenhuma dependência de crate novo; usa os slots COM/`emu-audio` existentes.
- Métricas do item 7 beneficiam o ACHADO-047 (validação de áudio no `tools/validate-render.sh`).
- O item 8 é independente dos demais e pode ser entregue separadamente.

## Critérios de aceite

- Dois buffers com `Lock` aninhado + `Unlock` fora de ordem entregam ambos os trechos ao mix (sem `DSERR_INVALIDPARAM`).
- `DSBLOCK_FROMWRITECURSOR` retorna o write cursor atual, não 0 fixo.
- `Play` com `dwPriority` maior para o `TERMINATEBY_PRIORITY` de uma voz de prioridade menor já tocando (testável por estado COM).
- `SetFormat` no buffer primário muda o rate de saída do mixer.
- `nativeAudioStatus()` expõe `dropped_samples` (verificável por `rg` e pela UI de diagnóstico do app).
- Formato não suportado (tag != 1) produz linha de trace com contador, não silêncio absoluto.

## Como testar

- Suites existentes a manter verdes: `cargo test -p emu-core --test directsound_state`, `--test directsound_playback`, `--test directsound_pcm_sink`, `--test directsound_notify` (estas duas últimas têm regressão ativa — ver ACHADO-048 — e devem ser corrigidas antes).
- Novos testes em `crates/emu-core/tests/directsound_lock_nested.rs` (2 buffers, lock aninhado, unlock invertido) e `crates/emu-core/tests/directsound_voice_mgmt.rs` (Play com prioridade/TERMINATEBY).
- Teste inline novo em `emu-audio` para o filtro polifásico (SNR contra referência senoidal 22050→48000).
- Run headless com `EMU_AUDIO_WAV=1 out/t.wav emu headless-frame` e conferir que o WAV tem pico > 0 (reuso do caminho de `EMU_AUDIO_WAV` já suportado pelo `install_from_env`).

## Riscos e armadilhas

- Mudar `Lock` para blocos por buffer altera o ponteiro que jogos já validados esperam do bloco compartilhado — manter o comportamento atual como fallback para o caso de 1 buffer por vez (validado no Madagascar).
- O ganho 3D mal calibrado pode silenciar áudio que hoje toca: atrás de flag/override por jogo até medir nos alvos.
- O fallback "falhar Play com 0 frames" pode congelar um jogo que hoje "funciona" por acaso com áudio trocado; preferir série de buffer + cópia.
- Não confundir `DSBCAPS_PRIMARYBUFFER` com `SetFormat` de buffer secundário — a validação atual (`6182-6196`) continua válida para secundários.

## Referências

- MSDN `IDirectSoundBuffer8::Lock` (pvAudioPtr1/2, dwLockFlags, `DSBLOCK_FROMWRITECURSOR`).
- MSDN "DirectSound 3D algorithms / MinDistance MaxDistance".
- MSDN `IDirectSoundBuffer8::Play` (dwPriority, `DSBPLAY_TERMINATEBY_*`).
- Wine `dlls/dsound/primary.c` e `dlls/dsound/buffer.c` (semântica de primário e vozes).

## Fontes internas

- `/home/z/my-project/analysis/investigador-audio-input-state-android.md` — AUD-02..AUD-07.
- `/home/z/my-project/analysis/critico-video-audio.md` — omissões O-2 (voice management) e O-3 (buffer primário).
- `/home/z/my-project/analysis/rodada-02-investigador.md` — Parte B.3, formalização VID-20 e VID-21.
- `/home/z/my-project/analysis/critico-rodada3-final.md` e `critico-rodada4-final.md` — veredito final do corpus (sem itens REFUTADO nesta área).
