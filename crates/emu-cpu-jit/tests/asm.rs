//! Testes de baixo nível do emissor AArch64 e do tradutor de blocos.

use emu_api::cpu::Registers;

#[test]
fn emissor_mov_imm_w() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.mov_imm_w(0, 0x1234_5678);
    // MOVZ W0, #0x5678 ; MOVK W0, #0x1234, LSL #16
    assert_eq!(a.code.len(), 2);
    assert_eq!(a.code[0], 0x5280_0000 | (0x5678 << 5));
    assert_eq!(a.code[1], 0x7280_0000 | (1 << 21) | (0x1234 << 5));
}

#[test]
fn tradutor_gera_eip_final() {
    use emu_cpu_jit::block::translate;
    // mov eax, 5 ; add eax, 3  -> cobre 8 bytes
    let code = [0xB8u8, 0x05, 0x00, 0x00, 0x00, 0x83, 0xC0, 0x03];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.x86_len, 8);
    // Termina com MOVZ/MOVK (eip=0x1008) + STR + RET.
    assert!(blk.code.len() >= 3);
    assert_eq!(*blk.code.last().unwrap(), 0xD65F_03C0); // ret (X30)
}

#[test]
fn emissor_lsl_imm_codifica_ubfm_correto() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.lsl_imm_w(4, 4, 3);
    // UBFM W4, W4, #29 (immr), #28 (imms)  => 0x531D7084
    assert_eq!(a.code[0], 0x531D_7084);
}

#[test]
fn tradutor_jmp_rel32_termina_no_alvo() {
    use emu_cpu_jit::block::translate;
    // mov eax,1 ; jmp rel32 +5 -> 0x100F (next_eip 0x100A + 5)
    let code = [
        0xB8u8, 0x01, 0x00, 0x00, 0x00, 0xE9, 0x05, 0x00, 0x00, 0x00,
    ];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    // MOVZ W10, #0x100F no epílogo.
    assert!(blk.code.contains(&(0x5280_0000 | (0x100F_u32 << 5) | 10)));
}

#[test]
fn tradutor_jcc_rel32_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // cmp eax,ebx ; je rel32 +0 ; nop
    let code = [0x39u8, 0xD8, 0x0F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3, "cmp, je rel32 e nop devem ser traduzidos");
    assert_eq!(blk.x86_len, 9);
}

