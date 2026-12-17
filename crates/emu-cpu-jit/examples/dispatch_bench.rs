//! Bench do despacho em cache vs nº de blocos residentes (rodada 2
//! da Fase 4): o `dead_count()` O(n) por despacho fazia o custo por
//! despacho crescer linearmente com `blocks.len()`; com os
//! contadores incrementais ele tem que ficar plano.
//!
//! Rodar sob QEMU: `cargo build -p emu-cpu-jit --example
//! dispatch_bench --target aarch64-unknown-linux-gnu` e executar o
//! binário com `qemu-aarch64 -L <sysroot>`. Imprime ns/despacho
//! para 1k/4k/16k blocos residentes (mediana de 3 voltas).

#[cfg(target_arch = "aarch64")]
fn main() {
    use emu_api::cpu::Registers;
    use emu_api::memory::{perms, GuestMemory};
    use std::time::Instant;

    if !emu_cpu_jit::jit::probe_exec_support() {
        println!("dispatch_bench: sem suporte a exec");
        return;
    }
    for n_blocks in [1_000u32, 4_000, 16_000] {
        let mut arena = emu_mem::GuestArena::reserve().unwrap();
        arena
            .map_region(0x1000, 0x10_0000, perms::READ | perms::WRITE | perms::EXEC)
            .unwrap();
        for i in 0..n_blocks {
            let at = 0x1000 + i * 16;
            let mut code = [0x90u8; 16];
            code[0] = 0xB8;
            code[1..5].copy_from_slice(&i.to_le_bytes());
            arena.write(at, &code).unwrap();
        }
        let mut jit = emu_cpu_jit::Jit::new();
        jit.set_enabled_raw(true);
        let (eptr, elen) = arena.write_epoch_table();
        jit.set_epoch_table(eptr, elen);
        let run_one = |jit: &mut emu_cpu_jit::Jit, at: u32| {
            let mut regs = Registers {
                eip: at,
                esp: 0x9_0000,
                ..Registers::default()
            };
            let mut buf = [0u8; 16];
            arena.read(at, &mut buf).unwrap();
            let (mut covered, mut bo) = (0u32, false);
            let base = arena.base() as *mut u8;
            let epoch = arena.page_write_epoch(at);
            // SAFETY: base é a memória do guest; JIT habilitado.
            let ran =
                unsafe { jit.try_run(&mut regs, base, &buf, &mut covered, &mut bo, epoch) }
                    .unwrap();
            assert!(ran);
            regs.eax
        };
        for i in 0..n_blocks {
            assert_eq!(run_one(&mut jit, 0x1000 + i * 16), i);
        }
        // Despacho em cache do último bloco, voltas de 20k.
        let at = 0x1000 + (n_blocks - 1) * 16;
        let mut times = Vec::new();
        for _ in 0..3 {
            let t0 = Instant::now();
            for _ in 0..20_000 {
                std::hint::black_box(run_one(&mut jit, at));
            }
            times.push(t0.elapsed().as_nanos() as f64 / 20_000.0);
        }
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let (ev, evicted, live, dead) = jit.eviction_stats();
        println!(
            "dispatch_bench blocks={n_blocks} live={live} dead={dead} evictions={ev} evicted={evicted} ns/dispatch={:.0}",
            times[1]
        );
    }
}

#[cfg(not(target_arch = "aarch64"))]
fn main() {
    println!("dispatch_bench: host não é aarch64 (rodar sob qemu-aarch64)");
}
