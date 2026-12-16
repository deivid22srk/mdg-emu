//! Testes diferenciais do x87 no JIT contra o interpretador.
//!
//! A FPU é comparada por efeitos observáveis: o código de teste termina com
//! `fstp` para a memória e/ou `fnstsw ax` (depois `mov [mem], eax`), e o
//! harness compara os GPRs e a região de dados entre interpretador e JIT.
//! Cada teste também afirma o resultado esperado do interpretador (valores
//! calculados à mão), então o teste valida a codificação e o interpretador
//! em x86_64 e o JIT contra o interpretador sob QEMU (`MDG_JIT_EXEC=1`).
//!
//! Encodings conferidos contra `crates/emu-cpu/src/decode.rs`:
//! `fld m64` = DD /0, `fstp m64` = DD /3, `fld m32` = D9 /0,
//! `fild m32` = DB /0, `fistp m32` = DB /3, `fild m16` = DF /0,
//! `fistp m16` = DF /3, `fild m64` = DF /5, `fistp m64` = DF /7,
//! `fldcw` = D9 /5, `fstcw` = D9 /6, `fnstsw ax` = DF E0.

use emu_api::cpu::{CpuBackend, Registers, StepResult};
use emu_api::memory::GuestMemory;

/// Endereço base do código e da área de dados.
const CODE: u32 = 0x1000;
const DATA: u32 = 0x1800;

/// Tamanho da área de dados comparada.
const DATA_LEN: usize = 64;

fn put_f64(data: &mut [u8], off: usize, v: f64) {
    data[off..off + 8].copy_from_slice(&v.to_le_bytes());
}

fn put_f32(data: &mut [u8], off: usize, v: f32) {
    data[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_i32(data: &mut [u8], off: usize, v: i32) {
    data[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_i16(data: &mut [u8], off: usize, v: i16) {
    data[off..off + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_i64(data: &mut [u8], off: usize, v: i64) {
    data[off..off + 8].copy_from_slice(&v.to_le_bytes());
}

fn get_f64(data: &[u8], off: usize) -> f64 {
    f64::from_le_bytes(data[off..off + 8].try_into().unwrap())
}

fn get_i64(data: &[u8], off: usize) -> i64 {
    i64::from_le_bytes(data[off..off + 8].try_into().unwrap())
}

fn get_i32(data: &[u8], off: usize) -> i32 {
    i32::from_le_bytes(data[off..off + 4].try_into().unwrap())
}

fn get_i16(data: &[u8], off: usize) -> i16 {
    i16::from_le_bytes(data[off..off + 2].try_into().unwrap())
}

fn get_u16(data: &[u8], off: usize) -> u16 {
    u16::from_le_bytes(data[off..off + 2].try_into().unwrap())
}

fn get_u32(data: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(data[off..off + 4].try_into().unwrap())
}

/// Roda `code` no interpretador por `n` passos e devolve (regs, dados).
fn run_interp_x87(
    code: &[u8],
    n: usize,
    data_init: &[u8],
    regs: Registers,
) -> (Registers, Vec<u8>) {
    use emu_api::memory::perms;
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(CODE, 0x2000, perms::READ | perms::WRITE | perms::EXEC)
        .unwrap();
    arena.write(CODE, code).unwrap();
    arena.write(DATA, data_init).unwrap();
    let mut regs = regs;
    regs.eip = CODE;
    let mut interp = emu_cpu::Interpreter::new();
    for _ in 0..n {
        match interp.step(&mut regs, &mut arena).unwrap() {
            StepResult::Continue => {}
            _ => break,
        }
    }
    let mut data = vec![0u8; DATA_LEN];
    arena.read(DATA, &mut data).unwrap();
    (regs, data)
}

/// Executa o mesmo código pelo JIT (via `try_run_fpu`) e compara com o
/// interpretador: GPRs e a região de dados. Devolve o resultado do
/// interpretador para as asserções de valor esperado.
#[allow(unused_unsafe)] // `try_run_fpu` é `unsafe` só no aarch64 (stub seguro)
fn compare_x87(code: &[u8], n: usize, data_init: &[u8], regs: Registers) -> (Registers, Vec<u8>) {
    let (expected_regs, expected_data) = run_interp_x87(code, n, data_init, regs);

    if std::env::var("MDG_JIT_EXEC").as_deref() != Ok("1") {
        return (expected_regs, expected_data);
    }
    if !emu_cpu_jit::jit::probe_exec_support() {
        return (expected_regs, expected_data);
    }

    use emu_api::memory::perms;
    use emu_cpu_jit::Jit;
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(CODE, 0x2000, perms::READ | perms::WRITE | perms::EXEC)
        .unwrap();
    arena.write(CODE, code).unwrap();
    arena.write(DATA, data_init).unwrap();
    let mut regs = regs;
    regs.eip = CODE;
    let mut fpu = emu_cpu::x87::Fpu::new();
    let mut jit = Jit::new();
    jit.set_enabled_raw(true);
    let mut steps = 0;
    while regs.eip != expected_regs.eip && steps < 100 {
        let mut buf = [0u8; 64];
        let _ = arena.read(regs.eip, &mut buf);
        let mut covered = 0u32;
        let base = arena.base() as *mut u8;
        let bytes = &buf[..(expected_regs.eip.wrapping_sub(regs.eip)).min(64) as usize];
        let mut bo = false;
        // SAFETY: base é a memória do guest; JIT habilitado.
        let ran =
            unsafe { jit.try_run_fpu(&mut regs, base, bytes, &mut covered, &mut bo, 0, &mut fpu) }
                .unwrap();
        if !ran {
            // O JIT recusou o bloco — por desenho, um bloco termina antes
            // de um `jcc` que não pode ser decidido nativamente (ex.: após
            // um `fcom`, que destrói o NZCV). O interpretador executa essa
            // instrução e o laço continua; o estado da FPU vai e volta via
            // `interp.fpu` (o mesmo que o `lib.rs` fará no caminho real).
            let mut interp = emu_cpu::Interpreter::new();
            interp.fpu = fpu.clone();
            match interp.step(&mut regs, &mut arena).unwrap() {
                StepResult::Continue => {}
                _ => break,
            }
            fpu = interp.fpu.clone();
            steps += 1;
            continue;
        }
        assert!(covered > 0);
        steps += 1;
    }
    assert_eq!(regs.eax, expected_regs.eax, "eax divergiu");
    assert_eq!(regs.ecx, expected_regs.ecx, "ecx divergiu");
    assert_eq!(regs.ebx, expected_regs.ebx, "ebx divergiu");
    assert_eq!(
        regs.eflags & 0x8D5,
        expected_regs.eflags & 0x8D5,
        "flags divergiram"
    );
    let mut data = vec![0u8; DATA_LEN];
    arena.read(DATA, &mut data).unwrap();
    assert_eq!(data, expected_data, "dados (fstp/fnstsw) divergiram");
    (expected_regs, expected_data)
}

fn compare(code: &[u8], n: usize, data_init: &[u8]) -> (Registers, Vec<u8>) {
    compare_x87(code, n, data_init, Registers::default())
}

#[test]
fn x87_entrada_via_cadeia_apos_bloco_sem_x87() {
    // Lazy sync: a entrada do despacho e so o jmp (sem x87); o bloco x87
    // e alcancado pela cadeia e o resolvedor sincroniza a FPU nele.
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 1.5);
    put_f64(&mut data, 8, 2.25);
    // jmp +6 ; nops ate 0x1008 ; fld qword [0x1800] ; fadd qword [0x1808] ; fstp qword [0x1810]
    let code = [
        0xEB, 0x06, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0xDD, 0x05, 0x00, 0x18, 0x00, 0x00, 0xDC,
        0x05, 0x08, 0x18, 0x00, 0x00, 0xDD, 0x1D, 0x10, 0x18, 0x00, 0x00,
    ];
    let (_, out) = compare(&code, 4, &data);
    assert_eq!(get_f64(&out, 16), 3.75);
}

#[test]
fn x87_fld_fstp_f64() {
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 1.5);
    // fld qword [0x1800] ; fstp qword [0x1808]
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, 0xDD, 0x1D, 0x08, 0x18, 0x00, 0x00,
    ];
    let (_, out) = compare(&code, 2, &data);
    assert_eq!(get_f64(&out, 8), 1.5);
}

#[test]
fn x87_fld_fstp_f32() {
    let mut data = [0u8; DATA_LEN];
    put_f32(&mut data, 0, 1.5);
    // fld dword [0x1800] ; fstp qword [0x1808]
    let code = [
        0xD9u8, 0x05, 0x00, 0x18, 0x00, 0x00, 0xDD, 0x1D, 0x08, 0x18, 0x00, 0x00,
    ];
    let (_, out) = compare(&code, 2, &data);
    assert_eq!(get_f64(&out, 8), 1.5);
}

#[test]
fn x87_fild_fistp_i32() {
    let mut data = [0u8; DATA_LEN];
    put_i32(&mut data, 0, 42);
    // fild dword [0x1800] ; fistp dword [0x1804]
    let code = [
        0xDBu8, 0x05, 0x00, 0x18, 0x00, 0x00, 0xDB, 0x1D, 0x04, 0x18, 0x00, 0x00,
    ];
    let (_, out) = compare(&code, 2, &data);
    assert_eq!(get_i32(&out, 4), 42);
}

#[test]
fn x87_fild_fistp_i16() {
    let mut data = [0u8; DATA_LEN];
    put_i16(&mut data, 0, -7);
    // fild word [0x1800] ; fistp word [0x1804]
    let code = [
        0xDFu8, 0x05, 0x00, 0x18, 0x00, 0x00, 0xDF, 0x1D, 0x04, 0x18, 0x00, 0x00,
    ];
    let (_, out) = compare(&code, 2, &data);
    assert_eq!(get_i16(&out, 4), -7);
}

#[test]
fn x87_fistp_i64() {
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 1_234_567_890_123.0);
    // fld qword [0x1800] ; fistp qword [0x1808]
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, 0xDF, 0x3D, 0x08, 0x18, 0x00, 0x00,
    ];
    let (_, out) = compare(&code, 2, &data);
    assert_eq!(get_f64(&out, 8).to_bits(), 1_234_567_890_123i64 as u64);
}

/// Regressão (Antz, 2026-12-08): `fild m64` (DF /5) era decodificado como
/// `fld m64` (F64). O inteiro de 64 bits era lido como float (denormal ~0),
/// o que zerava o delta de tempo do jogo ([0xb6c534]) e travava o título no
/// loop de fade para sempre. O valor 46.000.000 é da escala do timestamp QPC
/// do Antz; o valor grande testa o alcance de 64 bits.
#[test]
fn x87_fild_i64() {
    let mut data = [0u8; DATA_LEN];
    put_i64(&mut data, 0, 46_000_000);
    put_i64(&mut data, 16, 1_234_567_890_123);
    put_i64(&mut data, 32, -9_876_543_210);
    // fild qword [0x1800] ; fistp qword [0x1808]
    // fild qword [0x1810] ; fistp qword [0x1818]
    // fild qword [0x1820] ; fistp qword [0x1828]
    let code = [
        0xDFu8, 0x2D, 0x00, 0x18, 0x00, 0x00, // fild qword [0x1800]
        0xDF, 0x3D, 0x08, 0x18, 0x00, 0x00, // fistp qword [0x1808]
        0xDF, 0x2D, 0x10, 0x18, 0x00, 0x00, // fild qword [0x1810]
        0xDF, 0x3D, 0x18, 0x18, 0x00, 0x00, // fistp qword [0x1818]
        0xDF, 0x2D, 0x20, 0x18, 0x00, 0x00, // fild qword [0x1820]
        0xDF, 0x3D, 0x28, 0x18, 0x00, 0x00, // fistp qword [0x1828]
    ];
    let (_, out) = compare(&code, 6, &data);
    assert_eq!(get_i64(&out, 8), 46_000_000);
    assert_eq!(get_i64(&out, 24), 1_234_567_890_123);
    assert_eq!(get_i64(&out, 40), -9_876_543_210);
}

#[test]
fn x87_faddp() {
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 2.5);
    put_f64(&mut data, 8, 3.25);
    // fld [0x1800] ; fld [0x1808] ; faddp st(1), st(0) ; fstp [0x1810]
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld qword [0x1800]
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld qword [0x1808]
        0xDE, 0xC1, // faddp st(1), st(0)
        0xDD, 0x1D, 0x10, 0x18, 0x00, 0x00, // fstp qword [0x1810]
    ];
    let (_, out) = compare(&code, 4, &data);
    assert_eq!(get_f64(&out, 16), 5.75);
}

