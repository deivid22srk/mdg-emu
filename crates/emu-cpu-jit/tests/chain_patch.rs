//! Teste: um elo estatico remendado (`b` -> alvo) nao chama mais o resolvedor.
//!
//! Isola a questao perf3-dispatch: sob QEMU, arestas cujo `b` ja esta
//! remendado em memoria continuam chamando o resolvedor milhoes de vezes
//! (fast_ok/fast_patched = 93% dos fast hits no Antz 500M). O loop A<->B
//! abaixo tem 2 elos estaticos; apos o aquecimento, cada despacho executa
//! ~256 iteracoes (~512 travessias de elo) e o contador de resolves NAO
//! pode crescer se os remendos valem na execucao.

use emu_api::cpu::Registers;
use emu_api::memory::GuestMemory;

#[test]
fn elo_remendado_nao_rechama_resolvedor() {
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
    // A @0x1000: mov eax,1 ; jmp 0x100a
    // B @0x100a: mov eax,2 ; jmp 0x1000
    let code: [u8; 20] = [
        0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax,1
        0xE9, 0x00, 0x00, 0x00, 0x00, // jmp +0 -> 0x100a
        0xB8, 0x02, 0x00, 0x00, 0x00, // mov eax,2
        0xE9, 0xEC, 0xFF, 0xFF, 0xFF, // jmp -20 -> 0x1000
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
    let mut covereds = Vec::new();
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
            "[chain_patch] despacho {}: resolves={} patches={} fast_kinds={:?} words={:?} eip={:#x}",
            counts.len() - 1,
            jit.resolve_stats().0,
            jit.resolve_stats().2,
            jit.resolve_fast_kinds(),
            jit.resolve_fast_words(),
            regs.eip
        );
    }
    eprintln!("[chain_patch] resolve_calls por despacho: {counts:?} covered: {covereds:?}");
    // Anel: qual bl_addr repete nos fast hits (A: 0x...304c, B: 0x...30fc
    // — ver o dump dos elos abaixo).
    eprintln!(
        "[chain_patch] fast_ok bl_ring: {:#x?}",
        jit.resolve_fast_bl_ring()
    );
    // Estado real dos `b`s: le o `b` antecipado de cada elo (ptr + early*4)
    // e decodifica o alvo. Diz qual elo esta remendado em memoria e p/ onde.
    for (eip, ptr, chain_ptr, links) in jit.debug_blocks() {
        for (early, setup, _bl, ret) in links {
            let addr = ptr + early * 4;
            let w = unsafe { core::ptr::read_unaligned(addr as *const u32) };
            let tgt = if (w >> 26) == 0b000101 {
                let off = ((w & 0x03FF_FFFF) as i32) << 6 >> 6;
                (addr as isize).wrapping_add((off as isize) * 4) as usize
            } else {
                0
            };
            eprintln!(
                "[chain_patch] bloco eip={eip:#x} ptr={ptr:#x} chain_ptr={chain_ptr:#x} \
                 elo early={early} b@{addr:#x} word={w:#010x} alvo={tgt:#x} setup={:#x} ret={:#x}",
                ptr + setup * 4,
                ptr + ret * 4
            );
        }
    }
    // Despacho 0: 1 resolve (A->B, B ainda nao compilado -> no_cache).
    // Despacho 1: +2 resolves (B->A e A->B, lentos, remendam). Despachos
    // 2..4: +0 se os remendos valem na execucao (cadeia de ~1024 insn por
    // despacho, ~512 travessias de elo cada).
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
    assert!(
        covereds[1] >= 500,
        "cadeia curta demais no despacho 1: covered={}",
        covereds[1]
    );
    for (i, c) in counts.iter().enumerate().skip(2) {
        assert_eq!(
            *c, counts[1],
            "despacho {i}: resolvedor chamado de novo ({c} vs {}) — remendo nao vale na execucao",
            counts[1]
        );
    }
}

