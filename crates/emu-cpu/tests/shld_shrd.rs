//! `SHLD`/`SHRD` (0F A4/A5/AC/AD): shifts duplos com CF/OF/SF/ZF/PF.
//!
//! Regras (Intel SDM): contagem mascarada em 5 bits; contagem 0 não muda
//! nada (nem flags); CF = último bit deslocado para fora; OF = MSB do
//! resultado XOR MSB do destino original (definido só para n == 1; aqui
//! usamos a mesma fórmula para n > 1); contagem > largura (só possível
//! em 16 bits) deixa destino e flags intactos (indefinido no manual).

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

fn flags(ctx: &Ctx) -> (bool, bool, bool, bool, bool, bool) {
    let f = ctx.regs.eflags;
    (
        f & EFlags::CF.bits() != 0,
        f & EFlags::OF.bits() != 0,
        f & EFlags::SF.bits() != 0,
        f & EFlags::ZF.bits() != 0,
        f & EFlags::PF.bits() != 0,
        f & EFlags::AF.bits() != 0,
    )
}

#[test]
fn shld_imm() {
    let mut ctx = setup();
    ctx.regs.eax = 0x1234_5678;
    ctx.regs.ecx = 0xABCD_EF01;
    // shld eax, ecx, 4 (0F A4 C8 04)
    step(&mut ctx, &[0x0F, 0xA4, 0xC8, 0x04]);
    assert_eq!(ctx.regs.eax, 0x2345_678A);
    // CF = bit 28 de eax = 1; OF = MSB(res)=0 XOR MSB(eax)=0 = 0;
    // SF=0, ZF=0, PF: 0x8A tem 3 bits -> ímpar -> PF=0.
    assert_eq!(flags(&ctx), (true, false, false, false, false, false));
}

#[test]
fn shrd_imm() {
    let mut ctx = setup();
    ctx.regs.eax = 0x1234_5678;
    ctx.regs.ecx = 0xABCD_EF01;
    // shrd eax, ecx, 4 (0F AC C8 04)
    step(&mut ctx, &[0x0F, 0xAC, 0xC8, 0x04]);
    assert_eq!(ctx.regs.eax, 0x1123_4567);
    // CF = bit 3 de eax = 1; OF = MSB(res)=0 XOR MSB(eax)=0 = 0.
    assert_eq!(flags(&ctx), (true, false, false, false, false, false));
}

#[test]
fn shld_shrd_cl() {
    let mut ctx = setup();
    ctx.regs.eax = 0x1234_5678;
    ctx.regs.ecx = 0xABCD_EF04; // CL = 4
    // shld eax, ecx, cl (0F A5 C8)
    step(&mut ctx, &[0x0F, 0xA5, 0xC8]);
    assert_eq!(ctx.regs.eax, 0x2345_678A);
    let mut ctx = setup();
    ctx.regs.eax = 0x1234_5678;
    ctx.regs.ecx = 0xABCD_EF04;
    // shrd eax, ecx, cl (0F AD C8): (0x12345678>>4)|(0xABCDEF04<<28).
    step(&mut ctx, &[0x0F, 0xAD, 0xC8]);
    assert_eq!(ctx.regs.eax, 0x4123_4567);
}

#[test]
fn shld_count_zero_nao_muda_nada() {
    let mut ctx = setup();
    ctx.regs.eax = 0x1234_5678;
    ctx.regs.ecx = 0xABCD_EF01;
    ctx.regs.eflags = EFlags::CF.bits() | EFlags::OF.bits() | EFlags::AF.bits();
    // shld eax, ecx, 0
    step(&mut ctx, &[0x0F, 0xA4, 0xC8, 0x00]);
    assert_eq!(ctx.regs.eax, 0x1234_5678);
    assert_eq!(
        ctx.regs.eflags,
        EFlags::CF.bits() | EFlags::OF.bits() | EFlags::AF.bits()
    );
    // shrd eax, ecx, 0
    step(&mut ctx, &[0x0F, 0xAC, 0xC8, 0x00]);
    assert_eq!(ctx.regs.eax, 0x1234_5678);
    assert_eq!(
        ctx.regs.eflags,
        EFlags::CF.bits() | EFlags::OF.bits() | EFlags::AF.bits()
    );
}

#[test]
fn shld_count_32_mascarado_para_zero() {
    let mut ctx = setup();
    ctx.regs.eax = 0x1234_5678;
    ctx.regs.ecx = 0xABCD_EF01;
    // shld eax, ecx, 32 -> 32 & 31 = 0
    step(&mut ctx, &[0x0F, 0xA4, 0xC8, 0x20]);
    assert_eq!(ctx.regs.eax, 0x1234_5678);
}

#[test]
fn shld_shrd_16_bits() {
    let mut ctx = setup();
    ctx.regs.eax = 0xFFFF_1234;
    ctx.regs.ecx = 0x0000_ABCD;
    // shld ax, cx, 4 (66 0F A4 C8 04)
    step(&mut ctx, &[0x66, 0x0F, 0xA4, 0xC8, 0x04]);
    assert_eq!(ctx.regs.eax, 0xFFFF_234A);
    // CF = bit 12 de ax = 1.
    assert_eq!(flags(&ctx).0, true);
    let mut ctx = setup();
    ctx.regs.eax = 0xFFFF_1234;
    ctx.regs.ecx = 0x0000_ABCD;
    // shrd ax, cx, 4 (66 0F AC C8 04)
    step(&mut ctx, &[0x66, 0x0F, 0xAC, 0xC8, 0x04]);
    assert_eq!(ctx.regs.eax, 0xFFFF_D123);
    // CF = bit 3 de ax = 0.
    assert_eq!(flags(&ctx).0, false);
}

#[test]
fn shld_16_bits_count_maior_que_largura() {
    let mut ctx = setup();
    ctx.regs.eax = 0xFFFF_1234;
    ctx.regs.ecx = 0x0000_ABCD;
    ctx.regs.eflags = EFlags::CF.bits();
    // shld ax, cx, 20 (66 0F A4 C8 14): 20 > 16 -> indefinido; nada muda.
    step(&mut ctx, &[0x66, 0x0F, 0xA4, 0xC8, 0x14]);
    assert_eq!(ctx.regs.eax, 0xFFFF_1234);
    assert_eq!(ctx.regs.eflags, EFlags::CF.bits());
}

#[test]
fn shld_memoria() {
    let mut ctx = setup();
    ctx.arena.write_u32(0x2000, 0x1234_5678).unwrap();
    ctx.regs.ecx = 0xABCD_EF01;
    // shld dword [0x2000], ecx, 4 (0F A4 0D 00 20 00 00 04)
    step(
        &mut ctx,
        &[0x0F, 0xA4, 0x0D, 0x00, 0x20, 0x00, 0x00, 0x04],
    );
    assert_eq!(ctx.arena.read_u32(0x2000).unwrap(), 0x2345_678A);
    assert_eq!(flags(&ctx).0, true);
}
