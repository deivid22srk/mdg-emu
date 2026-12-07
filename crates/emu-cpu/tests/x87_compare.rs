//! `fcom`/`fcomp` com **memória**: a comparação é `cmp(ST0, mem)` — o `ST(0)`
//! é o primeiro termo. O código anterior computava `cmp(mem, ST0)`, invertendo
//! C0/C3, o que fazia o laço temporal do Madagascar (`0x57402d`) girar para
//! sempre.

use emu_api::cpu::{CpuBackend, Registers};
use emu_api::memory::GuestMemory;

/// Roda `fcomps dword [0x2000]` e devolve os bits C0/C2/C3 do status word.
fn cc(st0: f32, memval: f32) -> (bool, bool, bool) {
    // `fcomps dword [0x2000]` = D8 1D 00 20 00 00
    let bytes = [0xD8u8, 0x1D, 0x00, 0x20, 0x00, 0x00];
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena.write(0x1000, &bytes).unwrap();
    arena.write(0x2000, &memval.to_le_bytes()).unwrap();

    let mut it = emu_cpu::Interpreter::new();
    it.fpu.push(st0 as f64);
    let mut regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    it.step(&mut regs, &mut arena).unwrap();
    let s = it.fpu.status;
    (
        s & emu_cpu::x87::C0 != 0,
        s & emu_cpu::x87::C2 != 0,
        s & emu_cpu::x87::C3 != 0,
    )
}

#[test]
fn fcomps_m32_compara_st0_com_memoria() {
    // st0=3, mem=0: cmp(3, 0) => Greater => C0=0, C3=0.
    assert_eq!(cc(3.0, 0.0), (false, false, false), "st0>mem");
    // st0=3, mem=5: cmp(3, 5) => Less => C0=1, C3=0.
    assert_eq!(cc(3.0, 5.0), (true, false, false), "st0<mem");
    // st0=3, mem=3: Equal => C3=1, C0=0.
    assert_eq!(cc(3.0, 3.0), (false, false, true), "st0==mem");
}

/// `fucompp` (`DA E9`) compara `st(0)` com `st(1)` e dá **dois pops**.
/// O decodificador anterior mapeava `DA` para a tabela de constantes do
/// `D9`, então `fucompp` empilhava `fldlg2` em vez de comparar — o status
/// word ficava obsoleto e o idioma `fucompp; fnstsw; test $0x44,%ah; jnp`
/// do laço temporal do Madagascar (`0x424c40`, 350 ocorrências) nunca saía.
#[test]
fn da_e9_fucompp_compara_e_da_dois_pops() {
    let bytes = [0xDAu8, 0xE9]; // fucompp
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena.write(0x1000, &bytes).unwrap();

    // st0 == st1 => Equal => C3=1, C0=0, C2=0.
    let mut it = emu_cpu::Interpreter::new();
    it.fpu.push(0.0);
    it.fpu.push(0.0);
    let mut regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    it.step(&mut regs, &mut arena).unwrap();
    let s = it.fpu.status;
    assert!(
        s & emu_cpu::x87::C3 != 0,
        "fucompp 0.0 vs 0.0 deve dar Equal (C3=1), status={s:#06x}"
    );
    assert_eq!(s & emu_cpu::x87::C0, 0, "C0 deve ser 0 no Equal");
    assert_eq!(s & emu_cpu::x87::C2, 0, "C2 deve ser 0 no Equal");
    assert!(it.fpu.is_empty(0), "fucompp deve dar pop em st(0)");
    assert!(it.fpu.is_empty(1), "fucompp deve dar pop em st(1)");

    // st0 > st1 => Greater => C0=C2=C3=0.
    let mut it = emu_cpu::Interpreter::new();
    it.fpu.push(0.0);
    it.fpu.push(1.0);
    let mut regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    it.step(&mut regs, &mut arena).unwrap();
    let s = it.fpu.status;
    assert_eq!(
        s & (emu_cpu::x87::C0 | emu_cpu::x87::C2 | emu_cpu::x87::C3),
        0,
        "fucompp 1.0 vs 0.0 deve dar Greater, status={s:#06x}"
    );
}

/// `D9 E8-EE`: `fld1`, `fldl2t`, `fldl2e`, `fldpi`, `fldlg2`, `fldln2`,
/// `fldz` empilham a constante. O decodificador anterior tratava `fld1`
/// como `Nop` (e `fldlg2`/`fldln2` como `Sqrt`).
#[test]
fn d9_constantes_empilham_valor_correto() {
    let cases: &[(u8, f64)] = &[
        (0xE8, 1.0),                            // fld1
        (0xE9, std::f64::consts::LOG2_10),      // fldl2t
        (0xEA, std::f64::consts::LOG2_E),       // fldl2e
        (0xEB, std::f64::consts::PI),           // fldpi
        (0xEC, std::f64::consts::LOG10_2),      // fldlg2
        (0xED, std::f64::consts::LN_2),         // fldln2
        (0xEE, 0.0),                            // fldz
    ];
    for (modrm, want) in cases {
        let bytes = [0xD9u8, *modrm];
        let mut arena = emu_mem::GuestArena::reserve().unwrap();
        arena
            .map_region(
                0x1000,
                0x1000,
                emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
            )
            .unwrap();
        arena.write(0x1000, &bytes).unwrap();
        let mut it = emu_cpu::Interpreter::new();
        let mut regs = Registers {
            eip: 0x1000,
            ..Registers::default()
        };
        it.step(&mut regs, &mut arena).unwrap();
        assert_eq!(
            it.fpu.st(0),
            *want,
            "D9 {modrm:02X} deve empilhar {want}"
        );
    }
}

