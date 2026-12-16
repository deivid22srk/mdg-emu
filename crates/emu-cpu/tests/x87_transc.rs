//! Transcendentais x87: `fpatan`, `fptan`, `fsin`, `fcos`, `fsincos`,
//! `fyl2x`, `f2xm1`, `fprem`, `fprem1` — e a correção do `fscale`.
//!
//! Até `3071979` todos decodificavam como `X87::Nop`: o `fpatan` do jogo
//! (`0x420e58`, `atan2(dX, dx)`) não executava e o ângulo virava
//! `dx × 57,295776`, o que travava o jogo no loop de wrap de ângulo em
//! ~4,3B (park-findings.md). O `fscale` tinha os operandos trocados e um
//! `pop` a mais.

use emu_api::cpu::{CpuBackend, Registers};
use emu_api::memory::GuestMemory;

// Bits C0..C3 do status word (ver `emu_cpu::x87`).
const C0: u16 = 1 << 8;
const C1: u16 = 1 << 9;
const C2: u16 = 1 << 10;
const C3: u16 = 1 << 14;

fn run(bytes: &[u8], stack: &[f64]) -> (emu_cpu::Interpreter, Registers) {
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena
        .map_region(
            0x2000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena.write(0x1000, bytes).unwrap();
    let mut it = emu_cpu::Interpreter::new();
    for v in stack {
        it.fpu.push(*v);
    }
    let mut regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    it.step(&mut regs, &mut arena).unwrap();
    (it, regs)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn fpatan_atan2_basico() {
    // st0=dx=1.0, st1=dX=1.0, st2=99.0 → st0=atan2(1,1)=π/4, st1=99.0 (pop).
    let (it, _) = run(&[0xD9, 0xF3], &[99.0, 1.0, 1.0]);
    assert!(
        close(it.fpu.st(0), std::f64::consts::FRAC_PI_4),
        "st0={}",
        it.fpu.st(0)
    );
    assert!(
        close(it.fpu.st(1), 99.0),
        "st1={} (o pop não aconteceu)",
        it.fpu.st(1)
    );
}

#[test]
fn fpatan_quadrantes() {
    // atan2(-1,-1) = -3π/4.
    let (it, _) = run(&[0xD9, 0xF3], &[-1.0, -1.0]);
    assert!(
        close(it.fpu.st(0), -3.0 * std::f64::consts::FRAC_PI_4),
        "st0={}",
        it.fpu.st(0)
    );
    // atan2(0,-5) = π.
    let (it, _) = run(&[0xD9, 0xF3], &[0.0, -5.0]);
    assert!(
        close(it.fpu.st(0), std::f64::consts::PI),
        "st0={}",
        it.fpu.st(0)
    );
    // O caso do park: dX == dx == 829.38 → 45°.
    let (it, _) = run(&[0xD9, 0xF3], &[829.38, 829.38]);
    assert!(
        close(it.fpu.st(0), std::f64::consts::FRAC_PI_4),
        "st0={}",
        it.fpu.st(0)
    );
}

#[test]
fn fpatan_sequencia_do_jogo() {
    // A sequência exata de 0x420e50: flds dX; flds dx; fpatan; fmuls 57.295776;
    // fstps [0x200c]. Com o Nop antigo o resultado era dx*57.295776 (lixo);
    // com o fpatan é atan2(dX,dx)*57.295776 = 45.0.
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena
        .map_region(
            0x2000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    let code: &[u8] = &[
        0xD9, 0x05, 0x00, 0x20, 0x00, 0x00, // flds [0x2000] (dX)
        0xD9, 0x05, 0x04, 0x20, 0x00, 0x00, // flds [0x2004] (dx)
        0xD9, 0xF3, // fpatan
        0xD8, 0x0D, 0x08, 0x20, 0x00, 0x00, // fmuls [0x2008] (57.295776)
        0xD9, 0x1D, 0x0C, 0x20, 0x00, 0x00, // fstps [0x200c]
    ];
    arena.write(0x1000, code).unwrap();
    arena.write(0x2000, &829.38f32.to_le_bytes()).unwrap();
    arena.write(0x2004, &829.38f32.to_le_bytes()).unwrap();
    arena.write(0x2008, &57.295776f32.to_le_bytes()).unwrap();
    let mut it = emu_cpu::Interpreter::new();
    let mut regs = Registers {
        eip: 0x1000,
        ..Registers::default()
    };
    for _ in 0..5 {
        it.step(&mut regs, &mut arena).unwrap();
    }
    let mut buf = [0u8; 4];
    arena.read(0x200c, &mut buf).unwrap();
    let angle = f32::from_le_bytes(buf);
    assert!(
        (angle - 45.0f32).abs() < 1e-3,
        "ângulo={angle} (esperado 45.0)"
    );
    // Pilha equilibrada: 2 pushes, 1 pop do fpatan, 1 pop do fstps.
    assert_eq!(
        it.fpu.top, 0,
        "top={} (o Nop deixava a pilha com +1)",
        it.fpu.top
    );
}

#[test]
fn fptan_empilha_um() {
    // st0=tan(0.5), st1=1.0 (o push do 1.0 vem depois do tan).
    let (it, _) = run(&[0xD9, 0xF2], &[0.5]);
    assert!(close(it.fpu.st(1), 0.5f64.tan()), "st1={}", it.fpu.st(1));
    assert!(close(it.fpu.st(0), 1.0), "st0={}", it.fpu.st(0));
}

#[test]
fn fsin_fcos() {
    let (it, _) = run(&[0xD9, 0xFE], &[1.0]);
    assert!(
        close(it.fpu.st(0), 1.0f64.sin()),
        "sin st0={}",
        it.fpu.st(0)
    );
    let (it, _) = run(&[0xD9, 0xFF], &[1.0]);
    assert!(
        close(it.fpu.st(0), 1.0f64.cos()),
        "cos st0={}",
        it.fpu.st(0)
    );
}

#[test]
fn fsincos_empilha_cosseno() {
    // st0=cos(1.0), st1=sin(1.0).
    let (it, _) = run(&[0xD9, 0xFB], &[1.0]);
    assert!(close(it.fpu.st(0), 1.0f64.cos()), "st0={}", it.fpu.st(0));
    assert!(close(it.fpu.st(1), 1.0f64.sin()), "st1={}", it.fpu.st(1));
}

#[test]
fn fyl2x() {
    // st0=x=2.0, st1=y=8.0, st2=99.0 → st0=8*log2(2)=8.0, st1=99.0 (pop).
    let (it, _) = run(&[0xD9, 0xF1], &[99.0, 8.0, 2.0]);
    assert!(close(it.fpu.st(0), 8.0), "st0={}", it.fpu.st(0));
    assert!(close(it.fpu.st(1), 99.0), "st1={}", it.fpu.st(1));
}

#[test]
fn f2xm1() {
    let (it, _) = run(&[0xD9, 0xF0], &[1.0]);
    assert!(close(it.fpu.st(0), 1.0), "2^1-1 st0={}", it.fpu.st(0));
    let (it, _) = run(&[0xD9, 0xF0], &[0.0]);
    assert!(close(it.fpu.st(0), 0.0), "2^0-1 st0={}", it.fpu.st(0));
    let (it, _) = run(&[0xD9, 0xF0], &[-1.0]);
    assert!(close(it.fpu.st(0), -0.5), "2^-1-1 st0={}", it.fpu.st(0));
}

#[test]
fn fprem_resto_truncado_e_flags() {
    // st0=7.5, st1=2.0 → resto 1.5; quociente truncado 3 → C0=1, C3=1, C1=0,
    // C2=0 (redução completa — o laço `fstsw; sahf; jp` do CRT sai).
    let (it, _) = run(&[0xD9, 0xF8], &[2.0, 7.5]);
    assert!(close(it.fpu.st(0), 1.5), "st0={}", it.fpu.st(0));
    let st = it.fpu.status;
    assert_ne!(st & C0, 0, "C0 (Q0=1) status={st:#x}");
    assert_ne!(st & C3, 0, "C3 (Q1=1) status={st:#x}");
    assert_eq!(st & C1, 0, "C1 (Q2=0) status={st:#x}");
    assert_eq!(st & C2, 0, "C2 (completo) status={st:#x}");
}

#[test]
fn fprem1_resto_ieee_e_flags() {
    // st0=7.5, st1=2.0 → resto IEEE: 7.5 - round(3.75)*2 = -0.5;
    // quociente 4 → C0=0, C3=0, C1=1, C2=0.
    let (it, _) = run(&[0xD9, 0xF5], &[2.0, 7.5]);
    assert!(close(it.fpu.st(0), -0.5), "st0={}", it.fpu.st(0));
    let st = it.fpu.status;
    assert_eq!(st & C0, 0, "C0 (Q0=0) status={st:#x}");
    assert_eq!(st & C3, 0, "C3 (Q1=0) status={st:#x}");
    assert_ne!(st & C1, 0, "C1 (Q2=1) status={st:#x}");
    assert_eq!(st & C2, 0, "C2 (completo) status={st:#x}");
}

#[test]
fn fscale_operandos_corretos() {
    // st0=1.5, st1=3.0 → st0 = 1.5 * 2^3 = 12.0; st1 segue 3.0 (sem pop).
    let (it, _) = run(&[0xD9, 0xFD], &[3.0, 1.5]);
    assert!(close(it.fpu.st(0), 12.0), "st0={}", it.fpu.st(0));
    assert!(
        close(it.fpu.st(1), 3.0),
        "st1={} (o pop a mais sumiu?)",
        it.fpu.st(1)
    );
    // Expoente não-inteiro é truncado: 1.5 * 2^trunc(3.7) = 12.0.
    let (it, _) = run(&[0xD9, 0xFD], &[3.7, 1.5]);
    assert!(close(it.fpu.st(0), 12.0), "st0={}", it.fpu.st(0));
}
