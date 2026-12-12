//! Testes de integração: kernel32 — diretório corrente real.
//!
//! `GetCurrentDirectoryA` / `SetCurrentDirectoryA` / `GetFullPathNameA`
//! (lote 1 do round 5). O CWD é um estático por processo
//! (`CURRENT_DIR` em `emu-win32-core`) — por isso UM teste sequencial,
//! como nos testes de input; rodar com `--test-threads=1`.

use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000;
const BUF: u32 = SCRATCH + 0x1000;
const PART: u32 = SCRATCH + 0x2000;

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

fn read_cstr(m: &emu_core::Machine, addr: u32) -> String {
    String::from_utf8_lossy(&m.mem.read_cstr(addr, 1024).unwrap()).into_owned()
}

fn get_cwd(m: &mut emu_core::Machine) -> (u32, String) {
    let n = call(
        m,
        "kernel32.dll",
        "GetCurrentDirectoryA",
        &[260, BUF],
    );
    (n, read_cstr(m, BUF))
}

fn set_cwd(m: &mut emu_core::Machine, path: &str) -> u32 {
    write_cstr(m, BUF, path);
    call(m, "kernel32.dll", "SetCurrentDirectoryA", &[BUF])
}

fn full_path(m: &mut emu_core::Machine, input: &str) -> (u32, String, u32) {
    write_cstr(m, BUF, input);
    m.mem.write_u32(PART, 0xDEAD_BEEF).unwrap();
    let n = call(
        m,
        "kernel32.dll",
        "GetFullPathNameA",
        &[BUF, 260, BUF + 0x800, PART],
    );
    let part = m.mem.read_u32(PART).unwrap();
    (n, read_cstr(m, BUF + 0x800), part)
}

fn last_error(m: &mut emu_core::Machine) -> u32 {
    call(m, "kernel32.dll", "GetLastError", &[])
}

