//! Testes de integração: ole32 `CoGetMalloc` + `IMalloc` e
//! `CoTaskMemRealloc`.
//!
//! O `launch.exe` do Antz (VB6) pede o alocador de tarefa com
//! `CoGetMalloc(MEMCTX_TASK, &pMalloc)`; sem ele o loader falha com
//! `import não implementado: ole32.dll!CoGetMalloc`.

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

/// Chama um método do `IMalloc` pelo dispatch (mesmo contrato do
/// `d3d8::dispatch` usado nos testes de DirectSound).
fn im(m: &mut emu_core::Machine, index: usize, this: u32, args: [u32; 8]) -> (u32, u32) {
    emu_core::imalloc::dispatch(m, index, this, &args).unwrap()
}

const IID_IUNKNOWN: [u8; 16] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];
const IID_IMALLOC: [u8; 16] = [
    0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

/// `CoGetMalloc(MEMCTX_TASK, out)` e lê o `this` de `out`.
fn get_malloc(m: &mut emu_core::Machine) -> (u32, u32) {
    let hr = call(m, "ole32.dll", "CoGetMalloc", &[1, SCRATCH + 0x40]);
    (hr, m.mem.read_u32(SCRATCH + 0x40).unwrap())
}

#[test]
fn co_get_malloc_returns_task_allocator() {
    let mut m = new_machine();
    let (hr, obj) = get_malloc(&mut m);
    assert_eq!(hr, 0); // S_OK
    assert_ne!(obj, 0);
    let o = m.com.by_this(obj).unwrap();
    assert_eq!(o.kind, "IMalloc");
    assert_eq!(o.refcount, 1);
    assert_eq!(o.methods.len(), 9);
    // Cada chamada cria um objeto novo (sem estado por-objeto).
    let (hr2, obj2) = get_malloc(&mut m);
    assert_eq!(hr2, 0);
    assert_ne!(obj2, 0);
    assert_ne!(obj2, obj);
    // Contexto diferente de MEMCTX_TASK (1) -> E_INVALIDARG, *ppv = NULL.
    let hr = call(&mut m, "ole32.dll", "CoGetMalloc", &[2, SCRATCH + 0x40]);
    assert_eq!(hr, 0x8007_0057);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x40).unwrap(), 0);
    let hr = call(&mut m, "ole32.dll", "CoGetMalloc", &[0, SCRATCH + 0x40]);
    assert_eq!(hr, 0x8007_0057);
    // ppMalloc NULL -> E_POINTER.
    let hr = call(&mut m, "ole32.dll", "CoGetMalloc", &[1, 0]);
    assert_eq!(hr, 0x8000_4003);
}