#[test]
fn x87_fsub_fmul_fdiv() {
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 10.0);
    put_f64(&mut data, 8, 4.0);
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800]
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld [0x1808]
        0xDE, 0xE9, // fsubp st(1), st(0)
        0xDD, 0x1D, 0x10, 0x18, 0x00, 0x00, // fstp [0x1810] = 6.0
        0xDD, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800]
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld [0x1808]
        0xDE, 0xC9, // fmulp st(1), st(0)
        0xDD, 0x1D, 0x18, 0x18, 0x00, 0x00, // fstp [0x1818] = 40.0
        0xDD, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800]
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld [0x1808]
        0xDE, 0xF9, // fdivp st(1), st(0)
        0xDD, 0x1D, 0x20, 0x18, 0x00, 0x00, // fstp [0x1820] = 2.5
    ];
    let (_, out) = compare(&code, 12, &data);
    assert_eq!(get_f64(&out, 16), 6.0);
    assert_eq!(get_f64(&out, 24), 40.0);
    assert_eq!(get_f64(&out, 32), 2.5);
}

#[test]
fn x87_fld_const() {
    let data = [0u8; DATA_LEN];
    // fld1 ; fstp [0x1800] ; fldz ; fstp [0x1808] ; fldpi ; fstp [0x1810]
    let code = [
        0xD9u8, 0xE8, // fld1
        0xDD, 0x1D, 0x00, 0x18, 0x00, 0x00, // fstp [0x1800]
        0xD9, 0xEE, // fldz
        0xDD, 0x1D, 0x08, 0x18, 0x00, 0x00, // fstp [0x1808]
        0xD9, 0xEB, // fldpi
        0xDD, 0x1D, 0x10, 0x18, 0x00, 0x00, // fstp [0x1810]
    ];
    let (_, out) = compare(&code, 6, &data);
    assert_eq!(get_f64(&out, 0), 1.0);
    assert_eq!(get_f64(&out, 8), 0.0);
    assert_eq!(get_f64(&out, 16), std::f64::consts::PI);
}

#[test]
fn x87_fchs_fabs_fsqrt_frndint() {
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, -2.5);
    put_f64(&mut data, 24, 16.0);
    put_f64(&mut data, 40, 2.5);
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800] (-2.5)
        0xD9, 0xE0, // fchs
        0xDD, 0x1D, 0x08, 0x18, 0x00, 0x00, // fstp [0x1808] = 2.5
        0xDD, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800]
        0xD9, 0xE1, // fabs
        0xDD, 0x1D, 0x10, 0x18, 0x00, 0x00, // fstp [0x1810] = 2.5
        0xDD, 0x05, 0x18, 0x18, 0x00, 0x00, // fld [0x1818] (16.0)
        0xD9, 0xFA, // fsqrt
        0xDD, 0x1D, 0x20, 0x18, 0x00, 0x00, // fstp [0x1820] = 4.0
        0xDD, 0x05, 0x28, 0x18, 0x00, 0x00, // fld [0x1828] (2.5)
        0xD9, 0xFC, // frndint (2.5 -> 3.0, meio para longe de zero)
        0xDD, 0x1D, 0x30, 0x18, 0x00, 0x00, // fstp [0x1830] = 3.0
    ];
    let (_, out) = compare(&code, 12, &data);
    assert_eq!(get_f64(&out, 8), 2.5);
    assert_eq!(get_f64(&out, 16), 2.5);
    assert_eq!(get_f64(&out, 32), 4.0);
    assert_eq!(get_f64(&out, 48), 3.0);
}