/// Variante em LINHA (sem ciclo): A->B->C->ret. Discrimina se o elo
/// quebrado precisa de um ciclo (encadeamento mutuo de TBs no QEMU) ou
/// se e o primeiro remendo / a entrada pelo despachante que quebra.
#[test]
fn elo_remendado_linha() {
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
    // A @0x1000: mov eax,1 ; jmp 0x100a
    // B @0x100a: mov eax,2 ; jmp 0x1014
    // C @0x1014: mov eax,3 ; jmp 0x1014 (loop proprio; `ret` leria a
    // pilha guest vazia e faultaria — o loop proprio e o terminador
    // seguro e ja provado no teste de loop proprio).
    let code: [u8; 30] = [
        0xB8, 0x01, 0x00, 0x00, 0x00, 0xE9, 0x00, 0x00, 0x00, 0x00, // A
        0xB8, 0x02, 0x00, 0x00, 0x00, 0xE9, 0x00, 0x00, 0x00, 0x00, // B
        0xB8, 0x03, 0x00, 0x00, 0x00, 0xE9, 0xF6, 0xFF, 0xFF, 0xFF, // C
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
    // Despachos 0..2: fluxo natural (compila A, depois B, depois C).
    // Despachos 3..5: volta o eip p/ A — ai os elos ja remendados sao
    // exercidos (A->B remendado no despacho 3, B->C idem).
    for i in 0..6 {
        if i >= 3 {
            regs.eip = 0x1000;
        }
        let mut buf = [0u8; 64];
        let _ = arena.read(regs.eip, &mut buf);
        let mut covered = 0u32;
        let mut bo = false;
        let base = arena.base() as *mut u8;
        let ran = jit
            .try_run(&mut regs, base, &buf, &mut covered, &mut bo, 0)
            .unwrap();
        assert!(ran, "JIT recusou o bloco em {:#x}", regs.eip);
        assert!(!bo, "bailout inesperado");
        counts.push(jit.resolve_stats().0);
        eprintln!(
            "[chain_patch] linha despacho {}: resolves={} patches={} fast_kinds={:?} covered={} eip={:#x}",
            counts.len() - 1,
            jit.resolve_stats().0,
            jit.resolve_stats().2,
            jit.resolve_fast_kinds(),
            covered,
            regs.eip
        );
    }
    eprintln!("[chain_patch] linha resolve_calls: {counts:?}");
    eprintln!(
        "[chain_patch] linha fast_ok bl_ring: {:#x?}",
        jit.resolve_fast_bl_ring()
    );
    for (eip, ptr, chain_ptr, links) in jit.debug_blocks() {
        for (early, setup, _bl, ret) in links {
            let addr = ptr + early * 4;
            let w = unsafe { core::ptr::read_unaligned(addr as *const u32) };
            let tgt = if (w >> 26) == 0b000101 {
                let off = ((w & 0x03FF_FFFF) as i32) << 6 >> 6;
                (addr as isize).wrapping_add((off as isize) * 4) as usize
            } else {
                0
            };
            eprintln!(
                "[chain_patch] linha bloco eip={eip:#x} ptr={ptr:#x} chain_ptr={chain_ptr:#x} \
                 elo early={early} b@{addr:#x} word={w:#010x} alvo={tgt:#x} setup={:#x} ret={:#x}",
                ptr + setup * 4,
                ptr + ret * 4
            );
        }
    }
    // Despacho 3 remenda os 2 elos da linha (resolves 3->5; C->C ja foi
    // remendado no despacho 2); despachos 4..5: +0 se o remendo vale.
    assert_eq!(
        counts[3], 5,
        "aquecimento: esperava 5 resolves, obteve {}",
        counts[3]
    );
    for (i, c) in counts.iter().enumerate().skip(4) {
        assert_eq!(
            *c, counts[3],
            "despacho {i}: resolvedor chamado de novo ({c} vs {})",
            counts[3]
        );
    }
}

/// Variante de um so elo: bloco com salto p/ si mesmo. Isola se o remendo
/// de UM elo vale (sem interacao entre dois elos).
#[test]
fn elo_remendado_loop_proprio() {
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
    // A @0x1000: mov eax,1 ; jmp 0x1000
    let code: [u8; 10] = [
        0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax,1
        0xE9, 0xF6, 0xFF, 0xFF, 0xFF, // jmp -10 -> 0x1000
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
    for _ in 0..4 {
        let mut buf = [0u8; 64];
        let _ = arena.read(regs.eip, &mut buf);
        let mut covered = 0u32;
        let mut bo = false;
        let base = arena.base() as *mut u8;
        let ran = jit
            .try_run(&mut regs, base, &buf, &mut covered, &mut bo, 0)
            .unwrap();
        assert!(ran, "JIT recusou o bloco em {:#x}", regs.eip);
        assert!(!bo, "bailout inesperado");
        counts.push(jit.resolve_stats().0);
        eprintln!(
            "[chain_patch] self-loop despacho {}: resolves={} patches={} covered={}",
            counts.len() - 1,
            jit.resolve_stats().0,
            jit.resolve_stats().2,
            covered
        );
    }
    eprintln!("[chain_patch] self-loop resolve_calls: {counts:?}");
    // Despacho 0: 1 resolve (lento, remenda). Despachos 1..3: +0 se o
    // remendo vale na execucao.
    assert_eq!(
        counts[0], 1,
        "aquecimento: esperava 1 resolve, obteve {}",
        counts[0]
    );
    for (i, c) in counts.iter().enumerate().skip(1) {
        assert_eq!(
            *c, counts[0],
            "despacho {i}: resolvedor chamado de novo ({c} vs {})",
            counts[0]
        );
    }
}