#[test]
fn tradutor_jcc_be_apos_add_cai_no_interpretador() {
    use emu_cpu_jit::block::translate;
    // add eax,ebx ; jbe +1 : `Be` não tem código ARM único sobre ADD
    // (CF||ZF), então o bloco termina antes do `jcc`.
    let code = [0x01u8, 0xD8, 0x76, 0x01, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert_eq!(blk.x86_len, 2);
}

#[test]
fn tradutor_jcc_apos_or_cai_no_interpretador() {
    use emu_cpu_jit::block::translate;
    // or eax,ebx ; jne +1 : `or`/`xor` zeram o rastreio de flags por
    // conservadorismo (o `xor` usa `EOR` sem `S`, então NZCV fica obsoleto;
    // o `or` é agrupado com ele).
    let code = [0x09u8, 0xD8, 0x75, 0x01, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert_eq!(blk.x86_len, 2);
}

#[test]
fn tradutor_jcc_apos_inc_cai_no_interpretador() {
    use emu_cpu_jit::block::translate;
    // inc eax ; jne +1 : `inc` preserva CF no x86 mas o `ADDS` do ARM o
    // altera, então as flags ficam inconsistentes para `jcc`.
    let code = [0x40u8, 0x75, 0x01, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert_eq!(blk.x86_len, 1);
}

#[test]
fn tradutor_jmp_para_inicio_do_bloco() {
    use emu_cpu_jit::block::translate;
    // jmp -2 na primeira instrução: alvo == início, bloco vazio, sem
    // progresso — rejeitado (deixado para o interpretador).
    let code = [0xEBu8, 0xFE];
    let regs = Registers::default();
    assert!(translate(&code, 0x1000, &regs, false).is_err());
    // mov eax,5 ; jmp -7 -> 0x1000 (início): o bloco já progrediu, então o
    // `jmp` vira o terminador do bloco (2 instruções) e o epílogo encadeia
    // de volta ao início (a aresta de volta do loop quente — sem isso, cada
    // iteração voltaria ao despachante).
    let code = [0xB8u8, 0x05, 0x00, 0x00, 0x00, 0xEB, 0xF9];
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    assert_eq!(blk.chain_links.len(), 1, "o epílogo deve encadear");
}

#[test]
fn tradutor_dois_jcc_geram_dois_stubs() {
    use emu_cpu_jit::block::translate;
    // cmp eax,ebx ; je +1 ; jne +1 ; nop — dois desvios, dois stubs.
    let code = [0x39u8, 0xD8, 0x74, 0x01, 0x75, 0x01, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 4);
    // 1 `ret` do epílogo + 1 por stub.
    assert_eq!(
        blk.code.iter().filter(|&&w| w == 0xD65F_03C0).count(),
        3,
        "esperava 3 rets (epílogo + 2 stubs)"
    );
}

#[test]
fn tradutor_epilogo_e_stub_gravam_contagem_executada() {
    use emu_cpu_jit::block::translate;
    // cmp eax,ebx ; je +1 ; nop — 3 instruções traduzidas; se o `je` for
    // tomado, só 2 executaram. Ambas as contagens vão para o slot 14.
    let code = [0x39u8, 0xD8, 0x74, 0x01, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    // STR W10, [X0, #56] (slot 14): epílogo (3) + stub (2) = 2 ocorrências.
    // A contagem agora SOMA ao valor acumulado (`ldr`+`add`+`str`) em vez
    // de `movz`+`str` (ver `emit_chain`/encadeamento).
    let str_slot14 = 0xB900_0000 | (14 << 10) | 10;
    assert_eq!(
        blk.code.iter().filter(|&&w| w == str_slot14).count(),
        2,
        "epílogo e stub devem gravar a contagem no slot 14"
    );
    // ADD W10, W10, #3 (só o epílogo) e ADD W10, W10, #2 (só o stub).
    // ADD Wd, Wn, #imm: 0x11000000 | (imm << 10) | (rn << 5) | rd.
    assert_eq!(
        blk.code.iter().filter(|&&w| w == 0x1100_0D4A).count(),
        1,
        "só o epílogo deve somar 3"
    );
    assert_eq!(
        blk.code.iter().filter(|&&w| w == 0x1100_094A).count(),
        1,
        "só o stub deve somar 2"
    );
    // MOVZ W10, #2: só o KIND_SUB do `cmp` (o stub não usa mais MOVZ).
    assert_eq!(
        blk.code.iter().filter(|&&w| w == (0x5280_0000 | (2 << 5) | 10)).count(),
        1,
        "KIND_SUB do cmp"
    );
}

#[test]
fn tradutor_bloco_longo_com_jcc_no_meio() {
    use emu_cpu_jit::block::translate;
    // Sequência típica de corpo de laço: sem o `jcc`, o bloco terminaria no
    // `jne` com 3 instruções; com ele, o caminho reto inteiro vira um bloco.
    // mov eax,[esp+0x10] ; add eax,1 ; cmp eax,ebx ; jne +2 ; mov ecx,eax ;
    // add ecx,5 ; mov [esp+0x14],ecx (a escrita fica dentro do bloco)
    let code = [
        0x8Bu8, 0x44, 0x24, 0x10, // mov eax,[esp+0x10]
        0x83, 0xC0, 0x01, // add eax,1
        0x39, 0xD8, // cmp eax,ebx
        0x75, 0x02, // jne +2
        0x89, 0xC1, // mov ecx,eax
        0x83, 0xC1, 0x05, // add ecx,5
        0x89, 0x4C, 0x24, 0x14, // mov [esp+0x14],ecx
    ];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 7, "o bloco deve cobrir as 7 instruções");
    assert_eq!(blk.x86_len, 20); // 4+3+2+2+2+3+4
    assert!(blk.writes_mem, "o último mov escreve memória");
}

#[test]
fn tradutor_conta_instrucoes_nao_bytes() {
    use emu_cpu_jit::block::translate;
    // `mov eax, 5` + `mov ebx, 6` + `mov ecx, 7` (5 bytes cada; não afetam flags).
    // O orçamento é contado em **instruções** (3), não em bytes x86 (15).
    let mut code = vec![];
    for (reg, imm) in [(0xB8u8, 5u8), (0xBB, 6), (0xB9, 7)] {
        code.extend_from_slice(&[reg, imm, 0x00, 0x00, 0x00]);
    }
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.x86_len, 15, "bytes x86 cobertos");
    assert_eq!(blk.insn_count, 3, "instruções x86 cobertas");
}

// ---- Precise resume: push/pop/call/ret dentro do bloco ----

#[test]
fn tradutor_push_pop_nao_encerram_bloco() {
    use emu_cpu_jit::block::translate;
    // push eax ; pop ebx ; nop — antes cada um encerrava o bloco.
    let code = [0x50u8, 0x5B, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3, "push/pop devem ficar dentro do bloco");
    assert_eq!(blk.x86_len, 3);
}

#[test]
fn tradutor_escrita_no_meio_do_bloco() {
    use emu_cpu_jit::block::translate;
    // mov eax,5 ; mov [esp+0x10],eax ; add eax,1 ; nop
    let code = [
        0xB8u8, 0x05, 0x00, 0x00, 0x00, // mov eax,5
        0x89, 0x44, 0x24, 0x10, // mov [esp+0x10],eax
        0x83, 0xC0, 0x01, // add eax,1
        0x90, // nop
    ];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 4, "a escrita não deve mais encerrar o bloco");
    assert_eq!(blk.x86_len, 13);
    assert!(blk.writes_mem);
}

#[test]
fn tradutor_call_rel32_termina_no_alvo() {
    use emu_cpu_jit::block::translate;
    // mov eax,1 ; call rel32 +0 -> alvo 0x100A
    let code = [
        0xB8u8, 0x01, 0x00, 0x00, 0x00, 0xE8, 0x00, 0x00, 0x00, 0x00,
    ];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    // Epílogo grava o alvo (0x100A) como EIP final.
    assert!(blk.code.contains(&(0x5280_0000 | (0x100A_u32 << 5) | 10)));
    // O push do endereço de retorno: STR W6, [X5] (0xB900_00A6).
    assert!(blk.code.contains(&0xB900_00A6));
}

#[test]
fn tradutor_epilogo_call_marca_writes_mem() {
    use emu_cpu_jit::block::translate;
    // Epílogo real do jogo em 0x55f784 (run game-arm 47818749617):
    // mov -0x4(%ebp),%ecx ; pop %esi ; call 0x55b7cc.
    // O `call` empilha o endereço de retorno: o bloco ESCREVE memória.
    // O verificador diferencial (EMU_JIT_VERIFY) usa `writes_mem` para
    // pular a comparação — sem ele, o replay do interpretador lê a pilha
    // já alterada pelo `call` do JIT (o `pop %esi` relê o endereço de
    // retorno 0x55f78d) e acusa divergência falsa (esi 1252 vs 0x55f78d).
    let code = [
        0x8Bu8, 0x4D, 0xFC, // mov -0x4(%ebp),%ecx
        0x5E, // pop %esi
        0xE8, 0x3F, 0xC0, 0xFF, 0xFF, // call rel32 -> 0x55b7cc
    ];
    let regs = Registers::default();
    let blk = translate(&code, 0x55f784, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    assert_eq!(blk.x86_len, 9);
    assert!(blk.writes_mem, "o call empilha o endereço de retorno");
    assert!(blk.touches_mem);
}

#[test]
fn tradutor_call_indireto_marca_writes_mem() {
    use emu_cpu_jit::block::translate;
    // call [eax] — empilha o endereço de retorno como o call relativo.
    let code = [0xFFu8, 0x10];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert!(blk.writes_mem, "o call indireto empilha o endereço de retorno");
    assert!(blk.touches_mem);
}

#[test]
fn tradutor_ret_e_jmp_indireto_marcam_touches_mem() {
    use emu_cpu_jit::block::translate;
    // ret — desempilha o endereço de retorno (lê a pilha).
    let code = [0xC3u8];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert!(blk.touches_mem, "o ret lê a pilha");
    assert!(!blk.writes_mem);
    // ret 8 — idem.
    let code = [0xC2u8, 0x08, 0x00];
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert!(blk.touches_mem, "o ret imm lê a pilha");
    // jmp [eax] — lê o alvo da memória.
    let code = [0xFFu8, 0x20];
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert!(blk.touches_mem, "o jmp indireto lê o alvo da memória");
    assert!(!blk.writes_mem);
}

#[test]
fn tradutor_ret_usa_eip_dinamico() {
    use emu_cpu_jit::block::translate;
    // mov eax,1 ; ret — o ret grava o EIP desempilhado no slot 8 e o
    // epílogo NÃO deve sobrescrevê-lo.
    let code = [0xB8u8, 0x01, 0x00, 0x00, 0x00, 0xC3];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    // STR W6, [X0, #32] (slot 8): o ret gravando o EIP.
    assert!(blk.code.contains(&(0xB900_0000 | (8 << 10) | 6)));
    // STR W10, [X0, #32] seria o epílogo gravando o EIP — não pode existir.
    assert!(
        !blk.code.contains(&0xB900_200A),
        "o epílogo não deve gravar o EIP quando ele é dinâmico"
    );
}

#[test]
fn tradutor_call_indireto_e_jmp_indireto() {
    use emu_cpu_jit::block::translate;
    // call [eax] — 1 instrução, EIP dinâmico.
    let code = [0xFFu8, 0x10];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert!(!blk.code.contains(&0xB900_200A));
    // jmp [eax]
    let code = [0xFFu8, 0x20];
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert!(!blk.code.contains(&0xB900_200A));
}

#[test]
fn tradutor_ret_imm16() {
    use emu_cpu_jit::block::translate;
    // ret 8 — esp += 4 + 8 num único ADD imediato (12 <= 4095).
    let code = [0xC2u8, 0x08, 0x00];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert!(!blk.code.contains(&0xB900_200A));
    // ADD X3, X3, X10 (0x8B0A_0063) só aparece no caminho de imediato grande.
    assert!(!blk.code.contains(&0x8B0A_0063));
    // ret 0xFFFF — 4 + 0xFFFF não cabe em 12 bits: ADD #4 + ADD X3,X3,X10.
    let code = [0xC2u8, 0xFF, 0xFF];
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert!(blk.code.contains(&0x8B0A_0063));
}

#[test]
fn tradutor_guarda_de_fault_antes_de_cada_acesso() {
    use emu_cpu_jit::block::translate;
    // mov eax,[esp+0x10] ; add eax,1 ; mov [esp+0x14],eax — 2 acessos.
    let code = [
        0x8Bu8, 0x44, 0x24, 0x10, // mov eax,[esp+0x10] (pos 0, count 0)
        0x83, 0xC0, 0x01, // add eax,1 (pos 4, count 1)
        0x89, 0x44, 0x24, 0x14, // mov [esp+0x14],eax (pos 7, count 2)
    ];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    // STR W10, [X0, #52] (slot 13 = W_FAULT_INFO, valor empacotado):
    // 2 ocorrências, uma por acesso.
    let str_slot13 = 0xB900_0000 | (13 << 10) | 10;
    assert_eq!(
        blk.code.iter().filter(|&&w| w == str_slot13).count(),
        2,
        "um guarda por acesso à memória"
    );
    // MOVZ W10 com o valor empacotado (delta << 6) | count de cada acesso:
    // 1º acesso: delta 0, count 0 → 0. 2º acesso: delta 7, count 2 → 450.
    assert!(blk.code.contains(&(0x5280_0000 | (0_u32 << 5) | 10)));
    assert!(blk.code.contains(&(0x5280_0000 | (450_u32 << 5) | 10)));
    // STR W10, [X0, #56] (slot 14 = W_COUNT): só o epílogo (o guarda não
    // escreve mais a contagem aqui — ela vai empacotada no slot 13).
    let str_slot14 = 0xB900_0000 | (14 << 10) | 10;
    assert_eq!(
        blk.code.iter().filter(|&&w| w == str_slot14).count(),
        1,
        "só o epílogo grava a contagem no slot 14"
    );
    // ADD W10, W10, #3 (epílogo: total traduzido, somado ao W_COUNT).
    assert!(blk.code.contains(&0x1100_0D4A));
}

#[test]
fn tradutor_acesso_pilha_usa_ldur_stur() {
    use emu_cpu_jit::block::translate;
    // mov eax,[ebp-0x10] ; mov [ebp-0x14],eax — acessos [reg+disp] de 32
    // bits com disp pequeno devem usar LDUR/STUR (deslocamento no próprio
    // acesso) em vez do cálculo de EA completo (ldr + movz/movk + add).
    let code = [
        0x8Bu8, 0x45, 0xF0, // mov eax,[ebp-0x10]
        0x89, 0x45, 0xEC, // mov [ebp-0x14],eax
    ];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    // LDUR W6 (X_VAL), [X5 (X_EA), #-16]: 0xB8400000 | (0x1F0<<12) | (5<<5) | 6.
    assert!(
        blk.code.contains(&0xB85F_00A6),
        "o load [ebp-0x10] deve usar LDUR"
    );
    // STUR W6, [X5, #-20]: disp -20 → 0x1EC.
    assert!(
        blk.code.contains(&0xB81E_C0A6),
        "o store [ebp-0x14] deve usar STUR"
    );
    // Sem MOVZ/MOVK para o deslocamento (o EA completo não é calculado).
    // MOVZ W4, #0xFFF0 (disp -16 como u16) e MOVZ W4, #0xFFEC (-20).
    assert!(
        !blk.code.contains(&(0x5280_0000 | (0xFFF0_u32 << 5) | 4)),
        "não deve haver movz do disp -16"
    );
    assert!(
        !blk.code.contains(&(0x5280_0000 | (0xFFEC_u32 << 5) | 4)),
        "não deve haver movz do disp -20"
    );
}

#[test]
fn tradutor_push_grava_esp_depois_do_store() {
    use emu_cpu_jit::block::translate;
    // push eax — o store no guest deve vir ANTES do store do esp no array.
    let code = [0x50u8];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    let pos_store = blk
        .code
        .iter()
        .position(|&w| w == 0xB900_00A6) // STR W6, [X5]
        .expect("o push deve guardar o valor na pilha");
    let pos_esp = blk
        .code
        .iter()
        .position(|&w| w == 0xB900_1003) // STR W3, [X0, #16] (esp)
        .expect("o push deve guardar o esp");
    assert!(
        pos_store < pos_esp,
        "o esp só pode ser gravado depois do store no guest"
    );
}

#[test]
fn tradutor_escrita_absoluta_na_propria_pagina_encerra_bloco() {
    use emu_cpu_jit::block::translate;
    // mov [0x1000],eax ; nop — a escrita mira a própria página do bloco.
    let code = [0x89u8, 0x05, 0x00, 0x10, 0x00, 0x00, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(
        blk.insn_count, 1,
        "auto-patch com fall-through encerra o bloco"
    );
    assert_eq!(blk.x86_len, 6);
    // mov [0x3000],eax ; nop — outra página (nem a do bloco nem a próxima).
    let code = [0x89u8, 0x05, 0x00, 0x30, 0x00, 0x00, 0x90];
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(
        blk.insn_count, 2,
        "escrita noutra página não encerra o bloco"
    );
    assert_eq!(blk.x86_len, 7);
}

#[test]
fn emissor_mul_w_codifica_madd_wzr() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.mul_w(0, 1, 2);
    // MUL W0, W1, W2 = MADD W0, W1, W2, WZR
    assert_eq!(a.code[0], 0x1B02_7C20);
}

#[test]
fn emissor_sub_reg_x_codifica() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.sub_reg_x(0, 1, 2);
    // SUB X0, X1, X2
    assert_eq!(a.code[0], 0xCB02_0020);
}

#[test]
fn tradutor_shift_por_1_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // shl eax,1 ; shr ebx,1 ; sar ecx,1 ; nop
    let code = [0xD1u8, 0xE0, 0xD1, 0xEB, 0xD1, 0xF9, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 4);
    assert_eq!(blk.x86_len, 7);
}