#[test]
fn kernel32_current_directory_and_full_path() {
    // Raiz do VFS num diretório temporário com subdiretórios reais.
    let root = std::env::temp_dir().join(format!(
        "mdg-emu-test-cwd-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("data").join("levels")).unwrap();
    std::fs::create_dir_all(root.join("other")).unwrap();

    let mut m = new_machine();
    m.files.set_root(root.clone());

    // CWD inicial: o diretório do executável (module_path padrão
    // `C:\game\game.exe`).
    assert_eq!(get_cwd(&mut m), (7, "C:\\game".to_string()));
    // Buffer pequeno demais / NULL: devolve o necessário (com o NUL).
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetCurrentDirectoryA", &[4, BUF]),
        8
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetCurrentDirectoryA", &[0, 0]),
        8
    );

    // Raiz, relativo, `..` (sem sair da raiz).
    assert_eq!(set_cwd(&mut m, "C:\\"), 1);
    assert_eq!(get_cwd(&mut m), (3, "C:\\".to_string()));
    assert_eq!(set_cwd(&mut m, "data"), 1);
    assert_eq!(get_cwd(&mut m), (7, "C:\\data".to_string()));
    assert_eq!(set_cwd(&mut m, "levels"), 1);
    assert_eq!(get_cwd(&mut m), (14, "C:\\data\\levels".to_string()));
    assert_eq!(set_cwd(&mut m, ".."), 1);
    assert_eq!(get_cwd(&mut m), (7, "C:\\data".to_string()));
    assert_eq!(set_cwd(&mut m, "..\\.."), 1);
    assert_eq!(get_cwd(&mut m), (3, "C:\\".to_string()));

    // Diretório inexistente: 0 + ERROR_PATH_NOT_FOUND (3).
    assert_eq!(set_cwd(&mut m, "C:\\nope"), 0);
    assert_eq!(last_error(&mut m), 3);
    assert_eq!(set_cwd(&mut m, ""), 0);
    assert_eq!(last_error(&mut m), 3);
    // Arquivo não é diretório: `data` existe, mas criar um arquivo e
    // tentar entrar nele falha.
    std::fs::write(root.join("um_arquivo.txt"), b"x").unwrap();
    assert_eq!(set_cwd(&mut m, "C:\\um_arquivo.txt"), 0);
    assert_eq!(last_error(&mut m), 3);

    // O diretório do executável (`C:\game`) É a raiz do VFS — existe.
    assert_eq!(set_cwd(&mut m, "C:\\game"), 1);
    assert_eq!(get_cwd(&mut m), (7, "C:\\game".to_string()));
    // E os subdiretórios dele mapeiam para a raiz.
    assert_eq!(set_cwd(&mut m, "C:\\game\\data"), 1);
    assert_eq!(get_cwd(&mut m), (12, "C:\\game\\data".to_string()));
    assert_eq!(set_cwd(&mut m, "C:\\game\\other"), 1);

    // GetFullPathNameA com o CWD em `C:\game\other`.
    let (n, s, part) = full_path(&mut m, "foo.txt");
    assert_eq!((n, s.as_str()), (21, "C:\\game\\other\\foo.txt"));
    assert_eq!(read_cstr(&m, part), "foo.txt");
    let (n, s, _) = full_path(&mut m, "..\\bar.dat");
    assert_eq!((n, s.as_str()), (15, "C:\\game\\bar.dat"));
    let (n, s, part) = full_path(&mut m, "C:\\x\\y.txt");
    assert_eq!((n, s.as_str()), (10, "C:\\x\\y.txt"));
    assert_eq!(read_cstr(&m, part), "y.txt");
    // Drive diferente do CWD: relativo à raiz dele.
    let (n, s, _) = full_path(&mut m, "D:z.txt");
    assert_eq!((n, s.as_str()), (8, "D:\\z.txt"));
    // Absoluto na raiz do drive do CWD, `.` e `/`.
    let (n, s, _) = full_path(&mut m, "\\abs.txt");
    assert_eq!((n, s.as_str()), (10, "C:\\abs.txt"));
    let (n, s, _) = full_path(&mut m, "././x.txt");
    assert_eq!((n, s.as_str()), (19, "C:\\game\\other\\x.txt"));
    let (n, s, _) = full_path(&mut m, "a/b/c.txt");
    assert_eq!((n, s.as_str()), (23, "C:\\game\\other\\a\\b\\c.txt"));
    // `C:` sozinho = o CWD do drive C.
    let (n, s, _) = full_path(&mut m, "C:");
    assert_eq!((n, s.as_str()), (13, "C:\\game\\other"));

    // Buffer pequeno demais: devolve o necessário, sem escrever.
    write_cstr(&mut m, BUF, "foo.txt");
    write_cstr(&mut m, BUF + 0x800, "XXXX");
    let n = call(
        &mut m,
        "kernel32.dll",
        "GetFullPathNameA",
        &[BUF, 4, BUF + 0x800, 0],
    );
    assert_eq!(n, 22); // `C:\game\other\foo.txt` + NUL
    assert_eq!(read_cstr(&m, BUF + 0x800), "XXXX");
    // Buffer NULL: devolve o necessário.
    write_cstr(&mut m, BUF, "foo.txt");
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "GetFullPathNameA",
            &[BUF, 260, 0, 0]
        ),
        22
    );
    // Nome vazio: 0.
    write_cstr(&mut m, BUF, "");
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "GetFullPathNameA",
            &[BUF, 260, BUF + 0x800, 0]
        ),
        0
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn kernel32_environment_block() {
    let mut m = new_machine();

    // Default semeado: SystemRoot existe sem ninguém ter setado.
    write_cstr(&mut m, BUF, "SystemRoot");
    let n = call(
        &mut m,
        "kernel32.dll",
        "GetEnvironmentVariableA",
        &[BUF, BUF + 0x800, 260],
    );
    assert_eq!(n, 10);
    assert_eq!(read_cstr(&m, BUF + 0x800), "C:\\WINDOWS");
    // Variável inexistente: 0.
    write_cstr(&mut m, BUF, "NOPE_VAR_XYZ");
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "GetEnvironmentVariableA",
            &[BUF, BUF + 0x800, 260]
        ),
        0
    );

    // Set/get/delete via kernel32.
    write_cstr(&mut m, BUF, "MEU_TESTE");
    write_cstr(&mut m, BUF + 0x400, "42");
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "SetEnvironmentVariableA",
            &[BUF, BUF + 0x400]
        ),
        1
    );
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "GetEnvironmentVariableA",
            &[BUF, BUF + 0x800, 260]
        ),
        2
    );
    assert_eq!(read_cstr(&m, BUF + 0x800), "42");
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "SetEnvironmentVariableA",
            &[BUF, 0]
        ),
        1
    );
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "GetEnvironmentVariableA",
            &[BUF, BUF + 0x800, 260]
        ),
        0
    );

    // Bloco ANSI: contém o default e termina com NUL duplo.
    let addr = call(&mut m, "kernel32.dll", "GetEnvironmentStringsA", &[]);
    assert_ne!(addr, 0);
    let mut raw = vec![0u8; 4096];
    m.mem.read(addr, &mut raw).unwrap();
    let mut entries: Vec<String> = Vec::new();
    let mut i = 0;
    loop {
        let end = raw[i..].iter().position(|&b| b == 0).unwrap() + i;
        if end == i {
            break;
        }
        entries.push(String::from_utf8_lossy(&raw[i..end]).into_owned());
        i = end + 1;
    }
    assert!(
        entries.iter().any(|e| e == "SystemRoot=C:\\WINDOWS"),
        "entries={entries:?}"
    );
    assert!(entries.iter().any(|e| e == "TEMP=C:\\WINDOWS\\TEMP"));

    // Bloco wide: o mesmo conteúdo em UTF-16.
    let waddr = call(&mut m, "kernel32.dll", "GetEnvironmentStringsW", &[]);
    assert_ne!(waddr, 0);
    let mut wraw = vec![0u8; 2048];
    m.mem.read(waddr, &mut wraw).unwrap();
    let units: Vec<u16> = wraw
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let mut wentries: Vec<String> = Vec::new();
    let mut j = 0;
    loop {
        let end = units[j..].iter().position(|&u| u == 0).unwrap() + j;
        if end == j {
            break;
        }
        wentries.push(String::from_utf16_lossy(&units[j..end]));
        j = end + 1;
    }
    assert!(
        wentries.iter().any(|e| e == "SystemRoot=C:\\WINDOWS"),
        "wentries={wentries:?}"
    );
}

