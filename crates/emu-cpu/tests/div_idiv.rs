//! ACHADO-002: DIV/IDIV nos três tamanhos contra a semântica do SDM.
//!
//! Antes: a forma 16-bit caía no caminho 32-bit (dividendo EDX:EAX,
//! escrita completa — corrompia os bits altos), a forma 8-bit lia EAX
//! inteiro e escrevia o resto em DL (o certo é AX -> AL/AH), overflow
//! de quociente truncava em silêncio em vez de levantar #DE, o divisor
//! do IDIV r/m8 era zero-estendido e `i64::MIN / -1` panicava o
//! processo. Zero testes dedicados existiam.

use emu_api::cpu::{CpuBackend, Registers, StepResult};
use emu_api::memory::GuestMemory;

/// Executa uma instrução com EAX/EDX/ECX dados; devolve
/// `(StepResult, regs)`. O divisor vai em ECX (CL/CX/ECX conforme a
/// forma) para não colidir com o dividendo em EAX/EDX.
fn run(bytes: &[u8], eax: u32, edx: u32, ecx: u32) -> (StepResult, Registers) {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena.write(0x1000, bytes).unwrap();
    let mut regs = Registers {
        eax,
        edx,
        ecx,
        eip: 0x1000,
        ..Registers::default()
    };
    let mut it = emu_cpu::Interpreter::new();
    let r = it.step(&mut regs, &mut arena).unwrap();
    (r, regs)
}

fn raise_code(r: &StepResult) -> Option<u32> {
    match r {
        StepResult::Raise(e) => Some(e.code),
        _ => None,
    }
}

// div cl = F6 F1 (/6, mod=3 rm=1); idiv cl = F6 F9 (/7).
// div cx = 66 F7 F1; idiv cx = 66 F7 F9. div ecx = F7 F1; idiv ecx = F7 F9.

#[test]
fn div_r8_usa_ax_e_escreve_al_ah() {
    // AX=100, CL=7 -> AL=14, AH=2; bits altos de EAX e EDX intactos.
    let (r, regs) = run(&[0xF6, 0xF1], 0xABCD_0064, 0x1234_5678, 7);
    assert_eq!(raise_code(&r), None);
    assert_eq!(regs.eax, 0xABCD_020E);
    assert_eq!(regs.edx, 0x1234_5678);
}

#[test]
fn div_r8_overflow_e_de_com_codigo_de_overflow() {
    // AX=0x1000, CL=1 -> q=0x1000 não cabe em AL: #DE/0xC0000095.
    let (r, _) = run(&[0xF6, 0xF1], 0x1000, 0, 1);
    assert_eq!(raise_code(&r), Some(0xC000_0095));
}

#[test]
fn idiv_r8_divisor_negativo_sinal_estendido() {
    // AX=100, CL=-7 (0xF9) -> AL=-14, AH=2.
    let (r, regs) = run(&[0xF6, 0xF9], 0x0000_0064, 0x9999_9999, 0xF9);
    assert_eq!(raise_code(&r), None);
    assert_eq!(regs.eax, 0x0000_02F2); // AH=2, AL=-14=0xF2
    assert_eq!(regs.edx, 0x9999_9999);
}

#[test]
fn idiv_r8_overflow_e_de() {
    // AX=-32768, CL=-1 -> q=32768 não cabe em i8.
    let (r, _) = run(&[0xF6, 0xF9], 0x8000, 0, 0xFF);
    assert_eq!(raise_code(&r), Some(0xC000_0095));
    // AX=1000, CL=1 -> q=1000 > i8.
    let (r, _) = run(&[0xF6, 0xF9], 1000, 0, 1);
    assert_eq!(raise_code(&r), Some(0xC000_0095));
}

#[test]
fn div_r16_usa_dx_ax_e_preserva_bits_altos() {
    // DX:AX = 0x0001_0000 = 65536, CX=256 -> AX=256, DX=0.
    let (r, regs) = run(&[0x66, 0xF7, 0xF1], 0xABCD_0000, 0x1234_0001, 256);
    assert_eq!(raise_code(&r), None);
    assert_eq!(regs.eax, 0xABCD_0100);
    assert_eq!(regs.edx, 0x1234_0000);
}

