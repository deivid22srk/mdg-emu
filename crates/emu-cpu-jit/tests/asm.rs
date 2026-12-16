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
    // O RET do epílogo existe; o layout novo do `emit_chain` termina com
    // o bloco SETUP do resolvedor (última insn = `br x7`).
    assert!(blk.code.len() >= 3);
    assert!(blk.code.contains(&0xD65F_03C0), "ret (X30) do epílogo");
    assert_eq!(*blk.code.last().unwrap(), 0xD61F_00E0); // br x7 (fim do SETUP)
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
    let code = [0xB8u8, 0x01, 0x00, 0x00, 0x00, 0xE9, 0x05, 0x00, 0x00, 0x00];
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
    assert_eq!(
        blk.insn_count, 3,
        "cmp, je rel32 e nop devem ser traduzidos"
    );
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
fn tradutor_jcc_apos_or_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // or eax,ebx ; jne +1 ; nop — o emissor completa o `or` com
    // `ANDS tmp,res,res` (o AArch64 não tem ORRS de registrador), então o
    // NZCV fica vivo como `Logic` e o `jne` é decidido nativamente.
    let code = [0x09u8, 0xD8, 0x75, 0x01, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    assert_eq!(blk.x86_len, 5);
    assert!(!blk.entry_eflags, "decidido pelo NZCV, não pelo slot 9");
}

#[test]
fn tradutor_jcc_apos_inc_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // inc eax ; jne +1 ; nop — `jne` não depende de CF: o N/Z/V do `ADDS`
    // valem para o inc/dec (mapeamento `IncDec`), então o `jcc` fica
    // nativo. Condições com CF (`jb`/`jae`…) continuam caindo fora.
    let code = [0x40u8, 0x75, 0x01, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    assert_eq!(blk.x86_len, 4);
    assert!(!blk.entry_eflags, "decidido pelo NZCV, não pelo slot 9");
}

#[test]
fn tradutor_jcc_no_inicio_usa_eflags_de_entrada() {
    use emu_cpu_jit::block::translate;
    // jne +1 ; nop — sem flag-setter antes no bloco, o `jcc` era `Empty`
    // (interpretador). Agora ele é decidido pelos bits do slot 9 (EFLAGS
    // de entrada) e o bloco é marcado `entry_eflags` (não encadeável).
    let code = [0x75u8, 0x01, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    assert_eq!(blk.x86_len, 3);
    assert!(blk.entry_eflags, "o jcc lê o EFLAGS de entrada");
    // jne para o próprio início sem progresso continua rejeitado.
    let code = [0x75u8, 0xFE];
    assert!(translate(&code, 0x1000, &regs, false).is_err());
}

#[test]
fn emissor_cbnz_w_codifica() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.cbnz_w(4, 0x10);
    assert_eq!(a.code[0], 0x3500_0000 | (0x10 << 5) | 4);
    a.cbz_w(4, 0x10);
    assert_eq!(a.code[1], 0x3400_0000 | (0x10 << 5) | 4);
}

#[test]
fn tradutor_fwait_cdq_cwde_sahf_lahf_entram_no_bloco() {
    use emu_cpu_jit::block::translate;
    // fwait ; cdq ; cwde ; nop
    let code = [0x9Bu8, 0x99, 0x98, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 4);
    assert_eq!(blk.x86_len, 4);
    assert!(!blk.entry_eflags);
    // sahf ; lahf ; nop — leem/gravam o slot 9: bloco não encadeável.
    let code = [0x9Eu8, 0x9F, 0x90];
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    assert!(blk.entry_eflags, "sahf/lahf dependem do EFLAGS de entrada");
}

#[test]
fn tradutor_setcc_cmov_apos_cmp_entram_no_bloco() {
    use emu_cpu_jit::block::translate;
    // cmp eax,ebx ; setl cl ; cmovl eax,ebx ; nop
    let code = [0x39u8, 0xD8, 0x0F, 0x9C, 0xC1, 0x0F, 0x44, 0xC3, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 4);
    assert_eq!(blk.x86_len, 9);
    assert!(!blk.entry_eflags, "decidido pelo NZCV do cmp");
    // setl cl na cabeça do bloco: decidido pelo EFLAGS de entrada.
    let code = [0x0Fu8, 0x9C, 0xC1, 0x90];
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    assert!(blk.entry_eflags);
}

#[test]
fn tradutor_jecxz_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // jecxz +1 ; nop
    let code = [0xE3u8, 0x01, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    assert_eq!(blk.x86_len, 3);
}

