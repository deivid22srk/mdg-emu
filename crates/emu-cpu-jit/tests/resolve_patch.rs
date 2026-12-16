//! Testes: elos que nunca sao remendados nao devem chamar o resolvedor
//! repetidamente (perf4-resolves).
//!
//! (b) elo permanentemente recusado (alvo com primeiro flag-setter que
//! preserva flags, ou `entry_eflags`): o `b` antecipado e remendado p/ o
//! RET do `emit_chain` — a travessia volta ao despachante sem resolvedor.
//! (a) elo p/ alvo regalloc: o `b` antecipado e remendado p/ o `ptr` do
//! alvo (o prologo recarrega EAX-EBX dos slots, descarregados pelo spill
//! antes do `b` — a mesma mascara do spill do SETUP).
//!
//! Estilo `chain_patch.rs`: sob qemu-aarch64, `MDG_JIT_EXEC=1`. Na base
//! os dois testes FALHAM (o contador de resolves cresce a cada despacho);
//! com o fix, estabilizam apos o aquecimento.

use emu_api::cpu::Registers;
use emu_api::memory::GuestMemory;

fn arena() -> emu_mem::GuestArena {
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
    arena
}

/// `mov r32, imm32` (`B8+reg`): reg 0=eax, 1=ecx, 2=edx, 3=ebx.
fn mov_imm(reg: u8, imm: u32, out: &mut Vec<u8>) {
    out.push(0xB8 + reg);
    out.extend_from_slice(&imm.to_le_bytes());
}

/// `jmp rel32` p/ `target`; `at` e o eip da propria instrucao (5 bytes).
fn jmp_to(out: &mut Vec<u8>, at: u32, target: u32) {
    out.push(0xE9);
    out.extend_from_slice(&target.wrapping_sub(at + 5).to_le_bytes());
}

#[test]
fn elo_recusado_nao_rechama_resolvedor() {
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    use emu_cpu_jit::Jit;
    let mut arena = arena();
    // A @0x1000: mov eax,1 ; jmp 0x100a
    // B @0x100a: inc eax   ; jmp 0x1000 (primeiro flag-setter = INC:
    // preserva o CF — alvo recusado p/ encadeamento, ver o resolvedor).
    let code: [u8; 16] = [
        0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax,1
        0xE9, 0x00, 0x00, 0x00, 0x00, // jmp +0 -> 0x100a
        0x40, // inc eax
        0xE9, 0xF0, 0xFF, 0xFF, 0xFF, // jmp -16 -> 0x1000
    ];
    arena.write(0x1000, &code).unwrap();
    let mut jit = Jit::new();
    jit.set_enabled_raw(true);
    let mut regs = Registers {
        esp: 0x2000,
        eip: 0x1000,
        ..Registers::default()
    };
    let mut counts = Vec::new();
    // Despachos 0..2: fluxo natural (A compila, depois B). Despachos
    // 3..5: volta o eip p/ A — ai o elo recusado A->B e exercido.
    for i in 0..6 {
        if i >= 3 {
            regs.eip = 0x1000;
        }
        let mut buf = [0u8; 64];
        let _ = arena.read(regs.eip, &mut buf);
        let mut covered = 0u32;
        let mut bo = false;
        let base = arena.base() as *mut u8;
        // SAFETY: base é a memória do guest; JIT habilitado.
        let ran = jit
            .try_run(&mut regs, base, &buf, &mut covered, &mut bo, 0)
            .unwrap();
        assert!(ran, "JIT recusou o bloco em {:#x}", regs.eip);
        assert!(!bo, "bailout inesperado");
        counts.push(jit.resolve_stats().0);
        eprintln!(
            "[resolve_patch] recusado despacho {}: resolves={} patches={} fast_kinds={:?} covered={} eip={:#x} eax={}",
            counts.len() - 1,
            jit.resolve_stats().0,
            jit.resolve_stats().2,
            jit.resolve_fast_kinds(),
            covered,
            regs.eip,
            regs.eax
        );
    }
    eprintln!("[resolve_patch] recusado resolve_calls: {counts:?}");
    // Despacho 0: 1 resolve (A->B, B ainda nao compilado -> no_cache).
    // Despacho 1: +2 (B->A remenda; A->B recusa lenta). Despachos 2..5:
    // +0 se o elo recusado foi remendado p/ o RET (na base, +1 por
    // despacho — fast RK_REFUSE).
    assert_eq!(
        counts[0], 1,
        "aquecimento: esperava 1 resolve, obteve {}",
        counts[0]
    );
    assert_eq!(
        counts[1], 3,
        "aquecimento: esperava 3 resolves, obteve {}",
        counts[1]
    );
    for (i, c) in counts.iter().enumerate().skip(2) {
        assert_eq!(
            *c, counts[1],
            "despacho {i}: resolvedor chamado de novo ({c} vs {}) — elo recusado nao foi remendado p/ o RET",
            counts[1]
        );
    }
    // Valores: B roda 1x por despacho (inc) e A reescreve eax=1 em seguida.
    assert_eq!(regs.eax, 1, "eax final: esperava 1, obteve {}", regs.eax);
}