#[test]
fn kernel32_misc_real() {
    let mut m = new_machine();

    // CompareStringW: espelho wide do A.
    let write_wide = |m: &mut emu_core::Machine, addr: u32, s: &str| {
        let units: Vec<u16> = s.encode_utf16().collect();
        for (i, u) in units.iter().enumerate() {
            m.mem.write_u16(addr + i as u32 * 2, *u).unwrap();
        }
        m.mem.write_u16(addr + units.len() as u32 * 2, 0).unwrap();
    };
    write_wide(&mut m, BUF, "abc");
    write_wide(&mut m, BUF + 0x100, "abd");
    write_wide(&mut m, BUF + 0x200, "abc");
    // CompareStringW(Locale, flags, s1, cch1, s2, cch2); cch -1 = NUL.
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "CompareStringW",
            &[0x0409, 0, BUF, 0xFFFF_FFFF, BUF + 0x100, 0xFFFF_FFFF]
        ),
        1
    );
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "CompareStringW",
            &[0x0409, 0, BUF, 0xFFFF_FFFF, BUF + 0x200, 0xFFFF_FFFF]
        ),
        2
    );
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "CompareStringW",
            &[0x0409, 0, BUF + 0x100, 0xFFFF_FFFF, BUF, 0xFFFF_FFFF]
        ),
        3
    );
    // Com comprimentos explícitos: "ab" == "ab" mesmo com o resto diferente.
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "CompareStringW",
            &[0x0409, 0, BUF, 2, BUF + 0x100, 2]
        ),
        2
    );

    // IsBadCodePtr: mapeado → 0, não-mapeado → 1.
    assert_eq!(
        call(&mut m, "kernel32.dll", "IsBadCodePtr", &[STACK]),
        0
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "IsBadCodePtr", &[0x7000_0000]),
        1
    );

    // GetExitCodeProcess: -1 (processo corrente) → STILL_ACTIVE (259).
    m.mem.write_u32(BUF, 0).unwrap();
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "GetExitCodeProcess",
            &[0xFFFF_FFFF, BUF]
        ),
        1
    );
    assert_eq!(m.mem.read_u32(BUF).unwrap(), 259);
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "GetExitCodeProcess",
            &[0x1234, BUF]
        ),
        0
    );
    assert_eq!(last_error(&mut m), 6);

    // GetExitCodeThread: a thread principal (handle 0) está rodando → 259.
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "GetExitCodeThread",
            &[0, BUF]
        ),
        1
    );
    assert_eq!(m.mem.read_u32(BUF).unwrap(), 259);
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "GetExitCodeThread",
            &[0x9999, BUF]
        ),
        0
    );
    assert_eq!(last_error(&mut m), 6);

    // SetThreadLocale devolve a anterior; GetThreadLocale lê a guardada.
    assert_eq!(
        call(&mut m, "kernel32.dll", "SetThreadLocale", &[0x040C]),
        0x0409
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetThreadLocale", &[]),
        0x040C
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "SetThreadLocale", &[0x0409]),
        0x040C
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetThreadLocale", &[]),
        0x0409
    );

    // GetStartupInfoA: cb=68, desktop, display, flags.
    call(&mut m, "kernel32.dll", "GetStartupInfoA", &[BUF]);
    assert_eq!(m.mem.read_u32(BUF).unwrap(), 68);
    let desktop = m.mem.read_u32(BUF + 8).unwrap();
    assert_ne!(desktop, 0);
    assert_eq!(read_cstr(&m, desktop), "WinSta0\\Default");
    assert_eq!(m.mem.read_u32(BUF + 24).unwrap(), 1024);
    assert_eq!(m.mem.read_u32(BUF + 28).unwrap(), 768);
    assert_eq!(m.mem.read_u32(BUF + 44).unwrap(), 1); // STARTF_USESHOWWINDOW
    assert_eq!(m.mem.read_u32(BUF + 48).unwrap(), 1); // SW_SHOWNORMAL
    // GetStartupInfoW: o mesmo, com o desktop em wide.
    call(&mut m, "kernel32.dll", "GetStartupInfoW", &[BUF]);
    assert_eq!(m.mem.read_u32(BUF).unwrap(), 68);
    let wdesktop = m.mem.read_u32(BUF + 8).unwrap();
    assert_ne!(wdesktop, 0);
    let mut wunits = Vec::new();
    for i in 0..32 {
        let u = m.mem.read_u16(wdesktop + i * 2).unwrap();
        if u == 0 {
            break;
        }
        wunits.push(u);
    }
    assert_eq!(String::from_utf16_lossy(&wunits), "WinSta0\\Default");
}

