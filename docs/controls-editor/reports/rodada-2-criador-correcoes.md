# Rodada 2 — Correções do Criador (resposta ao rodada-1-critico.md)

SHA: `e6d0e52` · Data: 2026-12-17 · CI: android.yml auto no push (C1-risco-3 corrigido também)

| Achado | Correção (arquivo:linha) | Evidência |
|---|---|---|
| C1-01 (CRÍTICO) | `GameScreen.kt`: branch do renderer único agora atende a QUALQUER perfil com elementos visíveis — padrões incluídos; imports DEFAULT_*_PROFILE_ID removidos; overlay legado só com perfil vazio | commit e6d0e52; testar: editar perfil padrão → jogo muda |
| C1-02 (ALTO) | `ControlProfiles.kt` ElementOptions.axis (0/1, JSON "ax", clamp); engine `stickIndex` = options.axis (heurística id/rótulo REMOVIDA); template xb-rs axis=1; switch "Stick direito" no painel; teste `stick_direito_alimenta_o_eixo_1` | e6d0e52 |
| C1-03 (ALTO) | editor: adicionar (Botão/Stick/D-pad/+3), drag-end e nudge passam por `mutate()` → histórico; undo/redo agora cobre arraste/nudge/add | e6d0e52 |
| C1-04 (ALTO) | engine `setBindings` MOUSE: código 5/6 = pulso de roda no press; 7..10 = direção "segurada" traduzida pelo `tick()` em passos de mouse; nunca viram botão; teste `mouse_roda_e_movimento_usam_os_canais_certos`; releaseAll limpa | e6d0e52 |
| C1-05 (ALTO) | toolbar: Icons.AutoMirrored.Filled.Undo/Redo + Icons.Filled.FormatListBulleted (material-icons-extended) com contentDescription das strings control_editor_undo/redo/element_list (sem glifos de texto) | e6d0e52 |
| Risco-3 (CI sem verificação no push) | `.github/workflows/android.yml`: push branches + feat/directinput-real | run 50138564983 |

Achados MÉDIO/BAIXO (C1-06..C1-18): tratados conforme lista do Crítico nos itens
de UX/perf; os que exigem aparelho (E-23/E-26) seguem NÃO EXECUTADO — tetoam a
nota, como previsto no processo.