#[test]
fn tradutor_shift_por_imm_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // shl eax,2 ; shr ebx,3 ; sar ecx,4 ; nop
    let code = [0xC1u8, 0xE0, 0x02, 0xC1, 0xEB, 0x03, 0xC1, 0xF9, 0x04, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 4);
    assert_eq!(blk.x86_len, 10);
}

#[test]
fn tradutor_shift_por_cl_cai_no_interpretador() {
    use emu_cpu_jit::block::translate;
    // mov eax,1 ; shl eax,cl ; nop — shift por %cl não é traduzido.
    let code = [0xB8u8, 0x01, 0x00, 0x00, 0x00, 0xD3, 0xE0, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert_eq!(blk.x86_len, 5);
}

#[test]
fn tradutor_imul_2_operandos_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // imul eax,ebx ; nop
    let code = [0x0Fu8, 0xAF, 0xC3, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    assert_eq!(blk.x86_len, 4);
}

#[test]
fn tradutor_imul_3_operandos_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // imul eax,ebx,3 ; nop
    let code = [0x6Bu8, 0xC3, 0x03, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    assert_eq!(blk.x86_len, 4);
}

#[test]
fn tradutor_imul_1_operando_cai_no_interpretador() {
    use emu_cpu_jit::block::translate;
    // mov eax,1 ; imul ebx ; nop — 1 operando (EDX:EAX) não é traduzido.
    let code = [0xB8u8, 0x01, 0x00, 0x00, 0x00, 0xF7, 0xEB, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert_eq!(blk.x86_len, 5);
}

#[test]
fn tradutor_lea_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // lea eax,[ebx+ecx*4+0x10] ; nop
    let code = [0x8Du8, 0x44, 0x8B, 0x10, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    assert_eq!(blk.x86_len, 5);
}

#[test]
fn tradutor_alu_mem_fonte_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // and eax,[0x1100] ; nop
    let code = [0x23u8, 0x05, 0x00, 0x11, 0x00, 0x00, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    assert_eq!(blk.x86_len, 7);
}

#[test]
fn tradutor_alu_mem_destino_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // add [0x3000],eax ; nop — destino em memória noutra página.
    let code = [0x01u8, 0x05, 0x00, 0x30, 0x00, 0x00, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    assert_eq!(blk.x86_len, 7);
}

#[test]
fn tradutor_alu_mem_destino_grava_flags_antes_do_store() {
    use emu_cpu_jit::block::translate;
    // add [0x3000],eax : o store (STR no guest) tem de vir DEPOIS da gravação
    // dos metadados de flags (W_KIND no slot 10, STR W10, [X0, #40]).
    let code = [0x01u8, 0x05, 0x00, 0x30, 0x00, 0x00];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    let pos_kind = blk
        .code
        .iter()
        .position(|&w| w == 0xB900_280A) // STR W10, [X0, #40] (W_KIND)
        .expect("o kind de flags deve ser gravado");
    // O store do resultado usa X_EA (X5) como endereço: STR W6, [X5].
    let pos_store = blk
        .code
        .iter()
        .position(|&w| w == 0xB900_00A6) // STR W6, [X5]
        .expect("o store do resultado deve existir");
    assert!(
        pos_kind < pos_store,
        "metadados de flags antes do store (fault preciso)"
    );
}

#[test]
fn emissor_ubfm_w_codifica_uxtb() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.ubfm_w(0, 1, 0, 7);
    // UXTB W0, W1
    assert_eq!(a.code[0], 0x5300_1C20);
}

#[test]
fn emissor_sbfm_w_codifica_sxtb() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.sbfm_w(0, 1, 0, 7);
    // SXTB W0, W1
    assert_eq!(a.code[0], 0x1300_1C20);
}

