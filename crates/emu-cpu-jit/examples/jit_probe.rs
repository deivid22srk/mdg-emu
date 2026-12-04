//! Verifica, de forma isolada e reproduzível, se o dispositivo permite executar
//! memória gerada (JIT).
//!
//! Sintetiza o mesmo bloco mínimo da sonda interna (`mov x0, #1; ret`) numa
//! página anônima, faz o flush de cache I/D e o executa. Reporta OK/falha.
//!
//! Rodar: `cargo run -p emu-cpu-jit --example jit_probe`

#[cfg(target_arch = "aarch64")]
fn main() {
    // SAFETY: mmap/escrita/flush/chamada do próprio processo.
    let ok = unsafe {
        let mem = libc::mmap(
            std::ptr::null_mut(),
            4096,
            libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        );
        if mem == libc::MAP_FAILED {
            println!("jit_probe: mmap falhou");
            return;
        }
        let w = mem as *mut u32;
        std::ptr::write_unaligned(w, 0xD2800020u32); // mov x0, #1
        std::ptr::write_unaligned(w.add(1), 0xD65F03C0u32); // ret (x30)
        emu_cpu_jit::jit::flush_icache(mem as *mut u8, 4096);
        let f: unsafe extern "C" fn() -> u64 = std::mem::transmute(mem);
        let r = f();
        libc::munmap(mem, 4096);
        r == 1
    };
    println!("jit_probe: {}", if ok { "OK" } else { "FALHOU" });
}

#[cfg(not(target_arch = "aarch64"))]
fn main() {
    println!("jit_probe: host não é aarch64");
}