#[test]
fn tradutor_alu16_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // add ax,1 (66 83 C0 01) ; cmp ax,bx (66 39 D8) ; nop
    let code = [0x66u8, 0x83, 0xC0, 0x01, 0x66, 0x39, 0xD8, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    assert_eq!(blk.x86_len, 8);
}

#[test]
fn tradutor_alu_byte_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // add al,5 (80 C0 05) ; cmp al,0x10 (80 F8 10) ; nop
    let code = [0x80u8, 0xC0, 0x05, 0x80, 0xF8, 0x10, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    assert_eq!(blk.x86_len, 7);
    // inc al (FE C0) ; neg al (F6 D8) ; not al (F6 D0) ; nop
    let code = [0xFEu8, 0xC0, 0xF6, 0xD8, 0xF6, 0xD0, 0x90];
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 4);
    assert_eq!(blk.x86_len, 7);
}

#[test]
fn tradutor_dec_apos_neg_commita_sem_quebrar() {
    use emu_cpu_jit::block::translate;
    // neg eax ; dec eax — o `dec` preserva o CF do `neg`: as flags do neg
    // são commitadas no slot 9 e o bloco segue (antes quebrava — e sem o
    // commit a guarda nem disparava pois `neg` não estava em
    // `sets_flags_insn`: divergência de CF no VERIFY em 0x52ce0c).
    let code = [0xF7u8, 0xD8, 0x48];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    assert_eq!(blk.x86_len, 3);
}