#[test]
fn tradutor_movzx_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // movzx eax,al ; nop
    let code = [0x0Fu8, 0xB6, 0xC0, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    assert_eq!(blk.x86_len, 4);
}

#[test]
fn tradutor_movsx_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // movsx eax,ax ; nop
    let code = [0x0Fu8, 0xBF, 0xC0, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    assert_eq!(blk.x86_len, 4);
}

#[test]
fn tradutor_movzx_mem_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // movzx eax,byte [0x1100] ; nop
    let code = [0x0Fu8, 0xB6, 0x05, 0x00, 0x11, 0x00, 0x00, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    assert_eq!(blk.x86_len, 8);
}

#[test]
fn tradutor_imul_apos_add_termina_bloco() {
    use emu_cpu_jit::block::translate;
    // add $0xc,%esp ; imul $0x18,%ecx,%ecx — o imul preserva SF/ZF/AF/PF,
    // então o bloco termina antes dele (o guarda de flags). Regressão da
    // divergência em 0x4decf3 (VERIFY).
    let code = [0x83u8, 0xC4, 0x0C, 0x6B, 0xC9, 0x18];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert_eq!(blk.x86_len, 3);
}

#[test]
fn tradutor_imul_apos_imul_fica_no_bloco() {
    use emu_cpu_jit::block::translate;
    // imul eax,ebx ; imul ecx,edx — imul após imul é seguro (o primeiro
    // não muda SF/ZF/AF/PF), então os dois ficam no mesmo bloco.
    let code = [0x0Fu8, 0xAF, 0xC3, 0x0F, 0xAF, 0xCA];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    assert_eq!(blk.x86_len, 6);
}

