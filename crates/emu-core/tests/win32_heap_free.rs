//! Testes de integração: free-list real do heap do guest (round 6).
//!
//! `HeapFree` / `GlobalFree` / `free` / `CoTaskMemFree` / `VirtualFree` /
//! `FreeEnvironmentStringsA/W` devolvem o bloco à free-list
//! (`guest_free`), e o próximo `HeapAlloc` / `GlobalAlloc` / `malloc` /
//! `VirtualAlloc` do mesmo tamanho reutiliza o endereço. Também cobre
//! `HeapValidate` real, `HeapCreate`/`HeapDestroy` com handles distintos,
//! `GetDiskFreeSpaceExA` real (statvfs), `SetFileAttributesA` real,
//! `__dllonexit` com registro e `FreeLibrary` real.

use emu_api::hle::HleContext;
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

fn read_u64(m: &emu_core::Machine, addr: u32) -> u64 {
    let lo = m.mem.read_u32(addr).unwrap() as u64;
    let hi = m.mem.read_u32(addr + 4).unwrap() as u64;
    (hi << 32) | lo
}

#[test]
fn guest_free_reutiliza_bloco_exato() {
    let mut m = new_machine();
    let a1 = m.guest_alloc(100, 8);
    assert_ne!(a1, 0);
    assert!(m.is_live_alloc(a1));
    assert!(m.guest_free(a1));
    assert!(!m.is_live_alloc(a1));
    assert_eq!(m.heap_size(a1), 0);
    // Liberar de novo é falso (já liberado).
    assert!(!m.guest_free(a1));
    // Liberar um endereço que nunca foi alocado é falso.
    assert!(!m.guest_free(0x1234_5678));
    let a2 = m.guest_alloc(100, 8);
    assert_eq!(a2, a1);
    assert_eq!(m.heap_size(a2), 100);
    assert!(m.is_live_alloc(a2));
}

#[test]
fn guest_free_divide_bloco() {
    let mut m = new_machine();
    let a1 = m.guest_alloc(100, 8);
    assert!(m.guest_free(a1));
    let b1 = m.guest_alloc(40, 8);
    assert_eq!(b1, a1);
    // O resto (60 bytes a partir de a1+40; 40 % 8 == 0) é reutilizável.
    let b2 = m.guest_alloc(40, 8);
    assert_eq!(b2, a1 + 40);
    assert_eq!(m.heap_size(b1), 40);
    assert_eq!(m.heap_size(b2), 40);
}

#[test]
fn guest_free_coalesce_vizinhos() {
    let mut m = new_machine();
    let a1 = m.guest_alloc(64, 8);
    let a2 = m.guest_alloc(64, 8);
    assert_eq!(a2, a1 + 64);
    assert!(m.guest_free(a1));
    assert!(m.guest_free(a2));
    // Os dois blocos vizinhos coalesceram em 128 bytes.
    let b = m.guest_alloc(128, 8);
    assert_eq!(b, a1);
    assert_eq!(m.heap_size(b), 128);
}

#[test]
fn heap_free_via_hle_reutiliza() {
    let mut m = new_machine();
    let p = call(&mut m, "kernel32.dll", "HeapAlloc", &[0, 0, 0x100]);
    assert_ne!(p, 0);
    assert_eq!(call(&mut m, "kernel32.dll", "HeapSize", &[0, 0, p]), 0x100);
    assert_eq!(call(&mut m, "kernel32.dll", "HeapFree", &[0, 0, p]), 1);
    assert_eq!(call(&mut m, "kernel32.dll", "HeapSize", &[0, 0, p]), 0);
    let p2 = call(&mut m, "kernel32.dll", "HeapAlloc", &[0, 0, 0x100]);
    assert_eq!(p2, p);
    // HeapFree(NULL) é no-op com sucesso.
    assert_eq!(call(&mut m, "kernel32.dll", "HeapFree", &[0, 0, 0]), 1);
}