#[test]
fn tradutor_neg_not_32_entram_no_bloco() {
    use emu_cpu_jit::block::translate;
    // neg eax (F7 D8) ; not ebx (F7 D3) ; nop
    let code = [0xF7u8, 0xD8, 0xF7, 0xD3, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    assert_eq!(blk.x86_len, 5);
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
    // STR W23, [X0, #56] (slot 14): epílogo (3) + stub (2) = 2 ocorrências.
    // A contagem vive no registrador W23 (zerado por despacho) e é
    // descarregada no slot 14 a cada bloco (ver `emit_chain`).
    let str_slot14 = 0xB900_0000 | (14 << 10) | 23;
    assert_eq!(
        blk.code.iter().filter(|&&w| w == str_slot14).count(),
        2,
        "epílogo e stub devem gravar a contagem no slot 14"
    );
    // ADD W23, W23, #3 (só o epílogo) e ADD W23, W23, #2 (só o stub).
    // ADD Wd, Wn, #imm: 0x11000000 | (imm << 10) | (rn << 5) | rd.
    assert_eq!(
        blk.code.iter().filter(|&&w| w == 0x1100_0EF7).count(),
        1,
        "só o epílogo deve somar 3"
    );
    assert_eq!(
        blk.code.iter().filter(|&&w| w == 0x1100_0AF7).count(),
        1,
        "só o stub deve somar 2"
    );
    // MOVZ W10, #2: só o KIND_SUB do `cmp` (o stub não usa mais MOVZ).
    assert_eq!(
        blk.code
            .iter()
            .filter(|&&w| w == (0x5280_0000 | (2 << 5) | 10))
            .count(),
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
    assert_eq!(
        blk.insn_count, 4,
        "a escrita não deve mais encerrar o bloco"
    );
    assert_eq!(blk.x86_len, 13);
    assert!(blk.writes_mem);
}

#[test]
fn tradutor_call_rel32_termina_no_alvo() {
    use emu_cpu_jit::block::translate;
    // mov eax,1 ; call rel32 +0 -> alvo 0x100A
    let code = [0xB8u8, 0x01, 0x00, 0x00, 0x00, 0xE8, 0x00, 0x00, 0x00, 0x00];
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
    assert!(
        blk.writes_mem,
        "o call indireto empilha o endereço de retorno"
    );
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
    // Marcador de fault: 1 insn por acesso (`movz w17, #packed`), SEM
    // store no slot 13 (o run_block recupera pelo PC — ver `fault_sites`).
    let str_slot13 = 0xB900_0000 | (13 << 10) | 10;
    assert_eq!(
        blk.code.iter().filter(|&&w| w == str_slot13).count(),
        0,
        "o guarda não grava mais o slot 13"
    );
    let is_marker = |w: &u32| (w & 0xFFE0_001F) == 0x5280_0000 | 17;
    assert_eq!(
        blk.code.iter().filter(|&w| is_marker(w)).count(),
        2,
        "um marcador por acesso à memória"
    );
    // Valor empacotado (delta << 6) | count de cada acesso:
    // 1º acesso: delta 0, count 0 → 0. 2º acesso: delta 7, count 2 → 450.
    assert!(blk.code.contains(&(0x5280_0000 | 17)));
    assert!(blk.code.contains(&(0x5280_0000 | (450_u32 << 5) | 17)));
    // STR W23, [X0, #56] (slot 14 = W_COUNT): só o epílogo (o guarda não
    // escreve mais a contagem aqui — ela vai empacotada no marcador).
    let str_slot14 = 0xB900_0000 | (14 << 10) | 23;
    assert_eq!(
        blk.code.iter().filter(|&&w| w == str_slot14).count(),
        1,
        "só o epílogo grava a contagem no slot 14"
    );
    // ADD W23, W23, #3 (epílogo: total traduzido, somado ao contador).
    assert!(blk.code.contains(&0x1100_0EF7));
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
    // STUR W6 (X_VAL), [X5, #-20]: disp -20 → 0x1EC. (Com `REGALLOC` ligado
    // o valor viria de X19/EAX alocado — medido mais lento neste workload,
    // gate desligado.)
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
        .position(|&w| w == 0xB900_00A6) // STR W6, [X5] (valor em X_VAL)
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
fn tradutor_shift_por_cl_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // mov eax,1 ; shl eax,cl ; nop — shift por %cl traduzido (LSLV).
    let code = [0xB8u8, 0x01, 0x00, 0x00, 0x00, 0xD3, 0xE0, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    assert_eq!(blk.x86_len, 8);
}

#[test]
fn tradutor_idiv_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // mov eax,1 ; idiv ebx ; nop — idiv traduzido (div0 sai p/ o stub).
    let code = [0xB8u8, 0x01, 0x00, 0x00, 0x00, 0xF7, 0xFB, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    assert_eq!(blk.x86_len, 8);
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
fn tradutor_imul_1_operando_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // mov eax,1 ; imul ebx ; nop — 1 operando (EDX:EAX) traduzido (SMULL).
    let code = [0xB8u8, 0x01, 0x00, 0x00, 0x00, 0xF7, 0xEB, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    assert_eq!(blk.x86_len, 8);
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
fn tradutor_imul_apos_add_commita_sem_quebrar() {
    use emu_cpu_jit::block::translate;
    // add $0xc,%esp ; imul $0x18,%ecx,%ecx — o imul preserva SF/ZF/AF/PF:
    // antes o bloco terminava antes dele (guarda de flags, divergência em
    // 0x4decf3 no VERIFY); agora as flags do `add` são commitadas no slot 9
    // e o bloco segue inteiro.
    let code = [0x83u8, 0xC4, 0x0C, 0x6B, 0xC9, 0x18];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    assert_eq!(blk.x86_len, 6);
}

#[test]
fn tradutor_inc_apos_cmp_commita_sem_quebrar() {
    use emu_cpu_jit::block::translate;
    // cmp eax,ebx ; inc eax ; nop — o inc preserva o CF do cmp via commit.
    let code = [0x39u8, 0xD8, 0x40, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    assert_eq!(blk.x86_len, 4);
    // imul eax,ebx ; inc eax — último kind é IMUL (não commitável): quebra.
    let code = [0x0Fu8, 0xAF, 0xC3, 0x40, 0x90];
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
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
    // `bl` placeholder (offset 0, preenchido em `compile`), `br x7`,
    // `adr x3, ...` (X3 = endereço do `b` antecipado, offset negativo
    // até ele) e `adr x7, ...` (X7 = endereço do SETUP).
    assert!(blk.code.contains(&0x9400_0000), "bl placeholder");
    assert!(blk.code.contains(&0xD61F_00E0), "br x7");
    let has_adr = |rd: u32| {
        blk.code
            .iter()
            .any(|&w| (w & 0x9F00_0000) == 0x1000_0000 && (w & 31) == rd)
    };
    assert!(has_adr(3), "adr x3 (endereço do b antecipado)");
    assert!(has_adr(7), "adr x7 (endereço do SETUP)");
}

#[test]
fn tradutor_bloco_dinamico_encadeia_sem_remendar() {
    use emu_cpu_jit::block::translate;
    // `ret` sozinho: alvo dinâmico — o epílogo encadeia via resolvedor
    // (marcador no slot 45 impede o remendo `bl→b`, pois o mesmo `ret`
    // pode voltar para chamadores diferentes).
    let code = [0xC3u8];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert_eq!(
        blk.chain_links.len(),
        1,
        "saída dinâmica encadeia via resolvedor"
    );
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
    // fsin (D9 FE) ; nop — agora traduzido via chamada à libm
    // (`emit_libm_call`); o bloco cobre a instrução.
    let code = [0xD9u8, 0xFE, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, true).expect("fsin deve traduzir");
    assert_eq!(blk.insn_count, 2); // fsin + nop
    assert_eq!(blk.x86_len, 3);
    // fcomip (DF F0) ; nop — fcomi/fucomi traduzidos na rodada 11 (kind
    // `KIND_FCOMI`); o bloco cobre a instrução.
    // (DB F0 decodifica para `Nop` no decodificador — reg 6 não mapeado
    // no braço 0xDB — então o teste usa DF F0, que decodifica para
    // `CompareInt`.)
    let code = [0xDFu8, 0xF0, 0x90];
    let blk = translate(&code, 0x1000, &regs, true).expect("fcomip deve traduzir");
    assert_eq!(blk.insn_count, 2); // fcomip + nop
    assert_eq!(blk.x86_len, 3);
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

#[test]
fn tradutor_x87_fcomi_jcc_no_bloco() {
    use emu_cpu_jit::block::translate;
    // fld qword [eax] ; fld qword [eax] ; fcomi st(1) (DB E9) ; ja +0 ; nop
    // O `ja` seguinte ao `fcomi` DEVE ser decidido nativamente no mesmo
    // bloco (via `materialize_jcc` sobre `W_RES`) — sem o braço KIND_FCOMI
    // o bloco quebra antes do `ja` (insn_count 4, não 5).
    let code = [
        0xDDu8, 0x00, // fld qword [eax] (0x1000)
        0xDD, 0x00, // fld qword [eax] (0x1002)
        0xDB, 0xF1, // fcomi st(1) (0x1004)
        0x77, 0x00, // ja +0 -> 0x1008 (0x1006)
        0x90, // nop (0x1008)
    ];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, true).expect("fcomi+ja deve traduzir");
    assert_eq!(blk.insn_count, 5);
    assert_eq!(blk.x86_len, 9);
    // Sem o fix do decodificador (`DB /6` → `Nop`), o `fcomi` não
    // marcaria flags: `sets_flags` seria falso e `last_flag_kind` 0.
    assert!(blk.sets_flags);
    assert_eq!(blk.last_flag_kind, emu_cpu_jit::block::KIND_FCOMI);
}

#[test]
fn tradutor_x87_fcomi_setcc_no_bloco() {
    use emu_cpu_jit::block::translate;
    // fld ; fld ; fcomi st(1) ; seta %al (0F 97 C0) ; nop
    // Sem o caminho `emit_fcomi_cond_bit`, o bloco quebra antes do `seta`.
    let code = [0xDDu8, 0x00, 0xDD, 0x00, 0xDB, 0xF1, 0x0F, 0x97, 0xC0, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, true).expect("fcomi+seta deve traduzir");
    assert_eq!(blk.insn_count, 5);
    assert_eq!(blk.x86_len, 10);
    assert!(blk.sets_flags);
    assert_eq!(blk.last_flag_kind, emu_cpu_jit::block::KIND_FCOMI);
}

#[test]
fn tradutor_x87_fcomi_cmov_no_bloco() {
    use emu_cpu_jit::block::translate;
    // fld ; fld ; fcomi st(1) ; cmova %eax, %ebx (0F 47 C3) ; nop
    // Sem o caminho `emit_fcomi_cond_bit`, o bloco quebra antes do `cmova`.
    let code = [0xDDu8, 0x00, 0xDD, 0x00, 0xDB, 0xF1, 0x0F, 0x47, 0xC3, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, true).expect("fcomi+cmova deve traduzir");
    assert_eq!(blk.insn_count, 5);
    assert_eq!(blk.x86_len, 10);
    assert!(blk.sets_flags);
    assert_eq!(blk.last_flag_kind, emu_cpu_jit::block::KIND_FCOMI);
}

// ---------------------------------------------------------------------------
// Emissores NEON/SSE (JIT SSE, 2026-12-09).
//
// Cada palavra foi conferida contra `aarch64-linux-gnu-as` (ver
// `out-neon-probe.s` / `out-neon-probe.o`): a sonda monta o mnemônico e o
// `objdump` dá a palavra exata. Se um emissor mudar, estes testes quebram
// antes de qualquer divergência em jogo.
// ---------------------------------------------------------------------------

#[test]
fn emissor_neon_load_store_q() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.ldr_q(0, 0, 192);
    assert_eq!(a.code[0], 0x3DC0_3000);
    a.str_q(1, 0, 304);
    assert_eq!(a.code[1], 0x3D80_4C01);
    a.ldr_q_reg(4, 0, 3);
    assert_eq!(a.code[2], 0x3CE3_6804);
    a.str_q_reg(5, 0, 3);
    assert_eq!(a.code[3], 0x3CA3_6805);
}

#[test]
fn emissor_neon_fp_arit_vetor() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.fadd_v(0, 1, 2, false);
    assert_eq!(a.code[0], 0x4E22_D420);
    a.fsub_v(0, 1, 2, false);
    assert_eq!(a.code[1], 0x4EA2_D420);
    a.fmul_v(0, 1, 2, false);
    assert_eq!(a.code[2], 0x6E22_DC20);
    a.fdiv_v(0, 1, 2, false);
    assert_eq!(a.code[3], 0x6E22_FC20);
    a.fadd_v(0, 1, 2, true);
    assert_eq!(a.code[4], 0x4E62_D420);
    a.fdiv_v(0, 1, 2, true);
    assert_eq!(a.code[5], 0x6E62_FC20);
    a.fsqrt_v(0, 1, false);
    assert_eq!(a.code[6], 0x6EA1_F820);
    a.fsqrt_v(0, 1, true);
    assert_eq!(a.code[7], 0x6EE1_F820);
    a.fmin_v(0, 1, 2, false);
    assert_eq!(a.code[8], 0x4EA2_F420);
    a.fmax_v(0, 1, 2, true);
    assert_eq!(a.code[9], 0x4E62_F420);
}

#[test]
fn emissor_neon_fp_compara() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.fcmeq_v(0, 1, 2, false);
    assert_eq!(a.code[0], 0x4E22_E420);
    a.fcmgt_v(0, 1, 2, false);
    assert_eq!(a.code[1], 0x6EA2_E420);
    a.fcmge_v(0, 1, 2, true);
    assert_eq!(a.code[2], 0x6E62_E420);
    a.fcmp_s(0, 1);
    assert_eq!(a.code[3], 0x1E21_2000);
    a.fcmpz_s(0);
    assert_eq!(a.code[4], 0x1E20_2008);
    a.fcsel_s(0, 1, 2, 4);
    assert_eq!(a.code[5], 0x1E22_4C20);
    a.fcsel_d(0, 1, 2, 6);
    assert_eq!(a.code[6], 0x1E62_6C20);
}

#[test]
fn emissor_neon_logico_inteiro() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.and_v(0, 1, 2);
    assert_eq!(a.code[0], 0x4E22_1C20);
    a.orr_v(0, 1, 2);
    assert_eq!(a.code[1], 0x4EA2_1C20);
    a.eor_v(0, 1, 2);
    assert_eq!(a.code[2], 0x6E22_1C20);
    a.bic_v(0, 1, 2);
    assert_eq!(a.code[3], 0x4E62_1C20);
    a.bsl_v(0, 1, 2);
    assert_eq!(a.code[4], 0x6E62_1C20);
    // `BIT` é o select usual (seletor = `Vm`): `bit_v(qout, valor,
    // máscara)` = máscara ? valor : qout. (`BSL` tem o seletor no
    // próprio destino — não usar p/ esse padrão.)
    a.bit_v(0, 1, 1);
    assert_eq!(a.code[5], 0x6EA1_1C20);
    a.bit_v(0, 1, 2);
    assert_eq!(a.code[6], 0x6EA2_1C20);
    a.mvn_v(0, 1);
    assert_eq!(a.code[7], 0x6E20_5820);
    a.addsub_v(0, 1, 2, 0, false);
    assert_eq!(a.code[8], 0x4E22_8420);
    a.addsub_v(0, 1, 2, 1, true);
    assert_eq!(a.code[9], 0x6E62_8420);
    a.addsub_v(0, 1, 2, 3, false);
    assert_eq!(a.code[10], 0x4EE2_8420);
    a.cmeq_v(0, 1, 2, 2);
    assert_eq!(a.code[11], 0x6EA2_8C20);
    a.cmgt_v(0, 1, 2, 1);
    assert_eq!(a.code[12], 0x4E62_3420);
}

#[test]
fn emissor_neon_fp_escalar() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    // `rm=1` (e não 2): as bases antigas tinham `rm=2` embutido e o
    // teste com `rm=2` não pegava o bug (ver probe-bases.s).
    a.fadd_s(0, 1, 1);
    assert_eq!(a.code[0], 0x1E21_2820);
    a.fsub_s(0, 1, 1);
    assert_eq!(a.code[1], 0x1E21_3820);
    a.fmul_s(0, 1, 1);
    assert_eq!(a.code[2], 0x1E21_0820);
    a.fdiv_s(0, 1, 1);
    assert_eq!(a.code[3], 0x1E21_1820);
    a.fadd_d(0, 1, 1);
    assert_eq!(a.code[4], 0x1E61_2820);
    a.fdiv_d(0, 1, 1);
    assert_eq!(a.code[5], 0x1E61_1820);
}

#[test]
fn emissor_neon_minmax_sat_avg() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.uminmax_v(0, 1, 2, 0, false);
    assert_eq!(a.code[0], 0x6E22_6C20);
    a.uminmax_v(0, 1, 2, 1, true);
    assert_eq!(a.code[1], 0x6E62_6420);
    a.sminmax_v(0, 1, 2, 1, false);
    assert_eq!(a.code[2], 0x4E62_6C20);
    a.sminmax_v(0, 1, 2, 0, true);
    assert_eq!(a.code[3], 0x4E22_6420);
    a.sataddsub_v(0, 1, 2, 0, false, false);
    assert_eq!(a.code[4], 0x4E22_0C20);
    a.sataddsub_v(0, 1, 2, 1, true, true);
    assert_eq!(a.code[5], 0x6E62_2C20);
    a.urhadd_v(0, 1, 2, 0);
    assert_eq!(a.code[6], 0x6E22_1420);
    a.urhadd_v(0, 1, 2, 1);
    assert_eq!(a.code[7], 0x6E62_1420);
}

