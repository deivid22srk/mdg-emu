//! `CMPXCHG`/`XADD`/`CMPXCHG8B` (0F B0/B1/C0/C1/C7).
//!
//! Regras (Intel SDM):
//! - CMPXCHG: compara AL/AX/EAX com o destino; igual → ZF=1 e destino =
//!   fonte; diferente → ZF=0 e acumulador = destino. Flags como CMP.
//! - XADD: TEMP = dst+src; src = dst antigo; dst = TEMP; flags do ADD.
//!   Se dst == src (mesmo registrador), o destino termina com a soma.
//! - CMPXCHG8B: compara EDX:EAX com m64; igual → ZF=1 e m64 = ECX:EBX;
//!   senão ZF=0 e EDX:EAX = m64. Só o ZF é afetado.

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

fn cf(ctx: &Ctx) -> bool {
    ctx.regs.eflags & EFlags::CF.bits() != 0
}

#[test]
fn cmpxchg_igual() {
    let mut ctx = setup();
    ctx.regs.eax = 0x1234;
    ctx.regs.ecx = 0x5678;
    // cmpxchg eax, ecx (0F B1 C8): eax == eax -> ZF=1, eax = ecx.
    step(&mut ctx, &[0x0F, 0xB1, 0xC8]);
    assert!(zf(&ctx));
    assert_eq!(ctx.regs.eax, 0x5678);
}

#[test]
fn cmpxchg_diferente() {
    let mut ctx = setup();
    ctx.regs.eax = 0x1234;
    ctx.regs.edx = 0x9999;
    ctx.regs.ecx = 0x5678;
    // cmpxchg edx, ecx (0F B1 CA): eax != edx -> ZF=0, eax = edx.
    step(&mut ctx, &[0x0F, 0xB1, 0xCA]);
    assert!(!zf(&ctx));
    assert_eq!(ctx.regs.eax, 0x9999);
    assert_eq!(ctx.regs.edx, 0x9999);
}

#[test]
fn cmpxchg_flags_como_cmp() {
    let mut ctx = setup();
    // dst - acc = 0x20 - 0x10 = 0x10: CF=0, ZF=0, SF=0.
    ctx.regs.eax = 0x10;
    ctx.regs.edx = 0x20;
    ctx.regs.ecx = 0;
    step(&mut ctx, &[0x0F, 0xB1, 0xCA]);
    assert!(!cf(&ctx));
    assert!(!zf(&ctx));
    // dst - acc = 0x10 - 0x20: CF=1, SF=1.
    let mut ctx = setup();
    ctx.regs.eax = 0x20;
    ctx.regs.edx = 0x10;
    ctx.regs.ecx = 0;
    step(&mut ctx, &[0x0F, 0xB1, 0xCA]);
    assert!(cf(&ctx));
    assert!(!zf(&ctx));
    let sf = ctx.regs.eflags & EFlags::SF.bits() != 0;
    assert!(sf);
}

#[test]
fn cmpxchg_8_bits() {
    let mut ctx = setup();
    ctx.regs.eax = 0x42;
    ctx.regs.ecx = 0x99;
    // cmpxchg al, cl (0F B0 C8): al == al -> ZF=1, al = cl.
    step(&mut ctx, &[0x0F, 0xB0, 0xC8]);
    assert!(zf(&ctx));
    assert_eq!(ctx.regs.eax, 0x99);
    // cmpxchg dl, cl (0F B0 CA): al=0x99, dl=0x43 -> ZF=0, al = dl.
    let mut ctx = setup();
    ctx.regs.eax = 0x99;
    ctx.regs.edx = 0x43;
    ctx.regs.ecx = 0x77;
    step(&mut ctx, &[0x0F, 0xB0, 0xCA]);
    assert!(!zf(&ctx));
    assert_eq!(ctx.regs.eax, 0x43);
    assert_eq!(ctx.regs.edx, 0x43);
}

#[test]
fn cmpxchg_16_bits() {
    let mut ctx = setup();
    ctx.regs.eax = 0x1234;
    ctx.regs.edx = 0x1234;
    ctx.regs.ecx = 0x5678;
    // cmpxchg dx, cx (66 0F B1 CA): ax == dx -> ZF=1, dx = cx.
    step(&mut ctx, &[0x66, 0x0F, 0xB1, 0xCA]);
    assert!(zf(&ctx));
    assert_eq!(ctx.regs.edx & 0xFFFF, 0x5678);
    assert_eq!(ctx.regs.eax, 0x1234);
}

