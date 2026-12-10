//! Testes de integração: advapi32 — seed de registry do Antz (`CDroot`).
//!
//! O Antz lê `HKLM\SOFTWARE\Empire Interactive\antz extreme racing\CDroot`
//! (REG_SZ) no boot com `-C2`; o valor é a base do path do áudio de CD
//! (`CDAUDIO\CHASE4.WAV` é concatenado sem separador). Sem o seed, o helper
//! do jogo devolve o default hardcoded `c:\antz` (sem `\` final) e o buffer
//! de CD nunca é criado → fault em ~3B quando a faixa 4 começa.

use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000;
const BUF: u32 = SCRATCH + 0x1000;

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

#[test]
fn antz_cdroot_seed_e_reg_sz_com_barra_final() {
    let mut m = new_machine();
    // RegOpenKeyA(HKLM, "SOFTWARE\Empire Interactive\antz extreme racing", &h)
    write_cstr(
        &mut m,
        BUF,
        "SOFTWARE\\Empire Interactive\\antz extreme racing",
    );
    let h_out = SCRATCH + 0x2000;
    let r = call(
        &mut m,
        "advapi32.dll",
        "RegOpenKeyA",
        &[0x8000_0002, BUF, h_out],
    );
    assert_eq!(r, 0, "RegOpenKeyA deve abrir a chave semeada");
    let h = m.mem.read_u32(h_out).unwrap();
    assert_ne!(h, 0);

    // RegQueryValueExA(h, "CDroot", NULL, &type, buf, &cb)
    write_cstr(&mut m, BUF, "CDroot");
    let type_out = SCRATCH + 0x2010;
    let cb_out = SCRATCH + 0x2020;
    let data = SCRATCH + 0x2100;
    m.mem.write_u32(cb_out, 260).unwrap();
    let r = call(
        &mut m,
        "advapi32.dll",
        "RegQueryValueExA",
        &[h, BUF, 0, type_out, data, cb_out],
    );
    assert_eq!(r, 0, "RegQueryValueExA deve achar o CDroot semeado");
    assert_eq!(
        m.mem.read_u32(type_out).unwrap(),
        1,
        "CDroot deve ser REG_SZ (tipo 1)"
    );
    assert_eq!(
        m.mem.read_u32(cb_out).unwrap(),
        4,
        "tamanho deve incluir o NUL final (\"C:\\\" + NUL)"
    );
    assert_eq!(
        String::from_utf8_lossy(&m.mem.read_cstr(data, 260).unwrap()),
        "C:\\",
        "CDroot deve ser a raiz do jogo terminada em \\"
    );
}

#[test]
fn antz_cdroot_seed_via_open_aninhado_como_o_jogo_faz() {
    // O leitor do Antz abre a chave em dois passos (primeiro
    // `SOFTWARE\Empire Interactive`, depois `antz extreme racing` aninhado
    // ao handle anterior) e só então consulta `CDroot`. O HLE trata o open
    // aninhado como caminho absoluto, então a consulta cai em
    // `antz extreme racing\cdroot` — esse seed tem que existir.
    let mut m = new_machine();
    write_cstr(&mut m, BUF, "SOFTWARE\\Empire Interactive");
    let h1_out = SCRATCH + 0x2000;
    let r = call(
        &mut m,
        "advapi32.dll",
        "RegOpenKeyA",
        &[0x8000_0002, BUF, h1_out],
    );
    assert_eq!(r, 0);
    let h1 = m.mem.read_u32(h1_out).unwrap();
    assert_ne!(h1, 0);

    write_cstr(&mut m, BUF, "antz extreme racing");
    let h2_out = SCRATCH + 0x2010;
    let r = call(
        &mut m,
        "advapi32.dll",
        "RegOpenKeyA",
        &[h1, BUF, h2_out],
    );
    assert_eq!(r, 0, "open aninhado deve abrir a chave");
    let h2 = m.mem.read_u32(h2_out).unwrap();
    assert_ne!(h2, 0);

    write_cstr(&mut m, BUF, "CDroot");
    let type_out = SCRATCH + 0x2020;
    let cb_out = SCRATCH + 0x2030;
    let data = SCRATCH + 0x2100;
    m.mem.write_u32(cb_out, 260).unwrap();
    let r = call(
        &mut m,
        "advapi32.dll",
        "RegQueryValueExA",
        &[h2, BUF, 0, type_out, data, cb_out],
    );
    assert_eq!(r, 0, "CDroot deve ser achado via open aninhado");
    assert_eq!(m.mem.read_u32(type_out).unwrap(), 1, "CDroot é REG_SZ");
    assert_eq!(
        String::from_utf8_lossy(&m.mem.read_cstr(data, 260).unwrap()),
        "C:\\",
        "CDroot via open aninhado deve ser a raiz terminada em \\"
    );
}