#[test]
fn div_r16_overflow_e_de() {
    // DX:AX = 0xFFFF_FFFF, CX=1 -> q não cabe em AX.
    let (r, _) = run(&[0x66, 0xF7, 0xF1], 0xFFFF, 0xFFFF, 1);
    assert_eq!(raise_code(&r), Some(0xC000_0095));
}

#[test]
fn idiv_r16_negativo_e_preserva_bits_altos() {
    // DX:AX = -100000 (0xFFFE_7960), CX=7 -> AX=-14285, DX=-5.
    let (r, regs) = run(&[0x66, 0xF7, 0xF9], 0xABCD_7960, 0x1234_FFFE, 7);
    assert_eq!(raise_code(&r), None);
    assert_eq!(regs.eax, 0xABCD_C833); // -14285 = 0xC833
    assert_eq!(regs.edx, 0x1234_FFFB); // -5
}

#[test]
fn idiv_r16_overflow_e_de() {
    // DX:AX = i32::MIN, CX=-1 -> q=2^31 não cabe em i16 (e não panica).
    let (r, _) = run(&[0x66, 0xF7, 0xF9], 0x0000, 0x8000, 0xFFFF);
    assert_eq!(raise_code(&r), Some(0xC000_0095));
}

#[test]
fn div_r32_normal() {
    // EDX:EAX = 0x1_0000_0000, ECX=0x10000 -> EAX=0x10000, EDX=0.
    let (r, regs) = run(&[0xF7, 0xF1], 0, 1, 0x1_0000);
    assert_eq!(raise_code(&r), None);
    assert_eq!(regs.eax, 0x1_0000);
    assert_eq!(regs.edx, 0);
}

#[test]
fn div_r32_overflow_e_de_nao_trunca() {
    // EDX:EAX = 0xFFFF_FFFF_FFFF_FFFF, ECX=1 -> q > u32.
    let (r, _) = run(&[0xF7, 0xF1], 0xFFFF_FFFF, 0xFFFF_FFFF, 1);
    assert_eq!(raise_code(&r), Some(0xC000_0095));
}

#[test]
fn idiv_r32_normal_e_negativo() {
    // EDX:EAX = -100000, ECX=7 -> EAX=-14285, EDX=-5.
    let (r, regs) = run(&[0xF7, 0xF9], 0xFFFE_7960, 0xFFFF_FFFF, 7);
    assert_eq!(raise_code(&r), None);
    assert_eq!(regs.eax, (-14285i32) as u32);
    assert_eq!(regs.edx, (-5i32) as u32);
}

#[test]
fn idiv_r32_i64_min_menos_um_e_de_nao_panic() {
    // EDX:EAX = i64::MIN, ECX=-1: no Rust é panic de overflow de
    // divisão; no hardware é #DE. Este teste rodando até o fim já
    // prova que não panicou.
    let (r, _) = run(&[0xF7, 0xF9], 0, 0x8000_0000, 0xFFFF_FFFF);
    assert_eq!(raise_code(&r), Some(0xC000_0095));
}

#[test]
fn idiv_r32_quociente_fora_de_i32_e_de() {
    // EDX:EAX = 0x1_0000_0000, ECX=1 -> q=2^32 fora de i32.
    let (r, _) = run(&[0xF7, 0xF9], 0, 1, 1);
    assert_eq!(raise_code(&r), Some(0xC000_0095));
}

#[test]
fn divisor_zero_e_de_com_codigo_de_divisao_por_zero() {
    for bytes in [
        &[0xF6, 0xF1][..],
        &[0xF6, 0xF9][..],
        &[0x66, 0xF7, 0xF1][..],
        &[0x66, 0xF7, 0xF9][..],
        &[0xF7, 0xF1][..],
        &[0xF7, 0xF9][..],
    ] {
        let (r, _) = run(bytes, 100, 0, 0);
        assert_eq!(raise_code(&r), Some(0xC000_0094), "bytes {bytes:02x?}");
    }
}
