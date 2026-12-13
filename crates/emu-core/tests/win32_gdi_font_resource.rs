//! Testes de integração: `AddFontResourceA` / `RemoveFontResourceA` (GDI32).
//!
//! O Bob Esponja (sb4.exe) regista 3 fontes no startup (call sites
//! 0x40cc45 / 0x40cc4c / 0x40cc53: `fonts\tikiisla.ttf`,
//! `fonts\tikihut_.ttf` e `fonts\bikibr18.pfm|fonts\bikibr18.pfb`) e
//! CHECA o retorno de `AddFontResourceA` (`test %eax,%eax`): 0 desvia
//! para o erro "could not load multiple file font". O HLE não tem
//! rasterizador de fontes, então o stub devolve 1 (uma fonte) para
//! qualquer caminho não-vazio e 0 só com ponteiro NULL ou string vazia.

use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000;
const STR_ADDR: u32 = SCRATCH + 0x100;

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

fn write_ansi(m: &mut emu_core::Machine, addr: u32, s: &str) {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    m.mem.write(addr, &b).unwrap();
}

fn add_font(m: &mut emu_core::Machine, path: &str) -> u32 {
    write_ansi(m, STR_ADDR, path);
    call(m, "gdi32.dll", "AddFontResourceA", &[STR_ADDR])
}

fn remove_font(m: &mut emu_core::Machine, path: &str) -> u32 {
    write_ansi(m, STR_ADDR, path);
    call(m, "gdi32.dll", "RemoveFontResourceA", &[STR_ADDR])
}

#[test]
fn add_font_resource_a_as_3_fontes_do_jogo() {
    let mut m = new_machine();
    // As 3 fontes que o sb4.exe regista no startup — todas têm de
    // devolver >= 1, senão o jogo vai para o erro.
    assert_eq!(add_font(&mut m, "fonts\\tikiisla.ttf"), 1);
    assert_eq!(add_font(&mut m, "fonts\\tikihut_.ttf"), 1);
    // Forma multi-arquivo: .pfm|.pfb num só cstr.
    assert_eq!(add_font(&mut m, "fonts\\bikibr18.pfm|fonts\\bikibr18.pfb"), 1);
}

#[test]
fn add_font_resource_a_falha_com_null_ou_vazio() {
    let mut m = new_machine();
    assert_eq!(
        call(&mut m, "gdi32.dll", "AddFontResourceA", &[0]),
        0
    );
    write_ansi(&mut m, STR_ADDR, "");
    assert_eq!(
        call(&mut m, "gdi32.dll", "AddFontResourceA", &[STR_ADDR]),
        0
    );
}

#[test]
fn remove_font_resource_a_devolve_true_para_caminho_valido() {
    let mut m = new_machine();
    // O jogo remove as mesmas 3 fontes no caminho de saída (0x40d045 /
    // 0x40d04c / 0x40d053); o retorno não é checado, mas tem de ser != 0.
    assert_ne!(remove_font(&mut m, "fonts\\tikiisla.ttf"), 0);
    assert_ne!(remove_font(&mut m, "fonts\\tikihut_.ttf"), 0);
    assert_ne!(
        remove_font(&mut m, "fonts\\bikibr18.pfm|fonts\\bikibr18.pfb"),
        0
    );
    // NULL / vazio falham como no Windows.
    assert_eq!(
        call(&mut m, "gdi32.dll", "RemoveFontResourceA", &[0]),
        0
    );
    write_ansi(&mut m, STR_ADDR, "");
    assert_eq!(
        call(&mut m, "gdi32.dll", "RemoveFontResourceA", &[STR_ADDR]),
        0
    );
}