#[test]
fn imalloc_alloc_free_getsize_didalloc() {
    let mut m = new_machine();
    let (_, this) = get_malloc(&mut m);
    // Alloc(64) -> ponteiro válido, GetSize 64, DidAlloc 1.
    let (p, _) = im(&mut m, 3, this, [64, 0, 0, 0, 0, 0, 0, 0]);
    assert_ne!(p, 0);
    assert_eq!(im(&mut m, 6, this, [p, 0, 0, 0, 0, 0, 0, 0]).0, 64);
    assert_eq!(im(&mut m, 7, this, [p, 0, 0, 0, 0, 0, 0, 0]).0, 1);
    // Realloc(64 -> 128) preserva o conteúdo e libera o bloco antigo.
    let pattern: Vec<u8> = (0u8..64).collect();
    m.mem.write(p, &pattern).unwrap();
    let (q, _) = im(&mut m, 4, this, [p, 128, 0, 0, 0, 0, 0, 0]);
    assert_ne!(q, 0);
    assert_ne!(q, p);
    assert_eq!(im(&mut m, 6, this, [q, 0, 0, 0, 0, 0, 0, 0]).0, 128);
    assert_eq!(im(&mut m, 7, this, [q, 0, 0, 0, 0, 0, 0, 0]).0, 1);
    assert_eq!(im(&mut m, 7, this, [p, 0, 0, 0, 0, 0, 0, 0]).0, 0);
    assert_eq!(im(&mut m, 6, this, [p, 0, 0, 0, 0, 0, 0, 0]).0, 0);
    let mut back = [0u8; 64];
    m.mem.read(q, &mut back).unwrap();
    assert_eq!(back, pattern.as_slice());
    // Realloc(NULL, 32) comporta-se como Alloc.
    let (r, _) = im(&mut m, 4, this, [0, 32, 0, 0, 0, 0, 0, 0]);
    assert_ne!(r, 0);
    assert_eq!(im(&mut m, 6, this, [r, 0, 0, 0, 0, 0, 0, 0]).0, 32);
    // Realloc de ponteiro inválido -> NULL (e não crasha).
    assert_eq!(
        im(&mut m, 4, this, [0xDEAD_BEEF, 32, 0, 0, 0, 0, 0, 0]).0,
        0
    );
    // Free(NULL) é no-op; Free libera; GetSize/DidAlloc depois = 0.
    assert_eq!(im(&mut m, 5, this, [0, 0, 0, 0, 0, 0, 0, 0]).0, 0);
    assert_eq!(im(&mut m, 5, this, [r, 0, 0, 0, 0, 0, 0, 0]).0, 0);
    assert_eq!(im(&mut m, 7, this, [r, 0, 0, 0, 0, 0, 0, 0]).0, 0);
    assert_eq!(im(&mut m, 6, this, [r, 0, 0, 0, 0, 0, 0, 0]).0, 0);
    // DidAlloc de endereço desconhecido -> 0.
    assert_eq!(im(&mut m, 7, this, [0xDEAD_BEEF, 0, 0, 0, 0, 0, 0, 0]).0, 0);
    // HeapMinimize() -> 0 (no-op).
    assert_eq!(im(&mut m, 8, this, [0, 0, 0, 0, 0, 0, 0, 0]).0, 0);
    // Free do bloco da Realloc e confirma que o heap não vaza o registro.
    assert_eq!(im(&mut m, 5, this, [q, 0, 0, 0, 0, 0, 0, 0]).0, 0);
    assert_eq!(im(&mut m, 7, this, [q, 0, 0, 0, 0, 0, 0, 0]).0, 0);
}

#[test]
fn imalloc_query_interface_addref_release() {
    let mut m = new_machine();
    let (_, this) = get_malloc(&mut m);
    assert_eq!(m.com.by_this(this).unwrap().refcount, 1);
    // QueryInterface(IUnknown) -> S_OK, *ppv = this, refcount 2.
    m.mem.write(SCRATCH, &IID_IUNKNOWN).unwrap();
    let (hr, _) = im(&mut m, 0, this, [SCRATCH, SCRATCH + 0x40, 0, 0, 0, 0, 0, 0]);
    assert_eq!(hr, 0);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x40).unwrap(), this);
    assert_eq!(m.com.by_this(this).unwrap().refcount, 2);
    // QueryInterface(IMalloc) -> S_OK, refcount 3.
    m.mem.write(SCRATCH, &IID_IMALLOC).unwrap();
    let (hr, _) = im(&mut m, 0, this, [SCRATCH, SCRATCH + 0x40, 0, 0, 0, 0, 0, 0]);
    assert_eq!(hr, 0);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x40).unwrap(), this);
    assert_eq!(m.com.by_this(this).unwrap().refcount, 3);
    // QueryInterface(GUID desconhecido) -> E_NOINTERFACE, *ppv = NULL.
    m.mem.write(SCRATCH, &[0xAAu8; 16]).unwrap();
    let (hr, _) = im(&mut m, 0, this, [SCRATCH, SCRATCH + 0x40, 0, 0, 0, 0, 0, 0]);
    assert_eq!(hr, 0x8000_0402);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x40).unwrap(), 0);
    assert_eq!(m.com.by_this(this).unwrap().refcount, 3);
    // AddRef -> 4; Release -> 3 -> 2 -> 1 -> 0 (refcount v2: o objeto
    // NUNCA sai do registro, mesmo com refcount 0).
    assert_eq!(im(&mut m, 1, this, [0, 0, 0, 0, 0, 0, 0, 0]).0, 4);
    assert_eq!(im(&mut m, 2, this, [0, 0, 0, 0, 0, 0, 0, 0]).0, 3);
    assert_eq!(im(&mut m, 2, this, [0, 0, 0, 0, 0, 0, 0, 0]).0, 2);
    assert_eq!(im(&mut m, 2, this, [0, 0, 0, 0, 0, 0, 0, 0]).0, 1);
    assert_eq!(im(&mut m, 2, this, [0, 0, 0, 0, 0, 0, 0, 0]).0, 0);
    assert!(m.com.by_this(this).is_some());
    // Com refcount 0 o objeto continua funcional (o jogo chama métodos
    // em objetos já liberados — é o motivo do refcount v2).
    let (p, _) = im(&mut m, 3, this, [16, 0, 0, 0, 0, 0, 0, 0]);
    assert_ne!(p, 0);
}

