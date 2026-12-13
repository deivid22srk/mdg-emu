//! Histograma de execuções por bloco (`EMU_BLOCKHIST`, perf4 icache).
//!
//! Um único teste neste binário: ele liga/desliga o global
//! `BLOCKHIST_CTR`, então não pode dividir o binário com outros testes
//! que traduzam blocos (o endereço mudaria o `code_len` deles).
//! Mesmo padrão do `memcnt.rs` (perf3).

use emu_api::cpu::Registers;
use emu_cpu_jit::block::{set_blockhist_ctr, translate};

/// Restaura o contador global ao sair do teste, mesmo com panic.
struct BlockhistGuard;
impl Drop for BlockhistGuard {
    fn drop(&mut self) {
        set_blockhist_ctr(0);
    }
}

#[test]
fn tradutor_blockhist_emite_incremento_na_entrada() {
    // mov eax, 5 ; add eax, 3 (sem memória, sem jcc — só prólogo,
    // corpo e epílogo; mesmo bloco do teste de eip final em asm.rs).
    let regs = Registers::default();
    let code = [0xB8u8, 0x05, 0x00, 0x00, 0x00, 0x83, 0xC0, 0x03];
    let base = translate(&code, 0x1000, &regs, false).unwrap();
    let _guard = BlockhistGuard;
    // Endereço com os 4 grupos de 16 bits não-zero: movz + 3×movk.
    set_blockhist_ctr(0x1111_2222_3333_4444);
    let counted = translate(&code, 0x1000, &regs, false).unwrap();
    set_blockhist_ctr(0);
    // Sequência total = movz + movk×3 + ldr_x + add_imm + str_x = 7.
    assert_eq!(
        counted.code.len(),
        base.code.len() + 7,
        "entrada com BLOCKHIST deve somar 7 palavras (base={} counted={})",
        base.code.len(),
        counted.code.len()
    );
    // O incremento fica logo após o chain_offset (entrada comum).
    let at = (counted.chain_offset / 4) as usize;
    assert_eq!(
        counted.code[at],
        0xD280_0000 | (0x4444 << 5) | 10,
        "movz x10, #0x4444 na entrada comum"
    );
    assert_eq!(
        counted.code[at + 1],
        0xF280_0000 | (1 << 21) | (0x3333 << 5) | 10,
        "movk x10, #0x3333, lsl #16"
    );
    assert_eq!(counted.code[at + 4], 0xF940_014B, "ldr x11, [x10]");
    assert_eq!(counted.code[at + 5], 0x9100_056B, "add x11, x11, #1");
    assert_eq!(counted.code[at + 6], 0xF900_014B, "str x11, [x10]");
}
