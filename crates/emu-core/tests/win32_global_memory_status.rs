//! Testes de integração: `GlobalMemoryStatus` (KERNEL32).
//!
//! O Bob Esponja (sb4.exe, chamador 0x42109f) preenche MEMORYSTATUS
//! (dwLength=0x20) no startup e exige dwAvailPhys, dwTotalPageFile,
//! dwAvailPageFile e dwTotalVirtual != 0 (cheque de requisitos de
//! memória). Sem o handler o jogo morria com "import não implementado".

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

#[test]
fn global_memory_status_preenche_os_4_campos_exigidos() {
    let mut m = new_machine();
    // MEMORYSTATUS de 32 bytes, dwLength = 0x20 (como o sb4.exe).
    m.mem.write_u32(BUF, 32).unwrap();
    assert_eq!(
        call(&mut m, "kernel32.dll", "GlobalMemoryStatus", &[BUF]),
        0
    );
    // Retorno void: o valor em eax é 0.
    assert_eq!(m.mem.read_u32(BUF).unwrap(), 32); // dwLength intacto
    let load = m.mem.read_u32(BUF + 4).unwrap();
    assert!(load <= 100, "dwMemoryLoad={load}");
    let total_phys = m.mem.read_u32(BUF + 8).unwrap();
    let avail_phys = m.mem.read_u32(BUF + 12).unwrap();
    let total_page = m.mem.read_u32(BUF + 16).unwrap();
    let avail_page = m.mem.read_u32(BUF + 20).unwrap();
    let total_virt = m.mem.read_u32(BUF + 24).unwrap();
    let avail_virt = m.mem.read_u32(BUF + 28).unwrap();
    // Os 4 campos que o jogo exige != 0.
    assert_ne!(avail_phys, 0, "dwAvailPhys");
    assert_ne!(total_page, 0, "dwTotalPageFile");
    assert_ne!(avail_page, 0, "dwAvailPageFile");
    assert_ne!(total_virt, 0, "dwTotalVirtual");
    // Coerência: disponível <= total em cada par.
    assert!(avail_phys <= total_phys);
    assert!(avail_page <= total_page);
    assert!(avail_virt <= total_virt);
    assert_ne!(total_phys, 0);
    assert_ne!(avail_virt, 0);
}

#[test]
fn global_memory_status_dwlength_curto_nao_escreve() {
    let mut m = new_machine();
    // dwLength < 32: o handler não toca nos campos (como GetVersionExA
    // com size < 148).
    m.mem.write_u32(BUF, 16).unwrap();
    m.mem.write_u32(BUF + 12, 0xDEAD_BEEF).unwrap();
    assert_eq!(
        call(&mut m, "kernel32.dll", "GlobalMemoryStatus", &[BUF]),
        0
    );
    assert_eq!(m.mem.read_u32(BUF + 12).unwrap(), 0xDEAD_BEEF);
}