#[test]
fn co_task_mem_realloc() {
    let mut m = new_machine();
    // CoTaskMemAlloc(64) + Realloc(128) preserva o conteúdo.
    let p = call(&mut m, "ole32.dll", "CoTaskMemAlloc", &[64]);
    assert_ne!(p, 0);
    let pattern: Vec<u8> = (0u8..64).collect();
    m.mem.write(p, &pattern).unwrap();
    let q = call(&mut m, "ole32.dll", "CoTaskMemRealloc", &[p, 128]);
    assert_ne!(q, 0);
    assert_ne!(q, p);
    assert_eq!(m.alloc_sizes.get(&q), Some(&128));
    assert!(!m.alloc_sizes.contains_key(&p));
    let mut back = [0u8; 64];
    m.mem.read(q, &mut back).unwrap();
    assert_eq!(back, pattern.as_slice());
    // Realloc(NULL, 32) comporta-se como Alloc.
    let r = call(&mut m, "ole32.dll", "CoTaskMemRealloc", &[0, 32]);
    assert_ne!(r, 0);
    assert_eq!(m.alloc_sizes.get(&r), Some(&32));
    // Realloc de ponteiro inválido -> NULL.
    assert_eq!(
        call(&mut m, "ole32.dll", "CoTaskMemRealloc", &[0xDEAD_BEEF, 32]),
        0
    );
    // Realloc(pv, 0): aloca um bloco de tamanho 0 e libera o antigo.
    let s = call(&mut m, "ole32.dll", "CoTaskMemRealloc", &[q, 0]);
    assert_ne!(s, 0);
    assert_eq!(m.alloc_sizes.get(&s), Some(&0));
    assert!(!m.alloc_sizes.contains_key(&q));
    // (Não testamos tamanho absurdo, ex.: 0xFFFF_F000: o `guest_alloc`
    // soma com wrapping e o `end > heap_limit` não dispara — pré-existente,
    // fora do escopo; nenhum jogo pede 4 GB.)
}

/// `StringFromGUID2` formata o GUID em UTF-16 com chaves (Batman round 7):
/// o ctor do CInputDI5Device formata o GUID do device para nomeá-lo.
#[test]
fn string_from_guid2_formata_guid_com_chaves() {
    let mut m = new_machine();
    // GUID {5944E682-C92E-11CF-BFC7-444553540000} (IID_IDirectInputDevice2).
    let guid: [u8; 16] = [
        0x82, 0xE6, 0x44, 0x59, 0x2E, 0xC9, 0xCF, 0x11, 0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00,
        0x00,
    ];
    let guid_addr = SCRATCH;
    let out_addr = SCRATCH + 0x100;
    m.mem.write(guid_addr, &guid).unwrap();
    let n = call(
        &mut m,
        "ole32.dll",
        "StringFromGUID2",
        &[guid_addr, out_addr, 64],
    );
    assert_eq!(n, 39); // 38 chars + NUL
    let mut bytes = vec![0u8; 39 * 2];
    m.mem.read(out_addr, &mut bytes).unwrap();
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let s = String::from_utf16(&units).unwrap();
    assert_eq!(
        s.trim_end_matches('\0'),
        "{5944E682-C92E-11CF-BFC7-444553540000}"
    );
    // Buffer pequeno demais (cchMax < 39): 0 e nada escrito.
    m.mem.write_u16(out_addr, 0xFFFF).unwrap();
    let n2 = call(
        &mut m,
        "ole32.dll",
        "StringFromGUID2",
        &[guid_addr, out_addr, 10],
    );
    assert_eq!(n2, 0);
    assert_eq!(m.mem.read_u16(out_addr).unwrap(), 0xFFFF);
}