#[test]
fn heap_realloc_libera_bloco_antigo() {
    let mut m = new_machine();
    let p = call(&mut m, "kernel32.dll", "HeapAlloc", &[0, 0, 0x40]);
    assert_ne!(p, 0);
    // Escreve um marcador no bloco.
    m.mem.write_u32(p, 0xCAFEBABE).unwrap();
    let q = call(&mut m, "kernel32.dll", "HeapReAlloc", &[0, 0, p, 0x80]);
    assert_ne!(q, 0);
    assert_eq!(m.mem.read_u32(q).unwrap(), 0xCAFEBABE);
    // O bloco antigo foi liberado: o próximo alloc do mesmo tamanho o reusa.
    let r = call(&mut m, "kernel32.dll", "HeapAlloc", &[0, 0, 0x40]);
    assert_eq!(r, p);
}

#[test]
fn heap_validate_real() {
    let mut m = new_machine();
    let p = call(&mut m, "kernel32.dll", "HeapAlloc", &[0, 0, 0x40]);
    assert_ne!(p, 0);
    assert_eq!(call(&mut m, "kernel32.dll", "HeapValidate", &[0, 0, p]), 1);
    // NULL valida o heap inteiro.
    assert_eq!(call(&mut m, "kernel32.dll", "HeapValidate", &[0, 0, 0]), 1);
    // Ponteiro que nunca foi alocado é inválido.
    assert_eq!(
        call(&mut m, "kernel32.dll", "HeapValidate", &[0, 0, 0x1234_5678]),
        0
    );
    assert_eq!(call(&mut m, "kernel32.dll", "HeapFree", &[0, 0, p]), 1);
    // Bloco liberado é inválido.
    assert_eq!(call(&mut m, "kernel32.dll", "HeapValidate", &[0, 0, p]), 0);
}

#[test]
fn heap_create_destroy_handles_distintos() {
    let mut m = new_machine();
    let h1 = call(&mut m, "kernel32.dll", "HeapCreate", &[0, 0, 0]);
    let h2 = call(&mut m, "kernel32.dll", "HeapCreate", &[0, 0, 0]);
    assert_ne!(h1, 0);
    assert_ne!(h2, 0);
    assert_ne!(h1, h2);
    assert_ne!(h1, 0x00A0_0000);
    assert_ne!(h2, 0x00A0_0000);
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetProcessHeap", &[]),
        0x00A0_0000
    );
    assert_eq!(call(&mut m, "kernel32.dll", "HeapDestroy", &[h1]), 1);
    // Destruir de novo falha.
    assert_eq!(call(&mut m, "kernel32.dll", "HeapDestroy", &[h1]), 0);
    // O heap do processo não pode ser destruído.
    assert_eq!(
        call(&mut m, "kernel32.dll", "HeapDestroy", &[0x00A0_0000]),
        0
    );
    // O outro heap continua vivo.
    assert_eq!(call(&mut m, "kernel32.dll", "HeapDestroy", &[h2]), 1);
}

#[test]
fn virtual_free_release_reutiliza() {
    let mut m = new_machine();
    let addr = call(
        &mut m,
        "kernel32.dll",
        "VirtualAlloc",
        &[0, 0x2000, 0x1000, 0x04],
    );
    assert_ne!(addr, 0);
    assert_eq!(addr % 0x1000, 0);
    // MEM_RELEASE com dwSize != 0 falha.
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "VirtualFree",
            &[addr, 0x1000, 0x8000]
        ),
        0
    );
    // MEM_RELEASE com endereço desconhecido falha.
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "VirtualFree",
            &[0x1234_5000, 0, 0x8000]
        ),
        0
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "VirtualFree", &[addr, 0, 0x8000]),
        1
    );
    // O bloco volta à free-list: o próximo VirtualAlloc reutiliza.
    let addr2 = call(
        &mut m,
        "kernel32.dll",
        "VirtualAlloc",
        &[0, 0x2000, 0x1000, 0x04],
    );
    assert_eq!(addr2, addr);
}

#[test]
fn get_disk_free_space_ex_real() {
    let mut m = new_machine();
    let root = std::env::temp_dir();
    m.files.set_root(root);
    write_cstr(&mut m, BUF, "C:\\");
    let free_p = BUF + 0x100;
    let total_p = BUF + 0x108;
    let totalfree_p = BUF + 0x110;
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "GetDiskFreeSpaceExA",
            &[BUF, free_p, total_p, totalfree_p]
        ),
        1
    );
    let free = read_u64(&m, free_p);
    let total = read_u64(&m, total_p);
    let totalfree = read_u64(&m, totalfree_p);
    assert!(free > 0, "free={free}");
    assert!(total > 0, "total={total}");
    assert!(total >= free, "total={total} free={free}");
    assert_eq!(free, totalfree);
    // Não são os valores fixos antigos.
    assert_ne!(free, 0x1000_00000000);
    assert_ne!(total, 0x2000_00000000);
    // Com diretório NULL cai para a raiz do drive (também real).
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "GetDiskFreeSpaceExA",
            &[0, free_p, total_p, totalfree_p]
        ),
        1
    );
    assert!(read_u64(&m, free_p) > 0);
}