/// `D9 FA` = `fsqrt`, `D9 FD` = `fscale` (estavam mapeados errado/nada).
#[test]
fn d9_fa_fsqrt_e_d9_fd_fscale() {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    // fsqrt: st0 = sqrt(16) = 4.
    arena.write(0x1000, &[0xD9u8, 0xFA]).unwrap();
    let mut it = emu_cpu::Interpreter::new();
    it.fpu.push(16.0);
    let mut regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    it.step(&mut regs, &mut arena).unwrap();
    assert_eq!(it.fpu.st(0), 4.0, "fsqrt(16) deve ser 4");
    // fscale: st0 = st0 * 2^st(1) = 2 * 2^3 = 16, sem pop (Intel SDM). O teste
    // antigo esperava 12.0, que é a semântica invertida do `Scale` anterior
    // (st1 * 2^st0 com pop) — ela quebrava a rotina de `exp` do CRT
    // (0x55e410: `f2xm1` + `fscale`).
    arena.write(0x1000, &[0xD9u8, 0xFD]).unwrap();
    let mut it = emu_cpu::Interpreter::new();
    it.fpu.push(3.0);
    it.fpu.push(2.0);
    let mut regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    it.step(&mut regs, &mut arena).unwrap();
    assert_eq!(it.fpu.st(0), 16.0, "fscale 2 * 2^3 deve ser 16");
    assert_eq!(it.fpu.st(1), 3.0, "fscale não dá pop");
}

/// O idioma exato do laço temporal do Madagascar (`0x424cf6`):
/// `flds C; flds X; fucompp; fnstsw ax; test $0x44,%ah; jnp alvo`.
/// Com `X == C` o `jnp` tem de ser tomado (sair do laço); com `X != C`,
/// tem de cair no caminho reto (continuar o laço).
fn idioma_flds_fucompp_jnp(memval: f32) -> u32 {
    // 0x1000: D9 05 00 20 00 00  flds dword [0x2000] (C = 0.0)
    // 0x1006: D9 05 04 20 00 00  flds dword [0x2004] (X)
    // 0x100C: DA E9               fucompp
    // 0x100E: DF E0               fnstsw ax
    // 0x1010: F6 C4 44            test $0x44,%ah
    // 0x1013: 7B 02               jnp +2 -> 0x1017
    // 0x1015: 90                  nop (caminho reto)
    // 0x1016: 90                  nop
    // 0x1017: 90                  nop (alvo do jnp)
    let bytes = [
        0xD9u8, 0x05, 0x00, 0x20, 0x00, 0x00, 0xD9, 0x05, 0x04, 0x20, 0x00, 0x00, 0xDA,
        0xE9, 0xDF, 0xE0, 0xF6, 0xC4, 0x44, 0x7B, 0x02, 0x90, 0x90, 0x90,
    ];
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena.write(0x1000, &bytes).unwrap();
    arena.write(0x2000, &0.0f32.to_le_bytes()).unwrap();
    arena.write(0x2004, &memval.to_le_bytes()).unwrap();
    let mut it = emu_cpu::Interpreter::new();
    let mut regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    for _ in 0..6 {
        it.step(&mut regs, &mut arena).unwrap();
    }
    regs.eip
}

#[test]
fn idioma_fucompp_fnstsw_jnp_sai_quando_igual() {
    assert_eq!(
        idioma_flds_fucompp_jnp(0.0),
        0x1017,
        "X == C (0.0): jnp deve ser tomado (sair do laço)"
    );
    assert_eq!(
        idioma_flds_fucompp_jnp(1.0),
        0x1015,
        "X != C (1.0 vs 0.0): jnp não deve ser tomado (continuar o laço)"
    );
}

/// `fnstsw ax` (`DF E0`) precisa gravar o status word inteiro em AX — o `AH`
/// leva C0..C3, que os laços temporais do Madagascar (`testb $5,%ah`) usam.
#[test]
fn fnstsw_ax_grava_status_em_ax() {
    let bytes = [0xDFu8, 0xE0]; // fnstsw ax
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena.write(0x1000, &bytes).unwrap();
    let mut it = emu_cpu::Interpreter::new();
    // Força C0 (bit 8) via comparação `0.0` vs `1.0` => Less => C0=1.
    it.fpu.push(0.0);
    it.fpu.push(1.0);
    it.fpu.compare(0); // cmp(st0=1, st1=0) => Greater (C0=0); ainda exercita o store
    it.fpu.compare(0);
    let st = it.fpu.status;
    let mut regs = Registers {
        eax: 0x2220_f940,
        eip: 0x1000,
        ..Registers::default()
    };
    it.step(&mut regs, &mut arena).unwrap();
    assert_eq!(
        regs.eax & 0xFFFF,
        st as u32,
        "fnstsw deve gravar o status word inteiro em AX"
    );
    // O AH tem de conter os bits C0..C3 (byte alto do status).
    assert_eq!(
        (regs.eax >> 8) & 0xFF,
        ((st >> 8) & 0xFF) as u32,
        "AH = status[15:8]"
    );
}