#[test]
fn x87_fxch_fld_st() {
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 1.0);
    put_f64(&mut data, 8, 2.0);
    // fld [0x1800] ; fld [0x1808] ; fxch st(1) ; fstp [0x1810] ; fstp [0x1818]
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800]
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld [0x1808]
        0xD9, 0xC9, // fxch st(1)
        0xDD, 0x1D, 0x10, 0x18, 0x00, 0x00, // fstp [0x1810] = 1.0
        0xDD, 0x1D, 0x18, 0x18, 0x00, 0x00, // fstp [0x1818] = 2.0
    ];
    let (_, out) = compare(&code, 5, &data);
    assert_eq!(get_f64(&out, 16), 1.0);
    assert_eq!(get_f64(&out, 24), 2.0);
}

#[test]
fn x87_ffree() {
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 1.0);
    put_f64(&mut data, 8, 2.0);
    // fld [0x1800] ; fld [0x1808] ; ffree st(0) ; fstp [0x1810] ; fstp [0x1818]
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800]
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld [0x1808]
        0xDD, 0xC0, // ffree st(0)
        0xDD, 0x1D, 0x10, 0x18, 0x00, 0x00, // fstp [0x1810] = 0.0
        0xDD, 0x1D, 0x18, 0x18, 0x00, 0x00, // fstp [0x1818] = 1.0
    ];
    let (_, out) = compare(&code, 5, &data);
    assert_eq!(get_f64(&out, 16), 0.0);
    assert_eq!(get_f64(&out, 24), 1.0);
}

#[test]
fn x87_fcom_less() {
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 2.0);
    put_f64(&mut data, 8, 1.0);
    // fld [0x1800] ; fld [0x1808] ; fcom st(1) ; fnstsw ax
    // st(0)=1.0 < st(1)=2.0 -> C0 -> status 0x0100
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800]
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld [0x1808]
        0xD8, 0xD1, // fcom st(1)
        0xDF, 0xE0, // fnstsw ax
    ];
    let (regs, _) = compare(&code, 4, &data);
    assert_eq!(regs.eax, 0x0100);
}

#[test]
fn x87_fcom_equal() {
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 1.0);
    put_f64(&mut data, 8, 1.0);
    // fld ; fld ; fcom st(1) ; fnstsw ax — igual -> C3 -> 0x4000
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800]
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld [0x1808]
        0xD8, 0xD1, // fcom st(1)
        0xDF, 0xE0, // fnstsw ax
    ];
    let (regs, _) = compare(&code, 4, &data);
    assert_eq!(regs.eax, 0x4000);
}

#[test]
fn x87_fcom_nan() {
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, f64::NAN);
    put_f64(&mut data, 8, 1.0);
    // fld ; fld ; fcom st(1) ; fnstsw ax — NaN -> C0+C2 -> 0x0500
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800]
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld [0x1808]
        0xD8, 0xD1, // fcom st(1)
        0xDF, 0xE0, // fnstsw ax
    ];
    let (regs, _) = compare(&code, 4, &data);
    assert_eq!(regs.eax, 0x0500);
}

#[test]
fn x87_ftst_fxam() {
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, -1.0);
    put_f64(&mut data, 8, 0.0);
    // fld [0x1800] ; ftst ; fnstsw ax ; mov [0x1810], eax
    // fld [0x1808] ; fxam ; fnstsw ax ; mov [0x1818], eax
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800] (-1.0)
        0xD9, 0xE4, // ftst (-1.0 -> C0)
        0xDF, 0xE0, // fnstsw ax
        0xA3, 0x10, 0x18, 0x00, 0x00, // mov [0x1810], eax
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld [0x1808] (0.0)
        0xD9, 0xE5, // fxam (0.0 -> C3)
        0xDF, 0xE0, // fnstsw ax
        0xA3, 0x18, 0x18, 0x00, 0x00, // mov [0x1818], eax
    ];
    let (_, out) = compare(&code, 8, &data);
    assert_eq!(get_u32(&out, 16), 0x0100);
    assert_eq!(get_u32(&out, 24), 0x4000);
}

#[test]
fn x87_fldcw_fstcw() {
    let mut data = [0u8; DATA_LEN];
    put_i16(&mut data, 0, 0x027F);
    // fldcw [0x1800] ; fstcw [0x1808]
    let code = [
        0xD9u8, 0x2D, 0x00, 0x18, 0x00, 0x00, 0xD9, 0x35, 0x08, 0x18, 0x00, 0x00,
    ];
    let (_, out) = compare(&code, 2, &data);
    assert_eq!(get_u16(&out, 8), 0x027F);
}

#[test]
fn x87_fadd_mem_f32() {
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 1.5);
    put_f32(&mut data, 8, 2.25);
    // fld qword [0x1800] ; fadd dword [0x1808] ; fstp qword [0x1810]
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800]
        0xD8, 0x05, 0x08, 0x18, 0x00, 0x00, // fadd dword [0x1808]
        0xDD, 0x1D, 0x10, 0x18, 0x00, 0x00, // fstp [0x1810] = 3.75
    ];
    let (_, out) = compare(&code, 3, &data);
    assert_eq!(get_f64(&out, 16), 3.75);
}

#[test]
fn x87_fsubr_mem() {
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 10.0);
    put_f64(&mut data, 8, 4.0);
    // fld qword [0x1800] ; fsubr qword [0x1808] ; fstp qword [0x1810]
    // st(0) = 4.0 - 10.0 = -6.0
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800]
        0xDC, 0x2D, 0x08, 0x18, 0x00, 0x00, // fsubr qword [0x1808]
        0xDD, 0x1D, 0x10, 0x18, 0x00, 0x00, // fstp [0x1810] = -6.0
    ];
    let (_, out) = compare(&code, 3, &data);
    assert_eq!(get_f64(&out, 16), -6.0);
}

#[test]
fn x87_fadd_st() {
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 2.0);
    put_f64(&mut data, 8, 3.0);
    // fld [0x1800] ; fld [0x1808] ; fadd st(0), st(1)
    // fstp [0x1810] (=5.0) ; fstp [0x1818] (=2.0)
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800]
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld [0x1808]
        0xD8, 0xC1, // fadd st(0), st(1)
        0xDD, 0x1D, 0x10, 0x18, 0x00, 0x00, // fstp [0x1810] = 5.0
        0xDD, 0x1D, 0x18, 0x18, 0x00, 0x00, // fstp [0x1818] = 2.0
    ];
    let (_, out) = compare(&code, 5, &data);
    assert_eq!(get_f64(&out, 16), 5.0);
    assert_eq!(get_f64(&out, 24), 2.0);
}

#[test]
fn x87_fcomp() {
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 1.0);
    put_f64(&mut data, 8, 2.0);
    // fld [0x1800] ; fld [0x1808] ; fcomp st(1) ; fstp [0x1810] (=1.0)
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800]
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld [0x1808]
        0xD8, 0xD9, // fcomp st(1)
        0xDD, 0x1D, 0x10, 0x18, 0x00, 0x00, // fstp [0x1810] = 1.0
    ];
    let (_, out) = compare(&code, 4, &data);
    assert_eq!(get_f64(&out, 16), 1.0);
}

#[test]
fn x87_fucompp() {
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 1.0);
    put_f64(&mut data, 8, 2.0);
    // fld [0x1800] ; fld [0x1808] ; fucompp
    // fld [0x1800] ; fstp [0x1810] (=1.0 — prova que a pilha esvaziou)
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800]
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld [0x1808]
        0xDA, 0xE9, // fucompp
        0xDD, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800]
        0xDD, 0x1D, 0x10, 0x18, 0x00, 0x00, // fstp [0x1810] = 1.0
    ];
    let (_, out) = compare(&code, 5, &data);
    assert_eq!(get_f64(&out, 16), 1.0);
}