#[test]
fn emissor_neon_mul_narrow() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.mul_v8h(0, 1, 2);
    assert_eq!(a.code[0], 0x4E62_9C20);
    a.mull_v(0, 1, 2, false, false, false);
    assert_eq!(a.code[1], 0x0E62_C020);
    a.mull_v(0, 1, 2, false, true, true);
    assert_eq!(a.code[2], 0x6E62_C020);
    a.mull_v(0, 1, 2, true, false, true);
    assert_eq!(a.code[3], 0x2EA2_C020);
    a.addp_v4s(0, 1, 2);
    assert_eq!(a.code[4], 0x4EA2_BC20);
    a.sqxtn_v(0, 1, false, false);
    assert_eq!(a.code[5], 0x0E61_4820);
    a.sqxtn_v(0, 1, false, true);
    assert_eq!(a.code[6], 0x4E61_4820);
    a.sqxtn_v(0, 1, true, true);
    assert_eq!(a.code[7], 0x4EA1_4820);
    a.sqxtun_v(0, 1, false);
    assert_eq!(a.code[8], 0x2E61_2820);
    a.sqxtun_v(0, 1, true);
    assert_eq!(a.code[9], 0x6E61_2820);
    a.xtn_v(0, 1, false, false);
    assert_eq!(a.code[10], 0x0E61_2820);
    a.xtn_v(0, 1, true, false);
    assert_eq!(a.code[11], 0x0EA1_2820);
    a.sqxtn_v8b(0, 1, false);
    assert_eq!(a.code[12], 0x0E21_4820);
    a.sqxtn_v8b(0, 1, true);
    assert_eq!(a.code[13], 0x4E21_4820);
    a.sqxtun_v8b(0, 1, false);
    assert_eq!(a.code[14], 0x2E21_2820);
    a.sqxtun_v8b(0, 1, true);
    assert_eq!(a.code[15], 0x6E21_2820);
}