#[test]
fn kernel32_real_clock() {
    let mut m = new_machine();

    // GetSystemTime: ano/mês/dia/hora plausíveis e próximos do relógio do host.
    call(&mut m, "kernel32.dll", "GetSystemTime", &[BUF]);
    let mut st = [0u16; 8];
    for (i, v) in st.iter_mut().enumerate() {
        *v = m.mem.read_u16(BUF + i as u32 * 2).unwrap();
    }
    let (year, month, dow, day, hour, min, sec, _ms) =
        (st[0], st[1], st[2], st[3], st[4], st[5], st[6], st[7]);
    let host_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let host_year = 1970 + (host_secs / 31_556_952) as u16; // aproximação suficiente p/ o teste
    assert!(year >= 2026 && year <= host_year + 1, "year={year}");
    assert!((1..=12).contains(&month), "month={month}");
    assert!((1..=31).contains(&day), "day={day}");
    assert!(dow < 7, "dow={dow}");
    assert!(hour < 24 && min < 60 && sec < 60);

    // GetLocalTime = GetSystemTime (UTC, sem fuso do host).
    call(&mut m, "kernel32.dll", "GetLocalTime", &[BUF + 0x100]);
    let mut st2 = [0u16; 8];
    for (i, v) in st2.iter_mut().enumerate() {
        *v = m.mem.read_u16(BUF + 0x100 + i as u32 * 2).unwrap();
    }
    assert_eq!(st[0..7], st2[0..7]);

    // GetSystemTimeAsFileTime: a menos de 60 s do relógio do host.
    call(&mut m, "kernel32.dll", "GetSystemTimeAsFileTime", &[BUF]);
    let lo = m.mem.read_u32(BUF).unwrap() as u64;
    let hi = m.mem.read_u32(BUF + 4).unwrap() as u64;
    let ft = lo | (hi << 32);
    let ft_secs = ft / 10_000_000 - 11_644_473_600;
    let diff = ft_secs.abs_diff(host_secs);
    assert!(diff <= 60, "FILETIME a {diff}s do host");

    // GetTimeZoneInformation: 172 bytes zerados (UTC), retorna 0.
    for i in 0..43 {
        m.mem.write_u32(BUF + i * 4, 0xDEAD_BEEF).unwrap();
    }
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetTimeZoneInformation", &[BUF]),
        0
    );
    for i in 0..43 {
        assert_eq!(m.mem.read_u32(BUF + i * 4).unwrap(), 0, "dword {i}");
    }
}