/// `wcstombs` converte wide para char no locale "C" (Batman round 7): o
/// ctor do CInputDI5Device converte o GUID formatado por StringFromGUID2.
#[test]
fn wcstombs_converte_wide_para_char() {
    let mut m = new_machine();
    let s = "{5944E682-C92E-11CF-BFC7-444553540000}";
    let wide: Vec<u8> = s
        .encode_utf16()
        .chain(std::iter::once(0u16))
        .flat_map(|w| w.to_le_bytes())
        .collect();
    m.mem.write(SCRATCH, &wide).unwrap();
    let n = call(
        &mut m,
        "msvcrt.dll",
        "wcstombs",
        &[SCRATCH + 0x100, SCRATCH, 64],
    );
    assert_eq!(n, 38); // sem o NUL
    let bytes = m.mem.read_cstr(SCRATCH + 0x100, 64).unwrap();
    assert_eq!(bytes, s.as_bytes());
    // `count` corta antes do NUL: devolve `count`, sem terminador.
    let n2 = call(
        &mut m,
        "msvcrt.dll",
        "wcstombs",
        &[SCRATCH + 0x200, SCRATCH, 5],
    );
    assert_eq!(n2, 5);
    let mut five = [0u8; 5];
    m.mem.read(SCRATCH + 0x200, &mut five).unwrap();
    assert_eq!(&five, b"{5944");
    // Unidade > 0x7F: (size_t)-1 (não conversível no locale "C").
    let bad: Vec<u8> = [0xE9u16, 0u16]
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .collect();
    m.mem.write(SCRATCH + 0x300, &bad).unwrap();
    let n3 = call(
        &mut m,
        "msvcrt.dll",
        "wcstombs",
        &[SCRATCH + 0x400, SCRATCH + 0x300, 64],
    );
    assert_eq!(n3, u32::MAX);
}

