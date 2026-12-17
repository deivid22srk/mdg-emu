//! Teste diferencial do JIT contra o interpretador.
//!
//! A tradução é sempre validada. A **execução** do código nativo só roda se
//! `MDG_JIT_EXEC=1`, porque muitos aparelhos Android bloqueiam executar
//! memória gerada (JIT) e isso derrubaria o processo de teste.

use emu_api::cpu::{CpuBackend, Registers, StepResult};
use emu_api::memory::GuestMemory;

/// Estado final esperado, rodando no interpretador.
fn run_interp_at(code: &[u8], at: u32, n: usize, mut regs: Registers) -> Registers {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x2000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    arena.write(at, code).unwrap();
    regs.eip = at;
    let mut interp = emu_cpu::Interpreter::new();
    for _ in 0..n {
        match interp.step(&mut regs, &mut arena).unwrap() {
            StepResult::Continue => {}
            _ => break,
        }
    }
    regs
}

fn run_interp(code: &[u8], n: usize, regs: Registers) -> Registers {
    run_interp_at(code, 0x1000, n, regs)
}

/// Executa o mesmo código pelo JIT e compara com o interpretador.
fn compare(code: &[u8], n: usize, mut regs: Registers) {
    let expected = run_interp(code, n, regs);

    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }

    use emu_cpu_jit::Jit;
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x2000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    arena.write(0x1000, code).unwrap();
    regs.eip = 0x1000;
    let mut jit = Jit::new();
    jit.set_enabled_raw(true);
    // Executa bloco a bloco, sincronizando `eip`.
    let mut steps = 0;
    while regs.eip != expected.eip && steps < 100 {
        let mut buf = [0u8; 64];
        let _ = arena.read(regs.eip, &mut buf);
        let mut covered = 0u32;
        let base = arena.base() as *mut u8;
        let bytes = &buf[..(expected.eip.wrapping_sub(regs.eip)).min(64) as usize];
        // SAFETY: base é a memória do guest; JIT habilitado.
        let mut bo = false;
        let ran = unsafe { jit.try_run(&mut regs, base, bytes, &mut covered, &mut bo, 0) }.unwrap();
        if !ran {
            panic!("JIT recusou o bloco em {:#x}", regs.eip);
        }
        assert!(covered > 0);
        steps += 1;
    }
    assert_eq!(regs.eax, expected.eax, "eax divergiu");
    assert_eq!(regs.ecx, expected.ecx, "ecx divergiu");
    assert_eq!(regs.ebx, expected.ebx, "ebx divergiu");
    assert_eq!(
        regs.eflags & 0x8D5,
        expected.eflags & 0x8D5,
        "flags divergiram"
    );
}

#[test]
fn tradutor_cobre_e_termina_com_ret() {
    use emu_cpu_jit::block::translate;
    // mov eax,5 ; add eax,3 ; mov ecx,eax ; inc ecx — o `inc` preserva o CF:
    // as flags do `add` são commitadas no slot 9 e o bloco cobre tudo.
    let code = [
        0xB8u8, 0x05, 0x00, 0x00, 0x00, 0x83, 0xC0, 0x03, 0x89, 0xC1, 0x41,
    ];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.x86_len, 11); // inclui o `inc` (via commit de flags)
                                 // Layout novo do `emit_chain`: o `ret` existe no meio e o código
                                 // termina com o SETUP do resolvedor (`br x7`).
    assert!(blk.code.contains(&0xD65F_03C0), "ret (X30) do epílogo");
    assert_eq!(*blk.code.last().unwrap(), 0xD61F_00E0); // br x7 (fim do SETUP)
}

#[test]
fn diferencial_mov_add() {
    let code = [
        0xB8u8, 0x05, 0x00, 0x00, 0x00, // mov eax,5
        0x83, 0xC0, 0x03, // add eax,3
        0x89, 0xC1, // mov ecx,eax
        0x41, // inc ecx
    ];
    compare(&code, 4, Registers::default());
}

#[test]
fn diferencial_encadeado_reg_imm() {
    // mov eax,10 ; mov ecx,eax ; add ecx,5 ; sub eax,3 ; xor edx,edx ; or edx,ecx
    let code = [
        0xB8u8, 0x0A, 0x00, 0x00, 0x00, // mov eax,10
        0x89, 0xC1, // mov ecx,eax
        0x83, 0xC1, 0x05, // add ecx,5
        0x83, 0xE8, 0x03, // sub eax,3
        0x31, 0xD2, // xor edx,edx
        0x09, 0xCA, // or edx,ecx
    ];
    compare(&code, 6, Registers::default());
}

#[test]
fn tradutor_jmp_rel8_termina_no_alvo() {
    use emu_cpu_jit::block::translate;
    // mov eax,5 ; jmp +1 -> 0x1008 (next_eip 0x1007 + 1)
    let code = [0xB8u8, 0x05, 0x00, 0x00, 0x00, 0xEB, 0x01];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 2);
    // O epílogo grava o EIP-alvo (0x1008) no slot 8, não o EIP de fall-through.
    // Procura o `MOVZ X10` com o imediato 0x1007 antes do `STR`/`RET`.
    assert!(
        blk.code.contains(&(0x5280_0000 | (0x1008u32 << 5) | 10)),
        "esperava o EIP-alvo 0x1008 no epílogo"
    );
}

#[test]
fn tradutor_jcc_apos_cmp_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // cmp eax,ebx (39 D8) ; jne -0x10 (75 F0) — o `jcc` deve ser traduzido
    // (as flags de `cmp` estão vivas em NZCV), e o bloco segue pelo caminho reto.
    let code = [0x39u8, 0xD8, 0x75, 0xF0, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    // cmp + jne + nop (a instrução após o jcc continua no bloco).
    assert_eq!(blk.insn_count, 3, "cmp, jne e nop devem ser traduzidos");
}

#[test]
fn tradutor_jcc_sem_flags_usa_eflags_de_entrada() {
    use emu_cpu_jit::block::translate;
    // jne +1 na *primeira* instrução: sem flag viva em NZCV, o `jcc` é
    // decidido pelos bits do slot de EFLAGS de entrada (slot 9) — o bloco
    // é marcado `entry_eflags` e o resolvedor o recusa como alvo de cadeia.
    let code = [0x75u8, 0x01];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert!(blk.entry_eflags);
}

#[test]
fn diferencial_jcc_eflags_tomado_e_nao_tomado() {
    // `jne` na primeira instrução: decidido pelos bits do slot de EFLAGS
    // de entrada (slot 9), sem nenhum flag-setter no bloco.
    // jne +5 (0x1002+5 = 0x1007) ; mov eax,1 ; mov eax,2
    let code = [
        0x75u8, 0x05, // jne +5
        0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax,1
        0xB8, 0x02, 0x00, 0x00, 0x00, // mov eax,2
    ];
    // ZF=0 → tomado (pula o mov eax,1).
    compare(&code, 2, Registers::default());
    // ZF=1 → não tomado (executa os dois movs).
    let mut regs = Registers::default();
    regs.eflags = emu_api::cpu::EFlags::ZF.bits();
    compare(&code, 3, regs);
    // `jp` (PF) também só é decidível pelo EFLAGS de entrada.
    let code = [
        0x7Au8, 0x05, // jp +5
        0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax,1
        0xB8, 0x02, 0x00, 0x00, 0x00, // mov eax,2
    ];
    let mut regs = Registers::default();
    regs.eflags = emu_api::cpu::EFlags::PF.bits();
    compare(&code, 2, regs);
}

#[test]
fn diferencial_alu_byte_flags() {
    // add al,1 com al=0x7F: resultado 0x80 — SF=1, OF=1, AF=1, PF=0.
    let code = [
        0xB8u8, 0x7F, 0x00, 0x00, 0x00, // mov eax,0x7F
        0x80, 0xC0, 0x01, // add al,1
    ];
    compare(&code, 2, Registers::default());
    // inc ah (byte alto de eax) com ah=0x7F.
    let code = [
        0xB8u8, 0x00, 0x7F, 0x00, 0x00, // mov eax,0x7F00
        0xFE, 0xC4, // inc ah
    ];
    compare(&code, 2, Registers::default());
    // cmp al,5 ; je tomado (byte no topo + NZCV Sub) ; mov eax,9 ; mov ecx,3
    let code = [
        0xB8u8, 0x05, 0x00, 0x00, 0x00, // mov eax,5
        0x80, 0xF8, 0x05, // cmp al,5
        0x74, 0x05, // je +5 -> mov ecx,3
        0xB8, 0x09, 0x00, 0x00, 0x00, // mov eax,9
        0xB9, 0x03, 0x00, 0x00, 0x00, // mov ecx,3
    ];
    compare(&code, 4, Registers::default());
}

#[test]
fn diferencial_neg_not_byte_e_xor_jcc() {
    // neg al com al=5: 0xFB, CF=1, SF=1.
    let code = [
        0xB8u8, 0x05, 0x00, 0x00, 0x00, // mov eax,5
        0xF6, 0xD8, // neg al
    ];
    compare(&code, 2, Registers::default());
    // not al com al=0x0F: 0xF0, sem tocar nas flags.
    let code = [
        0xB8u8, 0x0F, 0x00, 0x00, 0x00, // mov eax,0x0F
        0xF6, 0xD0, // not al
    ];
    compare(&code, 2, Registers::default());
    // xor eax,eax ; je tomado — o `je` logo após o xor decide pelo NZCV
    // que o `ANDS` do emissor deixou vivo (Logic).
    let code = [
        0x31u8, 0xC0, // xor eax,eax
        0x74, 0x05, // je +5 -> mov ecx,7
        0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax,1
        0xB9, 0x07, 0x00, 0x00, 0x00, // mov ecx,7
    ];
    compare(&code, 3, Registers::default());
}

#[test]
fn diferencial_setcc_cmov_apos_cmp() {
    // mov eax,3 ; mov ebx,5 ; cmp eax,ebx ; setl cl ; cmovl eax,ebx
    // 3 < 5 (com sinal): cl=1 e eax=5.
    let code = [
        0xB8u8, 0x03, 0x00, 0x00, 0x00, // mov eax,3
        0xBB, 0x05, 0x00, 0x00, 0x00, // mov ebx,5
        0x39, 0xD8, // cmp eax,ebx
        0x0F, 0x9C, 0xC1, // setl cl
        0x0F, 0x44, 0xC3, // cmovl eax,ebx
    ];
    compare(&code, 5, Registers::default());
}

#[test]
fn diferencial_setcc_cmov_eflags_entrada() {
    // `setcc`/`cmov` na PRIMEIRA instrução do bloco: sem flag viva em
    // NZCV, a decisão sai dos bits do slot 9 (EFLAGS de entrada). O bit
    // isolado vale 1 quando a condição é verdadeira só nas condições com
    // `when_one` (O/B/E/S/P/Be/L/Le); nas outras (No/Ae/Ne/Ns/Np/A/Ge/G)
    // ele vale 1 quando a condição é FALSA e precisa ser invertido.
    // Sem o fix, um `setg` com EFLAGS de entrada 0x84 (SF=1, ZF=0, OF=0
    // → G falso) devolvia 1 no JIT e o atômico Y era descartado no
    // frustum do Antz (resíduo −806 draws, 1B). Rodada 9.
    //
    // Código por condição: jmp +2 ; nop ; nop ; setCC cl ; mov eax,1.
    // O `jmp` fecha o primeiro bloco e o `setcc` abre o segundo (caminho
    // do slot 9). O interpretador executa 3 passos (jmp, setcc, mov).
    let conds: [u8; 16] = [
        0x90, 0x91, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0x9B, 0x9C, 0x9D, 0x9E,
        0x9F,
    ];
    // EFLAGS de entrada: 0x000 (tudo zero), 0x084 (SF+PF, o caso do Antz),
    // 0x8C5 (CF+PF+ZF+SF+OF) e 0x801 (CF+OF). Juntos dão verdadeiro e falso
    // para cada uma das 16 condições.
    for flags in [0x000u32, 0x084, 0x8C5, 0x801] {
        for opc in conds {
            let code = [
                0xEBu8, 0x02, // jmp +2 -> 0x1004
                0x90, 0x90, // nop ; nop
                0x0F, opc, 0xC1, // setCC cl
                0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax,1
            ];
            let mut regs = Registers::default();
            regs.eflags = flags;
            compare(&code, 3, regs);
        }
    }
    // `cmov` pelo mesmo caminho: cmovCC eax,ebx com ebx=0x77.
    // Condições com `when_one=false` (Ne/A/Ge/G) usam `csel EQ`.
    for (opc, flags) in [
        (0x45u8, 0x084u32), // cmovne: ZF=0 -> eax=0x77
        (0x45u8, 0x8C5u32), // cmovne: ZF=1 -> eax=0
        (0x47u8, 0x084u32), // cmova: CF=0,ZF=0 -> eax=0x77
        (0x47u8, 0x8C5u32), // cmova: CF=1,ZF=1 -> eax=0
        (0x4Du8, 0x084u32), // cmovge: SF=1,OF=0 -> eax=0
        (0x4Du8, 0x8C5u32), // cmovge: SF=1,OF=1 -> eax=0x77
        (0x4Fu8, 0x084u32), // cmovg: SF=1,OF=0 -> eax=0
        (0x4Fu8, 0x000u32), // cmovg: ZF=0,SF=0,OF=0 -> eax=0x77
    ] {
        let code = [
            0xEBu8, 0x02, // jmp +2 -> 0x1004
            0x90, 0x90, // nop ; nop
            0x0F, opc, 0xC3, // cmovCC eax,ebx
            0xB9, 0x01, 0x00, 0x00, 0x00, // mov ecx,1
        ];
        let mut regs = Registers::default();
        regs.eflags = flags;
        regs.ebx = 0x77;
        compare(&code, 3, regs);
    }
}

#[test]
fn diferencial_cdq_cwde_fwait() {
    // mov eax,-5 ; cdq (edx=~0) ; fwait ; mov eax,0x12348000 ; cwde
    let code = [
        0xB8u8, 0xFB, 0xFF, 0xFF, 0xFF, // mov eax,-5
        0x99, // cdq
        0x9B, // fwait
        0xB8, 0x00, 0x80, 0x34, 0x12, // mov eax,0x12348000
        0x98, // cwde -> eax=0xFFFF8000
    ];
    compare(&code, 5, Registers::default());
}

#[test]
fn diferencial_sahf_lahf() {
    // mov eax,0x8000 (AH=0x80) ; sahf (SF=1, resto 0) ; lahf (AH=0x82)
    let code = [
        0xB8u8, 0x00, 0x80, 0x00, 0x00, // mov eax,0x8000
        0x9E, // sahf
        0x9F, // lahf
    ];
    compare(&code, 3, Registers::default());
}

#[test]
fn diferencial_jecxz_tomado_e_nao_tomado() {
    // jecxz +5 ; mov eax,1 ; mov eax,2
    let code = [
        0xE3u8, 0x05, // jecxz +5
        0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax,1
        0xB8, 0x02, 0x00, 0x00, 0x00, // mov eax,2
    ];
    compare(&code, 2, Registers::default()); // ecx=0: tomado
    let mut regs = Registers::default();
    regs.ecx = 7;
    compare(&code, 3, regs); // ecx≠0: não tomado
                             // ECX escrito no mesmo bloco antes do jecxz: com regalloc (EMU_REGALLOC=1)
                             // o valor vivo está em X20, não no slot 1 — ler do slot dava o salto errado.
                             // mov ecx,0 ; jecxz +5 ; mov eax,1 ; mov eax,2
    let code2 = [
        0xB9u8, 0x00, 0x00, 0x00, 0x00, // mov ecx,0
        0xE3, 0x05, // jecxz +5
        0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax,1
        0xB8, 0x02, 0x00, 0x00, 0x00, // mov eax,2
    ];
    let mut regs = Registers::default();
    regs.ecx = 7;
    compare(&code2, 3, regs); // ecx virou 0 no bloco: tomado
                              // mov ecx,9 ; jecxz +5 ; mov eax,1 ; mov eax,2
    let code3 = [
        0xB9u8, 0x09, 0x00, 0x00, 0x00, // mov ecx,9
        0xE3, 0x05, // jecxz +5
        0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax,1
        0xB8, 0x02, 0x00, 0x00, 0x00, // mov eax,2
    ];
    compare(&code3, 4, Registers::default()); // ecx=9 no bloco: não tomado
}

#[test]
fn diferencial_adc_sbb() {
    // xor ebx,ebx ; mov eax,-1 ; add eax,1 (CF=1) ; adc ebx,0 -> ebx=1
    let code = [
        0x31u8, 0xDB, // xor ebx,ebx
        0xB8, 0xFF, 0xFF, 0xFF, 0xFF, // mov eax,-1
        0x83, 0xC0, 0x01, // add eax,1
        0x83, 0xD3, 0x00, // adc ebx,0
    ];
    compare(&code, 4, Registers::default());
    // mov eax,3 ; mov ebx,5 ; cmp eax,ebx (CF=1) ; sbb ecx,ecx -> ecx=-1
    let code = [
        0xB8u8, 0x03, 0x00, 0x00, 0x00, // mov eax,3
        0xBB, 0x05, 0x00, 0x00, 0x00, // mov ebx,5
        0x39, 0xD8, // cmp eax,ebx
        0x19, 0xC9, // sbb ecx,ecx
    ];
    compare(&code, 4, Registers::default());
    // mov eax,7 ; neg eax (CF=1) ; sbb ebx,ebx — o idioma quente do jogo
    let code = [
        0xB8u8, 0x07, 0x00, 0x00, 0x00, // mov eax,7
        0xF7, 0xD8, // neg eax
        0x19, 0xDB, // sbb ebx,ebx
    ];
    compare(&code, 3, Registers::default());
    // xor ebx,ebx ; mov eax,0xFF ; add al,1 (CF=1) ; adc bl,0 -> ebx=1
    let code = [
        0x31u8, 0xDB, // xor ebx,ebx
        0xB8, 0xFF, 0x00, 0x00, 0x00, // mov eax,0xFF
        0x80, 0xC0, 0x01, // add al,1
        0x80, 0xD3, 0x00, // adc bl,0
    ];
    compare(&code, 4, Registers::default());
}