#[test]
fn antz_cdroot_seed_via_open_ex_aninhado_como_o_jogo_faz() {
    // O jogo NÃO usa RegOpenKeyA: ele só importa RegOpenKeyExA (5 args).
    // O handler antigo lia phkResult em arg(2) (= ulOptions, 0) para as
    // duas variantes — o handle nunca era escrito no out do jogo, o
    // handle global ficava 0 e o leitor devolvia o default `c:\antz` sem
    // nem chamar RegQueryValueExA. Este teste reproduz o fluxo exato do
    // jogo (ExA aninhado) e falha sem o fix do handler Ex.
    let mut m = new_machine();
    write_cstr(&mut m, BUF, "SOFTWARE\\Empire Interactive");
    let h1_out = SCRATCH + 0x2000;
    let r = call(
        &mut m,
        "advapi32.dll",
        "RegOpenKeyExA",
        &[0x8000_0002, BUF, 0, 0x20019, h1_out],
    );
    assert_eq!(r, 0, "RegOpenKeyExA deve abrir a chave");
    let h1 = m.mem.read_u32(h1_out).unwrap();
    assert_ne!(h1, 0, "RegOpenKeyExA deve escrever o handle em arg(4)");

    write_cstr(&mut m, BUF, "antz extreme racing");
    let h2_out = SCRATCH + 0x2010;
    let r = call(
        &mut m,
        "advapi32.dll",
        "RegOpenKeyExA",
        &[h1, BUF, 0, 0x20019, h2_out],
    );
    assert_eq!(r, 0, "open Ex aninhado deve abrir a chave");
    let h2 = m.mem.read_u32(h2_out).unwrap();
    assert_ne!(h2, 0, "RegOpenKeyExA aninhado deve escrever o handle");

    write_cstr(&mut m, BUF, "CDroot");
    let type_out = SCRATCH + 0x2020;
    let cb_out = SCRATCH + 0x2030;
    let data = SCRATCH + 0x2100;
    m.mem.write_u32(cb_out, 260).unwrap();
    let r = call(
        &mut m,
        "advapi32.dll",
        "RegQueryValueExA",
        &[h2, BUF, 0, type_out, data, cb_out],
    );
    assert_eq!(r, 0, "CDroot deve ser achado via open Ex aninhado");
    assert_eq!(m.mem.read_u32(type_out).unwrap(), 1, "CDroot é REG_SZ");
    assert_eq!(
        String::from_utf8_lossy(&m.mem.read_cstr(data, 260).unwrap()),
        "C:\\",
        "CDroot via open Ex aninhado deve ser a raiz terminada em \\"
    );
}

#[test]
fn reg_create_key_ex_a_escreve_handle_em_arg7() {
    // RegCreateKeyExA tem 9 args e phkResult é arg(7) — o handler antigo
    // lia arg(2) (= Reserved, 0) e nunca entregava o handle.
    let mut m = new_machine();
    write_cstr(&mut m, BUF, "SOFTWARE\\Empire Interactive\\antz extreme racing");
    let h_out = SCRATCH + 0x2000;
    let r = call(
        &mut m,
        "advapi32.dll",
        "RegCreateKeyExA",
        &[0x8000_0002, BUF, 0, 0, 0, 0x20006, 0, h_out, 0],
    );
    assert_eq!(r, 0, "RegCreateKeyExA deve criar a chave");
    let h = m.mem.read_u32(h_out).unwrap();
    assert_ne!(h, 0, "RegCreateKeyExA deve escrever o handle em arg(7)");
}

#[test]
fn antz_cdroot_seed_nao_mexe_no_seed_do_madagascar() {
    // O seed do Madagascar continua intacto (regressão do seed existente).
    let r = emu_core::seed_registry();
    let v = r
        .get("software\\activision\\madagascar\\settings\\options\\music")
        .expect("seed do Madagascar deve existir");
    assert_eq!(v.0, 4, "music continua DWORD");
    assert_eq!(v.1, 8u32.to_le_bytes().to_vec());
}