#[test]
fn tradutor_epilogo_de_jmp_emite_encadeamento() {
    use emu_cpu_jit::block::translate;
    // mov eax,5 ; jmp +0 (alvo 0x100a) — saída direta: o epílogo encadeia.
    let code = [0xB8u8, 0x05, 0x00, 0x00, 0x00, 0xE9, 0x00, 0x00, 0x00, 0x00];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    assert_eq!(blk.chain_links.len(), 1, "o epílogo deve ter 1 elo");
    // Marcadores da sequência de encadeamento (ver `emit_chain`):
    // `bl` placeholder (offset 0, preenchido em `compile`), `br x7` e
    // `adr x3, #4` (X3 = endereço do `bl`).
    assert!(blk.code.contains(&0x9400_0000), "bl placeholder");
    assert!(blk.code.contains(&0xD61F_00E0), "br x7");
    assert!(blk.code.contains(&0x1000_0023), "adr x3, #4");
}

#[test]
fn tradutor_bloco_dinamico_nao_encadeia() {
    use emu_cpu_jit::block::translate;
    // `ret` sozinho: alvo dinâmico — o epílogo retorna sem encadear.
    let code = [0xC3u8];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert!(blk.chain_links.is_empty(), "saída dinâmica não encadeia");
}

#[test]
fn tradutor_primeiro_flag_setter_e_registrado() {
    use emu_cpu_jit::block::{translate, KIND_ADD, KIND_IMUL};
    // imul eax,ebx ; mov ecx,eax — o primeiro (e único) flag-setter é o
    // imul: o resolvedor nunca encadeia PARA este bloco.
    let code = [0x0Fu8, 0xAF, 0xC3, 0x89, 0xC1];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.first_flag_kind, KIND_IMUL);
    assert_eq!(blk.last_flag_kind, KIND_IMUL);
    // add eax,3 ; mov ecx,eax — primeiro flag-setter é o add (cheio).
    let code = [0x83u8, 0xC0, 0x03, 0x89, 0xC1];
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.first_flag_kind, KIND_ADD);
    assert_eq!(blk.last_flag_kind, KIND_ADD);
}