/// `_splitpath` divide o caminho em drive/dir/nome/ext (Batman: o
/// Base_vf.dll chama para separar os arquivos encontrados na varredura
/// de diretório — no celular o run morreu com `import não implementado:
/// MSVCRT.dll!_splitpath` aos ~619.4M na tela de idioma).
#[test]
fn splitpath_divide_caminho() {
    let mut m = new_machine();
    // Lê os 4 componentes de volta como C strings.
    let split =
        |m: &mut emu_core::Machine, path: &str, drive: u32, dir: u32, fname: u32, ext: u32| {
            let mut p = path.as_bytes().to_vec();
            p.push(0);
            m.mem.write(SCRATCH, &p).unwrap();
            call(
                m,
                "msvcrt.dll",
                "_splitpath",
                &[SCRATCH, drive, dir, fname, ext],
            );
            let rd = |a: u32| {
                if a == 0 {
                    String::new()
                } else {
                    String::from_utf8(m.mem.read_cstr(a, 300).unwrap()).unwrap()
                }
            };
            (rd(drive), rd(dir), rd(fname), rd(ext))
        };
    let (d, di, f, e) = split(
        &mut m,
        "C:\\games\\batman\\save.sav",
        SCRATCH + 0x100,
        SCRATCH + 0x200,
        SCRATCH + 0x300,
        SCRATCH + 0x400,
    );
    assert_eq!(
        (d.as_str(), di.as_str(), f.as_str(), e.as_str()),
        ("C:", "\\games\\batman\\", "save", ".sav")
    );
    // Sem drive, só nome+ext.
    let (d, di, f, e) = split(
        &mut m,
        "save.sav",
        SCRATCH + 0x100,
        SCRATCH + 0x200,
        SCRATCH + 0x300,
        SCRATCH + 0x400,
    );
    assert_eq!(
        (d.as_str(), di.as_str(), f.as_str(), e.as_str()),
        ("", "", "save", ".sav")
    );
    // Drive relativo (sem barra após ':').
    let (d, di, f, e) = split(
        &mut m,
        "C:rel\\file",
        SCRATCH + 0x100,
        SCRATCH + 0x200,
        SCRATCH + 0x300,
        SCRATCH + 0x400,
    );
    assert_eq!(
        (d.as_str(), di.as_str(), f.as_str(), e.as_str()),
        ("C:", "rel\\", "file", "")
    );
    // Barra '/' vale como separador; vários pontos: vale o último.
    let (d, di, f, e) = split(
        &mut m,
        "a/b.c.d",
        SCRATCH + 0x100,
        SCRATCH + 0x200,
        SCRATCH + 0x300,
        SCRATCH + 0x400,
    );
    assert_eq!(
        (d.as_str(), di.as_str(), f.as_str(), e.as_str()),
        ("", "a/", "b.c", ".d")
    );
    // Ponto no início do nome: fname vazio, ext com o ponto.
    let (d, di, f, e) = split(
        &mut m,
        ".hidden",
        SCRATCH + 0x100,
        SCRATCH + 0x200,
        SCRATCH + 0x300,
        SCRATCH + 0x400,
    );
    assert_eq!(
        (d.as_str(), di.as_str(), f.as_str(), e.as_str()),
        ("", "", "", ".hidden")
    );
    // Ponto no fim: ext é só o ponto.
    let (d, di, f, e) = split(
        &mut m,
        "foo.",
        SCRATCH + 0x100,
        SCRATCH + 0x200,
        SCRATCH + 0x300,
        SCRATCH + 0x400,
    );
    assert_eq!(
        (d.as_str(), di.as_str(), f.as_str(), e.as_str()),
        ("", "", "foo", ".")
    );
    // Ponto em componente de diretório não é extensão.
    let (d, di, f, e) = split(
        &mut m,
        "a.b/c",
        SCRATCH + 0x100,
        SCRATCH + 0x200,
        SCRATCH + 0x300,
        SCRATCH + 0x400,
    );
    assert_eq!(
        (d.as_str(), di.as_str(), f.as_str(), e.as_str()),
        ("", "a.b/", "c", "")
    );
    // Caminho terminado em barra: dir com a barra, nome/ext vazios.
    let (d, di, f, e) = split(
        &mut m,
        "C:\\dir\\",
        SCRATCH + 0x100,
        SCRATCH + 0x200,
        SCRATCH + 0x300,
        SCRATCH + 0x400,
    );
    assert_eq!(
        (d.as_str(), di.as_str(), f.as_str(), e.as_str()),
        ("C:", "\\dir\\", "", "")
    );
    // Vazio e só drive.
    let (d, di, f, e) = split(
        &mut m,
        "",
        SCRATCH + 0x100,
        SCRATCH + 0x200,
        SCRATCH + 0x300,
        SCRATCH + 0x400,
    );
    assert_eq!(
        (d.as_str(), di.as_str(), f.as_str(), e.as_str()),
        ("", "", "", "")
    );
    let (d, di, f, e) = split(
        &mut m,
        "C:",
        SCRATCH + 0x100,
        SCRATCH + 0x200,
        SCRATCH + 0x300,
        SCRATCH + 0x400,
    );
    assert_eq!(
        (d.as_str(), di.as_str(), f.as_str(), e.as_str()),
        ("C:", "", "", "")
    );
    // UNC: sem drive, o prefixo `\\` fica no dir.
    let (d, di, f, e) = split(
        &mut m,
        "\\\\server\\share\\file.txt",
        SCRATCH + 0x100,
        SCRATCH + 0x200,
        SCRATCH + 0x300,
        SCRATCH + 0x400,
    );
    assert_eq!(
        (d.as_str(), di.as_str(), f.as_str(), e.as_str()),
        ("", "\\\\server\\share\\", "file", ".txt")
    );
    // Saídas NULL: só os componentes pedidos são escritos.
    let (d, di, f, e) = split(
        &mut m,
        "C:\\a\\b.txt",
        0,
        SCRATCH + 0x200,
        SCRATCH + 0x300,
        0,
    );
    assert_eq!(
        (d.as_str(), di.as_str(), f.as_str(), e.as_str()),
        ("", "\\a\\", "b", "")
    );
    // `path` NULL: nada é escrito (o MSVC setaria errno=EINVAL; o HLE
    // não tem estado de errno do guest).
    for a in [
        SCRATCH + 0x100,
        SCRATCH + 0x200,
        SCRATCH + 0x300,
        SCRATCH + 0x400,
    ] {
        m.mem.write_u8(a, 0xAA).unwrap();
    }
    call(
        &mut m,
        "msvcrt.dll",
        "_splitpath",
        &[
            0,
            SCRATCH + 0x100,
            SCRATCH + 0x200,
            SCRATCH + 0x300,
            SCRATCH + 0x400,
        ],
    );
    for a in [
        SCRATCH + 0x100,
        SCRATCH + 0x200,
        SCRATCH + 0x300,
        SCRATCH + 0x400,
    ] {
        assert_eq!(m.mem.read_u8(a).unwrap(), 0xAA);
    }
}
