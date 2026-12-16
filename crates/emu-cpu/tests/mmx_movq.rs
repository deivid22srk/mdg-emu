//! `movq` MMX (64 bits) vs `movdqa` SSE2 (128 bits).
//!
//! `0F 6F`/`0F 7F` **sem** o prefixo `66` são `movq` MMX (64 bits);
//! com `66` são `movdqa` (128 bits). O decodificador tratava os dois
//! casos como 128 bits: o `memset` MMX do SND do Batman: Vengeance
//! (`movq %mm0,(%edi)` / `movq %mm0,0x8(%edi)`) escrevia 16 bytes por
//! vez em vez de 8, corrompia o `ebp` salvo no frame do init e o `ret`
//! do init pulava para 0 (o jogo travava no logo com `eip=0x00000000`).

use emu_api::cpu::{CpuBackend, Registers};
use emu_api::memory::GuestMemory;

fn setup(code: &[u8]) -> (emu_mem::GuestArena, emu_cpu::Interpreter, Registers) {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    for base in [0x1000u32, 0x2000, 0x3000] {
        arena
            .map_region(
                base,
                0x1000,
                emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
            )
            .unwrap();
    }
    arena.write(0x1000, code).unwrap();
    let it = emu_cpu::Interpreter::new();
    let regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    (arena, it, regs)
}

fn step_n(
    arena: &mut emu_mem::GuestArena,
    it: &mut emu_cpu::Interpreter,
    regs: &mut Registers,
    n: usize,
) {
    for _ in 0..n {
        it.step(regs, arena).unwrap();
    }
}

fn read_u64(arena: &emu_mem::GuestArena, addr: u32) -> u64 {
    let lo = arena.read_u32(addr).unwrap() as u64;
    let hi = arena.read_u32(addr + 4).unwrap() as u64;
    lo | (hi << 32)
}

#[test]
fn movq_mmx_store_escreve_8_bytes() {
    // movq mm0,[0x2000] ; movq [0x3000],mm0
    let code = [
        0x0f, 0x6f, 0x05, 0x00, 0x20, 0x00, 0x00, // movq mm0,[0x2000]
        0x0f, 0x7f, 0x05, 0x00, 0x30, 0x00, 0x00, // movq [0x3000],mm0
    ];
    let (mut arena, mut it, mut regs) = setup(&code);
    // Valor de 64 bits na origem e sentinela logo após o destino.
    arena
        .write(0x2000, &0x1122_3344_5566_7788u64.to_le_bytes())
        .unwrap();
    arena.write(0x3000, &0u64.to_le_bytes()).unwrap();
    arena
        .write(0x3008, &0xAABB_CCDD_EEFF_0011u64.to_le_bytes())
        .unwrap();
    step_n(&mut arena, &mut it, &mut regs, 2);
    assert_eq!(
        regs.mm[0], 0x1122_3344_5566_7788,
        "mm0 deve ter o valor de 64 bits"
    );
    assert_eq!(
        read_u64(&arena, 0x3000),
        0x1122_3344_5566_7788,
        "store deve copiar 8 bytes"
    );
    assert_eq!(
        read_u64(&arena, 0x3008),
        0xAABB_CCDD_EEFF_0011,
        "o store de 64 bits NÃO pode tocar os 8 bytes seguintes (era o bug: escrevia 16)"
    );
}

#[test]
fn movq_mmx_reg_reg_copia_64_bits() {
    // movq mm0,[0x2000] ; movq mm1,mm0
    let code = [
        0x0f, 0x6f, 0x05, 0x00, 0x20, 0x00, 0x00, // movq mm0,[0x2000]
        0x0f, 0x6f, 0xc8, // movq mm1,mm0 (mod=11, reg=001, rm=000)
    ];
    let (mut arena, mut it, mut regs) = setup(&code);
    arena
        .write(0x2000, &0xDEAD_BEEF_CAFE_F00Du64.to_le_bytes())
        .unwrap();
    step_n(&mut arena, &mut it, &mut regs, 2);
    assert_eq!(regs.mm[0], 0xDEAD_BEEF_CAFE_F00D);
    assert_eq!(
        regs.mm[1], 0xDEAD_BEEF_CAFE_F00D,
        "mm1 deve copiar mm0 (64 bits)"
    );
}

#[test]
fn movdqa_com_prefixo_66_ainda_e_128_bits() {
    // movdqa xmm0,[0x2000] ; movdqa [0x3000],xmm0
    let code = [
        0x66, 0x0f, 0x6f, 0x05, 0x00, 0x20, 0x00, 0x00, // movdqa xmm0,[0x2000]
        0x66, 0x0f, 0x7f, 0x05, 0x00, 0x30, 0x00, 0x00, // movdqa [0x3000],xmm0
    ];
    let (mut arena, mut it, mut regs) = setup(&code);
    for i in 0..4u32 {
        arena
            .write_u32(0x2000 + i * 4, 0x1111_1111 * (i + 1))
            .unwrap();
    }
    arena.write(0x3000, &[0u8; 16]).unwrap();
    step_n(&mut arena, &mut it, &mut regs, 2);
    assert_eq!(
        regs.xmm[0],
        [0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444]
    );
    for i in 0..4u32 {
        assert_eq!(
            arena.read_u32(0x3000 + i * 4).unwrap(),
            0x1111_1111 * (i + 1),
            "movdqa deve copiar 16 bytes"
        );
    }
}