#[test]
fn emissor_neon_conversao() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.scvtf_v(0, 1, false);
    assert_eq!(a.code[0], 0x4E21_D820);
    a.scvtf_v(0, 1, true);
    assert_eq!(a.code[1], 0x4E61_D820);
    a.fcvtzs_v(0, 1, false);
    assert_eq!(a.code[2], 0x4EA1_B820);
    a.fcvtzs_v(0, 1, true);
    assert_eq!(a.code[3], 0x4EE1_B820);
    a.sxtl_v2d(0, 1);
    assert_eq!(a.code[4], 0x0F20_A420);
    a.fcvtl_v2d(0, 1);
    assert_eq!(a.code[5], 0x0E61_7820);
    a.fcvtn_v2s(0, 1);
    assert_eq!(a.code[6], 0x0E61_6820);
    a.scvtf_s_w(0, 10);
    assert_eq!(a.code[7], 0x1E22_0140);
    a.scvtf_s_x(0, 10);
    assert_eq!(a.code[8], 0x9E22_0140);
    a.fcvtzs_w_s(10, 0);
    assert_eq!(a.code[9], 0x1E38_000A);
    a.fcvtzs_x_s(10, 0);
    assert_eq!(a.code[10], 0x9E38_000A);
    a.fmov_s_w(0, 10);
    assert_eq!(a.code[11], 0x1E27_0140);
    a.fmov_w_s(10, 0);
    assert_eq!(a.code[12], 0x1E26_000A);
}

