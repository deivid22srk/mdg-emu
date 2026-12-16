//! `BT`/`BTS`/`BTR`/`BTC` (0F A3/AB/B3/BB + 0F BA /4–/7).
//!
//! Regras (Intel SDM): só o CF é afetado (valor do bit antigo). Com
//! registrador, o índice é mascarado em (largura-1). Com memória, o
//! índice (com sinal) seleciona o byte: addr + (índice div 8, divisão
//! aritmética), bit = índice mod 8.

use emu_api::cpu::{CpuBackend, EFlags, Registers};
use emu_api::memory::GuestMemory;

struct Ctx {
    arena: emu_mem::GuestArena,
    regs: Registers,
    it: emu_cpu::Interpreter,
}

fn setup() -> Ctx {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    Ctx {
        arena,
        regs: Registers {
            eip: 0x1000,
            ..Registers::default()
        },
        it: emu_cpu::Interpreter::new(),
    }
}

fn step(ctx: &mut Ctx, bytes: &[u8]) {
    ctx.arena.write(0x1000, bytes).unwrap();
    ctx.regs.eip = 0x1000;
    ctx.it.step(&mut ctx.regs, &mut ctx.arena).unwrap();
}

fn cf(ctx: &Ctx) -> bool {
    ctx.regs.eflags & EFlags::CF.bits() != 0
}

#[test]
fn bt_reg() {
    let mut ctx = setup();
    ctx.regs.eax = 0b1010;
    ctx.regs.ecx = 1;
    // bt eax, ecx (0F A3 C8)
    step(&mut ctx, &[0x0F, 0xA3, 0xC8]);
    assert!(cf(&ctx));
    assert_eq!(ctx.regs.eax, 0b1010);
    ctx.regs.ecx = 0;
    step(&mut ctx, &[0x0F, 0xA3, 0xC8]);
    assert!(!cf(&ctx));
    ctx.regs.ecx = 3;
    step(&mut ctx, &[0x0F, 0xA3, 0xC8]);
    assert!(cf(&ctx));
    // Índice mascarado em 31: ecx=32 -> bit 0 = 0.
    ctx.regs.ecx = 32;
    step(&mut ctx, &[0x0F, 0xA3, 0xC8]);
    assert!(!cf(&ctx));
}

#[test]
fn bts_btr_btc_reg() {
    let mut ctx = setup();
    // bts eax, ecx (0F AB C8): eax=0, ecx=5 -> eax=0x20, CF=0.
    ctx.regs.eax = 0;
    ctx.regs.ecx = 5;
    step(&mut ctx, &[0x0F, 0xAB, 0xC8]);
    assert_eq!(ctx.regs.eax, 0x20);
    assert!(!cf(&ctx));
    // Repetido: bit já setado -> CF=1, valor inalterado.
    step(&mut ctx, &[0x0F, 0xAB, 0xC8]);
    assert_eq!(ctx.regs.eax, 0x20);
    assert!(cf(&ctx));
    // btr eax, ecx (0F B3 C8): limpa o bit, CF=1.
    step(&mut ctx, &[0x0F, 0xB3, 0xC8]);
    assert_eq!(ctx.regs.eax, 0);
    assert!(cf(&ctx));
    // btr de novo: CF=0.
    step(&mut ctx, &[0x0F, 0xB3, 0xC8]);
    assert!(!cf(&ctx));
    // btc eax, ecx (0F BB C8): inverte 0 -> 1, CF=0.
    step(&mut ctx, &[0x0F, 0xBB, 0xC8]);
    assert_eq!(ctx.regs.eax, 0x20);
    assert!(!cf(&ctx));
    // btc de novo: 1 -> 0, CF=1.
    step(&mut ctx, &[0x0F, 0xBB, 0xC8]);
    assert_eq!(ctx.regs.eax, 0);
    assert!(cf(&ctx));
}

#[test]
fn bit_test_imm8() {
    let mut ctx = setup();
    ctx.regs.eax = 0b1000;
    // bt eax, 3 (0F BA E0 03)
    step(&mut ctx, &[0x0F, 0xBA, 0xE0, 0x03]);
    assert!(cf(&ctx));
    // bts eax, 2 (0F BA E8 02)
    ctx.regs.eax = 0;
    step(&mut ctx, &[0x0F, 0xBA, 0xE8, 0x02]);
    assert_eq!(ctx.regs.eax, 0x4);
    assert!(!cf(&ctx));
    // btr eax, 2 (0F BA F0 02)
    step(&mut ctx, &[0x0F, 0xBA, 0xF0, 0x02]);
    assert_eq!(ctx.regs.eax, 0);
    assert!(cf(&ctx));
    // btc eax, 0 (0F BA F8 00)
    step(&mut ctx, &[0x0F, 0xBA, 0xF8, 0x00]);
    assert_eq!(ctx.regs.eax, 0x1);
    assert!(!cf(&ctx));
}

