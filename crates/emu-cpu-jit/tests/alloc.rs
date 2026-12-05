//! O alocador de código do JIT deve usar poucos *chunks*, não um `mmap` por
//! bloco. Sem isso, o jogo gerava milhões de blocos e o RSS chegava a GBs,
//! derrubando o processo (e o Termux).
//!
//! Este teste só roda quando dá para executar memória gerada (`MDG_JIT_EXEC=1`).

use emu_api::cpu::Registers;

#[test]
fn muitos_blocos_usam_poucos_chunks() {
    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return;
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return;
    }
    use emu_api::memory::GuestMemory;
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
    // `inc eax` repetido: cada `eip` distinto gera um bloco próprio.
    let mut code = vec![0u8; 0x1000];
    for b in code.chunks_mut(1) {
        b[0] = 0x40; // inc eax
    }
    code[0x0FFF] = 0xC3; // ret
    arena.write(0x1000, &code).unwrap();

    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let base = arena.base() as *mut u8;
    let mut regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    // Executa ~4000 `eip` distintos.
    for i in 0..4000u32 {
        regs.eip = 0x1000 + i;
        let mut buf = [0u8; 64];
        let _ = arena.read(regs.eip, &mut buf);
        let mut covered = 0u32;
        let mut bailout = false;
        let _ = unsafe {
            jit.try_run(&mut regs, base, &buf, &mut covered, &mut bailout, 0)
        };
    }
    let blocks = jit.block_count();
    let chunks = jit.chunk_count();
    assert!(blocks >= 1000, "esperava muitos blocos, veio {blocks}");
    // Cada chunk de 1 MiB cabe milhares de blocos de 1 instrução; poucos chunks
    // bastam. O ponto do teste é garantir que **não** é um mmap por bloco.
    assert!(
        chunks * 50 < blocks,
        "chunks={chunks} para blocks={blocks} sugere alocação por bloco"
    );
}