#[test]
fn cmpxchg_memoria() {
    let mut ctx = setup();
    ctx.arena.write_u32(0x2000, 0x1234_5678).unwrap();
    ctx.regs.eax = 0x1234_5678;
    ctx.regs.ecx = 0xDEAD_BEEF;
    // cmpxchg [0x2000], ecx (0F B1 0D 00 20 00 00)
    step(&mut ctx, &[0x0F, 0xB1, 0x0D, 0x00, 0x20, 0x00, 0x00]);
    assert!(zf(&ctx));
    assert_eq!(ctx.arena.read_u32(0x2000).unwrap(), 0xDEAD_BEEF);
    // Diferente: eax recebe o valor da memória.
    let mut ctx = setup();
    ctx.arena.write_u32(0x2000, 0x1234_5678).unwrap();
    ctx.regs.eax = 0x1111_1111;
    ctx.regs.ecx = 0xDEAD_BEEF;
    step(&mut ctx, &[0x0F, 0xB1, 0x0D, 0x00, 0x20, 0x00, 0x00]);
    assert!(!zf(&ctx));
    assert_eq!(ctx.regs.eax, 0x1234_5678);
    assert_eq!(ctx.arena.read_u32(0x2000).unwrap(), 0x1234_5678);
}

#[test]
fn xadd_reg() {
    let mut ctx = setup();
    ctx.regs.eax = 5;
    ctx.regs.ecx = 3;
    // xadd eax, ecx (0F C1 C8): eax=8, ecx=5.
    step(&mut ctx, &[0x0F, 0xC1, 0xC8]);
    assert_eq!(ctx.regs.eax, 8);
    assert_eq!(ctx.regs.ecx, 5);
    assert!(!zf(&ctx));
    assert!(!cf(&ctx));
}

#[test]
fn xadd_mesmo_registrador() {
    let mut ctx = setup();
    ctx.regs.eax = 5;
    // xadd eax, eax (0F C1 C0): o destino termina com a soma (10).
    step(&mut ctx, &[0x0F, 0xC1, 0xC0]);
    assert_eq!(ctx.regs.eax, 10);
}

#[test]
fn xadd_8_bits_e_memoria() {
    let mut ctx = setup();
    ctx.regs.eax = 0x10;
    ctx.regs.ecx = 0x05;
    // xadd al, cl (0F C0 C8): al=0x15, cl=0x10.
    step(&mut ctx, &[0x0F, 0xC0, 0xC8]);
    assert_eq!(ctx.regs.eax, 0x15);
    assert_eq!(ctx.regs.ecx, 0x10);
    let mut ctx = setup();
    ctx.arena.write_u32(0x2000, 10).unwrap();
    ctx.regs.ecx = 5;
    // xadd [0x2000], ecx (0F C1 0D 00 20 00 00)
    step(&mut ctx, &[0x0F, 0xC1, 0x0D, 0x00, 0x20, 0x00, 0x00]);
    assert_eq!(ctx.arena.read_u32(0x2000).unwrap(), 15);
    assert_eq!(ctx.regs.ecx, 10);
}

#[test]
fn cmpxchg8b_igual() {
    let mut ctx = setup();
    ctx.arena.write_u32(0x2000, 0x3333_4444).unwrap();
    ctx.arena.write_u32(0x2004, 0x1111_2222).unwrap();
    ctx.regs.eax = 0x3333_4444;
    ctx.regs.edx = 0x1111_2222;
    ctx.regs.ebx = 0xAAAA_AAAA;
    ctx.regs.ecx = 0xBBBB_BBBB;
    // cmpxchg8b [0x2000] (0F C7 0D 00 20 00 00)
    step(&mut ctx, &[0x0F, 0xC7, 0x0D, 0x00, 0x20, 0x00, 0x00]);
    assert!(zf(&ctx));
    assert_eq!(ctx.arena.read_u32(0x2000).unwrap(), 0xAAAA_AAAA);
    assert_eq!(ctx.arena.read_u32(0x2004).unwrap(), 0xBBBB_BBBB);
}

#[test]
fn cmpxchg8b_diferente() {
    let mut ctx = setup();
    ctx.arena.write_u32(0x2000, 0x3333_4444).unwrap();
    ctx.arena.write_u32(0x2004, 0x1111_2222).unwrap();
    ctx.regs.eax = 0;
    ctx.regs.edx = 0;
    ctx.regs.ebx = 0xAAAA_AAAA;
    ctx.regs.ecx = 0xBBBB_BBBB;
    step(&mut ctx, &[0x0F, 0xC7, 0x0D, 0x00, 0x20, 0x00, 0x00]);
    assert!(!zf(&ctx));
    assert_eq!(ctx.regs.eax, 0x3333_4444);
    assert_eq!(ctx.regs.edx, 0x1111_2222);
    assert_eq!(ctx.arena.read_u32(0x2000).unwrap(), 0x3333_4444);
    assert_eq!(ctx.arena.read_u32(0x2004).unwrap(), 0x1111_2222);
}

#[test]
fn cmpxchg8b_forma_invalida_e_ud() {
    // 0F C7 /1 com mod=3 (registrador) é #UD.
    assert!(emu_cpu::decode::insn_len(&[0x0F, 0xC7, 0xC8]).is_err());
    // 0F C7 /0 também é #UD.
    assert!(emu_cpu::decode::insn_len(&[0x0F, 0xC7, 0x05, 0x00, 0x20, 0x00, 0x00]).is_err());
    // 0F C7 /1 com memória é válido (7 bytes).
    assert_eq!(
        emu_cpu::decode::insn_len(&[0x0F, 0xC7, 0x0D, 0x00, 0x20, 0x00, 0x00]).unwrap(),
        7
    );
}
