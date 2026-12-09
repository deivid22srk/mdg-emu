//! `BSF`/`BSR` (0F BC/BD): bit scan.
//!
//! Regras (Intel SDM): fonte 0 → ZF=1 e destino indefinido (aqui deixado
//! intacto, documentado); senão ZF=0 e destino = índice do bit menos
//! (BSF) ou mais (BSR) significativo.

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

fn zf(ctx: &Ctx) -> bool {
    ctx.regs.eflags & EFlags::ZF.bits() != 0
}

#[test]
fn bsf_normal() {
    let mut ctx = setup();
    // bsf eax, ecx (0F BC C1)
    ctx.regs.ecx = 0x1000;
    step(&mut ctx, &[0x0F, 0xBC, 0xC1]);
    assert_eq!(ctx.regs.eax, 12);
    assert!(!zf(&ctx));
    ctx.regs.ecx = 1;
    step(&mut ctx, &[0x0F, 0xBC, 0xC1]);
    assert_eq!(ctx.regs.eax, 0);
    ctx.regs.ecx = 0x8000_0000;
    step(&mut ctx, &[0x0F, 0xBC, 0xC1]);
    assert_eq!(ctx.regs.eax, 31);
    ctx.regs.ecx = 0x0000_8001;
    step(&mut ctx, &[0x0F, 0xBC, 0xC1]);
    assert_eq!(ctx.regs.eax, 0);
}

#[test]
fn bsr_normal() {
    let mut ctx = setup();
    // bsr eax, ecx (0F BD C1)
    ctx.regs.ecx = 0x1000;
    step(&mut ctx, &[0x0F, 0xBD, 0xC1]);
    assert_eq!(ctx.regs.eax, 12);
    assert!(!zf(&ctx));
    ctx.regs.ecx = 0x8000_0001;
    step(&mut ctx, &[0x0F, 0xBD, 0xC1]);
    assert_eq!(ctx.regs.eax, 31);
    ctx.regs.ecx = 1;
    step(&mut ctx, &[0x0F, 0xBD, 0xC1]);
    assert_eq!(ctx.regs.eax, 0);
    ctx.regs.ecx = 0x0000_8001;
    step(&mut ctx, &[0x0F, 0xBD, 0xC1]);
    assert_eq!(ctx.regs.eax, 15);
}

#[test]
fn bit_scan_fonte_zero() {
    let mut ctx = setup();
    ctx.regs.eax = 0xDEAD_BEEF;
    ctx.regs.ecx = 0;
    // bsf eax, ecx: ZF=1, destino inalterado.
    step(&mut ctx, &[0x0F, 0xBC, 0xC1]);
    assert!(zf(&ctx));
    assert_eq!(ctx.regs.eax, 0xDEAD_BEEF);
    // bsr eax, ecx: idem.
    step(&mut ctx, &[0x0F, 0xBD, 0xC1]);
    assert!(zf(&ctx));
    assert_eq!(ctx.regs.eax, 0xDEAD_BEEF);
}

#[test]
fn bit_scan_16_bits() {
    let mut ctx = setup();
    // bsf ax, cx (66 0F BC C1)
    ctx.regs.ecx = 0x0100;
    step(&mut ctx, &[0x66, 0x0F, 0xBC, 0xC1]);
    assert_eq!(ctx.regs.eax & 0xFFFF, 8);
    assert!(!zf(&ctx));
    // bsr ax, cx (66 0F BD C1)
    ctx.regs.ecx = 0x8001;
    step(&mut ctx, &[0x66, 0x0F, 0xBD, 0xC1]);
    assert_eq!(ctx.regs.eax & 0xFFFF, 15);
    // cx=0 -> ZF=1.
    ctx.regs.ecx = 0;
    step(&mut ctx, &[0x66, 0x0F, 0xBC, 0xC1]);
    assert!(zf(&ctx));
}

#[test]
fn bsf_memoria() {
    let mut ctx = setup();
    ctx.arena.write_u32(0x2000, 0x0000_1000).unwrap();
    // bsf eax, [0x2000] (0F BC 05 00 20 00 00)
    step(&mut ctx, &[0x0F, 0xBC, 0x05, 0x00, 0x20, 0x00, 0x00]);
    assert_eq!(ctx.regs.eax, 12);
    assert!(!zf(&ctx));
}