// ---- x87 (ponto flutuante) ----
//
// Encodings verificados contra o LLVM (`rustc --target
// aarch64-unknown-linux-gnu` com `asm!`, ver
// `out/validate-render/jit-x87-findings.md` §2).

#[test]
fn emissor_fp_aritmetica() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.fadd_d(0, 1, 2);
    a.fsub_d(0, 1, 2);
    a.fmul_d(0, 1, 2);
    a.fdiv_d(0, 1, 2);
    assert_eq!(a.code[0], 0x1E62_2820); // FADD D0, D1, D2
    assert_eq!(a.code[1], 0x1E62_3820); // FSUB D0, D1, D2
    assert_eq!(a.code[2], 0x1E62_0820); // FMUL D0, D1, D2
    assert_eq!(a.code[3], 0x1E62_1820); // FDIV D0, D1, D2
}

#[test]
fn emissor_fp_unario() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.fsqrt_d(3, 4);
    a.fneg_d(3, 4);
    a.fabs_d(3, 4);
    a.frinta_d(3, 4);
    assert_eq!(a.code[0], 0x1E61_C083); // FSQRT D3, D4
    assert_eq!(a.code[1], 0x1E61_4083); // FNEG D3, D4
    assert_eq!(a.code[2], 0x1E60_C083); // FABS D3, D4
    assert_eq!(a.code[3], 0x1E66_4083); // FRINTA D3, D4
}

