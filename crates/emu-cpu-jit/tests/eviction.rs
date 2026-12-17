//! Evicção incremental (Fase 4, ACHADO-013): com teto baixo
//! (`EMU_JIT_MAX_BLOCKS=64`), compilar muitos blocos evicta a metade
//! mais antiga em vez de reset total, e o conjunto vivo fica limitado.
//! Execução nativa só com `MDG_JIT_EXEC=1` (qemu-aarch64).

use emu_api::cpu::Registers;
use emu_api::memory::{perms, GuestMemory};

#[test]
fn eviccao_incremental_limita_vivos() {
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1")
        || !emu_cpu_jit::jit::probe_exec_support()
    {
        return;
    }
    // SAFETY: processo de teste dedicado a este arquivo.
    unsafe { std::env::set_var("EMU_JIT_MAX_BLOCKS", "64") };
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(0x1000, 0x10000, perms::READ | perms::WRITE | perms::EXEC)
        .unwrap();
    // 200 blocos distintos: mov eax,i ; nop (alinhados de 16 em 16).
    for i in 0..200u32 {
        let at = 0x1000 + i * 16;
        let mut code = [0x90u8; 16];
        code[0] = 0xB8;
        code[1..5].copy_from_slice(&i.to_le_bytes());
        arena.write(at, &code).unwrap();
    }
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let (eptr, elen) = arena.write_epoch_table();
    #[cfg(target_arch = "aarch64")]
    jit.set_epoch_table(eptr, elen);
    for i in 0..200u32 {
        let at = 0x1000 + i * 16;
        let mut regs = Registers {
            eip: at,
            esp: 0x9000,
            ..Registers::default()
        };
        let mut buf = [0u8; 16];
        arena.read(at, &mut buf).unwrap();
        let (mut covered, mut bo) = (0u32, false);
        let base = arena.base() as *mut u8;
        let epoch = arena.page_write_epoch(at);
        // SAFETY: base é a memória do guest; JIT habilitado.
        let ran =
            unsafe { jit.try_run(&mut regs, base, &buf, &mut covered, &mut bo, epoch) }.unwrap();
        assert!(ran, "bloco {i} recusado");
        assert_eq!(regs.eax, i);
    }
    let (evictions, evicted, live, dead) = jit.eviction_stats();
    assert!(evictions > 0, "devia ter evictado (evictions={evictions})");
    assert!(evicted > 0);
    assert!(live <= 96, "vivos limitados pelo teto: live={live}");
    // Contadores incrementais (rodada 2): vivos+mortos == total
    // residente, sem varredura no despacho/stats.
    assert_eq!(live + dead, jit.block_count(), "contador dessincronizado");
    // Despachos em cache não mexem nos contadores.
    for _ in 0..100 {
        let mut regs = Registers {
            eip: 0x1000 + 199 * 16,
            esp: 0x9000,
            ..Registers::default()
        };
        let mut buf = [0u8; 16];
        arena.read(regs.eip, &mut buf).unwrap();
        let (mut covered, mut bo) = (0u32, false);
        let base = arena.base() as *mut u8;
        let epoch = arena.page_write_epoch(regs.eip);
        // SAFETY: base é a memória do guest; JIT habilitado.
        let ran =
            unsafe { jit.try_run(&mut regs, base, &buf, &mut covered, &mut bo, epoch) }.unwrap();
        assert!(ran);
        assert_eq!(regs.eax, 199);
    }
    assert_eq!(jit.eviction_stats(), (evictions, evicted, live, dead));
    // Invalidate zera os contadores junto com os blocos.
    jit.invalidate();
    assert_eq!(jit.eviction_stats().2, 0);
    assert_eq!(jit.eviction_stats().3, 0);
    assert_eq!(jit.block_count(), 0);
}