#[test]
fn x87_cmp_fcom_jcc() {
    // O `fcom` destrói o NZCV do host; o `je` seguinte DEVE usar as flags
    // do `cmp` (EFLAGS), não o NZCV do FCMP. `cmp eax(3),ebx(3)` dá ZF=1
    // (je tomado), mas o `fcom` (2.0 > 1.0) deixa Z=0 — se o JIT decidisse
    // o `je` nativamente pelo NZCV, ele NÃO seria tomado e ecx seria
    // 0x11111111.
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 1.0);
    put_f64(&mut data, 8, 2.0);
    let code = [
        0x39u8, 0xD8, // cmp eax, ebx (0x1000)
        0xDD, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800] (0x1002)
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld [0x1808] (0x1008)
        0xD8, 0xD1, // fcom st(1) (0x100E)
        0x0F, 0x84, 0x0A, 0x00, 0x00, 0x00, // je +10 -> 0x1020 (0x1010)
        0xB9, 0x11, 0x11, 0x11, 0x11, // mov ecx, 0x11111111 (0x1016)
        0xE9, 0x05, 0x00, 0x00, 0x00, // jmp +5 -> 0x1025 (0x101B)
        0xB9, 0x22, 0x22, 0x22, 0x22, // mov ecx, 0x22222222 (0x1020)
    ];
    let regs = Registers {
        eax: 3,
        ebx: 3,
        ..Registers::default()
    };
    let (out_regs, _) = compare_x87(&code, 6, &data, regs);
    assert_eq!(
        out_regs.ecx, 0x2222_2222,
        "je deve ser tomado (ZF=1 do cmp)"
    );
}

#[test]
fn x87_sahf_jp_apos_fsin() {
    // Reprodução mínima do padrão do `sin` do CRT (Antz, 0x52ac6d):
    // `je (flags do chamador); cmpw $0x27f, cw; je; fldcw; fsin; fstsw ax;
    // sahf; jp redução`.
    // A palavra de controle é 0x037f (a inicial do emulador, != 0x27f),
    // então o `je` do `cmpw` NÃO é tomado e o bloco corre direto até o
    // `jp` — sem o `je` dividir o bloco. O `cmpw` (0x27f - 0x37f = 0xFF00,
    // byte baixo 0x00) deixa PF=1; o `fsin` (1.0, em faixa) NÃO toca no
    // status word, então C2=0 e o `sahf` deve deixar PF=0 — o `jp` NÃO
    // pode ser tomado. O bug: o bloco quebra antes do `jp` (o primeiro
    // `je` usa o ramo por EFLAGS de entrada, o que bloqueia o
    // `materialize_jcc`, e o `cmpw` mata o `eflags_live`), e o
    // `flags_to_x86` do fim do bloco reconstrói as flags dos metadados do
    // `cmpw` (PF=1), descartando o slot 9 que o `sahf` escreveu (PF=0).
    // O `jp` despachado fresco lê o PF=1 corrompido e é tomado — no jogo
    // isso virava 2.048 `fprem1` em 500M (0 no interpretador; Antz 500M:
    // 265 draws em vez de 266).
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 1.0);
    put_i16(&mut data, 8, 0x037f);
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld qword [0x1800] (0x1000)
        0x74, 0x00, // je +0 -> 0x1008 (flags de entrada, ZF=0, não tomado) (0x1006)
        0x66, 0x81, 0x3D, 0x08, 0x18, 0x00, 0x00, 0x7F,
        0x02, // cmpw $0x27f, [0x1808] (0x1008)
        0x74, 0x06, // je +6 -> 0x101B (nativo, ZF=0, não tomado) (0x1011)
        0xD9, 0x2D, 0x08, 0x18, 0x00, 0x00, // fldcw [0x1808] (0x1013)
        0xD9, 0xFE, // fsin (0x1019)
        0xDF, 0xE0, // fstsw ax (0x101B)
        0x9E, // sahf (0x101D)
        0x7A, 0x07, // jp +7 -> 0x1027 (0x101E)
        0xB8, 0x11, 0x11, 0x11, 0x11, // mov eax, 0x11111111 (0x1020)
        0xEB, 0x05, // jmp +5 -> 0x102C (0x1025)
        0xB8, 0x22, 0x22, 0x22, 0x22, // mov eax, 0x22222222 (0x1027)
    ];
    let (out_regs, _) = compare_x87(&code, 11, &data, Registers::default());
    assert_eq!(
        out_regs.eax, 0x1111_1111,
        "jp NÃO pode ser tomado: sahf deixa PF=C2=0 após fsin em faixa"
    );
}

#[test]
fn x87_xmm_vivo_apos_jcc() {
    // O pre-scan do tradutor parava no primeiro `jcc` e não via o SSE
    // depois dele: `has_sse=false` -> o prólogo NÃO carregava os XMM dos
    // slots e o bloco lia/escrevia zeros — na volta, o copy-back
    // sobrescrevia os XMM vivos com 0 (divergência do verify em 0x4c20cb
    // no Antz 1B: xmm4/5/6 zerados no JIT, 1.0 no interpretador).
    // Aqui o `je` NÃO é tomado (eax=1, ebx=2) e o fall-through tem SSE;
    // o xmm4 (1.0/2.0/3.0/4.0) tem que sobreviver intacto — o teste o
    // observa via `movaps xmm1, xmm4` + `movss [0x1820], xmm1`.
    let mut data = [0u8; DATA_LEN];
    put_f32(&mut data, 0, 9.0);
    let mut regs = Registers {
        eax: 1,
        ebx: 2,
        ..Registers::default()
    };
    regs.xmm[4] = [0x3F80_0000, 0x4000_0000, 0x4040_0000, 0x4080_0000];
    let code = [
        0x39, 0xD8, // cmp eax, ebx (0x1000)
        0x74, 0x02, // je +2 -> 0x1006 (não tomado: ZF=0) (0x1002)
        0xF3, 0x0F, 0x10, 0x05, 0x00, 0x18, 0x00, 0x00, // movss xmm0, [0x1800] (0x1004)
        0x0F, 0x28, 0xCC, // movaps xmm1, xmm4 (0x100C)
        0xF3, 0x0F, 0x11, 0x0D, 0x20, 0x18, 0x00, 0x00, // movss [0x1820], xmm1 (0x100F)
    ];
    let (out_regs, out) = compare_x87(&code, 5, &data, regs);
    assert_eq!(out_regs.eip, 0x1017, "não chegou no fim do bloco");
    assert_eq!(
        f32::from_le_bytes(out[32..36].try_into().unwrap()),
        1.0,
        "xmm4 foi zerado: o prólogo não carregou os XMM (SSE após jcc)"
    );
}

#[test]
fn p2_emms_esvazia_fpu() {
    // `emms` esvazia os 8 regs x87: um `fld st(0)` depois dele empilha
    // 0.0 (reg vazio), não o valor antigo.
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 1.0);
    put_f64(&mut data, 8, 2.0);
    let code = [
        0xDD, 0x05, 0x00, 0x18, 0x00, 0x00, // fld qword [0x1800] (1.0)
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld qword [0x1808] (2.0)
        0x0F, 0x77, // emms
        0xD9, 0xC0, // fld st(0) -> 0.0 (vazio)
        0xDD, 0x1D, 0x20, 0x18, 0x00, 0x00, // fstp qword [0x1820]
    ];
    let (out_regs, out) = compare_x87(&code, 5, &data, Registers::default());
    assert_eq!(out_regs.eip, 0x1016, "não chegou no fim do bloco");
    assert_eq!(
        get_f64(&out, 32),
        0.0,
        "emms não esvaziou a FPU: st(0) ainda vale o valor antigo"
    );
}