#[test]
fn emissor_fp_compare() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.fcmp_d(1, 2);
    a.fcmpz_d(1);
    assert_eq!(a.code[0], 0x1E62_2020); // FCMP D1, D2
    assert_eq!(a.code[1], 0x1E60_2028); // FCMP D1, #0.0
}

#[test]
fn emissor_fp_conversao() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.fcvt_d_s(0, 1);
    a.fcvt_s_d(0, 1);
    a.scvtf_d_w(0, 1);
    a.scvtf_d_x(0, 1);
    a.fcvtzs_w_d(0, 1);
    a.fcvtzs_x_d(0, 1);
    a.fmov_d_x(0, 1);
    a.fmov_x_d(0, 1);
    assert_eq!(a.code[0], 0x1E22_C020); // FCVT D0, S1
    assert_eq!(a.code[1], 0x1E62_4020); // FCVT S0, D1
    assert_eq!(a.code[2], 0x1E62_0020); // SCVTF D0, W1
    assert_eq!(a.code[3], 0x9E62_0020); // SCVTF D0, X1
    assert_eq!(a.code[4], 0x1E78_0020); // FCVTZS W0, D1
    assert_eq!(a.code[5], 0x9E78_0020); // FCVTZS X0, D1
    assert_eq!(a.code[6], 0x9E67_0020); // FMOV D0, X1
    assert_eq!(a.code[7], 0x9E66_0020); // FMOV X0, D1
}

#[test]
fn emissor_fp_load_store() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.ldr_d_reg(0, 1, 2);
    a.str_d_reg(0, 1, 2);
    a.ldr_s_reg(0, 1, 2);
    a.str_s_reg(0, 1, 2);
    a.ldr_d(0, 1, 8);
    a.str_d(0, 1, 8);
    a.ldr_s(0, 1, 4);
    a.str_s(0, 1, 4);
    a.ldr_h(0, 1, 2);
    a.str_h(0, 1, 2);
    assert_eq!(a.code[0], 0xFC62_6820); // LDR D0, [X1, X2]
    assert_eq!(a.code[1], 0xFC22_6820); // STR D0, [X1, X2]
    assert_eq!(a.code[2], 0xBC62_6820); // LDR S0, [X1, X2]
    assert_eq!(a.code[3], 0xBC22_6820); // STR S0, [X1, X2]
    assert_eq!(a.code[4], 0xFD40_0420); // LDR D0, [X1, #8]
    assert_eq!(a.code[5], 0xFD00_0420); // STR D0, [X1, #8]
    assert_eq!(a.code[6], 0xBD40_0420); // LDR S0, [X1, #4]
    assert_eq!(a.code[7], 0xBD00_0420); // STR S0, [X1, #4]
    assert_eq!(a.code[8], 0x7D40_0420); // LDR H0, [X1, #2]
    assert_eq!(a.code[9], 0x7D00_0420); // STR H0, [X1, #2]
}