#[test]
fn bit_test_memoria() {
    let mut ctx = setup();
    ctx.arena.write_u8(0x2000, 0x81).unwrap();
    ctx.arena.write_u8(0x2001, 0x00).unwrap();
    ctx.arena.write_u8(0x1FFF, 0xFF).unwrap();
    // bt [0x2000], ecx (0F A3 0D 00 20 00 00), ecx=0 -> bit 0 de 0x81 = 1.
    ctx.regs.ecx = 0;
    step(&mut ctx, &[0x0F, 0xA3, 0x0D, 0x00, 0x20, 0x00, 0x00]);
    assert!(cf(&ctx));
    // ecx=7 -> bit 7 de 0x81 = 1.
    ctx.regs.ecx = 7;
    step(&mut ctx, &[0x0F, 0xA3, 0x0D, 0x00, 0x20, 0x00, 0x00]);
    assert!(cf(&ctx));
    // ecx=8 -> byte 0x2001 (0x00), bit 0 = 0.
    ctx.regs.ecx = 8;
    step(&mut ctx, &[0x0F, 0xA3, 0x0D, 0x00, 0x20, 0x00, 0x00]);
    assert!(!cf(&ctx));
    // ecx=-1 -> byte 0x1FFF (0xFF), bit 7 = 1.
    ctx.regs.ecx = 0xFFFF_FFFF;
    step(&mut ctx, &[0x0F, 0xA3, 0x0D, 0x00, 0x20, 0x00, 0x00]);
    assert!(cf(&ctx));
    // bts [0x2000], ecx (0F AB 0D ...), ecx=8 -> seta bit 0 de 0x2001.
    ctx.regs.ecx = 8;
    step(&mut ctx, &[0x0F, 0xAB, 0x0D, 0x00, 0x20, 0x00, 0x00]);
    assert!(!cf(&ctx));
    assert_eq!(ctx.arena.read_u8(0x2001).unwrap(), 0x01);
    // btr [0x2000], ecx=0 -> limpa bit 0 de 0x2000 (0x81 -> 0x80).
    ctx.regs.ecx = 0;
    step(&mut ctx, &[0x0F, 0xB3, 0x0D, 0x00, 0x20, 0x00, 0x00]);
    assert!(cf(&ctx));
    assert_eq!(ctx.arena.read_u8(0x2000).unwrap(), 0x80);
}

#[test]
fn bit_test_outras_flags_intactas() {
    let mut ctx = setup();
    ctx.regs.eax = 0b1010;
    ctx.regs.ecx = 1;
    ctx.regs.eflags = EFlags::OF.bits()
        | EFlags::SF.bits()
        | EFlags::ZF.bits()
        | EFlags::AF.bits()
        | EFlags::PF.bits();
    // bt eax, ecx: só o CF muda.
    step(&mut ctx, &[0x0F, 0xA3, 0xC8]);
    assert_eq!(
        ctx.regs.eflags,
        EFlags::OF.bits()
            | EFlags::SF.bits()
            | EFlags::ZF.bits()
            | EFlags::AF.bits()
            | EFlags::PF.bits()
            | EFlags::CF.bits()
    );
}

#[test]
fn bit_test_16_bits() {
    let mut ctx = setup();
    ctx.regs.eax = 0x0000_8000;
    ctx.regs.ecx = 15;
    // bt ax, cx (66 0F A3 C8)
    step(&mut ctx, &[0x66, 0x0F, 0xA3, 0xC8]);
    assert!(cf(&ctx));
    // cx=16 -> mascarado para 0 -> bit 0 de 0x8000 = 0.
    ctx.regs.ecx = 16;
    step(&mut ctx, &[0x66, 0x0F, 0xA3, 0xC8]);
    assert!(!cf(&ctx));
}

#[test]
fn bit_test_imm8_forma_invalida_e_ud() {
    // 0F BA /0 (reg=0) é #UD: o decoder rejeita.
    assert!(emu_cpu::decode::insn_len(&[0x0F, 0xBA, 0xC0, 0x00]).is_err());
    assert!(emu_cpu::decode::insn_len(&[0x0F, 0xBA, 0xD8, 0x00]).is_err());
    // 0F BA /4 é válido (3 bytes).
    assert_eq!(
        emu_cpu::decode::insn_len(&[0x0F, 0xBA, 0xE0, 0x03]).unwrap(),
        4
    );
}