#[test]
fn kernel32_fls_pointer_metrics() {
    let mut m = new_machine();

    // FLS: espaço próprio, separado do TLS.
    let fls = call(&mut m, "kernel32.dll", "FlsAlloc", &[0]);
    assert!(fls < 128, "fls={fls}");
    assert_eq!(
        call(&mut m, "kernel32.dll", "FlsSetValue", &[fls, 0x1234_5678]),
        1
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "FlsGetValue", &[fls]),
        0x1234_5678
    );
    // O TLS é outro espaço: escrever nele não afeta o FLS.
    let tls = call(&mut m, "kernel32.dll", "TlsAlloc", &[]);
    assert_eq!(
        call(&mut m, "kernel32.dll", "TlsSetValue", &[tls, 0xAAAA_BBBB]),
        1
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "FlsGetValue", &[fls]),
        0x1234_5678
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "TlsGetValue", &[tls]),
        0xAAAA_BBBB
    );
    assert_eq!(call(&mut m, "kernel32.dll", "FlsFree", &[fls]), 1);
    assert_eq!(call(&mut m, "kernel32.dll", "FlsGetValue", &[fls]), 0);
    // Índice liberado é realocado.
    assert_eq!(call(&mut m, "kernel32.dll", "FlsAlloc", &[0]), fls);
    assert_eq!(call(&mut m, "kernel32.dll", "FlsFree", &[fls]), 1);
    // Índice fora da faixa: falha.
    assert_eq!(
        call(&mut m, "kernel32.dll", "FlsSetValue", &[200, 1]),
        0
    );

    // Encode/DecodePointer: XOR com o cookie, round-trip exato.
    assert_eq!(
        call(&mut m, "kernel32.dll", "EncodePointer", &[0x1234_5678]),
        0x1234_5678 ^ 0x5A17_C00C
    );
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "DecodePointer",
            &[0x1234_5678 ^ 0x5A17_C00C]
        ),
        0x1234_5678
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "EncodePointer", &[0]),
        0x5A17_C00C
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "DecodePointer", &[0x5A17_C00C]),
        0
    );

    // GetSystemMetrics (kernel32): a tabela do user32.
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetSystemMetrics", &[0]),
        1024
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetSystemMetrics", &[1]),
        768
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetSystemMetrics", &[4]),
        24
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetSystemMetrics", &[16]),
        1
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetSystemMetrics", &[43]),
        2
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetSystemMetrics", &[99]),
        0
    );
}

