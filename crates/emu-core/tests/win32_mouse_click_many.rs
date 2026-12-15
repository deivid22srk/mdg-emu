//! Teste de integração: mais de 8 alvos de clique de mouse
//! (`EMU_MOUSE_CLICK`).
//!
//! O roteiro do capítulo 1 do Bob Esponja até Conch Street encadeia
//! ~20 cliques (menu, sair do quarto, portas, espátula, freezer,
//! chuveiro, pia, baú, porta da rua...) e o capítulo inteiro
//! (Patrick, gelo, TV, técnico, Lula, telefone, escova) ~80, mas o
//! limite antigo era 8 alvos — o 9º em diante era ignorado em
//! silêncio e a cadeia quebrava no meio. O limite passou a 32 e
//! depois a 256; este teste prova que o 40º alvo dispara (além do
//! cap de 32 da rodada anterior).
//!
//! Arquivo separado dos outros `win32_mouse_click*.rs`: o alvo
//! parseado é um `OnceLock` por processo e a env difere — no mesmo
//! binário os testes repartiriam o parse entre si.

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000; // struct MSG (28 bytes) em SCRATCH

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
fn fortieth_click_target_fires() {
    std::env::remove_var("EMU_AUTOENTER");
    // 40 alvos, um clique cada, x distinto por alvo (100, 110, ...).
    let spec: Vec<String> = (0..40).map(|i| format!("{},200,1", 100 + i * 10)).collect();
    std::env::set_var("EMU_MOUSE_CLICK", spec.join(";"));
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
    m.set_main_hwnd(0x10000);
    // Coleta os WM_LBUTTONDOWN entregues (lParam = (y<<16)|x).
    let mut downs = Vec::new();
    for _ in 0..600 {
        let ret = call(&mut m, "USER32.dll", "PeekMessageA", &[SCRATCH, 0, 0, 0, 1]);
        if ret == 0 {
            continue;
        }
        let message = m.mem.read_u32(SCRATCH + 4).unwrap();
        let lparam = m.mem.read_u32(SCRATCH + 12).unwrap();
        if message == 0x0201 {
            downs.push(lparam & 0xFFFF);
        }
    }
    assert_eq!(
        downs.len(),
        40,
        "esperava 40 cliques (um por alvo), vieram {}: {downs:?}",
        downs.len()
    );
    assert!(
        downs.contains(&490),
        "o 40º alvo (x=490) não disparou: {downs:?}"
    );
}