#[test]
fn diferencial_rep_movs_stos_lods() {
    // mov esi,0x1100 ; mov edi,0x1200 ; mov ecx,3 ; rep movsl ;
    // mov edi,0x1300 ; mov eax,0xAABBCCDD ; mov ecx,2 ; rep stosl ;
    // mov esi,0x1100 ; lodsd ;
    // mov esi,0x110B ; mov edi,0x120B ; mov ecx,3 ; std ; rep movsb ; cld
    let code: &[u8] = &[
        0xBE, 0x00, 0x11, 0x00, 0x00, 0xBF, 0x00, 0x12, 0x00, 0x00, 0xB9, 0x03, 0x00, 0x00, 0x00,
        0xF3, 0xA5, 0xBF, 0x00, 0x13, 0x00, 0x00, 0xB8, 0xDD, 0xCC, 0xBB, 0xAA, 0xB9, 0x02, 0x00,
        0x00, 0x00, 0xF3, 0xAB, 0xBE, 0x00, 0x11, 0x00, 0x00, 0xAD, 0xBE, 0x0B, 0x11, 0x00, 0x00,
        0xBF, 0x0B, 0x12, 0x00, 0x00, 0xB9, 0x03, 0x00, 0x00, 0x00, 0xFD, 0xF3, 0xA4, 0xFC,
    ];
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    emu_cpu_jit::Jit::install_fault_handler();
    let setup = |a: &mut emu_mem::GuestArena| {
        a.map_region(0x1000, 0x3000, 7).unwrap();
        a.write(0x1000, code).unwrap();
        a.write_u32(0x1100, 0x1122_3344).unwrap();
        a.write_u32(0x1104, 0x5566_7788).unwrap();
        a.write_u32(0x1108, 0x99AA_BBCC).unwrap();
    };
    let mut ia = emu_mem::GuestArena::reserve().unwrap();
    setup(&mut ia);
    let mut ir = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    let mut it = emu_cpu::Interpreter::new();
    for _ in 0..16 {
        match it.step(&mut ir, &mut ia).unwrap() {
            StepResult::Continue => {}
            _ => break,
        }
    }
    let mut ja = emu_mem::GuestArena::reserve().unwrap();
    setup(&mut ja);
    let mut jr = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let base = ja.base() as *mut u8;
    let mut steps = 0;
    while jr.eip != ir.eip && steps < 100 {
        let mut buf = [0u8; 64];
        let _ = ja.read(jr.eip, &mut buf);
        let slice = &buf[..(0x1000 + code.len())
            .saturating_sub(jr.eip as usize)
            .min(64)];
        let mut cov = 0u32;
        let mut bo = false;
        let ran = unsafe { jit.try_run(&mut jr, base, slice, &mut cov, &mut bo, 0) }.unwrap();
        assert!(ran, "JIT recusou em {:#x}", jr.eip);
        steps += 1;
    }
    assert_eq!(jr.eip, ir.eip, "eip divergiu");
    assert_eq!(jr.eax, ir.eax, "eax divergiu");
    assert_eq!(jr.ecx, ir.ecx, "ecx divergiu");
    assert_eq!(jr.esi, ir.esi, "esi divergiu");
    assert_eq!(jr.edi, ir.edi, "edi divergiu");
    assert_eq!(jr.eflags & 0x8D5, ir.eflags & 0x8D5, "flags divergiram");
    let (mut jb, mut ib) = ([0u8; 0x300], [0u8; 0x300]);
    ja.read(0x1000, &mut jb).unwrap();
    ia.read(0x1000, &mut ib).unwrap();
    assert_eq!(jb, ib, "memória divergiu");
}

#[test]
fn diferencial_rep_stos_preserva_esi() {
    // mov esi,0x1100 ; mov edi,esi ; mov ecx,2 ; xor eax,eax ; rep stosl
    // O ESI não avança num STOS (regressão: fault em 0x4fe450 no Antz).
    let code = [
        0xBEu8, 0x00, 0x11, 0x00, 0x00, // mov esi,0x1100
        0x8B, 0xFE, // mov edi,esi
        0xB9, 0x02, 0x00, 0x00, 0x00, // mov ecx,2
        0x31, 0xC0, // xor eax,eax
        0xF3, 0xAB, // rep stosl
    ];
    compare_with_mem(
        &code,
        0x1000,
        5,
        &[(0x1100, 0xDEAD_BEEFu32)],
        Registers::default(),
    );
}

#[test]
fn diferencial_alu16_flags() {
    // mov eax,0x7FFF ; add ax,1 -> ax=0x8000, SF=1, OF=1, AF=1, PF=1
    let code = [
        0xB8u8, 0xFF, 0x7F, 0x00, 0x00, // mov eax,0x7FFF
        0x66, 0x83, 0xC0, 0x01, // add ax,1
    ];
    compare(&code, 2, Registers::default());
    // mov eax,0x12345678 ; mov ebx,0x5678 ; cmp ax,bx -> ZF=1
    let code = [
        0xB8u8, 0x78, 0x56, 0x34, 0x12, // mov eax,0x12345678
        0xBB, 0x78, 0x56, 0x00, 0x00, // mov ebx,0x5678
        0x66, 0x39, 0xD8, // cmp ax,bx
    ];
    compare(&code, 3, Registers::default());
    // mov eax,0xFFFF ; add eax,1 (CF=1) ; inc ax (ax=0, CF preservado)
    let code = [
        0xB8u8, 0xFF, 0xFF, 0x00, 0x00, // mov eax,0xFFFF
        0x83, 0xC0, 0x01, // add eax,1
        0x66, 0x40, // inc ax
    ];
    compare(&code, 3, Registers::default());
}

#[test]
fn diferencial_imul_inc_apos_flag_setter() {
    // mov eax,6 ; mov ebx,3 ; cmp eax,ebx (PF=1) ; imul ecx,eax,7
    // O imul preserva PF/SF/ZF/AF do cmp (commit no slot 9).
    let code = [
        0xB8u8, 0x06, 0x00, 0x00, 0x00, // mov eax,6
        0xBB, 0x03, 0x00, 0x00, 0x00, // mov ebx,3
        0x39, 0xD8, // cmp eax,ebx
        0x6B, 0xC8, 0x07, // imul ecx,eax,7
    ];
    compare(&code, 4, Registers::default());
    // mov eax,5 ; add eax,0xC (AF=1, PF=1) ; imul ecx,eax,3
    let code = [
        0xB8u8, 0x05, 0x00, 0x00, 0x00, // mov eax,5
        0x83, 0xC0, 0x0C, // add eax,0xC
        0x6B, 0xC8, 0x03, // imul ecx,eax,3
    ];
    compare(&code, 3, Registers::default());
    // mov eax,-1 ; add eax,1 (CF=1) ; inc ebx (preserva CF)
    let code = [
        0xB8u8, 0xFF, 0xFF, 0xFF, 0xFF, // mov eax,-1
        0x83, 0xC0, 0x01, // add eax,1
        0x43, // inc ebx
    ];
    compare(&code, 3, Registers::default());
}

#[test]
fn diferencial_jcc_nao_tomado() {
    // mov eax,5 ; cmp eax,eax ; jne +2 (não tomado) ; mov ecx,7
    let code = [
        0xB8u8, 0x05, 0x00, 0x00, 0x00, // mov eax,5
        0x39, 0xC0, // cmp eax,eax
        0x75, 0x02, // jne +2
        0xB9, 0x07, 0x00, 0x00, 0x00, // mov ecx,7
    ];
    compare(&code, 4, Registers::default());
}

#[test]
fn diferencial_jcc_tomado() {
    // mov eax,5 ; cmp eax,ebx(0) ; jne +1 (tomado, pula `inc ecx`) ; inc ecx ; mov ecx,2
    let code = [
        0xB8u8, 0x05, 0x00, 0x00, 0x00, // mov eax,5
        0x39, 0xD8, // cmp eax,ebx -> não iguais
        0x75, 0x01, // jne +1 -> 0x100A (tomado)
        0x41, // inc ecx (pulado)
        0xB9, 0x02, 0x00, 0x00, 0x00, // mov ecx,2
    ];
    // 3 instruções: mov, cmp, jne(tomado) -> eip 0x100A.
    compare(&code, 3, Registers::default());
}

/// Executa um único bloco do JIT a partir do início e compara o estado final com
/// o interpretador tendo executado até o **mesmo EIP**. Isso aceita que um
/// `jcc` tomado pare o bloco antes de instruções do caminho reto (o laço externo
/// as executará no próximo bloco), sem exigir um `end_eip` fixo.
fn compare_one_block(code: &[u8], mut regs: Registers) {
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    // Estado de entrada (antes de qualquer execução).
    let mut init = regs;
    init.eip = 0x1000;
    // JIT: um único bloco; observa onde ele parou.
    let mut ja = emu_mem::GuestArena::reserve().unwrap();
    ja.map_region(0x1000, 0x2000, 7).unwrap();
    ja.write(0x1000, code).unwrap();
    regs.eip = 0x1000;
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let mut buf = [0u8; 64];
    let _ = ja.read(0x1000, &mut buf);
    let base = ja.base() as *mut u8;
    let mut cov = 0u32;
    let mut bo = false;
    // Fatia ao tamanho do código: sem isto, os zeros do buffer viram
    // `add [eax],al` (ALU de 8 bits) estendendo o bloco além do teste.
    let ran =
        unsafe { jit.try_run(&mut regs, base, &buf[..code.len()], &mut cov, &mut bo, 0) }.unwrap();
    assert!(ran, "JIT recusou o bloco");
    let jit_eip = regs.eip;
    // Interp: a partir do estado inicial, executa até atingir o mesmo EIP.
    let mut ia = emu_mem::GuestArena::reserve().unwrap();
    ia.map_region(0x1000, 0x2000, 7).unwrap();
    ia.write(0x1000, code).unwrap();
    let mut ir = init;
    let mut it = emu_cpu::Interpreter::new();
    for _ in 0..16 {
        if ir.eip == jit_eip {
            break;
        }
        if !matches!(it.step(&mut ir, &mut ia).unwrap(), StepResult::Continue) {
            break;
        }
    }
    assert_eq!(ir.eip, jit_eip, "interpretador não chegou ao EIP do JIT");
    assert_eq!(regs.eax, ir.eax, "eax divergiu");
    assert_eq!(regs.ecx, ir.ecx, "ecx divergiu");
    assert_eq!(regs.edx, ir.edx, "edx divergiu");
    assert_eq!(regs.ebx, ir.ebx, "ebx divergiu");
    assert_eq!(
        regs.eflags & 0x8D5,
        ir.eflags & 0x8D5,
        "flags divergiram (jit={:#x} interp={:#x})",
        regs.eflags,
        ir.eflags
    );
}

/// Condições x86 que o JIT decide nativamente após um `cmp` (FlagOp::Sub).
///
/// Cada caso: `cmp eax, ebx` ; `jcc +1` ; `inc ecx`. Se o salto é tomado, o
/// `inc ecx` é pulado; senão, executa. Comparar `ecx` e `eip` distingue os dois
/// caminhos e valida que o `jcc` foi decidido certo.
#[test]
fn diferencial_condicoes_apos_cmp() {
    let jcc_codes = [
        0x74u8, // JE
        0x75,   // JNE
        0x72,   // JB
        0x73,   // JAE
        0x76,   // JBE
        0x77,   // JA
        0x7C,   // JL
        0x7D,   // JGE
        0x7E,   // JLE
        0x7F,   // JG
        0x78,   // JS
        0x79,   // JNS
        0x70,   // JO
        0x71,   // JNO
    ];
    let pairs = [(5u32, 5u32), (3, 7), (7, 3), (0, 0), (0x8000_0000, 1)];
    for &op in &jcc_codes {
        for &(a, b) in &pairs {
            // cmp eax,ebx ; jcc +1 (pula `inc ecx`) ; inc ecx
            let code = [0x39u8, 0xD8, op, 0x01, 0x41];
            let regs = Registers {
                eax: a,
                ebx: b,
                ..Registers::default()
            };
            compare_one_block(&code, regs);
        }
    }
}

/// Condições após `sub` (mesmo mapeamento de flags que `cmp`).
#[test]
fn diferencial_condicoes_apos_sub() {
    // sub eax, ebx ; jcc +1 ; inc ecx
    for op in [0x74u8, 0x75, 0x72, 0x73, 0x76, 0x77, 0x7C, 0x7D, 0x7E, 0x7F] {
        for &(a, b) in &[(5u32, 5u32), (3, 7), (7, 3), (0x8000_0000, 1)] {
            let code = [0x2Bu8, 0xC3, op, 0x01, 0x41];
            let regs = Registers {
                eax: a,
                ebx: b,
                ..Registers::default()
            };
            compare_one_block(&code, regs);
        }
    }
}

/// Condições após `add` (CF = carry, mapeamento de `B`/`Ae` inverte em relação
/// ao `cmp`).
#[test]
fn diferencial_condicoes_apos_add() {
    // add eax, ebx ; jcc +1 ; inc ecx
    for op in [0x74u8, 0x75, 0x72, 0x73, 0x78, 0x79, 0x70, 0x71] {
        for &(a, b) in &[
            (5u32, 5u32),
            (3, 7),
            (0xFFFF_FFFF, 1),
            (0x8000_0000, 0x8000_0000),
        ] {
            let code = [0x01u8, 0xD8, op, 0x01, 0x41];
            let regs = Registers {
                eax: a,
                ebx: b,
                ..Registers::default()
            };
            compare_one_block(&code, regs);
        }
    }
}

/// Condições após `and`/`test` (CF=OF=0): só NV importam.
#[test]
fn diferencial_condicoes_apos_and_test() {
    for op in [0x74u8, 0x75, 0x78, 0x79, 0x7C, 0x7D, 0x7E, 0x7F, 0x76, 0x77] {
        for &(a, b) in &[(5u32, 5u32), (0x8000_0000, 0x8000_0000), (1, 2)] {
            // and eax, ebx ; jcc +1 ; inc ecx
            let code = [0x21u8, 0xD8, op, 0x01, 0x41];
            let regs = Registers {
                eax: a,
                ebx: b,
                ..Registers::default()
            };
            compare_one_block(&code, regs);
            // test eax, ebx ; jcc +1 ; inc ecx
            let code = [0x85u8, 0xD8, op, 0x01, 0x41];
            compare_one_block(&code, regs);
        }
    }
}

/// JCC tomado: o stub grava o EIP-alvo e retorna; valida o caminho tomado.
#[test]
fn diferencial_jcc_tomado_stub() {
    // cmp eax, ebx ; je +3 (tomado quando iguais) ; 3 nops ; mov eax,0xAA
    // cmp/jcc ocupam 0x1000..0x1004; je alvo = next_eip(0x1004)+3 = 0x1007,
    // que é o início do `mov` (limite de instrução).
    let code = [
        0x39u8, 0xD8, // cmp eax,ebx
        0x74, 0x03, // je +3 -> 0x1007
        0x90, 0x90, 0x90, // 3 nops (pulados)
        0xB8, 0xAA, 0x00, 0x00, 0x00, // mov eax,0xAA (não executado)
    ];
    let regs = Registers {
        eax: 5,
        ebx: 5,
        ..Registers::default()
    };
    // Interpretador: cmp, je(tomado) -> eip 0x1007.
    compare_one_block(&code, regs);
}

/// JCC tomado após `add` (carry) exercita o mapeamento de CF de ADD.
#[test]
fn diferencial_add_carry_jc() {
    // add eax, ebx ; jb +3 (tomado se carry) ; 3 nops ; mov
    // add/jb ocupam 0x1000..0x1004; jb alvo = 0x1004+3 = 0x1007.
    let code = [
        0x01u8, 0xD8, // add eax,ebx
        0x72, 0x03, // jb +3 -> 0x1007
        0x90, 0x90, 0x90, // nops (pulados)
        0xB8, 0xBB, 0x00, 0x00, 0x00, // mov eax,0xBB
    ];
    let regs = Registers {
        eax: 0xFFFF_FFFF,
        ebx: 1, // carry
        ..Registers::default()
    };
    compare_one_block(&code, regs);
}

#[test]
fn diferencial_jmp_rel8() {
    // mov eax,1 ; jmp +2 ; mov eax,2 ; mov ecx,3
    let code = [
        0xB8u8, 0x01, 0x00, 0x00, 0x00, // mov eax,1
        0xEB, 0x05, // jmp +5 -> 0x100C
        0xB8, 0x02, 0x00, 0x00, 0x00, // mov eax,2 (pulado)
        0xB9, 0x03, 0x00, 0x00, 0x00, // mov ecx,3
    ];
    compare(&code, 2, Registers::default());
}

#[test]
fn jit_traduz_memoria_32bits() {
    // `mov eax, [esp+0x10]` acessa memória de 32 bits: agora o tradutor deve
    // aceitar o bloco (a proteção é o slot `W_FAULT_EIP` + handler de SIGSEGV).
    use emu_cpu_jit::block::translate;
    let code = [0x8Bu8, 0x44, 0x24, 0x10];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).expect("memória 32 bits deve ser traduzida");
    assert_eq!(blk.x86_len, 4);
    assert!(!blk.writes_mem, "mov r,[m] só lê");
}