#[test]
fn kernel32_sync_and_filetype() {
    let root = std::env::temp_dir().join(format!(
        "mdg-emu-test-ft-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("um_arquivo.txt"), b"conteudo").unwrap();

    let mut m = new_machine();
    m.files.set_root(root.clone());

    // CreateEventA + SetEvent + ResetEvent (observado via WaitForSingleObject).
    write_cstr(&mut m, BUF, "MEU_EVENTO");
    let ev = call(
        &mut m,
        "kernel32.dll",
        "CreateEventA",
        &[0, 1, 0, BUF],
    );
    assert_ne!(ev, 0);
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForSingleObject", &[ev, 0]),
        0x102 // WAIT_TIMEOUT — ainda não sinalizado
    );
    assert_eq!(call(&mut m, "kernel32.dll", "SetEvent", &[ev]), 1);
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForSingleObject", &[ev, 0]),
        0 // WAIT_OBJECT_0 — sinalizado
    );
    assert_eq!(call(&mut m, "kernel32.dll", "ResetEvent", &[ev]), 1);
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForSingleObject", &[ev, 0]),
        0x102 // de novo não sinalizado
    );

    // ResetEvent num semáforo e num handle inválido: 0 + ERROR_INVALID_HANDLE.
    let sem = call(
        &mut m,
        "kernel32.dll",
        "CreateSemaphoreA",
        &[0, 1, 5, 0],
    );
    assert_ne!(sem, 0);
    assert_eq!(call(&mut m, "kernel32.dll", "ResetEvent", &[sem]), 0);
    assert_eq!(last_error(&mut m), 6);
    assert_eq!(call(&mut m, "kernel32.dll", "ResetEvent", &[0x9999]), 0);
    assert_eq!(last_error(&mut m), 6);

    // OpenEventA acha o evento pelo nome; nome inexistente falha.
    write_cstr(&mut m, BUF, "MEU_EVENTO");
    assert_eq!(
        call(&mut m, "kernel32.dll", "OpenEventA", &[0, 0, BUF]),
        ev
    );
    write_cstr(&mut m, BUF, "NAO_EXISTE");
    assert_eq!(
        call(&mut m, "kernel32.dll", "OpenEventA", &[0, 0, BUF]),
        0
    );
    assert_eq!(last_error(&mut m), 2);

    // GetFileType: std handle → CHAR (2), arquivo → DISK (1),
    // sync → UNKNOWN (0), inválido → 0 + ERROR_INVALID_HANDLE.
    let stdout = call(&mut m, "kernel32.dll", "GetStdHandle", &[0xFFFF_FFF5]);
    assert_eq!(stdout, 0xF000_0011);
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetFileType", &[stdout]),
        2
    );
    write_cstr(&mut m, BUF, "um_arquivo.txt");
    let f = call(
        &mut m,
        "kernel32.dll",
        "CreateFileA",
        &[BUF, 0x8000_0000, 0, 0, 3, 0, 0],
    );
    assert_ne!(f, 0);
    assert_eq!(call(&mut m, "kernel32.dll", "GetFileType", &[f]), 1);
    assert_eq!(call(&mut m, "kernel32.dll", "GetFileType", &[ev]), 0);
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetFileType", &[0x9999]),
        0
    );
    assert_eq!(last_error(&mut m), 6);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn kernel32_priorities_filters_matherr() {
    let mut m = new_machine();

    // SetPriorityClass / GetPriorityClass (default NORMAL 0x20).
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetPriorityClass", &[0xFFFF_FFFF]),
        0x20
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "SetPriorityClass", &[0xFFFF_FFFF, 0x80]),
        1
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetPriorityClass", &[0xFFFF_FFFF]),
        0x80
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "SetPriorityClass", &[0xFFFF_FFFF, 0x999]),
        0
    );
    assert_eq!(last_error(&mut m), 87);
    // Classe inválida não muda o valor guardado.
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetPriorityClass", &[0xFFFF_FFFF]),
        0x80
    );

    // SetThreadPriority / GetThreadPriority (main thread = handle 0).
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetThreadPriority", &[0]),
        0
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "SetThreadPriority", &[0, 2]),
        1
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetThreadPriority", &[0]),
        2
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "SetThreadPriority", &[0, 16]),
        0
    );
    assert_eq!(last_error(&mut m), 87);
    assert_eq!(
        call(&mut m, "kernel32.dll", "SetThreadPriority", &[0x9999, 0]),
        0
    );
    assert_eq!(last_error(&mut m), 6);

    // SetUnhandledExceptionFilter devolve o anterior; sem filtro,
    // UnhandledExceptionFilter devolve EXCEPTION_CONTINUE_SEARCH (1).
    assert_eq!(
        call(&mut m, "kernel32.dll", "SetUnhandledExceptionFilter", &[0x1234]),
        0
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "SetUnhandledExceptionFilter", &[0x5678]),
        0x1234
    );
    // O filtro 0x5678 não é código válido — não o chamar; restaurar 0.
    assert_eq!(
        call(&mut m, "kernel32.dll", "SetUnhandledExceptionFilter", &[0]),
        0x5678
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "UnhandledExceptionFilter", &[0]),
        1
    );

    // __setusermatherr devolve o anterior.
    assert_eq!(
        call(&mut m, "msvcrt.dll", "__setusermatherr", &[0x1111]),
        0
    );
    assert_eq!(
        call(&mut m, "msvcrt.dll", "__setusermatherr", &[0x2222]),
        0x1111
    );

    // _controlfp: aplica a máscara e devolve a anterior.
    let cw0 = call(&mut m, "msvcrt.dll", "_controlfp", &[0, 0]);
    assert_eq!(cw0, 0x0008_001F);
    assert_eq!(
        call(&mut m, "msvcrt.dll", "_controlfp", &[0x1234, 0x00FF]),
        0x0008_001F
    );
    assert_eq!(
        call(&mut m, "msvcrt.dll", "_controlfp", &[0, 0]),
        0x0008_0034
    );

    // SetHandleCount devolve o número pedido; CancelIo devolve 1.
    assert_eq!(
        call(&mut m, "kernel32.dll", "SetHandleCount", &[32]),
        32
    );
    assert_eq!(call(&mut m, "kernel32.dll", "CancelIo", &[0]), 1);
}