#[test]
fn elo_regalloc_nao_rechama_resolvedor() {
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    use emu_cpu_jit::Jit;
    let mut arena = arena();
    // A @0x1000 (9 insns, sem acesso a memoria -> regalloc seletivo):
    // mov eax,0x2A; 7x mov edx/ebx; jmp B. B @0x102D (9 insns ->
    // regalloc): add ecx,eax; 7x mov edx/ebx; jmp A.
    // B acumula em ecx o eax escrito por A: se o `ptr` recarregasse
    // slots obsoletos, o ecx final divergiria (eax=0x2A por execucao
    // de B, nao 0).
    let mut code = Vec::new();
    mov_imm(0, 0x2A, &mut code); // mov eax,0x2A
    for (i, imm) in [1u32, 2, 3, 4, 5, 6, 7].iter().enumerate() {
        mov_imm(if i % 2 == 0 { 2 } else { 3 }, *imm, &mut code); // edx/ebx
    }
    jmp_to(&mut code, 0x1028, 0x102D); // jmp B
    assert_eq!(code.len(), 45, "layout de A mudou");
    code.extend_from_slice(&[0x01, 0xC1]); // add ecx,eax
    for (i, imm) in [1u32, 2, 3, 4, 5, 6, 7].iter().enumerate() {
        mov_imm(if i % 2 == 0 { 2 } else { 3 }, *imm, &mut code); // edx/ebx
    }
    jmp_to(&mut code, 0x1052, 0x1000); // jmp A
    assert_eq!(code.len(), 87, "layout de B mudou");
    arena.write(0x1000, &code).unwrap();
    let mut jit = Jit::new();
    jit.set_enabled_raw(true);
    let mut regs = Registers {
        esp: 0x2000,
        eip: 0x1000,
        ..Registers::default()
    };
    let mut counts = Vec::new();
    let mut covereds = Vec::new();
    // Sem reset de eip: o RET de cada despacho devolve ao outro bloco
    // (ret_eip), e o anel A<->B continua no despacho seguinte.
    for _ in 0..5 {
        let mut buf = [0u8; 64];
        let _ = arena.read(regs.eip, &mut buf);
        let mut covered = 0u32;
        let mut bo = false;
        let base = arena.base() as *mut u8;
        // SAFETY: base é a memória do guest; JIT habilitado.
        let ran = jit
            .try_run(&mut regs, base, &buf, &mut covered, &mut bo, 0)
            .unwrap();
        assert!(ran, "JIT recusou o bloco em {:#x}", regs.eip);
        assert!(!bo, "bailout inesperado");
        counts.push(jit.resolve_stats().0);
        covereds.push(covered);
        eprintln!(
            "[resolve_patch] regalloc despacho {}: resolves={} patches={} fast_kinds={:?} covered={} eip={:#x} eax={:#x} ecx={:#x}",
            counts.len() - 1,
            jit.resolve_stats().0,
            jit.resolve_stats().2,
            jit.resolve_fast_kinds(),
            covered,
            regs.eip,
            regs.eax,
            regs.ecx
        );
    }
    eprintln!("[resolve_patch] regalloc resolve_calls: {counts:?} covered: {covereds:?}");
    // Despacho 0: 1 resolve (A->B, B ainda nao compilado) e so A roda
    // (covered=9). Despacho 1: +2 (B->A e A->B, lentos, remendam).
    // Despachos 2..4: +0 se os elos regalloc foram remendados p/ o `ptr`
    // (na base, +~112 por despacho — fast RK_REGALLOC a cada travessia).
    assert_eq!(
        counts[0], 1,
        "aquecimento: esperava 1 resolve, obteve {}",
        counts[0]
    );
    assert_eq!(
        covereds[0], 9,
        "aquecimento: esperava covered=9, obteve {}",
        covereds[0]
    );
    assert_eq!(
        counts[1], 3,
        "aquecimento: esperava 3 resolves, obteve {}",
        counts[1]
    );
    assert!(
        covereds[1] >= 1000,
        "cadeia curta demais: covered={}",
        covereds[1]
    );
    for (i, c) in counts.iter().enumerate().skip(2) {
        assert_eq!(
            *c, counts[1],
            "despacho {i}: resolvedor chamado de novo ({c} vs {}) — elo regalloc nao foi remendado p/ o `ptr`",
            counts[1]
        );
    }
    // Valores: A sempre roda por ultimo (eax=0x2A); ecx acumula 0x2A por
    // execucao de B — o nº de execucoes sai do `covered` (9 insns por
    // bloco; despachos >= 1 comecam em B).
    assert_eq!(
        regs.eax, 0x2A,
        "eax final: esperava 0x2A, obteve {:#x}",
        regs.eax
    );
    let mut expected_ecx = 0u32;
    for (i, cov) in covereds.iter().enumerate() {
        if i == 0 {
            continue;
        }
        let blocks = cov / 9;
        let b_execs = blocks.div_ceil(2);
        expected_ecx += b_execs * 0x2A;
    }
    assert_eq!(
        regs.ecx, expected_ecx,
        "ecx final: esperava {:#x} (0x2A por execucao de B), obteve {:#x}",
        expected_ecx, regs.ecx
    );
}