#[test]
fn jit_traduz_alu16() {
    // `cmp ax, 1` é 16 bits: agora é traduzido (valor no topo do registrador,
    // `<<16`, flags reconstruidas com size=2). Antes ficava no interpretador.
    use emu_cpu_jit::block::translate;
    let code = [0x66u8, 0x83, 0xF8, 0x01]; // cmp ax, 1
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).expect("16 bits deve traduzir");
    assert_eq!(blk.insn_count, 1);
    assert_eq!(blk.x86_len, 4);
    // `xchg ax, bx` (66 87 D8) agora é traduzido: não mexe em flags e a
    // troca é load/load/store/store (ver `emit_insn`).
    let code = [0x66u8, 0x87, 0xD8]; // xchg ax, bx
    let blk = translate(&code, 0x1000, &regs, false).expect("xchg 16 bits deve traduzir");
    assert_eq!(blk.insn_count, 1);
    assert_eq!(blk.x86_len, 3);
    let mut regs = Registers::default();
    regs.eax = 0x1111_2222;
    regs.ebx = 0x3333_4444;
    compare(&code, 1, regs);
}

/// Compara JIT × interpretador incluindo o arquivo MMX e palavras de
/// memória (o `compare`/`compare_with_mem` só olham GPRs/flags).
/// `setup` escreve u32s em 0x1100+; `check_mem` lista os endereços cujos
/// u32s devem coincidir no fim.
fn compare_mm_mem(code: &[u8], n: usize, setup: &[(u32, u32)], check_mem: &[u32], regs: Registers) {
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    let mk_arena = || {
        let mut a = emu_mem::GuestArena::reserve().unwrap();
        a.map_region(0x1000, 0x2000, 7).unwrap();
        a.write(0x1000, code).unwrap();
        for &(addr, v) in setup {
            a.write_u32(addr, v).unwrap();
        }
        a
    };
    let mut ia = mk_arena();
    let mut ir = regs;
    ir.eip = 0x1000;
    let mut interp = emu_cpu::Interpreter::new();
    for _ in 0..n {
        if !matches!(interp.step(&mut ir, &mut ia).unwrap(), StepResult::Continue) {
            break;
        }
    }
    let mut ja = mk_arena();
    let mut jr = regs;
    jr.eip = 0x1000;
    emu_cpu_jit::Jit::install_fault_handler();
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let mut buf = [0u8; 64];
    let _ = ja.read(jr.eip, &mut buf);
    let mut covered = 0u32;
    let base = ja.base() as *mut u8;
    let mut bo = false;
    let slice = &buf[..code.len()];
    let ran = unsafe { jit.try_run(&mut jr, base, slice, &mut covered, &mut bo, 0) }.unwrap();
    assert!(ran, "JIT recusou o bloco movq/xchg");
    assert_eq!(jr.eip, ir.eip, "eip divergiu");
    assert_eq!(jr.eax, ir.eax, "eax divergiu");
    assert_eq!(jr.ecx, ir.ecx, "ecx divergiu");
    assert_eq!(jr.edx, ir.edx, "edx divergiu");
    assert_eq!(jr.ebx, ir.ebx, "ebx divergiu");
    assert_eq!(
        jr.mm, ir.mm,
        "mm divergiu (jit={:?} interp={:?})",
        jr.mm, ir.mm
    );
    for &addr in check_mem {
        let mut bj = [0u8; 4];
        let mut bi = [0u8; 4];
        ja.read(addr, &mut bj).unwrap();
        ia.read(addr, &mut bi).unwrap();
        assert_eq!(bj, bi, "memória em {addr:#x} divergiu");
    }
}

#[test]
fn diferencial_movq_mmx() {
    // `movq mm0,[0x1100]` ; `movq [0x1108],mm0`: load/store MMX de 64
    // bits no arquivo `regs.mm` (sem tocar o XMM). O `memset` MMX do
    // SND do Batman executa ~51k `movq` em 500M.
    let code = [
        0x0Fu8, 0x6F, 0x05, 0x00, 0x11, 0x00, 0x00, // movq mm0,[0x1100]
        0x0F, 0x7F, 0x05, 0x08, 0x11, 0x00, 0x00, // movq [0x1108],mm0
    ];
    let regs = Registers::default();
    compare_mm_mem(
        &code,
        2,
        &[(0x1100, 0xDEAD_BEEF), (0x1104, 0xCAFE_BABE)],
        &[0x1108, 0x110C],
        regs,
    );
    // reg-reg: `movq mm0,mm1`.
    let code = [0x0Fu8, 0x6F, 0xC1];
    let mut regs = Registers::default();
    regs.mm[1] = 0xDEAD_BEEF_CAFE_BABE;
    compare_mm_mem(&code, 1, &[], &[], regs);
}

#[test]
fn diferencial_mmx_blitter_bink() {
    // Uma iteração do corpo do blitter do Bink (`binkw32.dll`,
    // 0x100f3d31–0x100f3e0e, trecho 0x100f3d31–0x100f3dcf): a sequência
    // exata de ops MMX do loop, com os operandos-memória apontando para
    // a região de dados do teste. `mm7` é a constante de saturação do
    // blitter; `mm0` começa zerado (`pxor mm0,mm0` no loop).
    let code = [
        0x0Fu8, 0x6E, 0x25, 0x00, 0x11, 0x00, 0x00, // movd mm4,[0x1100]
        0x0F, 0xEF, 0xC0, // pxor mm0,mm0
        0x0F, 0x60, 0xE0, // punpcklbw mm4,mm0
        0x0F, 0xD9, 0x25, 0x08, 0x11, 0x00, 0x00, // psubusw mm4,[0x1108]
        0x0F, 0x71, 0xF4, 0x02, // psllw mm4,2
        0x0F, 0xE5, 0x25, 0x10, 0x11, 0x00, 0x00, // pmulhw mm4,[0x1110]
        0x0F, 0xFD, 0xCC, // paddw mm1,mm4
        0x0F, 0xED, 0xCF, // paddsw mm1,mm7
        0x0F, 0xD9, 0xCF, // psubusw mm1,mm7
        0x0F, 0x61, 0xC8, // punpcklwd mm1,mm0
        0x0F, 0x72, 0xF1, 0x08, // pslld mm1,8
        0x0F, 0xEB, 0xCA, // por mm1,mm2
        0x0F, 0x7F, 0x0D, 0x18, 0x11, 0x00, 0x00, // movq [0x1118],mm1
    ];
    let mut regs = Registers::default();
    regs.mm[1] = 0x0102_0304_0506_0708;
    regs.mm[2] = 0x1000_2000_3000_4000;
    regs.mm[7] = 0x00FF_00FF_00FF_00FF;
    compare_mm_mem(
        &code,
        13,
        &[
            (0x1100, 0x4433_2211),
            (0x1108, 0x0010_0020),
            (0x110C, 0x0030_0040),
            (0x1110, 0x4000_4000),
            (0x1114, 0x4000_4000),
        ],
        &[0x1118, 0x111C],
        regs,
    );
}

#[test]
fn diferencial_xchg_mem() {
    // `xchg [0x1100],eax`: o valor da memória vai para eax e o de eax
    // para a memória (ordem load/load/store/store do interpretador).
    let code = [0x87u8, 0x05, 0x00, 0x11, 0x00, 0x00];
    let mut regs = Registers::default();
    regs.eax = 0x1122_3344;
    compare_mm_mem(&code, 1, &[(0x1100, 0xDEAD_BEEF)], &[0x1100], regs);
}

/// Como `run_mixed`, mas com `try_run_fpu`: o JIT traduz o x87 (o estado
/// da FPU é sincronizado com `interp.fpu` a cada despacho) e só os blocos
/// recusados caem no interpretador. É o caminho que exercita as
/// transcendentais traduzidas (`fsin`/`fcos`/… via libm).
fn run_mixed_fpu(
    code: &[u8],
    setup: &[(u32, f32)],
) -> (Registers, emu_cpu::Interpreter, emu_mem::GuestArena) {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena.map_region(0x1000, 0x2000, 7).unwrap();
    arena.write(0x1000, code).unwrap();
    for &(addr, v) in setup {
        arena.write(addr, &v.to_le_bytes()).unwrap();
    }
    let mut regs = Registers::default();
    regs.eip = 0x1000;
    let mut interp = emu_cpu::Interpreter::new();
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let end = 0x1000 + code.len() as u32;
    let mut steps = 0;
    while regs.eip != end && steps < 200 {
        let mut buf = [0u8; 64];
        let _ = arena.read(regs.eip, &mut buf);
        let base = arena.base() as *mut u8;
        let mut cov = 0u32;
        let mut bo = false;
        let slice = &buf[..(end - regs.eip).min(64) as usize];
        let ran = unsafe {
            jit.try_run_fpu(
                &mut regs,
                base,
                slice,
                &mut cov,
                &mut bo,
                0,
                &mut interp.fpu,
            )
        }
        .unwrap();
        if !ran || bo {
            match interp.step(&mut regs, &mut arena).unwrap() {
                StepResult::Continue => {}
                _ => break,
            }
        }
        steps += 1;
    }
    (regs, interp, arena)
}

/// Compara o resultado de um programa x87 curto (JIT com FPU ×
/// interpretador puro): bytes de memória nos endereços de saída, `eip` e
/// `top` da FPU. A comparação é bit-exata — as transcendentais chamam a
/// mesma libm nos dois lados.
fn check_transcendental(code: &[u8], setup: &[(u32, f32)], outs: &[u32]) {
    // Referência: interpretador puro.
    let mut ia = emu_mem::GuestArena::reserve().unwrap();
    ia.map_region(0x1000, 0x2000, 7).unwrap();
    ia.write(0x1000, code).unwrap();
    for &(addr, v) in setup {
        ia.write(addr, &v.to_le_bytes()).unwrap();
    }
    let mut ir = Registers::default();
    ir.eip = 0x1000;
    let mut interp = emu_cpu::Interpreter::new();
    let end = 0x1000 + code.len() as u32;
    while ir.eip != end {
        if !matches!(interp.step(&mut ir, &mut ia).unwrap(), StepResult::Continue) {
            break;
        }
    }
    // JIT com FPU.
    let (mr, mit, mut ma) = run_mixed_fpu(code, setup);
    assert_eq!(mr.eip, ir.eip, "eip divergiu");
    assert_eq!(mit.fpu.top, interp.fpu.top, "top da FPU divergiu");
    for &addr in outs {
        let mut mj = [0u8; 4];
        let mut mi = [0u8; 4];
        ma.read(addr, &mut mj).unwrap();
        ia.read(addr, &mut mi).unwrap();
        assert_eq!(
            mj,
            mi,
            "saída em {addr:#x} divergiu (jit={:?} interp={:?})",
            f32::from_le_bytes(mj),
            f32::from_le_bytes(mi)
        );
    }
}

#[test]
fn diferencial_transcendentais() {
    // `fsin`/`fcos`/`fptan`/`fpatan`/`fsincos`/`fyl2x`/`f2xm1`/`fscale`
    // via libm, com valores normais, extremos e negativos. O `flds`/`fstps`
    // é o transporte f32↔f64 (exato nos dois lados).
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    // flds [0x2000]; <op>; fstps [0x2004]
    let one = |op: [u8; 2]| {
        [
            0xD9, 0x05, 0x00, 0x20, 0x00, 0x00, op[0], op[1], 0xD9, 0x1D, 0x04, 0x20, 0x00, 0x00,
        ]
    };
    let vals: [f32; 9] = [
        0.5,
        1.0,
        -1.0,
        0.0,
        2.0,
        std::f32::consts::PI,
        100.0,
        1e-6,
        -123.456,
    ];
    for &x in &vals {
        check_transcendental(&one([0xD9, 0xFE]), &[(0x2000, x)], &[0x2004]); // fsin
        check_transcendental(&one([0xD9, 0xFF]), &[(0x2000, x)], &[0x2004]); // fcos
        check_transcendental(&one([0xD9, 0xF0]), &[(0x2000, x)], &[0x2004]); // f2xm1
    }
    // fptan: fstps [0x2004] = 1.0, fstps [0x2008] = tan.
    for &x in &[0.5, 1.0, -1.0, 0.0, 2.0, std::f32::consts::PI] {
        let code = [
            0xD9, 0x05, 0x00, 0x20, 0x00, 0x00, // flds [0x2000]
            0xD9, 0xF2, // fptan
            0xD9, 0x1D, 0x04, 0x20, 0x00, 0x00, // fstps [0x2004] (1.0)
            0xD9, 0x1D, 0x08, 0x20, 0x00, 0x00, // fstps [0x2008] (tan)
        ];
        check_transcendental(&code, &[(0x2000, x)], &[0x2004, 0x2008]);
    }
    // fsincos: fstps [0x2004] = cos, fstps [0x2008] = sin.
    for &x in &[0.5, 1.0, -1.0, 0.0, 2.0, std::f32::consts::PI] {
        let code = [
            0xD9, 0x05, 0x00, 0x20, 0x00, 0x00, // flds [0x2000]
            0xD9, 0xFB, // fsincos
            0xD9, 0x1D, 0x04, 0x20, 0x00, 0x00, // fstps [0x2004] (cos)
            0xD9, 0x1D, 0x08, 0x20, 0x00, 0x00, // fstps [0x2008] (sin)
        ];
        check_transcendental(&code, &[(0x2000, x)], &[0x2004, 0x2008]);
    }
    // fpatan / fyl2x / fscale: dois operandos.
    // flds [0x2000]; flds [0x2004]; <op>; fstps [0x2008]
    let two = |op: [u8; 2]| {
        [
            0xD9, 0x05, 0x00, 0x20, 0x00, 0x00, 0xD9, 0x05, 0x04, 0x20, 0x00, 0x00, op[0], op[1],
            0xD9, 0x1D, 0x08, 0x20, 0x00, 0x00,
        ]
    };
    for &(a, b) in &[
        (829.38f32, 829.38f32),
        (1.0, 0.0),
        (0.0, 1.0),
        (-1.0, 1.0),
        (100.0, -3.0),
        (0.5, 2.0),
    ] {
        check_transcendental(&two([0xD9, 0xF3]), &[(0x2000, a), (0x2004, b)], &[0x2008]); // fpatan
        check_transcendental(&two([0xD9, 0xF1]), &[(0x2000, a), (0x2004, b)], &[0x2008]);
        // fyl2x
    }
    for &(x, e) in &[
        (2.0f32, 3.0f32),
        (1.5, -2.0),
        (0.5, 10.0),
        (3.0, 3.7),
        (1.0, -10.0),
        (0.25, 0.0),
    ] {
        check_transcendental(&two([0xD9, 0xFD]), &[(0x2000, x), (0x2004, e)], &[0x2008]);
        // fscale
    }
}

/// Executa um bloco pelo JIT e pelo interpretador sobre **arenas separadas**
/// (para blocos que leem/escrevem memória) e compara o estado.
fn compare_with_mem(code: &[u8], at: u32, n: usize, setup: &[(u32, u32)], regs: Registers) {
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    let mk_arena = || {
        let mut a = emu_mem::GuestArena::reserve().unwrap();
        a.map_region(0x1000, 0x2000, 7).unwrap();
        a.write(at, code).unwrap();
        for &(addr, v) in setup {
            let _ = addr;
            a.write_u32(0x1100, v).unwrap();
        }
        a
    };
    // interpretador
    let mut ia = mk_arena();
    let mut ir = regs;
    ir.eip = at;
    let mut interp = emu_cpu::Interpreter::new();
    for _ in 0..n {
        if !matches!(interp.step(&mut ir, &mut ia).unwrap(), StepResult::Continue) {
            break;
        }
    }
    // JIT
    let ja = mk_arena();
    let mut jr = regs;
    jr.eip = at;
    // O buffer de 64B tem zeros após o código: com a ALU de 8 bits no JIT,
    // eles viram `add [eax],al` dentro do bloco e podem faltar — o handler
    // de fault (precise resume) precisa estar instalado, como no
    // `Machine` real (`enable_jit`).
    emu_cpu_jit::Jit::install_fault_handler();
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    for _ in 0..n {
        let mut buf = [0u8; 64];
        let _ = ja.read(jr.eip, &mut buf);
        let mut covered = 0u32;
        let base = ja.base() as *mut u8;
        let mut bo = false;
        let slice = &buf[..(at as usize + code.len())
            .saturating_sub(jr.eip as usize)
            .min(64)];
        let ran = unsafe { jit.try_run(&mut jr, base, slice, &mut covered, &mut bo, 0) }.unwrap();
        if !ran {
            break;
        }
    }
    assert_eq!(jr.eax, ir.eax, "eax divergiu");
    assert_eq!(jr.ecx, ir.ecx, "ecx divergiu");
    assert_eq!(jr.edx, ir.edx, "edx divergiu");
    assert_eq!(jr.esi, ir.esi, "esi divergiu");
    assert_eq!(
        jr.eflags & 0x8D5,
        ir.eflags & 0x8D5,
        "flags divergiram (jit={:#x} interp={:#x})",
        jr.eflags,
        ir.eflags
    );
}

#[test]
fn diferencial_mov_mem_load_store() {
    // mov eax, [0x611b1c] ; mov [0x611b20], eax
    let code = [0xA1u8, 0x00, 0x11, 0x00, 0x00];
    let regs = Registers::default();
    compare_with_mem(&code, 0x1000, 1, &[(0x1100, 0xDEAD_BEEFu32)], regs);
}