#[test]
fn kernel32_locale_and_virtual_memory() {
    let mut m = new_machine();

    // GetLocaleInfoA: nomes de dias/meses, AM/PM, moeda, formato de hora.
    let out = SCRATCH;
    let read = |m: &emu_core::Machine| read_cstr(m, SCRATCH);
    // LOCALE_SDAYNAME1 (0x2A) = "Sunday".
    let n = call(
        &mut m,
        "kernel32.dll",
        "GetLocaleInfoA",
        &[0x0409, 0x2A, out, 64],
    );
    assert_eq!(n, 7);
    assert_eq!(read(&m), "Sunday");
    // LOCALE_S1159 (0x28) = "AM", LOCALE_S2359 (0x29) = "PM".
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetLocaleInfoA", &[0x0409, 0x28, out, 64]),
        3
    );
    assert_eq!(read(&m), "AM");
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetLocaleInfoA", &[0x0409, 0x29, out, 64]),
        3
    );
    assert_eq!(read(&m), "PM");
    // LOCALE_SCURRENCY (0x14) = "$", LOCALE_SSHORTDATE (0x1F) = "M/d/yyyy",
    // LOCALE_STIMEFORMAT (0x1003) = "h:mm:ss tt".
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetLocaleInfoA", &[0x0409, 0x14, out, 64]),
        2
    );
    assert_eq!(read(&m), "$");
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetLocaleInfoA", &[0x0409, 0x1F, out, 64]),
        9
    );
    assert_eq!(read(&m), "M/d/yyyy");
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "GetLocaleInfoA",
            &[0x0409, 0x1003, out, 64]
        ),
        11
    );
    assert_eq!(read(&m), "h:mm:ss tt");
    // Buffer curto: 0 + ERROR_INSUFFICIENT_BUFFER, nada escrito.
    m.mem.write(SCRATCH, b"XXXX\0").unwrap();
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetLocaleInfoA", &[0x0409, 0x2A, out, 4]),
        0
    );
    assert_eq!(last_error(&mut m), 122);
    assert_eq!(read(&m), "XXXX");
    // cchData = 0 devolve o tamanho necessário (incl. NUL).
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetLocaleInfoA", &[0x0409, 0x2A, 0, 0]),
        7
    );

    // VirtualProtect / VirtualQuery na pilha (0x0030_0000, mapeada).
    let old_ptr = SCRATCH;
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "VirtualProtect",
            &[STACK, 4096, 0x02, old_ptr]
        ),
        1
    );
    assert_eq!(m.mem.read_u32(old_ptr).unwrap(), 0x04); // era PAGE_READWRITE
    let mbi = SCRATCH + 0x100;
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "VirtualQuery",
            &[STACK, mbi, 28]
        ),
        28
    );
    assert_eq!(m.mem.read_u32(mbi).unwrap(), STACK & !0xFFF); // BaseAddress
    assert_eq!(m.mem.read_u32(mbi + 8).unwrap(), 0x02); // AllocationProtect
    assert_eq!(m.mem.read_u32(mbi + 16).unwrap(), 0x1000); // MEM_COMMIT
    assert_eq!(m.mem.read_u32(mbi + 20).unwrap(), 0x02); // Protect
    assert_eq!(m.mem.read_u32(mbi + 24).unwrap(), 0x20000); // MEM_PRIVATE
    // Segunda proteção: a antiga lida de volta é a que foi pedida.
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "VirtualProtect",
            &[STACK, 4096, 0x04, old_ptr]
        ),
        1
    );
    assert_eq!(m.mem.read_u32(old_ptr).unwrap(), 0x02);
    // Endereço não mapeado: VirtualProtect falha, VirtualQuery devolve 0.
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "VirtualProtect",
            &[0x0FFF_0000, 4096, 0x02, old_ptr]
        ),
        0
    );
    assert_eq!(last_error(&mut m), 487);
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "VirtualQuery",
            &[0x0FFF_0000, mbi, 28]
        ),
        0
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "VirtualQuery", &[STACK, mbi, 27]),
        0
    );
}

