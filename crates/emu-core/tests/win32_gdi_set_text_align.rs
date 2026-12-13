//! Testes de integração: `SetTextAlign` (GDI32).
//!
//! O Bob Esponja (sb4.exe) chama `SetTextAlign` no setup de fonte/DC
//! (call site 0x4078cd, slot IAT [0x46804c]): `push $0x0; push %edi` —
//! hdc=%edi, fMode=0 = TA_LEFT|TA_TOP|TA_NOUPDATECP — e IGNORA o
//! retorno (a próxima instrução, 0x4078d3, sobrescreve %ax). A API
//! devolve o alinhamento anterior; o HLE não guarda estado de DC,
//! então devolve o padrão do Windows, 0 — o mesmo padrão constante dos
//! vizinhos `set_text_color` (→0), `set_bk_color` (→0xffffff) e
//! `set_bk_mode` (→2).

use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000;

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

#[test]
fn set_text_align_devolve_padrao_zero() {
    let mut m = new_machine();
    // A chamada exata do jogo: hdc qualquer, fMode=0.
    assert_eq!(
        call(&mut m, "gdi32.dll", "SetTextAlign", &[0x2000_0008, 0]),
        0
    );
    // Outros modos também devolvem o alinhamento anterior (0), sem
    // guardar estado — o retorno do stub é sempre o padrão.
    assert_eq!(
        call(&mut m, "gdi32.dll", "SetTextAlign", &[0x2000_0008, 6]),
        0
    );
}