#[test]
fn diferencial_mov_index_scale8() {
    // mov edx, 0x1000(,%edi,8)  => bytes: 8B 14 FD 00 10 00 00
    let code = [0x8Bu8, 0x14, 0xFD, 0x00, 0x10, 0x00, 0x00];
    let mut a = emu_mem::GuestArena::reserve().unwrap();
    a.map_region(0x1000, 0x3000, 7).unwrap();
    a.write(0x1000, &code).unwrap();
    a.write_u32(0x1000 + 8 * 4, 0xABCD_1234).unwrap();
    // interp
    let mut ir = Registers {
        eip: 0x1000,
        edi: 4,
        ..Registers::default()
    };
    let mut ia = emu_mem::GuestArena::reserve().unwrap();
    ia.map_region(0x1000, 0x3000, 7).unwrap();
    ia.write(0x1000, &code).unwrap();
    ia.write_u32(0x1000 + 8 * 4, 0xABCD_1234).unwrap();
    emu_cpu::Interpreter::new().step(&mut ir, &mut ia).unwrap();
    // jit
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    let mut jr = Registers {
        eip: 0x1000,
        edi: 4,
        ..Registers::default()
    };
    emu_cpu_jit::Jit::install_fault_handler();
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let base = a.base() as *mut u8;
    let mut buf = [0u8; 64];
    a.read(0x1000, &mut buf).unwrap();
    let mut cov = 0u32;
    let mut bo = false;
    unsafe {
        jit.try_run(&mut jr, base, &buf[..code.len()], &mut cov, &mut bo, 0)
            .unwrap();
    }
    assert_eq!(
        jr.edx, ir.edx,
        "edx: jit={:#x} interp={:#x}",
        jr.edx, ir.edx
    );
}

#[test]
fn diferencial_guarda_de_fault_empacotada_retoma_no_eip_exato() {
    // Valida o guarda de fault empacotado `(delta << 6) | count` com
    // execução real: um acesso no MEIO do bloco falta, e o JIT deve
    // devolver bailout com o eip da instrução que faltou e o prefixo já
    // executado (precise resume).
    //   mov eax,0x11111111 ; mov ebx,[0x30000] ; mov ecx,0x22222222
    // 0x30000 não está mapeado: o 2º acesso falta. O 1º já executou, o 3º não.
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    emu_cpu_jit::Jit::install_fault_handler();
    let code = [
        0xB8u8, 0x11, 0x11, 0x11, 0x11, // mov eax,0x11111111 (pos 0)
        0x8B, 0x1D, 0x00, 0x00, 0x03, 0x00, // mov ebx,[0x30000] (pos 5)
        0xB9, 0x22, 0x22, 0x22, 0x22, // mov ecx,0x22222222 (pos 11)
    ];
    let mut a = emu_mem::GuestArena::reserve().unwrap();
    a.map_region(0x1000, 0x2000, 7).unwrap();
    a.write(0x1000, &code).unwrap();
    let mut jr = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let base = a.base() as *mut u8;
    let mut buf = [0u8; 64];
    a.read(0x1000, &mut buf).unwrap();
    let mut cov = 0u32;
    let mut bo = false;
    let ran = unsafe {
        jit.try_run(&mut jr, base, &buf, &mut cov, &mut bo, 0)
            .unwrap()
    };
    assert!(
        !ran,
        "o bloco com acesso inválido não deve executar até o fim"
    );
    assert!(bo, "o acesso inválido deve devolver bailout");
    assert_eq!(cov, 1, "só o 1º mov executou antes do fault");
    assert_eq!(jr.eip, 0x1005, "retoma na instrução que faltou (pos 5)");
    assert_eq!(jr.eax, 0x11111111, "o 1º mov já executou");
    assert_eq!(jr.ebx, 0, "o load que faltou não alterou ebx");
    assert_eq!(jr.ecx, 0, "o 3º mov não executou");
}

/// Compara JIT vs interpretador com pilha no guest (push/pop/leave).
fn compare_stack(code: &[u8], n: usize, regs: Registers, initial: &[(u32, u32)]) {
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    let mk = || {
        let mut a = emu_mem::GuestArena::reserve().unwrap();
        a.map_region(0x1000, 0x2000, 7).unwrap();
        a.write(0x1000, code).unwrap();
        for &(addr, v) in initial {
            a.write_u32(addr, v).unwrap();
        }
        a
    };
    let mut ia = mk();
    let mut ir = regs;
    ir.eip = 0x1000;
    let mut it = emu_cpu::Interpreter::new();
    for _ in 0..n {
        if !matches!(it.step(&mut ir, &mut ia).unwrap(), StepResult::Continue) {
            break;
        }
    }
    let ja = mk();
    let mut jr = regs;
    jr.eip = 0x1000;
    // Idem ao `compare_with_mem`: handler de fault instalado (os zeros do
    // buffer de 64B agora são traduzidos como ALU de 8 bits).
    emu_cpu_jit::Jit::install_fault_handler();
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    // Para quando o eip alcançar o do interpretador (como `compare` faz):
    // um `try_run` pode executar uma cadeia inteira, e rodar de novo no
    // mesmo eip re-executaria o bloco com o estado já avançado.
    let mut steps = 0;
    while jr.eip != ir.eip && steps < 100 {
        let mut buf = [0u8; 64];
        let _ = ja.read(jr.eip, &mut buf);
        let mut cov = 0u32;
        let mut bo = false;
        let base = ja.base() as *mut u8;
        let slice = &buf[..(0x1000 + code.len())
            .saturating_sub(jr.eip as usize)
            .min(64)];
        if !unsafe { jit.try_run(&mut jr, base, slice, &mut cov, &mut bo, 0) }.unwrap() {
            break;
        }
        steps += 1;
    }
    assert_eq!(jr.esp, ir.esp, "esp divergiu");
    assert_eq!(jr.ebp, ir.ebp, "ebp divergiu");
    assert_eq!(jr.eax, ir.eax, "eax divergiu");
    assert_eq!(jr.ecx, ir.ecx, "ecx divergiu");
    assert_eq!(jr.ebx, ir.ebx, "ebx divergiu");
}

#[test]
fn diferencial_push_pop_leave() {
    // push eax ; push ebx ; pop ecx ; push ecx ; leave
    let code = [0x50u8, 0x53, 0x59, 0x51, 0xC9];
    let regs = Registers {
        eax: 0x1111_1111,
        ebx: 0x2222_2222,
        ebp: 0x1F00,
        esp: 0x1F80,
        ..Registers::default()
    };
    compare_stack(&code, 5, regs, &[(0x1F00, 0xDEAD_BEEF)]);
}

#[test]
fn diferencial_call_epilogo_leave_encadeado() {
    // Reproduz o DIVERGE do VERIFY 500M (eip=0x55acf9, ebp divergiu):
    // um `call` direto encadeia para um epílogo com pops + `leave` +
    // `push ecx` + `ret`. O `leave` (`mov esp,ebp; pop ebp`) lê o ebp
    // salvo da pilha — o valor tem que ser o mesmo no JIT e no
    // interpretador depois da cadeia.
    // O alvo do `call` (0x1010) é DIFERENTE do endereço de retorno
    // (0x1005): se fossem iguais, o loop do harness pararia depois de só
    // o `call` (o eip já bateria com o final do interpretador) sem
    // executar o callee.
    // 0x1000: call 0x1010 ; 0x1005: nop×11 (endereço de retorno) ;
    // 0x1010: pop ecx ; pop edi ; pop esi ; pop ebx ; leave ; push ecx ; ret
    let mut code = vec![
        0xE8u8, 0x0B, 0x00, 0x00, 0x00, // call 0x1010
    ];
    code.extend([0x90u8; 11]); // nop × 11 (0x1005..0x100F)
    code.extend([
        0x59, // pop ecx
        0x5F, // pop edi
        0x5E, // pop esi
        0x5B, // pop ebx
        0xC9, // leave
        0x51, // push ecx
        0xC3, // ret
    ]);
    let regs = Registers {
        ebp: 0x1F00,
        esp: 0x1F80,
        ..Registers::default()
    };
    // [0x1F00] = ebp salvo (o `leave` tem que devolver este valor);
    // [0x1F80..] = valores dos pops.
    compare_stack(
        &code,
        8,
        regs,
        &[
            (0x1F00, 0xAAAA_0000),
            (0x1F80, 0x2222_2222),
            (0x1F84, 0x3333_3333),
            (0x1F88, 0x4444_4444),
        ],
    );
}

/// `chain_wrote_mem`: o flag do último `try_run` é o OR do `writes_mem` de
/// TODOS os blocos da cadeia. Regressão do falso positivo do VERIFY em
/// 0x55acf9: o bloco de entrada (só leitura) encadeava para um `call` +
/// epílogo que escrevem na pilha, mas o verificador olhava só o primeiro
/// bloco e reexecutava o interpretador sobre a memória já alterada.
/// O alvo precisa já estar compilado (senão o resolvedor recusa o elo na
/// primeira passada): pré-executa o alvo uma vez, depois roda da entrada.
fn chain_wrote_mem_once(code: &[u8], target_eip: u32, entry_eip: u32) -> Option<bool> {
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return None;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return None;
    }
    let mk = || {
        let mut a = emu_mem::GuestArena::reserve().unwrap();
        a.map_region(0x1000, 0x2000, 7).unwrap();
        a.write(0x1000, code).unwrap();
        a.write_u32(0x1F80, 0x1005).unwrap();
        a
    };
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let run = |jit: &mut emu_cpu_jit::Jit, arena: &emu_mem::GuestArena, eip: u32| {
        let mut r = Registers {
            esp: 0x1F80,
            ..Registers::default()
        };
        r.eip = eip;
        let mut buf = [0u8; 64];
        let _ = arena.read(eip, &mut buf);
        let mut cov = 0u32;
        let mut bo = false;
        let base = arena.base() as *mut u8;
        let ran = unsafe { jit.try_run(&mut r, base, &buf, &mut cov, &mut bo, 0) }.unwrap();
        assert!(ran, "try_run não executou em {:#x}", eip);
    };
    let a1 = mk();
    run(&mut jit, &a1, target_eip);
    let a2 = mk();
    run(&mut jit, &a2, entry_eip);
    Some(jit.chain_wrote_mem())
}

#[test]
fn cadeia_escreve_mem_flag() {
    // Entrada `jmp 0x1010` (não escreve) -> alvo `push eax; pop eax; ret`
    // (escreve): o flag tem que ser `true` — o OR da cadeia.
    let mut code = vec![0xE9u8, 0x0B, 0x00, 0x00, 0x00]; // jmp 0x1010
    code.extend([0x90u8; 11]);
    code.extend([0x50, 0x58, 0xC3]); // push eax ; pop eax ; ret
    if let Some(v) = chain_wrote_mem_once(&code, 0x1010, 0x1000) {
        assert!(v, "cadeia que escreve memória devolveu false");
    }
}

#[test]
fn cadeia_nao_escreve_mem_flag() {
    // Entrada `jmp 0x1010` -> alvo `mov eax,ebx; ret` (nada escreve):
    // o flag tem que ser `false`.
    let mut code = vec![0xE9u8, 0x0B, 0x00, 0x00, 0x00]; // jmp 0x1010
    code.extend([0x90u8; 11]);
    code.extend([0x89, 0xD8, 0xC3]); // mov eax,ebx ; ret
    if let Some(v) = chain_wrote_mem_once(&code, 0x1010, 0x1000) {
        assert!(!v, "cadeia que não escreve memória devolveu true");
    }
}

/// Execução mista JIT+interpretador — o modelo do `Machine::run`: o JIT
/// traduz o que suporta e o interpretador executa o resto (aqui o x87).
/// Devolve (regs, interpretador, arena) para comparar também o estado da
/// FPU e a memória escrita pelo `fstps`.
fn run_mixed(
    code: &[u8],
    setup: &[(u32, f32)],
) -> (Registers, emu_cpu::Interpreter, emu_mem::GuestArena) {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena.map_region(0x1000, 0x2000, 7).unwrap();
    arena.write(0x1000, code).unwrap();
    for &(addr, v) in setup {
        arena.write(addr, &v.to_le_bytes()).unwrap();
    }
    let mut regs = Registers::default();
    regs.eip = 0x1000;
    let mut interp = emu_cpu::Interpreter::new();
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let end = 0x1000 + code.len() as u32;
    let mut steps = 0;
    while regs.eip != end && steps < 200 {
        let mut buf = [0u8; 64];
        let _ = arena.read(regs.eip, &mut buf);
        let base = arena.base() as *mut u8;
        let mut cov = 0u32;
        let mut bo = false;
        let slice = &buf[..(end - regs.eip).min(64) as usize];
        let ran = unsafe { jit.try_run(&mut regs, base, slice, &mut cov, &mut bo, 0) }.unwrap();
        if !ran || bo {
            // JIT recusou (ex.: x87) ou o bloco sofreu fault: um passo no
            // interpretador, que é o dono do estado da FPU.
            match interp.step(&mut regs, &mut arena).unwrap() {
                StepResult::Continue => {}
                _ => break,
            }
        }
        steps += 1;
    }
    (regs, interp, arena)
}

#[test]
fn diferencial_fpatan_misto_jit_interp() {
    // A sequência do jogo (0x420e50) com GPRs ao redor: o JIT traduz os
    // `mov`/`add` e o interpretador executa `flds`/`fpatan`/`fmuls`/`fstps`.
    // Se o `fpatan` ainda fosse Nop, o ângulo seria 829.38*57.295776 e o
    // teste falharia; se o JIT engolisse o x87, divergiria do interpretador.
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    let code: &[u8] = &[
        0xB8, 0x05, 0x00, 0x00, 0x00, // mov eax, 5
        0xBB, 0x07, 0x00, 0x00, 0x00, // mov ebx, 7
        0xD9, 0x05, 0x00, 0x20, 0x00, 0x00, // flds [0x2000] (dX)
        0xD9, 0x05, 0x04, 0x20, 0x00, 0x00, // flds [0x2004] (dx)
        0xD9, 0xF3, // fpatan
        0xD8, 0x0D, 0x08, 0x20, 0x00, 0x00, // fmuls [0x2008] (57.295776)
        0xD9, 0x1D, 0x0C, 0x20, 0x00, 0x00, // fstps [0x200c]
        0x01, 0xD8, // add eax, ebx
    ];
    let setup = [
        (0x2000u32, 829.38f32),
        (0x2004, 829.38f32),
        (0x2008, 57.295776f32),
    ];
    // Esperado: interpretador puro.
    let mut ia = emu_mem::GuestArena::reserve().unwrap();
    ia.map_region(0x1000, 0x2000, 7).unwrap();
    ia.write(0x1000, code).unwrap();
    for &(addr, v) in &setup {
        ia.write(addr, &v.to_le_bytes()).unwrap();
    }
    let mut ir = Registers::default();
    ir.eip = 0x1000;
    let mut interp = emu_cpu::Interpreter::new();
    for _ in 0..8 {
        if !matches!(interp.step(&mut ir, &mut ia).unwrap(), StepResult::Continue) {
            break;
        }
    }
    let mut ebuf = [0u8; 4];
    ia.read(0x200c, &mut ebuf).unwrap();

    // Misto: JIT nos movs/add, interpretador no x87.
    let (mr, mit, mut ma) = run_mixed(code, &setup);
    let mut mbuf = [0u8; 4];
    ma.read(0x200c, &mut mbuf).unwrap();
    assert_eq!(
        mr.eax, ir.eax,
        "eax divergiu (jit={} interp={})",
        mr.eax, ir.eax
    );
    assert_eq!(mr.eip, ir.eip, "eip divergiu");
    assert_eq!(mit.fpu.top, interp.fpu.top, "top da FPU divergiu");
    assert_eq!(
        mbuf, ebuf,
        "ângulo divergiu (misto={:?} interp={:?})",
        mbuf, ebuf
    );
    assert!(
        (f32::from_le_bytes(ebuf) - 45.0f32).abs() < 1e-3,
        "ângulo={} (esperado 45.0)",
        f32::from_le_bytes(ebuf)
    );
}

// ---------------------------------------------------------------------------
// Shifts, imul, lea e ALU com memória (JIT efficiency, 2026-12-08).
// ---------------------------------------------------------------------------