#[test]
fn p2_cpuid_vendor_e_familia() {
    // `cpuid` eax=0 -> vendor "GenuineIntel"; eax=1 -> 0x6F2, EDX com
    // TSC+CMOV+MMX+SSE+SSE2; resto -> 0.
    let data = [0u8; DATA_LEN];
    let code = [
        0xB8, 0x00, 0x00, 0x00, 0x00, // mov eax, 0
        0x0F, 0xA2, // cpuid
        0xA3, 0x20, 0x18, 0x00, 0x00, // mov [0x1820], eax
        0x89, 0x1D, 0x24, 0x18, 0x00, 0x00, // mov [0x1824], ebx
        0x89, 0x0D, 0x28, 0x18, 0x00, 0x00, // mov [0x1828], ecx
        0x89, 0x15, 0x2C, 0x18, 0x00, 0x00, // mov [0x182C], edx
        0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax, 1
        0x0F, 0xA2, // cpuid
        0xA3, 0x30, 0x18, 0x00, 0x00, // mov [0x1830], eax
        0x89, 0x1D, 0x34, 0x18, 0x00, 0x00, // mov [0x1834], ebx
        0x89, 0x0D, 0x38, 0x18, 0x00, 0x00, // mov [0x1838], ecx
        0x89, 0x15, 0x3C, 0x18, 0x00, 0x00, // mov [0x183C], edx
    ];
    let (out_regs, out) = compare_x87(&code, 12, &data, Registers::default());
    assert_eq!(out_regs.eip, 0x103C, "não chegou no fim do bloco");
    assert_eq!(get_u32(&out, 32), 1, "cpuid(0): eax deve ser 1");
    assert_eq!(
        get_u32(&out, 36),
        0x756e_6547,
        "cpuid(0): ebx deve ser 'Genu'"
    );
    assert_eq!(
        get_u32(&out, 40),
        0x4965_6e69,
        "cpuid(0): ecx deve ser 'ineI'"
    );
    assert_eq!(
        get_u32(&out, 44),
        0x6c65_746e,
        "cpuid(0): edx deve ser 'ntel'"
    );
    assert_eq!(get_u32(&out, 48), 0x6F2, "cpuid(1): eax deve ser 0x6F2");
    assert_eq!(get_u32(&out, 52), 0, "cpuid(1): ebx deve ser 0");
    assert_eq!(get_u32(&out, 56), 0, "cpuid(1): ecx deve ser 0");
    assert_eq!(
        get_u32(&out, 60),
        0x0680_8010,
        "cpuid(1): edx deve ter TSC+CMOV+MMX+SSE+SSE2"
    );
}

#[test]
fn p2_cpuid_preserva_flags() {
    // O `cpuid` não pode destruir o NZCV: um `je` depois dele tem que
    // ver as flags do `cmp` anterior (a decisão é por `cbz`/`sub`).
    let data = [0u8; DATA_LEN];
    let regs = Registers {
        esp: 0x1840,
        ..Registers::default()
    };
    let code = [
        0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax, 1
        0xBB, 0x02, 0x00, 0x00, 0x00, // mov ebx, 2
        0x39, 0xD8, // cmp eax, ebx (ZF=0)
        0x0F, 0xA2, // cpuid
        0x74, 0x07, // je +7 -> 0x1017 (NÃO tomado se ZF=0)
        0xB8, 0x11, 0x11, 0x11, 0x11, // mov eax, 0x11111111
        0xEB, 0x05, // jmp +5 -> 0x101C
        0xB8, 0x22, 0x22, 0x22, 0x22, // mov eax, 0x22222222
        0xA3, 0x20, 0x18, 0x00, 0x00, // mov [0x1820], eax
    ];
    let (out_regs, out) = compare_x87(&code, 8, &data, regs);
    assert_eq!(out_regs.eip, 0x1021, "não chegou no fim do bloco");
    assert_eq!(
        get_u32(&out, 32),
        0x1111_1111,
        "cpuid destruiu as flags: o je depois dele foi tomado"
    );
}

#[test]
fn p2_pushf_popf32() {
    // `pushf` salva as flags do `cmp` (ZF=1); depois de outro `cmp`
    // (ZF=0), o `popf` restaura ZF=1 e o `je` é tomado.
    let data = [0u8; DATA_LEN];
    let regs = Registers {
        esp: 0x1840,
        ..Registers::default()
    };
    let code = [
        0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax, 1
        0xBB, 0x01, 0x00, 0x00, 0x00, // mov ebx, 1
        0x39, 0xD8, // cmp eax, ebx (ZF=1)
        0x9C, // pushf
        0xB8, 0x05, 0x00, 0x00, 0x00, // mov eax, 5
        0xBB, 0x03, 0x00, 0x00, 0x00, // mov ebx, 3
        0x39, 0xD8, // cmp eax, ebx (ZF=0)
        0x9D, // popf (restaura ZF=1)
        0x74, 0x07, // je +7 -> 0x1023 (tomado se ZF=1)
        0xB8, 0x22, 0x22, 0x22, 0x22, // mov eax, 0x22222222
        0xEB, 0x05, // jmp +5 -> 0x1028
        0xB8, 0x11, 0x11, 0x11, 0x11, // mov eax, 0x11111111
        0xA3, 0x20, 0x18, 0x00, 0x00, // mov [0x1820], eax
    ];
    let (out_regs, out) = compare_x87(&code, 11, &data, regs);
    assert_eq!(out_regs.eip, 0x102D, "não chegou no fim do bloco");
    assert_eq!(
        get_u32(&out, 32),
        0x1111_1111,
        "pushf/popf não restaurou ZF=1: o je depois do popf não foi tomado"
    );
}

#[test]
fn p2_pushf_popf16() {
    // Variante 16 bits (66 9C / 66 9D): só os 16 bits baixos do EFLAGS
    // são salvos/restaurados; o ZF (bit 6) tem que voltar igual.
    let data = [0u8; DATA_LEN];
    let regs = Registers {
        esp: 0x1840,
        ..Registers::default()
    };
    let code = [
        0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax, 1
        0xBB, 0x01, 0x00, 0x00, 0x00, // mov ebx, 1
        0x39, 0xD8, // cmp eax, ebx (ZF=1)
        0x66, 0x9C, // pushf (16 bits)
        0xB8, 0x05, 0x00, 0x00, 0x00, // mov eax, 5
        0xBB, 0x03, 0x00, 0x00, 0x00, // mov ebx, 3
        0x39, 0xD8, // cmp eax, ebx (ZF=0)
        0x66, 0x9D, // popf (16 bits, restaura ZF=1)
        0x74, 0x07, // je +7 -> 0x1025 (tomado se ZF=1)
        0xB8, 0x22, 0x22, 0x22, 0x22, // mov eax, 0x22222222
        0xEB, 0x05, // jmp +5 -> 0x102A
        0xB8, 0x11, 0x11, 0x11, 0x11, // mov eax, 0x11111111
        0xA3, 0x20, 0x18, 0x00, 0x00, // mov [0x1820], eax
    ];
    let (out_regs, out) = compare_x87(&code, 11, &data, regs);
    assert_eq!(out_regs.eip, 0x102F, "não chegou no fim do bloco");
    assert_eq!(
        get_u32(&out, 32),
        0x1111_1111,
        "pushf/popf16 não restaurou ZF=1"
    );
}

