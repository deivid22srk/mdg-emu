//! `BSWAP` (0F C8–CF): troca de endian (sempre 32 bits; o prefixo 66 é
//! ignorado). Não afeta flags.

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

#[test]
fn bswap_todos_registradores() {
    let mut ctx = setup();
    ctx.regs.eax = 0x1234_5678;
    ctx.regs.ecx = 0xAABB_CCDD;
    ctx.regs.edx = 0x0000_0001;
    ctx.regs.ebx = 0xFFFF_FFFF;
    ctx.regs.esi = 0x0102_0304;
    ctx.regs.edi = 0x8000_0000;
    // bswap eax (0F C8)
    step(&mut ctx, &[0x0F, 0xC8]);
    assert_eq!(ctx.regs.eax, 0x7856_3412);
    // bswap ecx (0F C9)
    step(&mut ctx, &[0x0F, 0xC9]);
    assert_eq!(ctx.regs.ecx, 0xDDCC_BBAA);
    // bswap edx (0F CA)
    step(&mut ctx, &[0x0F, 0xCA]);
    assert_eq!(ctx.regs.edx, 0x0100_0000);
    // bswap ebx (0F CB)
    step(&mut ctx, &[0x0F, 0xCB]);
    assert_eq!(ctx.regs.ebx, 0xFFFF_FFFF);
    // bswap esi (0F CE)
    step(&mut ctx, &[0x0F, 0xCE]);
    assert_eq!(ctx.regs.esi, 0x0403_0201);
    // bswap edi (0F CF)
    step(&mut ctx, &[0x0F, 0xCF]);
    assert_eq!(ctx.regs.edi, 0x0000_0080);
}

#[test]
fn bswap_nao_afeta_flags_e_ignora_66() {
    let mut ctx = setup();
    ctx.regs.eax = 0x1234_5678;
    ctx.regs.eflags = EFlags::CF.bits() | EFlags::ZF.bits() | EFlags::OF.bits();
    // bswap eax com prefixo 66: continua 32 bits.
    step(&mut ctx, &[0x66, 0x0F, 0xC8]);
    assert_eq!(ctx.regs.eax, 0x7856_3412);
    assert_eq!(
        ctx.regs.eflags,
        EFlags::CF.bits() | EFlags::ZF.bits() | EFlags::OF.bits()
    );
}