#[test]
fn emissor_neon_frint() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.frint_s(0, 1, 0, false);
    assert_eq!(a.code[0], 0x1E24_4020);
    a.frint_s(0, 1, 1, false);
    assert_eq!(a.code[1], 0x1E25_4020);
    a.frint_s(0, 1, 2, false);
    assert_eq!(a.code[2], 0x1E24_C020);
    a.frint_s(0, 1, 3, true);
    assert_eq!(a.code[3], 0x1E65_C020);
    a.frint_v(0, 1, 0, false);
    assert_eq!(a.code[4], 0x4E21_8820);
    a.frint_v(0, 1, 1, false);
    assert_eq!(a.code[5], 0x4E21_9820);
    a.frint_v(0, 1, 2, true);
    assert_eq!(a.code[6], 0x4EE1_8820);
    a.frint_v(0, 1, 3, true);
    assert_eq!(a.code[7], 0x4EE1_9820);
}

#[test]
fn emissor_neon_dup_ins_umov() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.dup_v_lane0(0, 1, 2);
    assert_eq!(a.code[0], 0x4E04_0420);
    a.dup_v_lane0(0, 1, 3);
    assert_eq!(a.code[1], 0x4E08_0420);
    a.dup_v_gpr(0, 10, 1);
    assert_eq!(a.code[2], 0x4E02_0D40);
    a.dup_v_gpr(0, 10, 2);
    assert_eq!(a.code[3], 0x4E04_0D40);
    a.dup_v_gpr(0, 10, 3);
    assert_eq!(a.code[4], 0x4E08_0D40);
    a.ins_v_lane0(0, 1, 1, 2);
    assert_eq!(a.code[5], 0x6E0C_0420);
    a.ins_v_lane0(0, 1, 1, 3);
    assert_eq!(a.code[6], 0x6E18_0420);
    a.ins_v_gpr(0, 3, 10, 1);
    assert_eq!(a.code[7], 0x4E0E_1D40);
    a.ins_v_gpr(0, 2, 10, 2);
    assert_eq!(a.code[8], 0x4E14_1D40);
    a.ins_v_gpr(0, 0, 10, 3);
    assert_eq!(a.code[9], 0x4E08_1D40);
    a.umov_w(10, 1, 2, 2);
    assert_eq!(a.code[10], 0x0E14_3C2A);
    a.umov_w(10, 1, 5, 1);
    assert_eq!(a.code[11], 0x0E16_3C2A);
    a.umov_x(10, 1, 1);
    assert_eq!(a.code[12], 0x4E18_3C2A);
}