#[test]
fn p2_pusha_popa() {
    // `pusha` empilha os 8 GPRs (o esp ORIGINAL é o 5º valor); o `popa`
    // restaura tudo e o esp volta a 0x1840. O teste também confere o
    // layout da pilha (esp empilhado em [0x182C], eax em [0x183C]).
    let data = [0u8; DATA_LEN];
    let regs = Registers {
        esp: 0x1840,
        ..Registers::default()
    };
    let code = [
        0xB8, 0x11, 0x11, 0x11, 0x11, // mov eax, 0x11111111
        0xB9, 0x22, 0x22, 0x22, 0x22, // mov ecx, 0x22222222
        0xBA, 0x33, 0x33, 0x33, 0x33, // mov edx, 0x33333333
        0xBB, 0x44, 0x44, 0x44, 0x44, // mov ebx, 0x44444444
        0xBD, 0x55, 0x55, 0x55, 0x55, // mov ebp, 0x55555555
        0xBE, 0x66, 0x66, 0x66, 0x66, // mov esi, 0x66666666
        0xBF, 0x77, 0x77, 0x77, 0x77, // mov edi, 0x77777777
        0x60, // pusha
        0x8B, 0x05, 0x2C, 0x18, 0x00, 0x00, // mov eax, [0x182C] (esp empilhado)
        0xA3, 0x00, 0x18, 0x00, 0x00, // mov [0x1800], eax
        0x8B, 0x05, 0x3C, 0x18, 0x00, 0x00, // mov eax, [0x183C] (eax empilhado)
        0xA3, 0x04, 0x18, 0x00, 0x00, // mov [0x1804], eax
        0xB8, 0x00, 0x00, 0x00, 0x00, // mov eax, 0
        0xB9, 0x00, 0x00, 0x00, 0x00, // mov ecx, 0
        0xBA, 0x00, 0x00, 0x00, 0x00, // mov edx, 0
        0xBB, 0x00, 0x00, 0x00, 0x00, // mov ebx, 0
        0xBD, 0x00, 0x00, 0x00, 0x00, // mov ebp, 0
        0xBE, 0x00, 0x00, 0x00, 0x00, // mov esi, 0
        0xBF, 0x00, 0x00, 0x00, 0x00, // mov edi, 0
        0x61, // popa
        0xA3, 0x08, 0x18, 0x00, 0x00, // mov [0x1808], eax
        0x89, 0x0D, 0x0C, 0x18, 0x00, 0x00, // mov [0x180C], ecx
        0x89, 0x15, 0x10, 0x18, 0x00, 0x00, // mov [0x1810], edx
        0x89, 0x1D, 0x14, 0x18, 0x00, 0x00, // mov [0x1814], ebx
        0x89, 0x2D, 0x18, 0x18, 0x00, 0x00, // mov [0x1818], ebp
        0x89, 0x35, 0x1C, 0x18, 0x00, 0x00, // mov [0x181C], esi
        0x89, 0x3D, 0x20, 0x18, 0x00, 0x00, // mov [0x1820], edi
        0x89, 0x25, 0x24, 0x18, 0x00, 0x00, // mov [0x1824], esp
    ];
    let (out_regs, out) = compare_x87(&code, 28, &data, regs);
    assert_eq!(out_regs.eip, 0x108D, "não chegou no fim do bloco");
    assert_eq!(
        get_u32(&out, 0),
        0x1840,
        "pusha: o esp empilhado não é o original"
    );
    assert_eq!(
        get_u32(&out, 4),
        0x1111_1111,
        "pusha: o eax empilhado está errado"
    );
    assert_eq!(get_u32(&out, 8), 0x1111_1111, "popa não restaurou eax");
    assert_eq!(get_u32(&out, 12), 0x2222_2222, "popa não restaurou ecx");
    assert_eq!(get_u32(&out, 16), 0x3333_3333, "popa não restaurou edx");
    assert_eq!(get_u32(&out, 20), 0x4444_4444, "popa não restaurou ebx");
    assert_eq!(get_u32(&out, 24), 0x5555_5555, "popa não restaurou ebp");
    assert_eq!(get_u32(&out, 28), 0x6666_6666, "popa não restaurou esi");
    assert_eq!(get_u32(&out, 32), 0x7777_7777, "popa não restaurou edi");
    assert_eq!(get_u32(&out, 36), 0x1840, "popa não restaurou esp");
}

#[test]
fn p2_popf16_debug_eflags() {
    // Isola o `popf16`: depois dele, `pushf`/`pop eax` devolve o EFLAGS
    // restaurado (0x246: ZF=1, PF=1, IF=1, bit1).
    let data = [0u8; DATA_LEN];
    let regs = Registers {
        esp: 0x1840,
        ..Registers::default()
    };
    let code = [
        0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax, 1
        0xBB, 0x01, 0x00, 0x00, 0x00, // mov ebx, 1
        0x39, 0xD8, // cmp eax, ebx (ZF=1)
        0x66, 0x9C, // pushf (16 bits)
        0xB8, 0x05, 0x00, 0x00, 0x00, // mov eax, 5
        0xBB, 0x03, 0x00, 0x00, 0x00, // mov ebx, 3
        0x39, 0xD8, // cmp eax, ebx (ZF=0)
        0x66, 0x9D, // popf (16 bits, restaura ZF=1)
        0x9C, // pushf (32 bits, devolve o EFLAGS restaurado)
        0x58, // pop eax
        0xA3, 0x20, 0x18, 0x00, 0x00, // mov [0x1820], eax
    ];
    let (out_regs, out) = compare_x87(&code, 11, &data, regs);
    assert_eq!(out_regs.eip, 0x1023, "não chegou no fim do bloco");
    assert_eq!(
        get_u32(&out, 32),
        out_regs.eflags,
        "o EFLAGS lido de volta não é o EFLAGS restaurado"
    );
    assert_eq!(
        out_regs.eflags & 0x40,
        0x40,
        "ZF não foi restaurado pelo popf16"
    );
}

/// Código comum dos testes de `fprem`/`fprem1`:
/// `fld [0x1808]` (y) ; `fld [0x1800]` (x) ; `fprem(1)` ;
/// `fstp [0x1810]` (resto) ; `fnstsw ax` ; `mov [0x1818], eax`.
/// st(0)=x, st(1)=y na hora do `fprem(1)`.
fn prem_code(prem1: bool) -> [u8; 27] {
    let op = if prem1 { 0xF5 } else { 0xF8 };
    [
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld [0x1808] (y)
        0xDD, 0x05, 0x00, 0x18, 0x00, 0x00, // fld [0x1800] (x)
        0xD9, op, // fprem1 (F5) / fprem (F8)
        0xDD, 0x1D, 0x10, 0x18, 0x00, 0x00, // fstp [0x1810] (resto)
        0xDF, 0xE0, // fnstsw ax
        0xA3, 0x18, 0x18, 0x00, 0x00, // mov [0x1818], eax
    ]
}

#[test]
fn x87_fprem1() {
    // (x, y, resto esperado, status esperado).
    // q = round_ties_even(x/y); r = x - q*y; status = bits 0/1/2 de q
    // (C0/C3/C1) quando finito e |q| < 9e18, senão 0; C2 = 0.
    // Casos: quocientes 3, 4, 2, 4 (meio-para-par), -3, |q| > 9e18,
    // |q| = 9e18 (limite estrito), zero, -0.0, NaN, inf, y = 0 e y = inf.
    let cases: [(f64, f64, f64, u32); 14] = [
        (10.0, 3.0, 1.0, 0x4100),
        (7.5, 2.0, -0.5, 0x0200),
        (5.0, 2.0, 1.0, 0x4000),
        (7.0, 2.0, -1.0, 0x0200),
        (-10.0, 3.0, -1.0, 0x0300),
        (
            1e20,
            3.0,
            1e20 - (1e20f64 / 3.0).round_ties_even() * 3.0,
            0x0000,
        ),
        (1e18, 1.0, 0.0, 0x0000),
        (9e18, 1.0, 0.0, 0x0000),
        (0.0, 5.0, 0.0, 0x0000),
        (-0.0, 3.0, 0.0, 0x0000),
        (f64::NAN, 3.0, f64::NAN, 0x0000),
        (f64::INFINITY, 3.0, f64::NAN, 0x0000),
        (5.0, 0.0, f64::NAN, 0x0000),
        (5.0, f64::INFINITY, f64::NAN, 0x0000),
    ];
    let code = prem_code(true);
    for (x, y, expected_r, expected_status) in cases {
        let mut data = [0u8; DATA_LEN];
        put_f64(&mut data, 0, x);
        put_f64(&mut data, 8, y);
        let (_, out) = compare(&code, 6, &data);
        let r = get_f64(&out, 16);
        if expected_r.is_nan() {
            assert!(r.is_nan(), "fprem1({x}, {y}): resto devia ser NaN, foi {r}");
        } else {
            assert_eq!(
                r.to_bits(),
                expected_r.to_bits(),
                "fprem1({x}, {y}): resto errado"
            );
        }
        assert_eq!(
            get_u32(&out, 24),
            expected_status,
            "fprem1({x}, {y}): status errado"
        );
    }
}

