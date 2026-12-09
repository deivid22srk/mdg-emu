//! Testes de integração: a família `lstrcmp` do kernel32
//! (`lstrcmpA`/`lstrcmpiA`/`lstrcmpW`/`lstrcmpiW`).
//!
//! O MSVBVM60.DLL (runtime do VB6, usado pelo `launch.exe` do Antz)
//! importa `lstrcmpiA`/`lstrcmpA`/`lstrcmpiW` — sem eles o Antz
//! convertido para ISO não abre no celular ("import não implementado:
//! KERNEL32.dll!lstrcmpiW"). O retorno é <0, 0 ou >0; aqui o HLE
//! devolve -1 (0xFFFFFFFF), 0 ou 1.

use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000;
const A: u32 = SCRATCH;
const B: u32 = SCRATCH + 0x1000;

const NEG: u32 = (-1i32) as u32;

fn new_machine() -> emu_core::Machine {
    let mut m = emu_core::Machine::new().unwrap();
    m.mem
        .map_region(
            STACK,
            0x3000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.mem
        .map_region(
            SCRATCH,
            0x3000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, STACK);
    m
}

/// Chama um handler HLE com os argumentos na pilha ([ret][args...]).
fn call(m: &mut emu_core::Machine, dll: &str, name: &str, args: &[u32]) -> u32 {
    let mut sp = STACK;
    for &v in args.iter().rev() {
        sp -= 4;
        m.mem.write_u32(sp, v).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let f = m.hle.resolve(dll, name).unwrap().handler;
    f(m).unwrap()
}

fn write_cstr(m: &mut emu_core::Machine, addr: u32, s: &str) {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    m.mem.write(addr, &b).unwrap();
}

fn write_wstr(m: &mut emu_core::Machine, addr: u32, s: &str) {
    let mut b = Vec::with_capacity((s.chars().count() + 1) * 2);
    for u in s.encode_utf16() {
        b.extend_from_slice(&u.to_le_bytes());
    }
    b.extend_from_slice(&[0, 0]);
    m.mem.write(addr, &b).unwrap();
}

fn cmp_a(m: &mut emu_core::Machine, name: &str, a: &str, b: &str) -> u32 {
    write_cstr(m, A, a);
    write_cstr(m, B, b);
    call(m, "kernel32.dll", name, &[A, B])
}

fn cmp_w(m: &mut emu_core::Machine, name: &str, a: &str, b: &str) -> u32 {
    write_wstr(m, A, a);
    write_wstr(m, B, b);
    call(m, "kernel32.dll", name, &[A, B])
}

#[test]
fn lstrcmp_a_basico() {
    let mut m = new_machine();
    // Iguais.
    assert_eq!(cmp_a(&mut m, "lstrcmpA", "abc", "abc"), 0);
    assert_eq!(cmp_a(&mut m, "lstrcmpA", "", ""), 0);
    // Diferentes.
    assert_eq!(cmp_a(&mut m, "lstrcmpA", "abc", "abd"), NEG);
    assert_eq!(cmp_a(&mut m, "lstrcmpA", "abd", "abc"), 1);
    // Case-sensitive: 'a' (0x61) > 'A' (0x41).
    assert_eq!(cmp_a(&mut m, "lstrcmpA", "abc", "ABC"), 1);
    assert_eq!(cmp_a(&mut m, "lstrcmpA", "ABC", "abc"), NEG);
    // String vazia.
    assert_eq!(cmp_a(&mut m, "lstrcmpA", "", "a"), NEG);
    assert_eq!(cmp_a(&mut m, "lstrcmpA", "a", ""), 1);
    // Prefixo: a mais curta é menor.
    assert_eq!(cmp_a(&mut m, "lstrcmpA", "abc", "abcd"), NEG);
    assert_eq!(cmp_a(&mut m, "lstrcmpA", "abcd", "abc"), 1);
}

#[test]
fn lstrcmpi_a_case_insensitive() {
    let mut m = new_machine();
    assert_eq!(cmp_a(&mut m, "lstrcmpiA", "abc", "ABC"), 0);
    assert_eq!(cmp_a(&mut m, "lstrcmpiA", "AbC", "aBc"), 0);
    assert_eq!(cmp_a(&mut m, "lstrcmpiA", "Antz", "ANTZ"), 0);
    assert_eq!(cmp_a(&mut m, "lstrcmpiA", "abc", "abd"), NEG);
    assert_eq!(cmp_a(&mut m, "lstrcmpiA", "abd", "ABC"), 1);
    assert_eq!(cmp_a(&mut m, "lstrcmpiA", "", ""), 0);
    assert_eq!(cmp_a(&mut m, "lstrcmpiA", "", "a"), NEG);
    assert_eq!(cmp_a(&mut m, "lstrcmpiA", "abc", "abcd"), NEG);
}

#[test]
fn lstrcmp_w_basico() {
    let mut m = new_machine();
    assert_eq!(cmp_w(&mut m, "lstrcmpW", "abc", "abc"), 0);
    assert_eq!(cmp_w(&mut m, "lstrcmpW", "", ""), 0);
    assert_eq!(cmp_w(&mut m, "lstrcmpW", "abc", "abd"), NEG);
    assert_eq!(cmp_w(&mut m, "lstrcmpW", "abd", "abc"), 1);
    assert_eq!(cmp_w(&mut m, "lstrcmpW", "abc", "ABC"), 1);
    assert_eq!(cmp_w(&mut m, "lstrcmpW", "", "a"), NEG);
    assert_eq!(cmp_w(&mut m, "lstrcmpW", "abc", "abcd"), NEG);
    assert_eq!(cmp_w(&mut m, "lstrcmpW", "abcd", "abc"), 1);
    // Não-ASCII case-sensitive: 'É' (U+00C9) < 'é' (U+00E9).
    assert_eq!(cmp_w(&mut m, "lstrcmpW", "É", "é"), NEG);
}

#[test]
fn lstrcmpi_w_case_insensitive() {
    let mut m = new_machine();
    assert_eq!(cmp_w(&mut m, "lstrcmpiW", "abc", "ABC"), 0);
    assert_eq!(cmp_w(&mut m, "lstrcmpiW", "AbC", "aBc"), 0);
    assert_eq!(cmp_w(&mut m, "lstrcmpiW", "Antz", "ANTZ"), 0);
    assert_eq!(cmp_w(&mut m, "lstrcmpiW", "abc", "abd"), NEG);
    assert_eq!(cmp_w(&mut m, "lstrcmpiW", "abd", "ABC"), 1);
    assert_eq!(cmp_w(&mut m, "lstrcmpiW", "", ""), 0);
    assert_eq!(cmp_w(&mut m, "lstrcmpiW", "abc", "abcd"), NEG);
    // Não-ASCII case-insensitive: 'É' dobra para 'é'.
    assert_eq!(cmp_w(&mut m, "lstrcmpiW", "É", "é"), 0);
    assert_eq!(cmp_w(&mut m, "lstrcmpiW", "CAFÉ", "café"), 0);
}
