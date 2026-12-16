//! Contagem dinâmica de acessos à memória (`EMU_MEMCNT`, perf3).
//!
//! Um único teste neste binário: ele liga/desliga a flag global
//! `MEMCNT_ENABLED`, então não pode dividir o binário com outros testes
//! que traduzam blocos (a flag mudaria o `code_len` deles).

use emu_api::cpu::Registers;
use emu_cpu_jit::block::{set_memcnt, translate};

/// Restaura a flag ao sair do teste, mesmo com panic.
struct MemcntGuard;
impl Drop for MemcntGuard {
    fn drop(&mut self) {
        set_memcnt(false);
    }
}

#[test]
fn tradutor_memcnt_emite_soma_no_epilogo() {
    // Mesmo bloco do teste de tamanho do LDUR: 3 loads + 2 stores de
    // 1/2 bytes (L12=3, S12=2) + ret, sem `jcc` (só o sítio do epílogo).
    let regs = Registers::default();
    let code = [
        0x8Au8, 0x45, 0xFC, 0x8A, 0x45, 0xF8, 0x88, 0x45, 0xF4, 0x66, 0x8B, 0x45, 0xF0, 0x66, 0x89,
        0x45, 0xEC, 0xC3,
    ];
    let base = translate(&code, 0x1000, &regs, false).unwrap();
    assert_eq!(base.mem_mix[2], 3, "L12ok");
    assert_eq!(base.mem_mix[6], 2, "S12ok");
    // Nota: o `ret` NÃO entra no mix (o pop de [esp] é emitido inline
    // no braço do `ret`, fora de `load_op`).
    let _guard = MemcntGuard;
    set_memcnt(true);
    let counted = translate(&code, 0x1000, &regs, false).unwrap();
    set_memcnt(false);
    // Empacotado = L12=3<<16 | S12=2<<48: movz + movk(16) + movk(48) =
    // 3 palavras; sequência total = ldr_x + movz + movk + movk + add +
    // str_x = 6 palavras.
    assert_eq!(
        counted.code.len(),
        base.code.len() + 6,
        "epílogo com MEMCNT deve somar 6 palavras (base={} counted={})",
        base.code.len(),
        counted.code.len()
    );
    assert_eq!(counted.mem_mix, base.mem_mix, "mem_mix inalterado");
}