#[test]
fn x87_fprem() {
    // (x, y, resto esperado, status esperado).
    // q = trunc(x/y); r = x % y (fmod); status como no `fprem1`.
    let cases: [(f64, f64, f64, u32); 7] = [
        (10.0, 3.0, 1.0, 0x4100),
        (7.5, 2.0, 1.5, 0x4100),
        (-10.0, 3.0, -1.0, 0x0300),
        (5.0, 2.0, 1.0, 0x4000),
        (1e20, 3.0, 1e20 % 3.0, 0x0000),
        (5.0, 0.0, f64::NAN, 0x0000),
        (f64::INFINITY, 3.0, f64::NAN, 0x0000),
    ];
    let code = prem_code(false);
    for (x, y, expected_r, expected_status) in cases {
        let mut data = [0u8; DATA_LEN];
        put_f64(&mut data, 0, x);
        put_f64(&mut data, 8, y);
        let (_, out) = compare(&code, 6, &data);
        let r = get_f64(&out, 16);
        if expected_r.is_nan() {
            assert!(r.is_nan(), "fprem({x}, {y}): resto devia ser NaN, foi {r}");
        } else {
            assert_eq!(
                r.to_bits(),
                expected_r.to_bits(),
                "fprem({x}, {y}): resto errado"
            );
        }
        assert_eq!(
            get_u32(&out, 24),
            expected_status,
            "fprem({x}, {y}): status errado"
        );
    }
}

#[test]
fn x87_fcomi() {
    // fcomi: o resultado vai para o EFLAGS (CF/ZF/PF), não para o status
    // word — como o `fcom` clássico. Cada caso carrega b e a, faz
    // `fcomi st(1)` (DB F1) e observa as flags com 7 `setcc` gravados em
    // memória (o harness compara também o eflags & 0x8D5). Casos: GT, LT,
    // EQ, NaN dos dois lados, -0.0/+0.0, ±inf.
    // NaN dá os MESMOS bits que LT no interpretador (`compare_values`
    // mapeia NaN para `Less`) — diferente do hardware real (unordered:
    // CF=ZF=PF=1). O JIT espelha o interpretador, não o hardware.
    // Ordem dos bytes gravados: [seta, setb, sete, setbe, setp, setae, setne].
    let cases: [(f64, f64, [u8; 7]); 8] = [
        (2.0, 1.0, [1, 0, 0, 0, 0, 1, 1]),                         // GT
        (1.0, 2.0, [0, 1, 0, 1, 0, 0, 1]),                         // LT
        (1.5, 1.5, [0, 0, 1, 1, 0, 1, 0]),                         // EQ
        (f64::NAN, 1.0, [0, 1, 0, 1, 0, 0, 1]),                    // NaN = LT no interp
        (1.0, f64::NAN, [0, 1, 0, 1, 0, 0, 1]),                    // NaN = LT no interp
        (-0.0, 0.0, [0, 0, 1, 1, 0, 1, 0]),                        // -0 == +0
        (f64::INFINITY, 1.0e308, [1, 0, 0, 0, 0, 1, 1]),           // +inf GT
        (f64::NEG_INFINITY, f64::INFINITY, [0, 1, 0, 1, 0, 0, 1]), // -inf LT
    ];
    // fld [0x1800] (b) ; fld [0x1808] (a) ; fcomi st(1) ; 7× (setcc, mov [mem],al)
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld qword [0x1800]
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld qword [0x1808]
        0xDB, 0xF1, // fcomi st(1)
        0x0F, 0x97, 0xC0, // seta %al
        0x88, 0x05, 0x10, 0x18, 0x00, 0x00, // mov [0x1810], %al
        0x0F, 0x92, 0xC0, // setb %al
        0x88, 0x05, 0x11, 0x18, 0x00, 0x00, // mov [0x1811], %al
        0x0F, 0x94, 0xC0, // sete %al
        0x88, 0x05, 0x12, 0x18, 0x00, 0x00, // mov [0x1812], %al
        0x0F, 0x96, 0xC0, // setbe %al
        0x88, 0x05, 0x13, 0x18, 0x00, 0x00, // mov [0x1813], %al
        0x0F, 0x9A, 0xC0, // setp %al
        0x88, 0x05, 0x14, 0x18, 0x00, 0x00, // mov [0x1814], %al
        0x0F, 0x93, 0xC0, // setae %al
        0x88, 0x05, 0x15, 0x18, 0x00, 0x00, // mov [0x1815], %al
        0x0F, 0x95, 0xC0, // setne %al
        0x88, 0x05, 0x16, 0x18, 0x00, 0x00, // mov [0x1816], %al
    ];
    for (a, b, expected) in cases {
        let mut data = [0u8; DATA_LEN];
        put_f64(&mut data, 0, b);
        put_f64(&mut data, 8, a);
        let (_, out) = compare(&code, 17, &data);
        assert_eq!(&out[16..23], &expected, "fcomi({a}, {b}): setcc errado");
    }
}

#[test]
fn x87_fcomi_jcc() {
    // `ja`/`jb`/`je`/`jp` logo após o `fcomi`: o `jcc` é decidido
    // nativamente no mesmo bloco (via `materialize_jcc` sobre `W_RES`).
    // O caso NaN+`jp` é o discriminador contra o hardware: no
    // interpretador PF=0 (NaN = LT), então o `jp` NUNCA pula — no
    // hardware real (PF=1) ele pularia.
    // Layout: fld b; fld a; fcomi st(1); jcc +4; xor eax,eax; jmp +5;
    //   mov eax,1; mov [0x1810],al. Tomado: 6 passos; não tomado: 7.
    let cases: [(f64, f64, u8, u8, usize); 8] = [
        (2.0, 1.0, 0x77, 1, 6),      // GT, ja pula
        (1.0, 2.0, 0x77, 0, 7),      // LT, ja não pula
        (1.0, 2.0, 0x72, 1, 6),      // LT, jb pula
        (2.0, 1.0, 0x72, 0, 7),      // GT, jb não pula
        (1.5, 1.5, 0x74, 1, 6),      // EQ, je pula
        (2.0, 1.0, 0x74, 0, 7),      // GT, je não pula
        (f64::NAN, 1.0, 0x7A, 0, 7), // NaN, jp NÃO pula (PF=0)
        (2.0, 1.0, 0x7A, 0, 7),      // GT, jp não pula (PF=0)
    ];
    for (a, b, jcc, expected, n) in cases {
        let code = [
            0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld qword [0x1800]
            0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld qword [0x1808]
            0xDB, 0xF1, // fcomi st(1)
            jcc, 0x04, // jcc +4 -> 0x1014
            0x31, 0xC0, // xor eax, eax
            0xEB, 0x05, // jmp +5 -> 0x1019
            0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax, 1
            0x88, 0x05, 0x10, 0x18, 0x00, 0x00, // mov [0x1810], %al
        ];
        let mut data = [0u8; DATA_LEN];
        put_f64(&mut data, 0, b);
        put_f64(&mut data, 8, a);
        let (_, out) = compare(&code, n, &data);
        assert_eq!(
            out[16], expected,
            "fcomi({a}, {b}) + jcc 0x{jcc:02X}: esperado {expected}"
        );
    }
}

