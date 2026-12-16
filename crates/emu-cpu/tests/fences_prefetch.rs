//! `SFENCE`/`LFENCE`/`MFENCE` (0F AE /7,/5,/6 mod=3), `PREFETCH`/
//! `PREFETCHW` (0F 0D), `PREFETCHNTA`/`T0`/`T1`/`T2` (0F 18) e `CLFLUSH`
//! (0F AE /7 mod!=3): todos no-ops no modelo de memória do emulador
//! (sem modelo de cache, sem reordenação). Prefetch nunca falha, mesmo
//! com endereço inválido.

use emu_api::cpu::{CpuBackend, Registers};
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

fn snapshot(ctx: &Ctx) -> (u32, u32, u32, u32, u32, u32, u32, u32) {
    (
        ctx.regs.eax,
        ctx.regs.ebx,
        ctx.regs.ecx,
        ctx.regs.edx,
        ctx.regs.esi,
        ctx.regs.edi,
        ctx.regs.ebp,
        ctx.regs.eflags,
    )
}

#[test]
fn fences_sao_noops() {
    let mut ctx = setup();
    ctx.regs.eax = 0x1234_5678;
    ctx.regs.eflags = 0x246;
    let before = snapshot(&ctx);
    // sfence (0F AE F8)
    step(&mut ctx, &[0x0F, 0xAE, 0xF8]);
    assert_eq!(snapshot(&ctx), before);
    // lfence (0F AE E8)
    step(&mut ctx, &[0x0F, 0xAE, 0xE8]);
    assert_eq!(snapshot(&ctx), before);
    // mfence (0F AE F0)
    step(&mut ctx, &[0x0F, 0xAE, 0xF0]);
    assert_eq!(snapshot(&ctx), before);
}

#[test]
fn prefetch_e_clflush_sao_noops() {
    let mut ctx = setup();
    ctx.arena.write_u32(0x2000, 0xDEAD_BEEF).unwrap();
    ctx.regs.eax = 0x1234_5678;
    ctx.regs.eflags = 0x246;
    let before = snapshot(&ctx);
    // prefetch [0x2000] (0F 0D 05 00 20 00 00)
    step(&mut ctx, &[0x0F, 0x0D, 0x05, 0x00, 0x20, 0x00, 0x00]);
    assert_eq!(snapshot(&ctx), before);
    // prefetchw [0x2000] (0F 0D 0D ...)
    step(&mut ctx, &[0x0F, 0x0D, 0x0D, 0x00, 0x20, 0x00, 0x00]);
    assert_eq!(snapshot(&ctx), before);
    // prefetchnta [0x2000] (0F 18 05 ...)
    step(&mut ctx, &[0x0F, 0x18, 0x05, 0x00, 0x20, 0x00, 0x00]);
    assert_eq!(snapshot(&ctx), before);
    // prefetcht0 [0x2000] (0F 18 0D ...)
    step(&mut ctx, &[0x0F, 0x18, 0x0D, 0x00, 0x20, 0x00, 0x00]);
    assert_eq!(snapshot(&ctx), before);
    // prefetcht1 [0x2000] (0F 18 15 ...)
    step(&mut ctx, &[0x0F, 0x18, 0x15, 0x00, 0x20, 0x00, 0x00]);
    assert_eq!(snapshot(&ctx), before);
    // prefetcht2 [0x2000] (0F 18 1D ...)
    step(&mut ctx, &[0x0F, 0x18, 0x1D, 0x00, 0x20, 0x00, 0x00]);
    assert_eq!(snapshot(&ctx), before);
    // clflush [0x2000] (0F AE 3D 00 20 00 00)
    step(&mut ctx, &[0x0F, 0xAE, 0x3D, 0x00, 0x20, 0x00, 0x00]);
    assert_eq!(snapshot(&ctx), before);
    assert_eq!(ctx.arena.read_u32(0x2000).unwrap(), 0xDEAD_BEEF);
}

#[test]
fn prefetch_endereco_invalido_nao_falha() {
    let mut ctx = setup();
    // prefetch [0x7F000000] (fora da arena): dica de cache nunca falha.
    step(&mut ctx, &[0x0F, 0x0D, 0x05, 0x00, 0x00, 0x00, 0x7F]);
    // prefetcht0 [0x7F000000] idem.
    step(&mut ctx, &[0x0F, 0x18, 0x0D, 0x00, 0x00, 0x00, 0x7F]);
    // prefetch com mod=3 (registrador) também é no-op.
    step(&mut ctx, &[0x0F, 0x0D, 0xC0]);
}

#[test]
fn tamanhos_e_formas_invalidas() {
    // sfence/lfence/mfence = 3 bytes.
    assert_eq!(emu_cpu::decode::insn_len(&[0x0F, 0xAE, 0xF8]).unwrap(), 3);
    assert_eq!(emu_cpu::decode::insn_len(&[0x0F, 0xAE, 0xE8]).unwrap(), 3);
    assert_eq!(emu_cpu::decode::insn_len(&[0x0F, 0xAE, 0xF0]).unwrap(), 3);
    // prefetch [disp32] = 7 bytes; com SIB+disp32 = 8 bytes.
    assert_eq!(
        emu_cpu::decode::insn_len(&[0x0F, 0x0D, 0x05, 0x00, 0x20, 0x00, 0x00]).unwrap(),
        7
    );
    assert_eq!(
        emu_cpu::decode::insn_len(&[0x0F, 0x0D, 0x04, 0x85, 0x00, 0x10, 0x00, 0x00]).unwrap(),
        8
    );
    // clflush [disp32] = 7 bytes.
    assert_eq!(
        emu_cpu::decode::insn_len(&[0x0F, 0xAE, 0x3D, 0x00, 0x20, 0x00, 0x00]).unwrap(),
        7
    );
    // 0F AE /0-/3 com mod=3 é #UD; /5,/6 com memória é #UD.
    assert!(emu_cpu::decode::insn_len(&[0x0F, 0xAE, 0xC0]).is_err());
    assert!(emu_cpu::decode::insn_len(&[0x0F, 0xAE, 0x28, 0x00, 0x20, 0x00, 0x00]).is_err());
    assert!(emu_cpu::decode::insn_len(&[0x0F, 0xAE, 0x30, 0x00, 0x20, 0x00, 0x00]).is_err());
}