#[test]
fn emissor_csel_and_bic() {
    use emu_cpu_jit::aarch64::{cond::EQ, Asm};
    let mut a = Asm::new();
    a.csel_w(0, 1, 2, EQ);
    a.and_reg_w(0, 1, 2);
    a.bic_reg_w(0, 1, 2);
    assert_eq!(a.code[0], 0x1A82_0020); // CSEL W0, W1, W2, eq
    assert_eq!(a.code[1], 0x0A02_0020); // AND W0, W1, W2
    assert_eq!(a.code[2], 0x0A22_0020); // BIC W0, W1, W2
}

#[test]
fn emissor_mov_imm_x64() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    // PI = 0x400921FB54442D18 — todos os 4 halfwords são não-zero.
    a.mov_imm_x64(0, 0x4009_21FB_5444_2D18);
    // MOVZ X0, #0x2D18 ; MOVK X0, #0x5444, LSL #16
    // MOVK X0, #0x21FB, LSL #32 ; MOVK X0, #0x4009, LSL #48
    assert_eq!(a.code.len(), 4);
    assert_eq!(a.code[0], 0xD285_A300);
    assert_eq!(a.code[1], 0xF2AA_8880);
    assert_eq!(a.code[2], 0xF2C4_3F60);
    assert_eq!(a.code[3], 0xF2E8_0120);
    // 1.0 = 0x3FF0000000000000 — só o halfword alto é não-zero.
    let mut b = Asm::new();
    b.mov_imm_x64(0, 0x3FF0_0000_0000_0000);
    assert_eq!(b.code.len(), 2);
    assert_eq!(b.code[0], 0xD280_0000);
    assert_eq!(b.code[1], 0xF2E7_FE00);
}

#[test]
fn tradutor_x87_com_fpu() {
    use emu_cpu_jit::block::translate;
    // fld qword [eax] ; faddp st(1), st(0) ; nop
    // DD 00 | DE C1 | 90
    let code = [0xDDu8, 0x00, 0xDE, 0xC1, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, true).unwrap();
    assert!(blk.has_x87, "o bloco deve marcar has_x87");
    assert_eq!(blk.insn_count, 3, "fld, faddp e nop devem ser traduzidos");
    assert_eq!(blk.x86_len, 5);
}

#[test]
fn tradutor_x87_sem_fpu_termina_antes() {
    use emu_cpu_jit::block::translate;
    // fld qword [eax] ; nop — sem FPU o bloco termina antes do fld
    // (o tradutor retorna `Empty` porque nenhuma instrução foi coberta).
    let code = [0xDDu8, 0x00, 0x90];
    let regs = Registers::default();
    assert!(translate(&code, 0x1000, &regs, false).is_err());
}

#[test]
fn tradutor_x87_nao_suportado_termina_antes() {
    use emu_cpu_jit::block::translate;
    // fsin (D9 FE) ; nop — fsin não é traduzido em v1.
    let code = [0xD9u8, 0xFE, 0x90];
    let regs = Registers::default();
    assert!(translate(&code, 0x1000, &regs, true).is_err());
    // fcomip (DF F0) ; nop — fcomi/fucomi não são traduzidos em v1.
    // (DB F0 decodifica para `Nop` no decodificador — reg 6 não mapeado
    // no braço 0xDB — então o teste usa DF F0, que decodifica para
    // `CompareInt`.)
    let code = [0xDFu8, 0xF0, 0x90];
    assert!(translate(&code, 0x1000, &regs, true).is_err());
}

#[test]
fn tradutor_x87_fcom_no_bloco() {
    use emu_cpu_jit::block::translate;
    // fld qword [eax] ; fcom st(1) (D8 D1) ; nop
    // O FCMP destrói o NZCV do host — o `last_flag` é limpo para um `jcc`
    // posterior não ser decidido nativamente (a correção disso é coberta
    // pelo teste diferencial `cmp_fcom_jcc` em `x87.rs`).
    let code = [0xDDu8, 0x00, 0xD8, 0xD1, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, true).unwrap();
    assert!(blk.has_x87);
    assert_eq!(blk.insn_count, 3);
}