#[test]
fn emissor_neon_zip_ext_shift() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    // `rm=1` (e não 2): a base poluída com `rm=2` dá o mesmo word p/
    // `rm=2` — o teste antigo não pegava o bug (ver probe-bases.s).
    a.zip1_v(0, 1, 1, 0);
    assert_eq!(a.code[0], 0x4E01_3820);
    a.zip2_v(0, 1, 1, 3);
    assert_eq!(a.code[1], 0x4EC1_7820);
    a.uzp1_v4s(0, 1, 1);
    assert_eq!(a.code[2], 0x4E81_1820);
    a.ext_v(0, 1, 2, 3);
    assert_eq!(a.code[3], 0x6E02_1820);
    a.ext_v(0, 1, 2, 13);
    assert_eq!(a.code[4], 0x6E02_6820);
    a.ushr_v_imm(0, 1, 7, 0);
    assert_eq!(a.code[5], 0x6F09_0420);
    a.ushr_v_imm(0, 1, 15, 1);
    assert_eq!(a.code[6], 0x6F11_0420);
    a.sshr_v_imm(0, 1, 31, 2);
    assert_eq!(a.code[7], 0x4F21_0420);
    a.shl_v_imm(0, 1, 3, 1);
    assert_eq!(a.code[8], 0x4F13_5420);
    a.ushl_v(0, 1, 1, 1);
    assert_eq!(a.code[9], 0x6E61_4420);
    a.sshl_v(0, 1, 1, 2);
    assert_eq!(a.code[10], 0x4EA1_4420);
    a.uabd_v(0, 1, 2, 0);
    assert_eq!(a.code[11], 0x6E22_7420);
    a.uaddlp_v(0, 1, 0);
    assert_eq!(a.code[12], 0x6E20_2820);
    a.uaddlp_v(0, 1, 2);
    assert_eq!(a.code[13], 0x6EA0_2820);
    a.movi_v4s_min(0);
    assert_eq!(a.code[14], 0x4F04_6400);
    a.lsr_imm_x(10, 11, 56);
    assert_eq!(a.code[15], 0xD378_FD6A);
    a.cmp_imm_x(10, 255);
    assert_eq!(a.code[16], 0xF103_FD5F);
    a.mul_x(10, 11, 12);
    assert_eq!(a.code[17], 0x9B0C_7D6A);
}