#[test]
fn x87_fcomip() {
    // `fcomip` (DF F1): compara e dá pop — o st0 restante é o b.
    // fld [0x1800] (b) ; fld [0x1808] (a) ; fcomip st(1) ; seta %al ;
    // mov [0x1810],al ; fstp qword [0x1818] (devolve o st0 restante).
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld qword [0x1800]
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld qword [0x1808]
        0xDF, 0xF1, // fcomip st(1)
        0x0F, 0x97, 0xC0, // seta %al
        0x88, 0x05, 0x10, 0x18, 0x00, 0x00, // mov [0x1810], %al
        0xDD, 0x1D, 0x18, 0x18, 0x00, 0x00, // fstp qword [0x1818]
    ];
    for (a, b, expected_seta) in [(2.0, 1.0, 1u8), (1.0, 2.0, 0u8)] {
        let mut data = [0u8; DATA_LEN];
        put_f64(&mut data, 0, b);
        put_f64(&mut data, 8, a);
        let (_, out) = compare(&code, 6, &data);
        assert_eq!(out[16], expected_seta, "fcomip({a}, {b}): seta errado");
        assert_eq!(
            get_f64(&out, 24).to_bits(),
            b.to_bits(),
            "fcomip({a}, {b}): pop errado — st0 restante devia ser {b}"
        );
    }
}

#[test]
fn x87_fucomi() {
    // `fucomi` (DB E9) e `fucomip` (DF E9): o interpretador ignora o
    // `unord` — os bits são idênticos aos do `fcomi`/`fcomip`, inclusive
    // NaN = LT. Mesmo layout do `x87_fcomi`, 3 casos.
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld qword [0x1800]
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld qword [0x1808]
        0xDB, 0xE9, // fucomi st(1)
        0x0F, 0x97, 0xC0, // seta %al
        0x88, 0x05, 0x10, 0x18, 0x00, 0x00, // mov [0x1810], %al
        0x0F, 0x92, 0xC0, // setb %al
        0x88, 0x05, 0x11, 0x18, 0x00, 0x00, // mov [0x1811], %al
        0x0F, 0x94, 0xC0, // sete %al
        0x88, 0x05, 0x12, 0x18, 0x00, 0x00, // mov [0x1812], %al
        0x0F, 0x96, 0xC0, // setbe %al
        0x88, 0x05, 0x13, 0x18, 0x00, 0x00, // mov [0x1813], %al
        0x0F, 0x9A, 0xC0, // setp %al
        0x88, 0x05, 0x14, 0x18, 0x00, 0x00, // mov [0x1814], %al
        0x0F, 0x93, 0xC0, // setae %al
        0x88, 0x05, 0x15, 0x18, 0x00, 0x00, // mov [0x1815], %al
        0x0F, 0x95, 0xC0, // setne %al
        0x88, 0x05, 0x16, 0x18, 0x00, 0x00, // mov [0x1816], %al
    ];
    for (a, b, expected) in [
        (2.0, 1.0, [1u8, 0, 0, 0, 0, 1, 1]),
        (1.0, 2.0, [0, 1, 0, 1, 0, 0, 1]),
        (f64::NAN, 1.0, [0, 1, 0, 1, 0, 0, 1]),
    ] {
        let mut data = [0u8; DATA_LEN];
        put_f64(&mut data, 0, b);
        put_f64(&mut data, 8, a);
        let (_, out) = compare(&code, 17, &data);
        assert_eq!(&out[16..23], &expected, "fucomi({a}, {b}): setcc errado");
    }
    // `fucomip` (DF E9): compara e dá pop.
    let code = [
        0xDDu8, 0x05, 0x00, 0x18, 0x00, 0x00, // fld qword [0x1800]
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld qword [0x1808]
        0xDF, 0xE9, // fucomip st(1)
        0x0F, 0x97, 0xC0, // seta %al
        0x88, 0x05, 0x10, 0x18, 0x00, 0x00, // mov [0x1810], %al
        0xDD, 0x1D, 0x18, 0x18, 0x00, 0x00, // fstp qword [0x1818]
    ];
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 1.0);
    put_f64(&mut data, 8, 2.0);
    let (_, out) = compare(&code, 6, &data);
    assert_eq!(out[16], 1, "fucomip(2.0, 1.0): seta errado");
    assert_eq!(
        get_f64(&out, 24).to_bits(),
        1.0f64.to_bits(),
        "fucomip(2.0, 1.0): pop errado"
    );
}

#[test]
fn x87_fcomi_preserva_sf_af() {
    // `fcomi` preserva SF/AF: o `flags_to_x86` do fim do bloco os tira do
    // slot 9 — se um flag-setter já rodou neste bloco, o guarda do
    // tradutor commita as flags antes do `fcomi`. Sem o guarda, os dois
    // casos abaixo divergem (SF/AF voltam do EFLAGS de entrada do bloco).
    // Caso SF: `cmp eax,0` com eax=-1 deixa SF=1; `fcomi` GT; o `sets`
    // (SF) sai do bloco (condição S não é nativa no `W_RES`) e é decidido
    // pelo despachante com as flags sincronizadas. (`setg` não serviria
    // como probe: o interpretador zera OF no `fcomi`, então SF==OF nunca
    // vale com SF=1.)
    let code_sf = [
        0xB8u8, 0xFF, 0xFF, 0xFF, 0xFF, // mov eax, -1
        0x83, 0xF8, 0x00, // cmp eax, 0
        0xDD, 0x05, 0x00, 0x18, 0x00, 0x00, // fld qword [0x1800] (b=1.0)
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld qword [0x1808] (a=2.0)
        0xDB, 0xF1, // fcomi st(1) ; GT
        0x0F, 0x98, 0xC0, // sets %al
        0x88, 0x05, 0x10, 0x18, 0x00, 0x00, // mov [0x1810], %al
    ];
    let mut data = [0u8; DATA_LEN];
    put_f64(&mut data, 0, 1.0);
    put_f64(&mut data, 8, 2.0);
    let (regs, out) = compare(&code_sf, 7, &data);
    assert_eq!(out[16], 1, "fcomi preserva SF: sets devia ser 1");
    assert_eq!(
        regs.eflags & 0x8D5,
        0x80,
        "fcomi preserva SF: eflags devia ser só SF"
    );
    // Caso AF: `add $1,%eax` com eax=0xF deixa AF=1; `fcomi` GT; o `seta`
    // é nativo no mesmo bloco.
    let code_af = [
        0xB8u8, 0x0F, 0x00, 0x00, 0x00, // mov eax, 0xF
        0x83, 0xC0, 0x01, // add $1, %eax
        0xDD, 0x05, 0x00, 0x18, 0x00, 0x00, // fld qword [0x1800] (b=1.0)
        0xDD, 0x05, 0x08, 0x18, 0x00, 0x00, // fld qword [0x1808] (a=2.0)
        0xDB, 0xF1, // fcomi st(1) ; GT
        0x0F, 0x97, 0xC0, // seta %al
        0x88, 0x05, 0x10, 0x18, 0x00, 0x00, // mov [0x1810], %al
    ];
    let (regs, out) = compare(&code_af, 7, &data);
    assert_eq!(out[16], 1, "fcomi preserva AF: seta devia ser 1");
    assert_eq!(
        regs.eflags & 0x8D5,
        0x10,
        "fcomi preserva AF: eflags devia ser só AF"
    );
}

#[test]
fn lahf_apos_add() {
    // `lahf` lê o EFLAGS do slot 9: o guarda novo (mesmo do `pushf`)
    // commita as flags do `add` antes do `lahf`. Sem o guarda, o `lahf`
    // leria o slot 9 obsoleto (AF=0) e o AH sairia 0x02 em vez de 0x12.
    // `add $1,%eax` com eax=0xF: AF=1, resto 0 — AH = AF(0x10) | bit1(0x02).
    let code = [
        0xB8u8, 0x0F, 0x00, 0x00, 0x00, // mov eax, 0xF
        0x83, 0xC0, 0x01, // add $1, %eax
        0x9F, // lahf
        0x88, 0x25, 0x10, 0x18, 0x00, 0x00, // mov [0x1810], %ah
    ];
    let data = [0u8; DATA_LEN];
    let (_, out) = compare(&code, 4, &data);
    assert_eq!(out[16], 0x12, "lahf após add: AH devia ser 0x12 (AF|bit1)");
}