#[test]
fn diferencial_shift_shl_1_flags() {
    // mov eax,0x80000001 ; shl eax,1  -> eax=2, CF=1, OF=1
    let code = [0xB8u8, 0x01, 0x00, 0x00, 0x80, 0xD1, 0xE0];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_shift_shr_1_flags() {
    // mov eax,0x80000003 ; shr eax,1  -> eax=0x40000001, CF=1, OF=1
    let code = [0xB8u8, 0x03, 0x00, 0x00, 0x80, 0xD1, 0xE8];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_shift_sar_imm_flags() {
    // mov eax,0x80000000 ; sar eax,4  -> eax=0xF8000000, CF=0, OF=0, SF=1
    let code = [0xB8u8, 0x00, 0x00, 0x00, 0x80, 0xC1, 0xF8, 0x04];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_shift_shl_imm_overflow() {
    // mov eax,0x40000000 ; shl eax,2  -> eax=0, CF=1, OF=1, ZF=1
    let code = [0xB8u8, 0x00, 0x00, 0x00, 0x40, 0xC1, 0xE0, 0x02];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_shift16_flags() {
    // shl ax,1: mov eax,0x12348001 ; shl ax,1 -> eax=0x12340002, CF=1, OF=1
    let code = [0xB8u8, 0x01, 0x00, 0x34, 0x12, 0x66, 0xD1, 0xE0];
    compare_one_block(&code, Registers::default());
    // shr ax,4: mov eax,0xFFFF8003 ; shr ax,4 -> ax=0x0800, CF=0, OF=1
    let code = [0xB8u8, 0x03, 0x80, 0xFF, 0xFF, 0x66, 0xC1, 0xE8, 0x04];
    compare_one_block(&code, Registers::default());
    // sar ax,4: mov eax,0x12348000 ; sar ax,4 -> ax=0xF800, SF=1, CF=0
    let code = [0xB8u8, 0x00, 0x80, 0x34, 0x12, 0x66, 0xC1, 0xF8, 0x04];
    compare_one_block(&code, Registers::default());
    // shl ax,2 (overflow p/ zero): ax=0x4000 -> 0, CF=1, OF=1, ZF=1
    let code = [0xB8u8, 0x00, 0x40, 0x00, 0x00, 0x66, 0xC1, 0xE0, 0x02];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_shift16_mem() {
    // shl word [0x1100],1 ; mov eax,[0x1100]  ([0x1100] word=0x4000 -> 0x8000)
    let code = [
        0x66u8, 0xD1, 0x25, 0x00, 0x11, 0x00, 0x00, // shl word [0x1100],1
        0xA1, 0x00, 0x11, 0x00, 0x00, // mov eax,[0x1100]
    ];
    compare_with_mem(
        &code,
        0x1000,
        2,
        &[(0x1100, 0x0000_4000)],
        Registers::default(),
    );
}

#[test]
fn diferencial_shift_por_cl() {
    // shl eax,cl: eax=0x80000001, ecx=1 -> eax=2, CF=1, OF=1
    let code = [
        0xB8u8, 0x01, 0x00, 0x00, 0x80, // mov eax,0x80000001
        0xB9, 0x01, 0x00, 0x00, 0x00, // mov ecx,1
        0xD3, 0xE0, // shl eax,cl
    ];
    compare_one_block(&code, Registers::default());
    // shr eax,cl: eax=0x80000003, ecx=1 -> 0x40000001, CF=1, OF=1
    let code = [
        0xB8u8, 0x03, 0x00, 0x00, 0x80, // mov eax,0x80000003
        0xB9, 0x01, 0x00, 0x00, 0x00, // mov ecx,1
        0xD3, 0xE8, // shr eax,cl
    ];
    compare_one_block(&code, Registers::default());
    // sar eax,cl com contagem 36 (mascarada p/ 4): -> 0xF8000000, CF=0, SF=1
    let code = [
        0xB8u8, 0x00, 0x00, 0x00, 0x80, // mov eax,0x80000000
        0xB9, 0x24, 0x00, 0x00, 0x00, // mov ecx,36
        0xD3, 0xF8, // sar eax,cl
    ];
    compare_one_block(&code, Registers::default());
    // shl ebx,cl com cl=0: valor e flags intocados (xor eax,eax -> ZF=1)
    let code = [
        0xBBu8, 0x78, 0x56, 0x34, 0x12, // mov ebx,0x12345678
        0x31, 0xC0, // xor eax,eax
        0xB9, 0x00, 0x00, 0x00, 0x00, // mov ecx,0
        0xD3, 0xE3, // shl ebx,cl
    ];
    compare_one_block(&code, Registers::default());
    // shr ax,cl (66 D3): eax=0xFFFF8003, ecx=4 -> ax=0x0800, CF=0, OF=1
    let code = [
        0xB8u8, 0x03, 0x80, 0xFF, 0xFF, // mov eax,0xFFFF8003
        0xB9, 0x04, 0x00, 0x00, 0x00, // mov ecx,4
        0x66, 0xD3, 0xE8, // shr ax,cl
    ];
    compare_one_block(&code, Registers::default());
    // shl word [mem],cl: ecx=2, word 0x1000 -> 0x4000
    let code = [
        0xB9u8, 0x02, 0x00, 0x00, 0x00, // mov ecx,2
        0x66, 0xD3, 0x25, 0x00, 0x11, 0x00, 0x00, // shl word [0x1100],cl
        0xA1, 0x00, 0x11, 0x00, 0x00, // mov eax,[0x1100]
    ];
    compare_with_mem(
        &code,
        0x1000,
        3,
        &[(0x1100, 0x0000_1000)],
        Registers::default(),
    );
}

#[test]
fn diferencial_idiv32() {
    // 100 / 7 (size4): eax=14, edx=2
    let code = [
        0xBAu8, 0x00, 0x00, 0x00, 0x00, // mov edx,0
        0xB8, 0x64, 0x00, 0x00, 0x00, // mov eax,100
        0xBB, 0x07, 0x00, 0x00, 0x00, // mov ebx,7
        0xF7, 0xFB, // idiv ebx
    ];
    compare_one_block(&code, Registers::default());
    // -100 / 7: q=-14, r=-2 (trunca p/ zero)
    let code = [
        0xBAu8, 0xFF, 0xFF, 0xFF, 0xFF, // mov edx,-1
        0xB8, 0x9C, 0xFF, 0xFF, 0xFF, // mov eax,-100
        0xBB, 0x07, 0x00, 0x00, 0x00, // mov ebx,7
        0xF7, 0xFB, // idiv ebx
    ];
    compare_one_block(&code, Registers::default());
    // 100 / -7: q=-14, r=2
    let code = [
        0xBAu8, 0x00, 0x00, 0x00, 0x00, // mov edx,0
        0xB8, 0x64, 0x00, 0x00, 0x00, // mov eax,100
        0xBB, 0xF9, 0xFF, 0xFF, 0xFF, // mov ebx,-7
        0xF7, 0xFB, // idiv ebx
    ];
    compare_one_block(&code, Registers::default());
    // Quociente fora de i32 (ACHADO-002): o JIT desvia p/ o stub de
    // saida no eip do idiv e o interpretador levanta #DE la — nenhum
    // registrador muda. EDX:EAX = 0x2_00000000, /1
    let code = [
        0xBAu8, 0x02, 0x00, 0x00, 0x00, // mov edx,2
        0xB8, 0x00, 0x00, 0x00, 0x00, // mov eax,0
        0xBB, 0x01, 0x00, 0x00, 0x00, // mov ebx,1
        0xF7, 0xFB, // idiv ebx
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_idiv1() {
    // size1: AX=100 / BL=7 -> AL=14, AH=2 (EDX e altos de EAX intactos)
    let code = [
        0xBAu8, 0x78, 0x56, 0x34, 0x12, // mov edx,0x12345678
        0xB8, 0x64, 0x00, 0x00, 0x00, // mov eax,100
        0xB3, 0x07, // mov bl,7
        0xF6, 0xFB, // idiv bl
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_idiv2() {
    // size2: DX:AX=1000 / BX=7 -> AX=142, DX=6 (altos preservados)
    let code = [
        0xBAu8, 0x00, 0x00, 0x00, 0x00, // mov edx,0
        0xB8, 0xE8, 0x03, 0x00, 0x00, // mov eax,1000
        0x66, 0xBB, 0x07, 0x00, // mov bx,7
        0x66, 0xF7, 0xFB, // idiv bx
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_mul_div_imul1() {
    // mul size4 overflow: 0xFFFFFFFF*2 -> edx=1, CF=OF=1
    let code = [
        0xB8u8, 0xFF, 0xFF, 0xFF, 0xFF, // mov eax,0xFFFFFFFF
        0xBB, 0x02, 0x00, 0x00, 0x00, // mov ebx,2
        0xF7, 0xE3, // mul ebx
    ];
    compare_one_block(&code, Registers::default());
    // mul size4 sem overflow: 6*7=42, edx=0 (sobrescreve), CF=OF=0
    let code = [
        0xBAu8, 0x78, 0x56, 0x34, 0x12, // mov edx,0x12345678
        0xB8, 0x06, 0x00, 0x00, 0x00, // mov eax,6
        0xBB, 0x07, 0x00, 0x00, 0x00, // mov ebx,7
        0xF7, 0xE3, // mul ebx
    ];
    compare_one_block(&code, Registers::default());
    // mul size2: AX=1000 * 1000 = 1000000 (AX=0x4240, DX=9), CF=1
    let code = [
        0xBAu8, 0x00, 0x00, 0x22, 0x22, // mov edx,0x22220000
        0xB8, 0xE8, 0x03, 0x11, 0x11, // mov eax,0x111103E8
        0x66, 0xBB, 0xE8, 0x03, // mov bx,1000
        0x66, 0xF7, 0xE3, // mul bx
    ];
    compare_one_block(&code, Registers::default());
    // mul size1: AL=200 * 200 = 40000 -> AX=0x9C40, CF=1, EDX intocado
    let code = [
        0xBAu8, 0x78, 0x56, 0x34, 0x12, // mov edx,0x12345678
        0xB8, 0xC8, 0x56, 0x34, 0x12, // mov eax,0x123456C8
        0xB3, 0xC8, // mov bl,200
        0xF6, 0xE3, // mul bl
    ];
    compare_one_block(&code, Registers::default());
    // imul size4: -3*7 = -21, CF=OF=0
    let code = [
        0xB8u8, 0xFD, 0xFF, 0xFF, 0xFF, // mov eax,-3
        0xBB, 0x07, 0x00, 0x00, 0x00, // mov ebx,7
        0xF7, 0xEB, // imul ebx
    ];
    compare_one_block(&code, Registers::default());
    // imul size4 overflow: 0x10000^2 -> eax=0, edx=1, CF=OF=1
    let code = [
        0xB8u8, 0x00, 0x00, 0x01, 0x00, // mov eax,0x10000
        0xBB, 0x00, 0x00, 0x01, 0x00, // mov ebx,0x10000
        0xF7, 0xEB, // imul ebx
    ];
    compare_one_block(&code, Registers::default());
    // imul size1: AL=-5 * -3 = 15 (CF=0); overflow: -128 * -128 = 16384 (CF=1)
    let code = [
        0xB8u8, 0xFB, 0x56, 0x34, 0x12, // mov eax,0x123456FB
        0xB3, 0xFD, // mov bl,-3
        0xF6, 0xEB, // imul bl
    ];
    compare_one_block(&code, Registers::default());
    let code = [
        0xB8u8, 0x80, 0x56, 0x34, 0x12, // mov eax,0x12345680
        0xB3, 0x80, // mov bl,-128
        0xF6, 0xEB, // imul bl
    ];
    compare_one_block(&code, Registers::default());
    // imul size2: AX=-7 * -3 = 21 (DX=0, CF=0)
    let code = [
        0xBAu8, 0x00, 0x00, 0x22, 0x22, // mov edx,0x22220000
        0xB8, 0xF9, 0xFF, 0x11, 0x11, // mov eax,0x1111FFF9
        0x66, 0xBB, 0xFD, 0xFF, // mov bx,-3
        0x66, 0xF7, 0xEB, // imul bx
    ];
    compare_one_block(&code, Registers::default());
    // div size4: 100/7 -> 14 r2
    let code = [
        0xBAu8, 0x00, 0x00, 0x00, 0x00, // mov edx,0
        0xB8, 0x64, 0x00, 0x00, 0x00, // mov eax,100
        0xBB, 0x07, 0x00, 0x00, 0x00, // mov ebx,7
        0xF7, 0xF3, // div ebx
    ];
    compare_one_block(&code, Registers::default());
    // div size4 com overflow de quociente (ACHADO-002): stub de
    // saida no eip do div, registradores intactos.
    // EDX:EAX=0x2_00000000 /1
    let code = [
        0xBAu8, 0x02, 0x00, 0x00, 0x00, // mov edx,2
        0xB8, 0x00, 0x00, 0x00, 0x00, // mov eax,0
        0xBB, 0x01, 0x00, 0x00, 0x00, // mov ebx,1
        0xF7, 0xF3, // div ebx
    ];
    compare_one_block(&code, Registers::default());
    // div size2: DX:AX=1000/7 -> AX=142, DX=6
    let code = [
        0xBAu8, 0x00, 0x00, 0x00, 0x00, // mov edx,0
        0xB8, 0xE8, 0x03, 0x00, 0x00, // mov eax,1000
        0x66, 0xBB, 0x07, 0x00, // mov bx,7
        0x66, 0xF7, 0xF3, // div bx
    ];
    compare_one_block(&code, Registers::default());
    // div size1: AX=100/7 -> AL=14, AH=2 (EDX intacto)
    let code = [
        0xBAu8, 0x78, 0x56, 0x34, 0x12, // mov edx,0x12345678
        0xB8, 0x64, 0x00, 0x00, 0x00, // mov eax,100
        0xB3, 0x07, // mov bl,7
        0xF6, 0xF3, // div bl
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_div_idiv_fase1() {
    // ACHADO-002: formas 8/16 com bits altos vivos, divisor negativo
    // sinal-estendido e overflow (#DE via stub de saida) nos 3 tamanhos.
    // idiv bl: AX=100 / BL=-7 -> AL=-14, AH=2, EDX intacto
    let code = [
        0xBAu8, 0x78, 0x56, 0x34, 0x12, // mov edx,0x12345678
        0xB8, 0x64, 0x00, 0xCD, 0xAB, // mov eax,0xABCD0064
        0xB3, 0xF9, // mov bl,-7
        0xF6, 0xFB, // idiv bl
    ];
    compare_one_block(&code, Registers::default());
    // idiv bx: DX:AX=-100000 / BX=7 -> AX=-14285, DX=-5, altos intactos
    let code = [
        0xBAu8, 0xFE, 0xFF, 0x34, 0x12, // mov edx,0x1234FFFE
        0xB8, 0x60, 0x79, 0xCD, 0xAB, // mov eax,0xABCD7960
        0x66, 0xBB, 0x07, 0x00, // mov bx,7
        0x66, 0xF7, 0xFB, // idiv bx
    ];
    compare_one_block(&code, Registers::default());
    // div bx: DX:AX=0x00010000 / BX=256 -> AX=256, DX=0, altos intactos
    let code = [
        0xBAu8, 0x01, 0x00, 0x34, 0x12, // mov edx,0x12340001
        0xB8, 0x00, 0x00, 0xCD, 0xAB, // mov eax,0xABCD0000
        0x66, 0xBB, 0x00, 0x01, // mov bx,256
        0x66, 0xF7, 0xF3, // div bx
    ];
    compare_one_block(&code, Registers::default());
    // Overflow size1: AX=0x1000 / BL=1 -> stub de saida (#DE no interp)
    let code = [
        0xB8u8, 0x00, 0x10, 0x00, 0x00, // mov eax,0x1000
        0xB3, 0x01, // mov bl,1
        0xF6, 0xF3, // div bl
    ];
    compare_one_block(&code, Registers::default());
    // Overflow size2: DX:AX=0xFFFFFFFF / BX=1 -> stub de saida
    let code = [
        0xBAu8, 0xFF, 0xFF, 0x00, 0x00, // mov edx,0xFFFF
        0xB8, 0xFF, 0xFF, 0x00, 0x00, // mov eax,0xFFFF
        0x66, 0xBB, 0x01, 0x00, // mov bx,1
        0x66, 0xF7, 0xF3, // div bx
    ];
    compare_one_block(&code, Registers::default());
    // i64::MIN / -1: stub de saida (nunca SIGFPE/panic no host)
    let code = [
        0xBAu8, 0x00, 0x00, 0x00, 0x80, // mov edx,0x80000000
        0xB8, 0x00, 0x00, 0x00, 0x00, // mov eax,0
        0xBB, 0xFF, 0xFF, 0xFF, 0xFF, // mov ebx,-1
        0xF7, 0xFB, // idiv ebx
    ];
    compare_one_block(&code, Registers::default());
    // Divisor zero size2: stub de saida
    let code = [
        0xB8u8, 0x64, 0x00, 0x00, 0x00, // mov eax,100
        0x66, 0xBB, 0x00, 0x00, // mov bx,0
        0x66, 0xF7, 0xFB, // idiv bx
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_nop_longo_e_loop() {
    // ACHADO-001: NOP multi-byte traduz como Nop; LOOP nao tem
    // traducao nativa (o bloco termina antes e o interpretador
    // executa) — o diferencial cobre o prefixo ate o loop.
    let code = [
        0xB8u8, 0x05, 0x00, 0x00, 0x00, // mov eax,5
        0x0F, 0x1F, 0x44, 0x00, 0x00, // nop [eax+eax+0]
        0x0F, 0x19, 0x00, // hint-nop [eax]
        0x83, 0xC0, 0x03, // add eax,3
    ];
    compare_one_block(&code, Registers::default());
    let code = [
        0xB9u8, 0x03, 0x00, 0x00, 0x00, // mov ecx,3
        0x40, // inc eax
        0xE2, 0xFD, // loop -3 (interpretador)
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_cmps_scas_string() {
    fn store8(code: &mut Vec<u8>, addr: u32, val: u8) {
        code.extend_from_slice(&[0xC6, 0x05]);
        code.extend_from_slice(&addr.to_le_bytes());
        code.push(val);
    }
    fn store32(code: &mut Vec<u8>, addr: u32, val: u32) {
        code.extend_from_slice(&[0xC7, 0x05]);
        code.extend_from_slice(&addr.to_le_bytes());
        code.extend_from_slice(&val.to_le_bytes());
    }
    fn imm32(code: &mut Vec<u8>, op: u8, v: u32) {
        code.push(op);
        code.extend_from_slice(&v.to_le_bytes());
    }
    // REPNE SCASB achando 'l' na posicao 2 de "hello" (edi+3, ecx=2, ZF=1)
    let mut code = Vec::new();
    store32(&mut code, 0x1100, u32::from_le_bytes(*b"hell"));
    store8(&mut code, 0x1104, b'o');
    imm32(&mut code, 0xBF, 0x1100); // mov edi,0x1100
    code.extend_from_slice(&[0xB0, b'l']); // mov al,'l'
    imm32(&mut code, 0xB9, 5); // mov ecx,5
    code.extend_from_slice(&[0xFC, 0xF2, 0xAE]); // cld; repne scasb
    compare_one_block(&code, Registers::default());
    // REPNE SCASB nao achando 'z' em "abc" (ecx=0, ZF=0)
    let mut code = Vec::new();
    store32(&mut code, 0x1100, u32::from_le_bytes(*b"abc\0"));
    imm32(&mut code, 0xBF, 0x1100);
    code.extend_from_slice(&[0xB0, b'z']);
    imm32(&mut code, 0xB9, 3);
    code.extend_from_slice(&[0xFC, 0xF2, 0xAE]);
    compare_one_block(&code, Registers::default());
    // REPE CMPSB divergindo no 4o byte ("abcX" vs "abcY"): ecx=0, ZF=0
    let mut code = Vec::new();
    store32(&mut code, 0x1100, u32::from_le_bytes(*b"abcX"));
    store32(&mut code, 0x1200, u32::from_le_bytes(*b"abcY"));
    imm32(&mut code, 0xBE, 0x1100); // mov esi,0x1100
    imm32(&mut code, 0xBF, 0x1200); // mov edi,0x1200
    imm32(&mut code, 0xB9, 4);
    code.extend_from_slice(&[0xFC, 0xF3, 0xA6]); // cld; repe cmpsb
    compare_one_block(&code, Registers::default());
    // REPE CMPSB tudo igual ("abc"=="abc"): ecx=0, ZF=1
    let mut code = Vec::new();
    store32(&mut code, 0x1100, u32::from_le_bytes(*b"abc\0"));
    store32(&mut code, 0x1200, u32::from_le_bytes(*b"abc\0"));
    imm32(&mut code, 0xBE, 0x1100);
    imm32(&mut code, 0xBF, 0x1200);
    imm32(&mut code, 0xB9, 3);
    code.extend_from_slice(&[0xFC, 0xF3, 0xA6]);
    compare_one_block(&code, Registers::default());
    // REPNE SCASB com ECX=0: nada muda (flags do xor anterior preservadas)
    let mut code = Vec::new();
    store8(&mut code, 0x1100, b'x');
    code.extend_from_slice(&[0x31, 0xDB]); // xor ebx,ebx (ZF=1)
    imm32(&mut code, 0xBF, 0x1100);
    code.extend_from_slice(&[0xB0, b'x']);
    imm32(&mut code, 0xB9, 0);
    code.extend_from_slice(&[0xFC, 0xF2, 0xAE]);
    compare_one_block(&code, Registers::default());
    // Backward (std): edi em 'c', busca 'b' em "abc" descendo
    let mut code = Vec::new();
    store32(&mut code, 0x1100, u32::from_le_bytes(*b"abc\0"));
    imm32(&mut code, 0xBF, 0x1102);
    code.extend_from_slice(&[0xB0, b'b']);
    imm32(&mut code, 0xB9, 5);
    code.extend_from_slice(&[0xFD, 0xF2, 0xAE]); // std; repne scasb
    compare_one_block(&code, Registers::default());
    // CMPSB single (sem REP): compara uma vez e avanca os dois
    let mut code = Vec::new();
    store8(&mut code, 0x1100, b'a');
    store8(&mut code, 0x1200, b'b');
    imm32(&mut code, 0xBE, 0x1100);
    imm32(&mut code, 0xBF, 0x1200);
    code.extend_from_slice(&[0xFC, 0xA6]); // cld; cmpsb
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_shift8() {
    // shr al,1: AL=0x81 -> 0xC0, CF=1, OF=1 (MSB), SF=1
    let code = [
        0xB8u8, 0x81, 0x56, 0x34, 0x12, // mov eax,0x12345681
        0xD0, 0xE8, // shr al,1
    ];
    compare_one_block(&code, Registers::default());
    // shl al,1: AL=0x80 -> 0, CF=1, OF=1, ZF=1
    let code = [
        0xB8u8, 0x80, 0x56, 0x34, 0x12, // mov eax,0x12345680
        0xD0, 0xE0, // shl al,1
    ];
    compare_one_block(&code, Registers::default());
    // sar al,4: AL=0xF0 (-16) -> 0xFF (-1), CF=0, SF=1, OF=0
    let code = [
        0xB8u8, 0xF0, 0x56, 0x34, 0x12, // mov eax,0x123456F0
        0xC0, 0xF8, 0x04, // sar al,4
    ];
    compare_one_block(&code, Registers::default());
    // shr al,cl: ecx=1, AL=0x81 -> 0xC0, CF=1
    let code = [
        0xB8u8, 0x81, 0x56, 0x34, 0x12, // mov eax,0x12345681
        0xB9, 0x01, 0x00, 0x00, 0x00, // mov ecx,1
        0xD2, 0xE8, // shr al,cl
    ];
    compare_one_block(&code, Registers::default());
    // shr byte [mem],1
    let code = [
        0xD0u8, 0x25, 0x00, 0x11, 0x00, 0x00, // shr byte [0x1100],1
        0xA1, 0x00, 0x11, 0x00, 0x00, // mov eax,[0x1100]
    ];
    compare_with_mem(&code, 0x1000, 2, &[(0x1100, 0x81)], Registers::default());
}

#[test]
fn diferencial_movzx16() {
    // movzx ax,al: eax=0x12345680 -> eax=0x12340080 (topo preservado)
    let code = [
        0xB8u8, 0x80, 0x56, 0x34, 0x12, // mov eax,0x12345680
        0x66, 0x0F, 0xB6, 0xC0, // movzx ax,al
    ];
    compare_one_block(&code, Registers::default());
    // movzx ax,ah: eax=0x12348000 -> eax=0x12340080
    let code = [
        0xB8u8, 0x00, 0x80, 0x34, 0x12, // mov eax,0x12348000
        0x66, 0x0F, 0xB6, 0xC4, // movzx ax,ah
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_shift_mem_destino() {
    // shl dword [0x1100],1 ; mov eax,[0x1100]  ([0x1100]=0x40000000 -> 0x80000000)
    let code = [
        0xD1u8, 0x25, 0x00, 0x11, 0x00, 0x00, // shl dword [0x1100],1
        0xA1, 0x00, 0x11, 0x00, 0x00, // mov eax,[0x1100]
    ];
    compare_with_mem(
        &code,
        0x1000,
        2,
        &[(0x1100, 0x4000_0000)],
        Registers::default(),
    );
}

#[test]
fn diferencial_imul_2_operandos_overflow() {
    // mov eax,0x7FFFFFFF ; mov ebx,2 ; imul eax,ebx  -> eax=0xFFFFFFFE, CF=OF=1
    let code = [
        0xB8u8, 0xFF, 0xFF, 0xFF, 0x7F, // mov eax,0x7FFFFFFF
        0xBB, 0x02, 0x00, 0x00, 0x00, // mov ebx,2
        0x0F, 0xAF, 0xC3, // imul eax,ebx
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_imul_2_operandos_negativo() {
    // mov eax,-1 ; mov ebx,-1 ; imul eax,ebx  -> eax=1, CF=OF=0
    let code = [
        0xB8u8, 0xFF, 0xFF, 0xFF, 0xFF, // mov eax,-1
        0xBB, 0xFF, 0xFF, 0xFF, 0xFF, // mov ebx,-1
        0x0F, 0xAF, 0xC3, // imul eax,ebx
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_imul_3_operandos() {
    // mov ebx,100 ; imul eax,ebx,3  -> eax=300, CF=OF=0
    let code = [
        0xBBu8, 0x64, 0x00, 0x00, 0x00, // mov ebx,100
        0x6B, 0xC3, 0x03, // imul eax,ebx,3
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_imul_3_operandos_overflow() {
    // mov ebx,0x40000000 ; imul eax,ebx,4  -> eax=0, CF=OF=1
    let code = [
        0xBBu8, 0x00, 0x00, 0x00, 0x40, // mov ebx,0x40000000
        0x6B, 0xC3, 0x04, // imul eax,ebx,4
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_lea_base_index_scale_disp() {
    // mov ebx,0x1000 ; mov ecx,3 ; lea eax,[ebx+ecx*4+0x10]  -> eax=0x101C
    let code = [
        0xBBu8, 0x00, 0x10, 0x00, 0x00, // mov ebx,0x1000
        0xB9, 0x03, 0x00, 0x00, 0x00, // mov ecx,3
        0x8D, 0x44, 0x8B, 0x10, // lea eax,[ebx+ecx*4+0x10]
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_lea_disp8() {
    // mov ebx,0x1000 ; lea eax,[ebx+0x20]  -> eax=0x1020
    let code = [
        0xBBu8, 0x00, 0x10, 0x00, 0x00, // mov ebx,0x1000
        0x8D, 0x43, 0x20, // lea eax,[ebx+0x20]
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_alu_mem_fonte_and() {
    // mov eax,0xFF00FF00 ; and eax,[0x1100]  ([0x1100]=0x0F0F0F0F -> eax=0x0F000F00)
    let code = [
        0xB8u8, 0x00, 0xFF, 0x00, 0xFF, // mov eax,0xFF00FF00
        0x23, 0x05, 0x00, 0x11, 0x00, 0x00, // and eax,[0x1100]
    ];
    compare_with_mem(
        &code,
        0x1000,
        2,
        &[(0x1100, 0x0F0F_0F0F)],
        Registers::default(),
    );
}

#[test]
fn diferencial_cmp_mem_fonte() {
    // mov eax,5 ; cmp eax,[0x1100]  ([0x1100]=5 -> ZF=1)
    let code = [
        0xB8u8, 0x05, 0x00, 0x00, 0x00, // mov eax,5
        0x3B, 0x05, 0x00, 0x11, 0x00, 0x00, // cmp eax,[0x1100]
    ];
    compare_with_mem(&code, 0x1000, 2, &[(0x1100, 5)], Registers::default());
}

#[test]
fn diferencial_add_mem_destino() {
    // mov eax,0x20 ; add [0x1100],eax ; mov ebx,[0x1100]
    // ([0x1100]=0x100 -> 0x120, ebx=0x120)
    let code = [
        0xB8u8, 0x20, 0x00, 0x00, 0x00, // mov eax,0x20
        0x01, 0x05, 0x00, 0x11, 0x00, 0x00, // add [0x1100],eax
        0x8B, 0x1D, 0x00, 0x11, 0x00, 0x00, // mov ebx,[0x1100]
    ];
    compare_with_mem(&code, 0x1000, 3, &[(0x1100, 0x100)], Registers::default());
}

#[test]
fn diferencial_jcc_apos_shl_1() {
    // mov eax,0x80000000 ; shl eax,1 ; jc +1 ; inc ecx
    // shl deixa CF=1, então o jc é tomado e o inc ecx é pulado (ecx=0).
    let code = [
        0xB8u8, 0x00, 0x00, 0x00, 0x80, // mov eax,0x80000000
        0xD1, 0xE0, // shl eax,1
        0x72, 0x01, // jc +1
        0x41, // inc ecx
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_morton_shape_mem_and_jcc() {
    // Forma do loop interno da Morton: load, and com reg, jcc nativo.
    // mov eax,0xFF ; mov edx,[0x1100] ; and edx,eax ; je +1 ; inc ebx ; nop
    // ([0x1100]=0x100 -> and dá 0, ZF=1, je tomado, ebx=0; o alvo do je é o
    // nop, para o código não escorrer para os zeros do arena.)
    let code = [
        0xB8u8, 0xFF, 0x00, 0x00, 0x00, // mov eax,0xFF
        0x8B, 0x15, 0x00, 0x11, 0x00, 0x00, // mov edx,[0x1100]
        0x23, 0xD0, // and edx,eax
        0x74, 0x01, // je +1
        0x43, // inc ebx
        0x90, // nop (alvo do je)
    ];
    compare_with_mem(&code, 0x1000, 5, &[(0x1100, 0x100)], Registers::default());
}

#[test]
fn diferencial_movzx_al() {
    // mov eax,0x12345680 ; movzx ecx,al  -> ecx=0x80
    let code = [
        0xB8u8, 0x80, 0x56, 0x34, 0x12, // mov eax,0x12345680
        0x0F, 0xB6, 0xC8, // movzx ecx,al
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_movzx_ah() {
    // mov eax,0x12348000 ; movzx ecx,ah  -> ecx=0x80 (ah = bits [15:8])
    let code = [
        0xB8u8, 0x00, 0x80, 0x34, 0x12, // mov eax,0x12348000
        0x0F, 0xB6, 0xCC, // movzx ecx,ah
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_movsx_al_negativo() {
    // mov eax,0x12345680 ; movsx ecx,al  -> ecx=0xFFFFFF80
    let code = [
        0xB8u8, 0x80, 0x56, 0x34, 0x12, // mov eax,0x12345680
        0x0F, 0xBE, 0xC8, // movsx ecx,al
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_movsx_ah_negativo() {
    // mov eax,0x12348000 ; movsx ecx,ah  -> ecx=0xFFFFFF80
    let code = [
        0xB8u8, 0x00, 0x80, 0x34, 0x12, // mov eax,0x12348000
        0x0F, 0xBE, 0xCC, // movsx ecx,ah
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_movzx_ax() {
    // mov eax,0x12348000 ; movzx ecx,ax  -> ecx=0x8000
    let code = [
        0xB8u8, 0x00, 0x80, 0x34, 0x12, // mov eax,0x12348000
        0x0F, 0xB7, 0xC8, // movzx ecx,ax
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_movsx_ax_negativo() {
    // mov eax,0x12348000 ; movsx ecx,ax  -> ecx=0xFFFF8000
    let code = [
        0xB8u8, 0x00, 0x80, 0x34, 0x12, // mov eax,0x12348000
        0x0F, 0xBF, 0xC8, // movsx ecx,ax
    ];
    compare_one_block(&code, Registers::default());
}

#[test]
fn diferencial_movzx_mem_byte() {
    // movzx eax,byte [0x1100]  ([0x1100]=0x80 -> eax=0x80)
    let code = [0x0Fu8, 0xB6, 0x05, 0x00, 0x11, 0x00, 0x00];
    compare_with_mem(&code, 0x1000, 1, &[(0x1100, 0x80)], Registers::default());
}

#[test]
fn diferencial_movsx_mem_byte() {
    // movsx eax,byte [0x1100]  ([0x1100]=0x80 -> eax=0xFFFFFF80)
    let code = [0x0Fu8, 0xBE, 0x05, 0x00, 0x11, 0x00, 0x00];
    compare_with_mem(&code, 0x1000, 1, &[(0x1100, 0x80)], Registers::default());
}

#[test]
fn diferencial_movzx_mem_word() {
    // movzx eax,word [0x1100]  ([0x1100]=0x8000 -> eax=0x8000)
    let code = [0x0Fu8, 0xB7, 0x05, 0x00, 0x11, 0x00, 0x00];
    compare_with_mem(&code, 0x1000, 1, &[(0x1100, 0x8000)], Registers::default());
}

#[test]
fn diferencial_movsx_mem_word() {
    // movsx eax,word [0x1100]  ([0x1100]=0x8000 -> eax=0xFFFF8000)
    let code = [0x0Fu8, 0xBF, 0x05, 0x00, 0x11, 0x00, 0x00];
    compare_with_mem(&code, 0x1000, 1, &[(0x1100, 0x8000)], Registers::default());
}

#[test]
fn diferencial_imul_apos_add_preserva_flags() {
    // Sequência real da divergência em 0x4decf3 (VERIFY):
    // add $0xc,%esp (esp=0x1ffc2c -> AF=1, PF=0) ; mov ecx,0x10 ;
    // imul $0x18,%ecx,%ecx (só muda CF/OF).
    // O bloco tem de terminar antes do imul (guarda de flags).
    let code = [
        0x83u8, 0xC4, 0x0C, // add $0xc,%esp
        0xB9, 0x10, 0x00, 0x00, 0x00, // mov ecx,0x10
        0x6B, 0xC9, 0x18, // imul $0x18,%ecx,%ecx
    ];
    let mut regs = Registers::default();
    regs.esp = 0x1ffc2c;
    compare(&code, 3, regs);
}

#[test]
fn diferencial_imul_apos_imul() {
    // mov eax,3 ; mov ebx,4 ; imul eax,ebx ; imul eax,ebx
    // (3*4=12, 12*4=48, CF=OF=0; imul após imul fica no mesmo bloco.)
    let code = [
        0xB8u8, 0x03, 0x00, 0x00, 0x00, // mov eax,3
        0xBB, 0x04, 0x00, 0x00, 0x00, // mov ebx,4
        0x0F, 0xAF, 0xC3, // imul eax,ebx
        0x0F, 0xAF, 0xC3, // imul eax,ebx
    ];
    compare(&code, 4, Registers::default());
}

#[test]
fn diferencial_cadeia_bloco_jmp() {
    // mov eax,1 ; add eax,2 ; jmp 0x100d ; mov ecx,eax ; add ecx,3.
    // Dois blocos: o primeiro termina num `jmp` direto e encadeia para o
    // segundo. O `covered` deve somar os dois blocos (3 + 2 = 5).
    let code = [
        0xB8u8, 0x01, 0x00, 0x00, 0x00, // mov eax,1
        0x83, 0xC0, 0x02, // add eax,2
        0xE9, 0x00, 0x00, 0x00, 0x00, // jmp 0x100d
        0x89, 0xC1, // mov ecx,eax
        0x83, 0xC1, 0x03, // add ecx,3
    ];
    let regs = Registers::default();
    compare(&code, 5, regs);
}

#[test]
fn diferencial_loop_encadeado() {
    // Loop com aresta de volta para o próprio início do bloco (o `jmp` no
    // fim) e saída por `jcc` tomado. Exercita o remendo do `bl` (1ª
    // iteração) e o caminho remendado (demais iterações), e o acúmulo do
    // `W_COUNT` (14 instruções no total).
    // cmp ecx,0 ; je +8 ; sub ecx,1 ; jmp -13 ; nop
    let code = [
        0x83u8, 0xF9, 0x00, // cmp ecx,0
        0x74, 0x08, // je 0x100d
        0x83, 0xE9, 0x01, // sub ecx,1
        0xE9, 0xF3, 0xFF, 0xFF, 0xFF, // jmp 0x1000
        0x90, // nop (fim)
    ];
    let mut regs = Registers::default();
    regs.ecx = 3;
    compare(&code, 14, regs);
}

#[test]
fn diferencial_cadeia_imul_recusado() {
    // add eax,1 ; jmp 0x1008 ; imul ecx,ecx,2 ; cmp ecx,8 ; jl 0x1000.
    // O bloco do `imul` tem `first_flag_kind == IMUL` (o `imul` preserva
    // SF/ZF/AF/PF), então o resolvedor RECUSA encadear para ele — a aresta
    // add -> imul volta ao despachante a cada iteração, e as flags do `add`
    // chegam corretas ao `imul`. Se encadeasse, o `flags_to_x86` do `imul`
    // reconstruiria AF/PF das flags de entrada (obsoletas).
    // n=15 (não 14): o interpretador para em 0x1010, a SAÍDA do loop
    // (o `jl` não tomado) — fronteira real de bloco. Com n=14 ele pararia
    // em 0x100E (o `jl`, meio do bloco B) e o harness cortaria `bytes` ali,
    // criando um bloco B truncado sem o `jl` (fall-through falso que atalha
    // o loop). ecx dobra a cada iteração (1→2→4→8): 3 iterações de 5 insns.
    let code = [
        0x83u8, 0xC0, 0x01, // add eax,1
        0xE9, 0x00, 0x00, 0x00, 0x00, // jmp 0x1008
        0x6B, 0xC9, 0x02, // imul ecx,ecx,2
        0x83, 0xF9, 0x08, // cmp ecx,8
        0x7C, 0xF0, // jl 0x1000
        0x90, // nop (fim)
    ];
    let mut regs = Registers::default();
    regs.eax = 0x0F;
    regs.ecx = 1;
    compare(&code, 15, regs);
}

#[test]
fn tradutor_mov8_mov16_no_bloco() {
    use emu_cpu_jit::block::translate;
    // mov al,0x42 ; mov ah,0x11 ; mov bl,al ; mov [0x3000],bl ;
    // mov cl,[0x3000] ; mov ax,0x1234 ; mov [0x3004],ax ; mov dx,[0x3004] ; ret
    let code = [
        0xB0u8, 0x42, // mov al,0x42
        0xB4, 0x11, // mov ah,0x11
        0x88, 0xC3, // mov bl,al
        0x88, 0x1D, 0x00, 0x30, 0x00, 0x00, // mov [0x3000],bl
        0x8A, 0x0D, 0x00, 0x30, 0x00, 0x00, // mov cl,[0x3000]
        0x66, 0xB8, 0x34, 0x12, // mov ax,0x1234
        0x66, 0x89, 0x05, 0x04, 0x30, 0x00, 0x00, // mov [0x3004],ax
        0x66, 0x8B, 0x15, 0x04, 0x30, 0x00, 0x00, // mov dx,[0x3004]
        0xC3, // ret
    ];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 9);
    assert_eq!(blk.x86_len, 37);
}

#[test]
fn diferencial_mov8_reg() {
    // mov al,0x42 ; mov ah,0x11 ; mov bl,al ; mov bh,ah ; mov cl,ah ; mov ch,bl
    // eax 0xAABBCCDD -> 0xAABB1142 ; ebx 0x11223344 -> 0x11221142 ; ecx 0 -> 0x4211
    let code = [
        0xB0u8, 0x42, // mov al,0x42
        0xB4, 0x11, // mov ah,0x11
        0x88, 0xC3, // mov bl,al
        0x88, 0xE7, // mov bh,ah
        0x88, 0xE1, // mov cl,ah
        0x88, 0xDB, // mov ch,bl
    ];
    let mut regs = Registers::default();
    regs.eax = 0xAABBCCDD;
    regs.ebx = 0x11223344;
    regs.ecx = 0;
    compare(&code, 6, regs);
}

#[test]
fn diferencial_mov16_reg() {
    // mov ax,0x1234 ; mov bx,ax ; mov cx,bx
    // eax 0xAABBCCDD -> 0xAABB1234 ; ebx 0x11223344 -> 0x11221234 ; ecx 0 -> 0x1234
    let code = [
        0x66u8, 0xB8, 0x34, 0x12, // mov ax,0x1234
        0x66, 0x89, 0xC3, // mov bx,ax
        0x66, 0x89, 0xD9, // mov cx,bx
    ];
    let mut regs = Registers::default();
    regs.eax = 0xAABBCCDD;
    regs.ebx = 0x11223344;
    regs.ecx = 0;
    compare(&code, 3, regs);
}

#[test]
fn diferencial_mov8_mov16_mem() {
    // mov al,[0x3000] ; mov [0x3001],al ; mov bl,[0x3001] ;
    // mov ax,0xBEEF ; mov [0x3004],ax ; mov dx,[0x3004]
    // [0x3000]=0x5A, eax inicial 0x0000AB00 (ah=0xAB, preservado até o `mov ax`).
    // Esperado: eax=0x0000BEEF, ebx=0x5A, edx=0xBEEF, [0x3001]=0x5A,
    // [0x3004]=0xEF, [0x3005]=0xBE.
    // (Endereços 0x3000+: fora da página do bloco e da próxima — senão o
    // guarda de auto-patch encerraria o bloco no primeiro store.)
    let code = [
        0x8Au8, 0x05, 0x00, 0x30, 0x00, 0x00, // mov al,[0x3000]
        0x88, 0x05, 0x01, 0x30, 0x00, 0x00, // mov [0x3001],al
        0x8A, 0x1D, 0x01, 0x30, 0x00, 0x00, // mov bl,[0x3001]
        0x66, 0xB8, 0xEF, 0xBE, // mov ax,0xBEEF
        0x66, 0x89, 0x05, 0x04, 0x30, 0x00, 0x00, // mov [0x3004],ax
        0x66, 0x8B, 0x15, 0x04, 0x30, 0x00, 0x00, // mov dx,[0x3004]
    ];
    let mk_arena = || {
        let mut a = emu_mem::GuestArena::reserve().unwrap();
        a.map_region(0x1000, 0x4000, 7).unwrap();
        a.write(0x1000, &code).unwrap();
        a.write(0x3000, &[0x5A]).unwrap();
        a
    };
    // interpretador: 6 passos.
    let mut ia = mk_arena();
    let mut ir = Registers {
        eip: 0x1000,
        eax: 0x0000_AB00,
        ..Registers::default()
    };
    for _ in 0..6 {
        emu_cpu::Interpreter::new().step(&mut ir, &mut ia).unwrap();
    }
    // JIT: um bloco só (tudo traduzido).
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    let ja = mk_arena();
    let mut jr = Registers {
        eip: 0x1000,
        eax: 0x0000_AB00,
        ..Registers::default()
    };
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let base = ja.base() as *mut u8;
    let mut buf = [0u8; 64];
    ja.read(0x1000, &mut buf).unwrap();
    let mut cov = 0u32;
    let mut bo = false;
    let ran =
        unsafe { jit.try_run(&mut jr, base, &buf[..code.len()], &mut cov, &mut bo, 0) }.unwrap();
    assert!(ran, "JIT recusou o bloco mov8/mov16");
    assert_eq!(cov, 6, "o bloco deveria cobrir 6 instruções");
    assert_eq!(
        jr.eax, ir.eax,
        "eax: jit={:#x} interp={:#x}",
        jr.eax, ir.eax
    );
    assert_eq!(
        jr.ebx, ir.ebx,
        "ebx: jit={:#x} interp={:#x}",
        jr.ebx, ir.ebx
    );
    assert_eq!(
        jr.edx, ir.edx,
        "edx: jit={:#x} interp={:#x}",
        jr.edx, ir.edx
    );
    let mut b = [0u8; 1];
    ja.read(0x3001, &mut b).unwrap();
    let mut ib = [0u8; 1];
    ia.read(0x3001, &mut ib).unwrap();
    assert_eq!(b, ib, "[0x3001] divergiu");
    assert_eq!(b[0], 0x5A, "[0x3001] deveria ser 0x5A");
    let mut w = [0u8; 2];
    ja.read(0x3004, &mut w).unwrap();
    let mut iw = [0u8; 2];
    ia.read(0x3004, &mut iw).unwrap();
    assert_eq!(w, iw, "[0x3004..0x3005] divergiu");
    assert_eq!(
        w,
        [0xEF, 0xBE],
        "[0x3004] deveria ser EF BE (little-endian)"
    );
}

// ---- ALU 8/16 bits (fix 2.1) -------------------------------------------
//
// Cada teste termina logo após a operação que seta as flags, para o
// `eflags` final (comparado por `compare`, máscara 0x8D5 = CF/PF/AF/ZF/
// SF/OF) refletir exatamente essa operação. O ponto delicado é o canal
// de tamanho (`W_FLAG_SIZE`): sem ele, `flags_to_x86` calcularia as
// flags do byte como se fossem de 32 bits (CF/SF/OF errados).

#[test]
fn tradutor_alu8_no_bloco() {
    use emu_cpu_jit::block::translate;
    // add al,1 ; sub bl,2 ; and cl,0x0F ; or al,0xF0 ; xor bl,0xFF ;
    // cmp al,0x80 ; test bl,0x80 ; neg cl ; not al ; ret
    let code = [
        0x80u8, 0xC0, 0x01, // add al,1
        0x80, 0xEB, 0x02, // sub bl,2
        0x80, 0xE1, 0x0F, // and cl,0x0F
        0x80, 0xC8, 0xF0, // or al,0xF0
        0x80, 0xF3, 0xFF, // xor bl,0xFF
        0x80, 0xF8, 0x80, // cmp al,0x80
        0xF6, 0xC3, 0x80, // test bl,0x80
        0xF6, 0xD9, // neg cl
        0xF6, 0xD0, // not al
        0xC3, // ret
    ];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    // 9 ops ALU8/Not/Neg + o `ret` (que conta no `insn_count`).
    assert_eq!(blk.insn_count, 10);
}

#[test]
fn diferencial_alu8_add_carry() {
    // mov eax,0xFF ; add al,1 -> al=0x00, CF=1, ZF=1, PF=1, AF=1.
    let code = [
        0xB8u8, 0xFF, 0x00, 0x00, 0x00, // mov eax,0xFF
        0x80, 0xC0, 0x01, // add al,1
    ];
    compare(&code, 2, Registers::default());
}

#[test]
fn diferencial_alu8_add_overflow() {
    // mov eax,0x7F ; add al,1 -> al=0x80, OF=1, SF=1, CF=0, PF=0.
    let code = [
        0xB8u8, 0x7F, 0x00, 0x00, 0x00, // mov eax,0x7F
        0x80, 0xC0, 0x01, // add al,1
    ];
    compare(&code, 2, Registers::default());
}

#[test]
fn diferencial_alu8_sub_borrow() {
    // mov eax,0x00 ; sub al,1 -> al=0xFF, CF=1, SF=1, OF=0, PF=1.
    let code = [
        0xB8u8, 0x00, 0x00, 0x00, 0x00, // mov eax,0x00
        0x80, 0xE8, 0x01, // sub al,1
    ];
    compare(&code, 2, Registers::default());
}

#[test]
fn diferencial_alu8_test_logic() {
    // mov eax,0x80 ; test al,0x80 -> ZF=0, SF=1, CF=0, OF=0, PF=0.
    // and al,0x0F -> al=0x00, ZF=1, SF=0, PF=1.
    let code = [
        0xB8u8, 0x80, 0x00, 0x00, 0x00, // mov eax,0x80
        0xF6, 0xC0, 0x80, // test al,0x80
        0x80, 0xE0, 0x0F, // and al,0x0F
    ];
    compare(&code, 3, Registers::default());
}

#[test]
fn diferencial_alu8_neg_overflow() {
    // mov eax,0x80 ; neg al -> al=0x80, OF=1, CF=1, SF=1, ZF=0.
    // (O caso que distingue 8 de 32 bits: OF de 32 bits seria 0.)
    let code = [
        0xB8u8, 0x80, 0x00, 0x00, 0x00, // mov eax,0x80
        0xF6, 0xD8, // neg al
    ];
    compare(&code, 2, Registers::default());
}

#[test]
fn diferencial_not_preserva_flags() {
    // mov eax,0x80 ; neg al (OF=1, CF=1, SF=1) ; not al (al=0x7F,
    // flags inalteradas) ; mov ebx,eax. O eflags final tem que ser o
    // do NEG — se o NOT escrevesse metadados, as flags mudariam.
    let code = [
        0xB8u8, 0x80, 0x00, 0x00, 0x00, // mov eax,0x80
        0xF6, 0xD8, // neg al
        0xF6, 0xD0, // not al
        0x89, 0xC3, // mov ebx,eax
    ];
    compare(&code, 4, Registers::default());
}

#[test]
fn diferencial_alu8_misto_32() {
    // A armadilha do tamanho velho: um flag-setter 8 bits seguido de um
    // 32 bits no mesmo bloco. O eflags final tem que refletir o de 32
    // bits (SF=0); com o tamanho velho (1), SF seria 1.
    // mov eax,0x100 ; add al,0xFF (al=0xFF, SF=1) ;
    // add eax,0xFF (eax=0x1FF, size 4: SF=0, CF=0, PF=1).
    let code = [
        0xB8u8, 0x00, 0x01, 0x00, 0x00, // mov eax,0x100
        0x80, 0xC0, 0xFF, // add al,0xFF
        0x83, 0xC0, 0xFF, // add eax,0xFF
        0x89, 0xC3, // mov ebx,eax
    ];
    compare(&code, 4, Registers::default());
}

#[test]
fn diferencial_alu8_mem() {
    // mov al,[0x3000] ; add al,1 ; mov [0x3001],al ; mov bl,[0x3001] ;
    // test byte [0x3000],0x80.
    // [0x3000]=0xFF: al=0x00 (CF=1, ZF=1), [0x3001]=0x00, ebx=0,
    // test: ZF=0, SF=1, CF=0, OF=0.
    let code = [
        0x8Au8, 0x05, 0x00, 0x30, 0x00, 0x00, // mov al,[0x3000]
        0x80, 0xC0, 0x01, // add al,1
        0x88, 0x05, 0x01, 0x30, 0x00, 0x00, // mov [0x3001],al
        0x8A, 0x1D, 0x01, 0x30, 0x00, 0x00, // mov bl,[0x3001]
        0xF6, 0x05, 0x00, 0x30, 0x00, 0x00, 0x80, // test byte [0x3000],0x80
    ];
    let mk_arena = || {
        let mut a = emu_mem::GuestArena::reserve().unwrap();
        a.map_region(0x1000, 0x4000, 7).unwrap();
        a.write(0x1000, &code).unwrap();
        a.write(0x3000, &[0xFF]).unwrap();
        a
    };
    // interpretador: 5 passos.
    let mut ia = mk_arena();
    let mut ir = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    for _ in 0..5 {
        emu_cpu::Interpreter::new().step(&mut ir, &mut ia).unwrap();
    }
    // JIT: um bloco só (tudo traduzido).
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    // Handler de fault (sem ele, um SIGSEGV do código gerado mata o
    // processo — o teste não o instalava, e rodado sozinho sob QEMU
    // morria com signal 11; na suíte completa falhava com "recusou"
    // porque um teste anterior já o tinha instalado) e buffer fatiado
    // no tamanho do programa (o buffer cheio de 64 bytes fazia o
    // tradutor cobrir os zeros depois do programa e falhar no
    // endereço 0 — mesmo bug do `run_jit` de `sse.rs`).
    emu_cpu_jit::Jit::install_fault_handler();
    let ja = mk_arena();
    let mut jr = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let base = ja.base() as *mut u8;
    let mut buf = [0u8; 64];
    ja.read(0x1000, &mut buf).unwrap();
    let bytes = &buf[..code.len()];
    let mut cov = 0u32;
    let mut bo = false;
    let ran = unsafe { jit.try_run(&mut jr, base, bytes, &mut cov, &mut bo, 0) }.unwrap();
    assert!(ran, "JIT recusou o bloco alu8/mem");
    assert_eq!(cov, 5, "o bloco deveria cobrir 5 instruções");
    assert_eq!(
        jr.eax, ir.eax,
        "eax: jit={:#x} interp={:#x}",
        jr.eax, ir.eax
    );
    assert_eq!(
        jr.ebx, ir.ebx,
        "ebx: jit={:#x} interp={:#x}",
        jr.ebx, ir.ebx
    );
    assert_eq!(
        jr.eflags & 0x8D5,
        ir.eflags & 0x8D5,
        "flags divergiram: jit={:#x} interp={:#x}",
        jr.eflags,
        ir.eflags
    );
    let mut b = [0u8; 1];
    ja.read(0x3001, &mut b).unwrap();
    assert_eq!(b[0], 0x00, "[0x3001] deveria ser 0x00");
}

/// Fix 2.2 — materialização de NZCV no `jcc` a partir dos metadados do
/// último flag-setter (ADD/SUB/LOGIC de qualquer tamanho).

#[test]
fn tradutor_jcc_apos_test8_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // test al,al (84 C0) ; je +1 (74 01) ; nop — o `test` 8 bits zera o
    // rastreio de flags vivas, mas o 2.2 materializa o NZCV dos metadados
    // (kind LOGIC, W_RES) e o `jcc` entra no bloco.
    let code = [0x84u8, 0xC0, 0x74, 0x01, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    assert_eq!(blk.x86_len, 5);
}

#[test]
fn tradutor_jcc_apos_add8_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // add al,1 (80 C0 01) ; jo +1 (70 01) ; nop — idem, kind ADD, size 1.
    let code = [0x80u8, 0xC0, 0x01, 0x70, 0x01, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    assert_eq!(blk.x86_len, 6);
}

#[test]
fn tradutor_jcc_rel32_apos_cmp8_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // cmp al,bl (38 D8) ; je rel32 +1 (0F 84 01 00 00 00) ; nop — o
    // `jcc` rel32 usa o mesmo caminho do rel8.
    let code = [0x38u8, 0xD8, 0x0F, 0x84, 0x01, 0x00, 0x00, 0x00, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    assert_eq!(blk.x86_len, 9);
}

#[test]
fn tradutor_jcc_apos_test32_entra_no_bloco() {
    use emu_cpu_jit::block::translate;
    // test eax,eax (85 C0) ; je +1 (74 01) ; nop — 32 bits: antes o `jcc`
    // usava o NZCV vivo (com C/V obsoleto — risco §1.4); agora
    // materializa (kind LOGIC, size 4). A contagem não muda.
    let code = [0x85u8, 0xC0, 0x74, 0x01, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 3);
    assert_eq!(blk.x86_len, 5);
}

#[test]
fn tradutor_jcc_jp_apos_test8_cai_no_interpretador() {
    use emu_cpu_jit::block::translate;
    // test al,al ; jp +1 : PF não existe no NZCV — o `jcc` fica no
    // interpretador mesmo com a materialização.
    let code = [0x84u8, 0xC0, 0x7A, 0x01, 0x90];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(blk.insn_count, 1);
    assert_eq!(blk.x86_len, 2);
}

/// Matriz de condições após ALU 8 bits (add/sub/cmp/test), via
/// `compare_one_block`: `mov al,a ; mov bl,b ; <op> al,bl ; jcc +1 ;
/// inc ecx`. Cada par exercita um canto das flags de 8 bits (carry,
/// overflow, zero, sinal) — o caso que distingue o `adds`/`subs` de 32
/// bits do de 8 bits é o par (0xFF, 0x01): soma 0x100 (ZF 32 bits = 0,
/// ZF 8 bits = 1).
#[test]
fn diferencial_jcc_apos_alu8() {
    let ops = [
        [0x00u8, 0xD8], // add al,bl
        [0x28, 0xD8],   // sub al,bl
        [0x38, 0xD8],   // cmp al,bl
        [0x84, 0xD8],   // test al,bl
    ];
    let jccs = [
        0x74u8, // JE
        0x75,   // JNE
        0x72,   // JB
        0x73,   // JAE
        0x76,   // JBE
        0x77,   // JA
        0x7C,   // JL
        0x7D,   // JGE
        0x7E,   // JLE
        0x7F,   // JG
        0x78,   // JS
        0x79,   // JNS
        0x70,   // JO
        0x71,   // JNO
    ];
    let pairs: [(u8, u8); 6] = [
        (0xFF, 0x01),
        (0x7F, 0x01),
        (0x00, 0x00),
        (0x01, 0x00),
        (0x80, 0x01),
        (0x05, 0x05),
    ];
    for op in ops {
        for &jcc in &jccs {
            for &(a, b) in &pairs {
                let code = [0xB0u8, a, 0xB3, b, op[0], op[1], jcc, 0x01, 0x41];
                compare_one_block(&code, Registers::default());
            }
        }
    }
}

/// Matriz de condições após ALU 16 bits (add/sub/cmp).
#[test]
fn diferencial_jcc_apos_alu16() {
    let ops = [
        [0x66u8, 0x01, 0xD8], // add ax,bx
        [0x66, 0x29, 0xD8],   // sub ax,bx
        [0x66, 0x39, 0xD8],   // cmp ax,bx
    ];
    let jccs = [
        0x74u8, // JE
        0x75,   // JNE
        0x72,   // JB
        0x73,   // JAE
        0x76,   // JBE
        0x77,   // JA
        0x7C,   // JL
        0x7D,   // JGE
        0x7E,   // JLE
        0x7F,   // JG
    ];
    let pairs: [(u16, u16); 4] = [
        (0x7FFF, 0x0001),
        (0xFFFF, 0x0001),
        (0x8000, 0x0001),
        (0x0005, 0x0005),
    ];
    for op in ops {
        for &jcc in &jccs {
            for &(a, b) in &pairs {
                let code = [
                    0x66u8,
                    0xB8,
                    (a & 0xFF) as u8,
                    (a >> 8) as u8, // mov ax,a
                    0x66,
                    0xBB,
                    (b & 0xFF) as u8,
                    (b >> 8) as u8, // mov bx,b
                    op[0],
                    op[1],
                    op[2], // <op> ax,bx
                    jcc,
                    0x01, // jcc +1
                    0x41, // inc ecx
                ];
                compare_one_block(&code, Registers::default());
            }
        }
    }
}

/// Condições após `neg al` (kind SUB, a=0, b=src).
#[test]
fn diferencial_jcc_apos_neg8() {
    let jccs = [
        0x74u8, // JE
        0x75,   // JNE
        0x72,   // JB
        0x73,   // JAE
        0x7C,   // JL
        0x7D,   // JGE
        0x7E,   // JLE
        0x7F,   // JG
        0x78,   // JS
        0x70,   // JO
    ];
    for &jcc in &jccs {
        for &a in &[0x00u8, 0x01, 0x80, 0xFF] {
            // mov al,a ; neg al ; jcc +1 ; inc ecx
            let code = [0xB0u8, a, 0xF6, 0xD8, jcc, 0x01, 0x41];
            compare_one_block(&code, Registers::default());
        }
    }
}

/// `jcc` rel32 após `cmp` 8 bits.
#[test]
fn diferencial_jcc_rel32_apos_cmp8() {
    for &(a, b) in &[(5u8, 5u8), (3, 7), (7, 3), (0xFF, 0x01)] {
        // mov al,a ; mov bl,b ; cmp al,bl ; je rel32 +1 ; inc ecx
        let code = [
            0xB0u8, a, 0xB3, b, 0x38, 0xD8, 0x0F, 0x84, 0x01, 0x00, 0x00, 0x00, 0x41,
        ];
        compare_one_block(&code, Registers::default());
    }
}

/// Risco latente §1.4: `TEST` seguido de `JLE`/`JG` com V=1 residual.
///
/// `add eax,0x7fffffff` (eax=1) deixa V=1 no NZCV vivo; o `test cl,cl`
/// (cl=1: ZF=0, SF=0) usa `ands`, que NÃO zera V — o caminho vivo
/// decidiria `JLE` como tomado (N≠V com N=0, V=1) e `JG` como não
/// tomado, ambos errados (o certo é V=0: `JLE` não tomado, `JG`
/// tomado). A materialização (LOGIC: `adds #0` → C=V=0) decide certo.
/// Sem o 2.2, este teste falha sob `MDG_JIT_EXEC=1`.
#[test]
fn diferencial_jcc_test_v_residual() {
    // mov eax,1 ; add eax,0x7fffffff ; mov ecx,1 ; test cl,cl ;
    // jle +1 ; inc edx
    let code_le = [
        0xB8u8, 0x01, 0x00, 0x00, 0x00, // mov eax,1
        0x05, 0xFF, 0xFF, 0xFF, 0x7F, // add eax,0x7fffffff (V=1)
        0xB9, 0x01, 0x00, 0x00, 0x00, // mov ecx,1
        0x84, 0xC9, // test cl,cl (ZF=0, SF=0, V deve ser 0)
        0x7E, 0x01, // jle +1 (certo: NÃO tomado)
        0x42, // inc edx
    ];
    compare_one_block(&code_le, Registers::default());
    // Mesmo setup, `jg +1` (certo: tomado).
    let code_g = [
        0xB8u8, 0x01, 0x00, 0x00, 0x00, // mov eax,1
        0x05, 0xFF, 0xFF, 0xFF, 0x7F, // add eax,0x7fffffff (V=1)
        0xB9, 0x01, 0x00, 0x00, 0x00, // mov ecx,1
        0x84, 0xC9, // test cl,cl
        0x7F, 0x01, // jg +1 (certo: tomado)
        0x42, // inc edx
    ];
    compare_one_block(&code_g, Registers::default());
}

#[test]
fn diferencial_transcendentais_pilha_cheia() {
    // Transcendentais com a pilha x87 PRÉ-CARREGADA (3 valores vivos):
    // o `fsin`/`fcos`/etc. tem que operar sobre o `st(0)` certo e
    // preservar `st(1)`/`st(2)` e o `top` — o teste de pilha vazia não
    // cobre um `top` deslocado nem o `push`/`pop` com vizinhos vivos.
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    // flds [0x2000] (a); flds [0x2004] (b); flds [0x2008] (c);
    // <op em st(0)=c>; fstps [0x200c] (resultado); fstps [0x2010] (b);
    // fstps [0x2014] (a).
    let prog = |op: [u8; 2]| {
        [
            0xD9, 0x05, 0x00, 0x20, 0x00, 0x00, // flds [0x2000]
            0xD9, 0x05, 0x04, 0x20, 0x00, 0x00, // flds [0x2004]
            0xD9, 0x05, 0x08, 0x20, 0x00, 0x00, // flds [0x2008]
            op[0], op[1], // <op>
            0xD9, 0x1D, 0x0C, 0x20, 0x00, 0x00, // fstps [0x200c]
            0xD9, 0x1D, 0x10, 0x20, 0x00, 0x00, // fstps [0x2010]
            0xD9, 0x1D, 0x14, 0x20, 0x00, 0x00, // fstps [0x2014]
        ]
    };
    let setup = [(0x2000u32, 1.5f32), (0x2004, -2.5f32), (0x2008, 0.5f32)];
    for op in [[0xD9, 0xFE], [0xD9, 0xFF], [0xD9, 0xF0]] {
        // fsin/fcos/f2xm1 sobre c=0.5; b e a têm que sair intactos.
        check_transcendental(&prog(op), &setup, &[0x200c, 0x2010, 0x2014]);
    }
    // fptan com pilha cheia: st(0)=1.0, st(1)=tan(c), st(2)=b, st(3)=a.
    let code = [
        0xD9, 0x05, 0x00, 0x20, 0x00, 0x00, // flds [0x2000] (a)
        0xD9, 0x05, 0x04, 0x20, 0x00, 0x00, // flds [0x2004] (b)
        0xD9, 0x05, 0x08, 0x20, 0x00, 0x00, // flds [0x2008] (c)
        0xD9, 0xF2, // fptan
        0xD9, 0x1D, 0x0C, 0x20, 0x00, 0x00, // fstps [0x200c] (1.0)
        0xD9, 0x1D, 0x10, 0x20, 0x00, 0x00, // fstps [0x2010] (tan c)
        0xD9, 0x1D, 0x14, 0x20, 0x00, 0x00, // fstps [0x2014] (b)
        0xD9, 0x1D, 0x18, 0x20, 0x00, 0x00, // fstps [0x2018] (a)
    ];
    check_transcendental(&code, &setup, &[0x200c, 0x2010, 0x2014, 0x2018]);
    // fsincos com pilha cheia: st(0)=cos(c), st(1)=sin(c), st(2)=b, st(3)=a.
    let code = [
        0xD9, 0x05, 0x00, 0x20, 0x00, 0x00, 0xD9, 0x05, 0x04, 0x20, 0x00, 0x00, 0xD9, 0x05, 0x08,
        0x20, 0x00, 0x00, 0xD9, 0xFB, // fsincos
        0xD9, 0x1D, 0x0C, 0x20, 0x00, 0x00, // fstps [0x200c] (cos c)
        0xD9, 0x1D, 0x10, 0x20, 0x00, 0x00, // fstps [0x2010] (sin c)
        0xD9, 0x1D, 0x14, 0x20, 0x00, 0x00, // fstps [0x2014] (b)
        0xD9, 0x1D, 0x18, 0x20, 0x00, 0x00, // fstps [0x2018] (a)
    ];
    check_transcendental(&code, &setup, &[0x200c, 0x2010, 0x2014, 0x2018]);
    // fpatan com pilha cheia: flds a; flds b; flds c; flds d; fpatan
    // (st1=atan2(c,d)... na ordem: st0=d, st1=c → atan2(c,d)); depois
    // fstps para conferir st(0), st(1)=b, st(2)=a.
    let code = [
        0xD9, 0x05, 0x00, 0x20, 0x00, 0x00, // flds [0x2000] (a)
        0xD9, 0x05, 0x04, 0x20, 0x00, 0x00, // flds [0x2004] (b)
        0xD9, 0x05, 0x08, 0x20, 0x00, 0x00, // flds [0x2008] (c)
        0xD9, 0x05, 0x0C, 0x20, 0x00, 0x00, // flds [0x200c] (d)
        0xD9, 0xF3, // fpatan
        0xD9, 0x1D, 0x10, 0x20, 0x00, 0x00, // fstps [0x2010] (atan2)
        0xD9, 0x1D, 0x14, 0x20, 0x00, 0x00, // fstps [0x2014] (b)
        0xD9, 0x1D, 0x18, 0x20, 0x00, 0x00, // fstps [0x2018] (a)
    ];
    let setup4 = [
        (0x2000u32, 1.5f32),
        (0x2004, -2.5f32),
        (0x2008, 0.5f32),
        (0x200c, 2.0f32),
    ];
    check_transcendental(&code, &setup4, &[0x2010, 0x2014, 0x2018]);
}

/// Saída de loop do blitter Bink (F8 Bob Esponja): `mov eax,[moffs32]`
/// (A1 — ponteiro de fim guardado num global da DLL) ; `cmp edi,eax` ;
/// `jb` de volta ao loop. O `jb` após `cmp` já é coberto por
/// `diferencial_condicoes_apos_cmp`; aqui o ponto é o A1/A3 (moffs32) no
/// mesmo bloco que decide a saída. edi < fim → jb tomado (ecx=0);
/// edi >= fim → não tomado (ecx=1).
#[test]
fn diferencial_bink_loop_exit_moffs() {
    // mov eax,0x1840 ; mov [0x2000],eax ; mov eax,[0x2000] ; cmp edi,eax ;
    // jb +1 (pula o inc ecx) ; inc ecx
    let code = [
        0xB8u8, 0x40, 0x18, 0x00, 0x00, // mov eax,0x1840
        0xA3, 0x00, 0x20, 0x00, 0x00, // mov [0x2000],eax
        0xA1, 0x00, 0x20, 0x00, 0x00, // mov eax,[0x2000]
        0x3B, 0xF8, // cmp edi,eax
        0x72, 0x01, // jb +1
        0x41, // inc ecx
    ];
    for edi in [0x1800u32, 0x1830, 0x1840, 0x1900, 0x17F0] {
        let regs = Registers {
            edi,
            ..Registers::default()
        };
        compare_one_block(&code, regs);
    }
}

/// Blocos de 1 instrução do blitter Bink (F8): entre dois MMX o JIT só
/// traduz 1 instrução inteira (ex.: `add $0x10,%edi` isolado). Se o
/// epílogo de um bloco de 1 instrução não gravar o registrador, o contador
/// do loop nunca avança e o loop é infinito — padrão que só aparece em
/// código MMX intercalado (Antz/Batman/Madagascar têm loops inteiros longos).
#[test]
fn diferencial_bink_bloco_1_insn() {
    // add edi,0x10 (uma única instrução no bloco)
    let regs = Registers {
        edi: 0x1800,
        ..Registers::default()
    };
    compare_one_block(&[0x83u8, 0xC7, 0x10], regs);
    // xor eax,eax (1 instrução, zera o registrador)
    let regs = Registers {
        eax: 0x1234,
        ..Registers::default()
    };
    compare_one_block(&[0x31u8, 0xC0], regs);
    // mov eax,[0x2000] (1 instrução, moffs) — precisa do valor na memória;
    // aqui só valida que o bloco executa sem divergir de eflags/regs.
    let regs = Registers {
        eax: 0x1234,
        ..Registers::default()
    };
    compare_one_block(&[0xA1u8, 0x00, 0x20, 0x00, 0x00], regs);
    // add edx,4 (outro contador do loop)
    let regs = Registers {
        edx: 0x100,
        ..Registers::default()
    };
    compare_one_block(&[0x83u8, 0xC2, 0x04], regs);
}

/// Bloco REAL de saída do loop1 do blitter Bink (F8): `mov eax,[moffs]`
/// ; `movq [edi-8],mm4` (0F 7F — MovqStore, TRADUZIDO pelo JIT, por isso
/// o bloco inclui o `cmp`/`jb` e o trap em 0x100f3e0c nunca dispara) ;
/// `cmp edi,eax` ; `jb`. Se o `movq` corromper edi/flags, o loop nunca sai.
#[test]
fn diferencial_bink_loop_exit_com_movq() {
    // mov eax,0x1840 ; mov [0x2000],eax ; mov eax,[0x2000] ;
    // movq [edi-8],mm4 ; cmp edi,eax ; jb +1 ; inc ecx
    let code = [
        0xB8u8, 0x40, 0x18, 0x00, 0x00, // mov eax,0x1840
        0xA3, 0x00, 0x20, 0x00, 0x00, // mov [0x2000],eax
        0xA1, 0x00, 0x20, 0x00, 0x00, // mov eax,[0x2000]
        0x0F, 0x7F, 0x67, 0xF8, // movq [edi-8],mm4
        0x3B, 0xF8, // cmp edi,eax
        0x72, 0x01, // jb +1
        0x41, // inc ecx
    ];
    for edi in [0x1800u32, 0x1830, 0x1840, 0x1900, 0x17F0] {
        let regs = Registers {
            edi,
            ..Registers::default()
        };
        compare_one_block(&code, regs);
    }
}
