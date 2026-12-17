//! Testes de integração: `comctl32.dll` (`InitCommonControlsEx` por
//! nome e por ordinal #17) e `ddraw.dll` (criação/enumeração flat +
//! dispatch COM mínimo de `IDirectDraw7`/`IDirectDrawSurface7`).

use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000;
const CODE: u32 = 0x0000_1000;

fn new_machine() -> emu_core::Machine {
    let mut m = emu_core::Machine::new().unwrap();
    for (base, perms) in [
        (
            STACK,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        ),
        (
            SCRATCH,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        ),
        (
            CODE,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        ),
    ] {
        m.mem.map_region(base, 0x3000, perms).unwrap();
    }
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

fn dd(
    m: &mut emu_core::Machine,
    kind: &str,
    index: usize,
    this: u32,
    args: [u32; 8],
) -> (u32, u32) {
    emu_core::ddraw::dispatch(m, kind, index, this, &args).unwrap()
}

const IID_IUNKNOWN: [u8; 16] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

#[test]
fn comctl32_resolve_e_init_retornam_true() {
    let mut m = new_machine();
    // Resolução por nome (case-insensitive de DLL) e por ordinal #17.
    assert!(m
        .hle
        .resolve("comctl32.dll", "InitCommonControlsEx")
        .is_some());
    assert!(m.hle.resolve("COMCTL32", "ord#17").is_some());
    assert!(m
        .hle
        .resolve("comctl32.dll", "InitCommonControls")
        .is_some());
    // InitCommonControlsEx(picce) -> TRUE, por nome e por ordinal.
    assert_eq!(
        call(&mut m, "comctl32.dll", "InitCommonControlsEx", &[SCRATCH]),
        1
    );
    assert_eq!(call(&mut m, "comctl32.dll", "ord#17", &[0]), 1);
    assert_eq!(call(&mut m, "comctl32.dll", "InitCommonControls", &[]), 1);
    // ImageList_Create(7 args reais são 5) -> handle não-nulo; Destroy -> TRUE.
    let himl = call(
        &mut m,
        "comctl32.dll",
        "ImageList_Create",
        &[16, 16, 0, 4, 4],
    );
    assert_ne!(himl, 0);
    assert_eq!(
        call(&mut m, "comctl32.dll", "ImageList_Destroy", &[himl]),
        1
    );
}

#[test]
fn ddraw_create_e_create_ex_criam_idirectdraw7() {
    let mut m = new_machine();
    for name in ["DirectDrawCreate", "DirectDrawCreateEx"] {
        assert!(m.hle.resolve("ddraw.dll", name).is_some(), "{name}");
    }
    for name in [
        "DirectDrawEnumerateExA",
        "DirectDrawEnumerateExW",
        "DirectDrawEnumerateA",
        "DirectDrawEnumerateW",
    ] {
        assert!(m.hle.resolve("DDRAW.DLL", name).is_some(), "{name}");
    }
    // DirectDrawCreate(NULL, &obj, NULL) -> DD_OK + objeto.
    let hr = call(
        &mut m,
        "ddraw.dll",
        "DirectDrawCreate",
        &[0, SCRATCH + 0x40, 0],
    );
    assert_eq!(hr, 0);
    let obj = m.mem.read_u32(SCRATCH + 0x40).unwrap();
    assert_ne!(obj, 0);
    let o = m.com.by_this(obj).unwrap();
    // DirectDrawCreate devolve IDirectDraw (v1), como na API real (Fase 6).
    assert_eq!(o.kind, "IDirectDraw");
    assert_eq!(o.methods.len(), 23);
    assert_eq!(o.refcount, 1);
    // DirectDrawCreateEx com GUID não-NULL também funciona.
    m.mem.write(SCRATCH, &[0xAAu8; 16]).unwrap();
    let hr = call(
        &mut m,
        "ddraw.dll",
        "DirectDrawCreateEx",
        &[SCRATCH, SCRATCH + 0x44, 0, 0],
    );
    assert_eq!(hr, 0);
    let obj2 = m.mem.read_u32(SCRATCH + 0x44).unwrap();
    assert_ne!(obj2, 0);
    assert_ne!(obj2, obj);
    // Out NULL -> E_POINTER.
    assert_eq!(
        call(&mut m, "ddraw.dll", "DirectDrawCreate", &[0, 0, 0]),
        0x8000_4003
    );
}

#[test]
fn ddraw7_metodos_minimos() {
    let mut m = new_machine();
    assert_eq!(
        call(
            &mut m,
            "ddraw.dll",
            "DirectDrawCreate",
            &[0, SCRATCH + 0x40, 0]
        ),
        0
    );
    let v1 = m.mem.read_u32(SCRATCH + 0x40).unwrap();
    // QI v1 -> v7: objeto novo com a vtable do 7 (Fase 6).
    m.mem
        .write(SCRATCH, &emu_core::ddraw::IID_IDIRECTDRAW7)
        .unwrap();
    let (hr, _) = dd(
        &mut m,
        "IDirectDraw",
        0,
        v1,
        [SCRATCH, SCRATCH + 0x44, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!(hr, 0);
    let this = m.mem.read_u32(SCRATCH + 0x44).unwrap();
    assert_ne!(this, v1);
    assert_eq!(m.com.by_this(this).unwrap().kind, "IDirectDraw7");

    // QueryInterface(IID_IDirectDraw7) -> S_OK, *ppv = this, refcount 2.
    m.mem
        .write(SCRATCH, &emu_core::ddraw::IID_IDIRECTDRAW7)
        .unwrap();
    let (hr, n) = dd(
        &mut m,
        "IDirectDraw7",
        0,
        this,
        [SCRATCH, SCRATCH + 0x50, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!((hr, n), (0, 2));
    assert_eq!(m.mem.read_u32(SCRATCH + 0x50).unwrap(), this);
    assert_eq!(m.com.by_this(this).unwrap().refcount, 2);
    // QueryInterface(IUnknown) -> S_OK.
    m.mem.write(SCRATCH, &IID_IUNKNOWN).unwrap();
    let (hr, _) = dd(
        &mut m,
        "IDirectDraw7",
        0,
        this,
        [SCRATCH, SCRATCH + 0x50, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!(hr, 0);
    assert_eq!(m.com.by_this(this).unwrap().refcount, 3);
    // QueryInterface(GUID desconhecido) -> E_NOINTERFACE, *ppv = NULL.
    m.mem.write(SCRATCH, &[0xAAu8; 16]).unwrap();
    let (hr, _) = dd(
        &mut m,
        "IDirectDraw7",
        0,
        this,
        [SCRATCH, SCRATCH + 0x50, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!(hr, 0x8000_0402);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x50).unwrap(), 0);
    // AddRef/Release com contagem simples.
    assert_eq!(dd(&mut m, "IDirectDraw7", 1, this, [0; 8]).0, 4);
    assert_eq!(dd(&mut m, "IDirectDraw7", 2, this, [0; 8]).0, 3);

    // SetCooperativeLevel(hwnd, flags) -> DD_OK, 2 args, guarda os valores.
    let (hr, n) = dd(
        &mut m,
        "IDirectDraw7",
        21,
        this,
        [0x1234, 0x11, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!((hr, n), (0, 2));
    // Estado na raiz partilhada entre versões (Fase 6): o v1 vê o que
    // o v7 gravou.
    assert_eq!(m.com.data(v1, 0), 0x1234);
    assert_eq!(m.com.data(v1, 1), 0x11);

    // GetCaps(caps, helCaps) -> DD_OK e estruturas zeradas com dwSize.
    m.mem.write(SCRATCH + 0x100, &[0xFFu8; 108]).unwrap();
    m.mem.write(SCRATCH + 0x200, &[0xFFu8; 108]).unwrap();
    let (hr, n) = dd(
        &mut m,
        "IDirectDraw7",
        11,
        this,
        [SCRATCH + 0x100, SCRATCH + 0x200, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!((hr, n), (0, 2));
    assert_eq!(m.mem.read_u32(SCRATCH + 0x100).unwrap(), 108);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x104).unwrap(), 0);

    // Slot não implementado (EnumSurfaces) -> E_NOTIMPL com nargs real.
    let (hr, n) = dd(&mut m, "IDirectDraw7", 9, this, [0; 8]);
    assert_eq!((hr, n), (0x8000_4001, 4));

    // CreateSurface(desc, &surf, NULL) -> DD_OK + superfície mínima.
    // DDSURFACEDESC2: dwHeight@8, dwWidth@12.
    m.mem.write_u32(SCRATCH + 0x300, 124).unwrap();
    m.mem.write_u32(SCRATCH + 0x308, 480).unwrap();
    m.mem.write_u32(SCRATCH + 0x30C, 640).unwrap();
    let (hr, n) = dd(
        &mut m,
        "IDirectDraw7",
        6,
        this,
        [SCRATCH + 0x300, SCRATCH + 0x60, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!((hr, n), (0, 3));
    let surf = m.mem.read_u32(SCRATCH + 0x60).unwrap();
    assert_ne!(surf, 0);
    let so = m.com.by_this(surf).unwrap();
    assert_eq!(so.kind, "IDirectDrawSurface7");
    assert_eq!(so.methods.len(), 38);
    assert_eq!(m.com.data(surf, 1), 640);
    assert_eq!(m.com.data(surf, 2), 480);

    // Superfície: Flip/Blt/BltFast -> DD_OK com nargs corretos.
    assert_eq!(
        dd(
            &mut m,
            "IDirectDrawSurface7",
            11,
            surf,
            [0, 0, 0, 0, 0, 0, 0, 0]
        ),
        (0, 1)
    );
    assert_eq!(
        dd(
            &mut m,
            "IDirectDrawSurface7",
            5,
            surf,
            [0, 0, 0, 0, 0, 0, 0, 0]
        ),
        (0, 5)
    );
    assert_eq!(
        dd(
            &mut m,
            "IDirectDrawSurface7",
            7,
            surf,
            [0, 0, 0, 0, 0, 0, 0, 0]
        ),
        (0, 5)
    );
    // GetSurfaceDesc -> dwSize 124, largura/altura guardadas.
    m.mem.write_u32(SCRATCH + 0x400, 124).unwrap();
    let (hr, _) = dd(
        &mut m,
        "IDirectDrawSurface7",
        22,
        surf,
        [SCRATCH + 0x400, 0, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!(hr, 0);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x400).unwrap(), 124);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x408).unwrap(), 480);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x40C).unwrap(), 640);
}

/// Callback de enumeração em código guest real:
/// `mov eax,[esp+4]; mov [0x310050],eax; mov eax,1; ret 20`.
const ENUM_CB: [u8; 17] = [
    0x8B, 0x44, 0x24, 0x04, // mov eax,[esp+4]
    0xA3, 0x50, 0x00, 0x31, 0x00, // mov [0x310050],eax
    0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax,1 (DDENUMRET_OK)
    0xC2, 0x14, 0x00, // ret 20
];

#[test]
fn ddraw_enumerate_ex_a_chama_callback_uma_vez() {
    let mut m = new_machine();
    m.mem.write(CODE, &ENUM_CB).unwrap();
    let hr = call(
        &mut m,
        "ddraw.dll",
        "DirectDrawEnumerateExA",
        &[CODE, 0x777, 0],
    );
    assert_eq!(hr, 0); // DD_OK
    let name_ptr = m.mem.read_u32(SCRATCH + 0x50).unwrap();
    assert_ne!(name_ptr, 0);
    assert_eq!(
        m.mem.read_cstr(name_ptr, 64).unwrap(),
        b"Primary Display Driver"
    );
    // Callback NULL -> erro, sem executar código.
    let hr = call(&mut m, "ddraw.dll", "DirectDrawEnumerateA", &[0, 0]);
    assert_eq!(hr, 0x8000_4003);
}