#[test]
fn set_file_attributes_real() {
    let dir = std::env::temp_dir().join(format!("mdg-attrs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("testfile.txt"), b"hello").unwrap();
    let mut m = new_machine();
    m.files.set_root(dir.clone());
    write_cstr(&mut m, BUF, "C:\\testfile.txt");
    // FILE_ATTRIBUTE_HIDDEN = 0x02.
    assert_eq!(
        call(&mut m, "kernel32.dll", "SetFileAttributesA", &[BUF, 0x02]),
        1
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetFileAttributesA", &[BUF]),
        0x02
    );
    // Case-insensitive: outra grafia lê o mesmo override.
    write_cstr(&mut m, BUF, "c:\\TESTFILE.txt");
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetFileAttributesA", &[BUF]),
        0x02
    );
    // GetFileAttributesExA também lê o override.
    let out = BUF + 0x100;
    write_cstr(&mut m, BUF, "C:\\testfile.txt");
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "GetFileAttributesExA",
            &[BUF, 0, out]
        ),
        1
    );
    assert_eq!(m.mem.read_u32(out).unwrap(), 0x02);
    // Caminho inexistente falha.
    write_cstr(&mut m, BUF, "C:\\naoexiste.txt");
    assert_eq!(
        call(&mut m, "kernel32.dll", "SetFileAttributesA", &[BUF, 0x02]),
        0
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dllonexit_registra() {
    let mut m = new_machine();
    assert_eq!(
        call(&mut m, "msvcrt.dll", "__dllonexit", &[0x1234, 0, 0]),
        0x1234
    );
    assert_eq!(
        call(&mut m, "msvcrt.dll", "__dllonexit", &[0x5678, 0, 0]),
        0x5678
    );
}

#[test]
fn free_library_real() {
    let mut m = new_machine();
    let h = m.load_library("foo.dll");
    assert_ne!(h, 0);
    assert_eq!(m.library_name(h).as_deref(), Some("foo.dll"));
    assert_eq!(call(&mut m, "kernel32.dll", "FreeLibrary", &[h]), 1);
    assert_eq!(m.library_name(h), None);
    assert_eq!(call(&mut m, "kernel32.dll", "FreeLibrary", &[h]), 0);
    // Handle que nunca existiu falha.
    assert_eq!(
        call(&mut m, "kernel32.dll", "FreeLibrary", &[0xDEAD_BEEF]),
        0
    );
}

#[test]
fn crt_free_e_cotaskmemfree_reutilizam() {
    let mut m = new_machine();
    // malloc/free do CRT (o malloc tem header de 8 bytes; o free entende).
    let p = call(&mut m, "msvcrt.dll", "malloc", &[64]);
    assert_ne!(p, 0);
    assert_eq!(call(&mut m, "msvcrt.dll", "free", &[p]), 0);
    let p2 = call(&mut m, "msvcrt.dll", "malloc", &[64]);
    assert_eq!(p2, p);
    // realloc libera o bloco antigo.
    let q = call(&mut m, "msvcrt.dll", "realloc", &[p2, 128]);
    assert_ne!(q, 0);
    let q2 = call(&mut m, "msvcrt.dll", "malloc", &[64]);
    assert_eq!(q2, p2);
    // CoTaskMemAlloc/CoTaskMemFree do ole32.
    let r = call(&mut m, "ole32.dll", "CoTaskMemAlloc", &[64]);
    assert_ne!(r, 0);
    assert_eq!(call(&mut m, "ole32.dll", "CoTaskMemFree", &[r]), 0);
    let r2 = call(&mut m, "ole32.dll", "CoTaskMemAlloc", &[64]);
    assert_eq!(r2, r);
}
