//! Testes de integração: `SHGetSpecialFolderPathA` (SHELL32).
//!
//! O Bob Esponja (sb4.exe) chama `SHGetSpecialFolderPathA` com
//! csidl=0x2e (CSIDL_COMMON_DOCUMENTS) para montar o caminho do
//! save-game (`"%s\last.sb4"` / `"%s\%s.sb4"`, helpers 0x40b4c0 e
//! 0x40b550, slot IAT [0x46818c], retorno 0x40b515/0x40b59c) e CHECA
//! o retorno (`test %eax,%eax; je`): FALSE pula a concatenação e o
//! save não acontece. `BOOL SHGetSpecialFolderPathA(HWND, LPSTR, int,
//! BOOL)`, stdcall, 4 args. O HLE devolve TRUE (1) e escreve o
//! diretório do jogo no buffer: no guest o diretório do jogo É `C:\`
//! (`GetModuleFileNameA` devolve `C:\sb4.exe`), e o VFS resolve todo
//! caminho sob a raiz do jogo — o save cai ao lado do jogo e o load
//! o reencontra pelo mesmo caminho. (No `Machine` de teste o
//! `module_path` padrão é `C:\game\game.exe`, então o diretório
//! devolvido é `C:\game\`.) fCreate=FALSE: não cria diretório.

use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000;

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

/// Lê uma string C do scratch.
fn read_cstr(m: &mut emu_core::Machine, addr: u32) -> String {
    let mut buf = vec![0u8; 260];
    m.mem.read(addr, &mut buf).unwrap();
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

#[test]
fn sh_get_special_folder_path_common_documents_devolve_true_e_dir_do_jogo() {
    let mut m = new_machine();
    // A chamada exata do jogo: hwnd=NULL, buf, csidl=0x2e, fCreate=FALSE.
    assert_eq!(
        call(
            &mut m,
            "shell32.dll",
            "SHGetSpecialFolderPathA",
            &[0, SCRATCH, 0x2e, 0]
        ),
        1
    );
    assert_eq!(read_cstr(&mut m, SCRATCH), "C:\\game\\");
}

#[test]
fn sh_get_special_folder_path_outro_csidl_tambem_devolve_dir_do_jogo() {
    let mut m = new_machine();
    // CSIDL_PERSONAL (0x05): mesma decisão — todo CSIDL resolve para
    // o diretório do jogo, o único diretório garantido no VFS.
    assert_eq!(
        call(
            &mut m,
            "shell32.dll",
            "SHGetSpecialFolderPathA",
            &[0, SCRATCH, 0x05, 0]
        ),
        1
    );
    assert_eq!(read_cstr(&mut m, SCRATCH), "C:\\game\\");
}

#[test]
fn sh_get_special_folder_path_buffer_null_devolve_true() {
    let mut m = new_machine();
    assert_eq!(
        call(
            &mut m,
            "shell32.dll",
            "SHGetSpecialFolderPathA",
            &[0, 0, 0x2e, 0]
        ),
        1
    );
}