/// Valores fixos de `GlobalMemoryStatus` (contrato do lote SpongeBob):
/// struct de 32 bytes com dwLength=32 e os totais documentados no
/// handler. Ponteiro NULL não escreve nada.
#[test]
fn global_memory_status_preenche_struct_fixa() {
    let mut m = new_machine();
    let p = BUF;
    call(&mut m, "kernel32.dll", "GlobalMemoryStatus", &[p]);
    let esperado = [
        32u32,
        50,
        0x2000_0000,
        0x1000_0000,
        0x4000_0000,
        0x3000_0000,
        0x7FFF_0000,
        0x7FFE_0000,
    ];
    for (i, v) in esperado.iter().enumerate() {
        assert_eq!(m.mem.read_u32(p + 4 * i as u32).unwrap(), *v, "campo {i}");
    }
    assert_eq!(call(&mut m, "kernel32.dll", "SetStdHandle", &[0xFFFF_FFF5u32, 0x1234]), 1);
    assert_eq!(call(&mut m, "kernel32.dll", "SetStdHandle", &[0, 0]), 1);
}

/// `WaitForMultipleObjects` (importado pelo binkw32.dll): poll com
/// timeout 0 sobre eventos; o sinalizado consome e devolve
/// WAIT_OBJECT_0+índice; nenhum sinalizado devolve WAIT_TIMEOUT.
#[test]
fn wait_for_multiple_objects_poll() {
    let mut m = new_machine();
    let e1 = call(&mut m, "kernel32.dll", "CreateEventA", &[0, 0, 0, 0]);
    let e2 = call(&mut m, "kernel32.dll", "CreateEventA", &[0, 0, 0, 0]);
    assert_ne!(e1, 0);
    assert_ne!(e2, 0);
    m.mem.write_u32(BUF, e1).unwrap();
    m.mem.write_u32(BUF + 4, e2).unwrap();
    // Nenhum sinalizado, timeout 0.
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForMultipleObjects", &[2, BUF, 0, 0]),
        0x102
    );
    // Sinaliza o segundo: índice 1, consumido (auto-reset).
    assert_eq!(call(&mut m, "kernel32.dll", "SetEvent", &[e2]), 1);
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForMultipleObjects", &[2, BUF, 0, 0]),
        1
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForMultipleObjects", &[2, BUF, 0, 0]),
        0x102
    );
    // nCount 0 é WAIT_FAILED.
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForMultipleObjects", &[0, BUF, 0, 0]),
        0xFFFF_FFFF
    );
}