#[test]
fn emissor_neon_conversao_escalar() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.fcvtzs_w_d(10, 0);
    assert_eq!(a.code[0], 0x1E78_000A);
    a.fcvtzs_x_d(10, 0);
    assert_eq!(a.code[1], 0x9E78_000A);
    a.scvtf_d_w(0, 1);
    assert_eq!(a.code[2], 0x1E62_0020);
    a.scvtf_d_x(0, 1);
    assert_eq!(a.code[3], 0x9E62_0020);
    a.fcvt_d_s(0, 1);
    assert_eq!(a.code[4], 0x1E22_C020);
    a.fcvt_s_d(0, 1);
    assert_eq!(a.code[5], 0x1E62_4020);
    a.and_reg_x(10, 11, 12);
    assert_eq!(a.code[6], 0x8A0C_016A);
    a.orr_reg_x(10, 11, 12);
    assert_eq!(a.code[7], 0xAA0C_016A);
}

#[test]
fn emissor_ldur_bh_codifica() {
    use emu_cpu_jit::aarch64::Asm;
    // Encodings conferidos com `aarch64-linux-gnu-as` (ver out/notes):
    // ldurb w0,[x1,#-5]=0x385fb020 sturb w2,[x3,#7]=0x38007062
    // ldurh w4,[x5,#-128]=0x785800a4 sturh w6,[x7,#255]=0x780ff0e6
    let mut a = Asm::new();
    a.ldur_b(0, 1, -5);
    assert_eq!(a.code[0], 0x385F_B020);
    a.stur_b(2, 3, 7);
    assert_eq!(a.code[1], 0x3800_7062);
    a.ldur_h(4, 5, -128);
    assert_eq!(a.code[2], 0x7858_00A4);
    a.stur_h(6, 7, 255);
    assert_eq!(a.code[3], 0x780F_F0E6);
}

#[test]
fn tradutor_ldur_1_2_bytes() {
    use emu_cpu_jit::block::translate;
    let regs = Registers::default();
    // mov al, [ebp-4] ; ret — tem que usar LDURB (não o EA completo).
    let blk = translate(&[0x8Au8, 0x45, 0xFC, 0xC3], 0x1000, &regs, false).unwrap();
    assert!(
        blk.code.iter().any(|w| (w & 0xFFC0_0000) == 0x3840_0000),
        "LDURB ausente: {:08x?}",
        blk.code
    );
    assert_eq!(blk.mem_mix[2], 1, "L12ok");
    // mov [ebp-8], al ; ret — STURB.
    let blk = translate(&[0x88u8, 0x45, 0xF8, 0xC3], 0x1000, &regs, false).unwrap();
    assert!(
        blk.code.iter().any(|w| (w & 0xFFC0_0000) == 0x3800_0000),
        "STURB ausente: {:08x?}",
        blk.code
    );
    assert_eq!(blk.mem_mix[6], 1, "S12ok");
    // mov ax, [ebp-4] ; ret — LDURH.
    let blk = translate(&[0x66u8, 0x8B, 0x45, 0xFC, 0xC3], 0x1000, &regs, false).unwrap();
    assert!(
        blk.code.iter().any(|w| (w & 0xFFC0_0000) == 0x7840_0000),
        "LDURH ausente: {:08x?}",
        blk.code
    );
    assert_eq!(blk.mem_mix[2], 1, "L12ok");
    // mov [ebp-4], ax ; ret — STURH.
    let blk = translate(&[0x66u8, 0x89, 0x45, 0xFC, 0xC3], 0x1000, &regs, false).unwrap();
    assert!(
        blk.code.iter().any(|w| (w & 0xFFC0_0000) == 0x7800_0000),
        "STURH ausente: {:08x?}",
        blk.code
    );
    assert_eq!(blk.mem_mix[6], 1, "S12ok");
    // Controle: mov eax, [ebp-4] continua LDUR (palavra).
    let blk = translate(&[0x8Bu8, 0x45, 0xFC, 0xC3], 0x1000, &regs, false).unwrap();
    assert!(
        blk.code.iter().any(|w| (w & 0xFFC0_0000) == 0xB840_0000),
        "LDUR ausente: {:08x?}",
        blk.code
    );
    assert_eq!(blk.mem_mix[0], 1, "L4ok");
}
