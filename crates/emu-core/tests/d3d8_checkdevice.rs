//! Teste de integração: `IDirect3D8::CheckDeviceType`,
//! `CheckDeviceFormat` e `CheckDeviceMultiSampleType` validam de verdade
//! (adaptador/tipo/formato/uso) em vez de sempre devolver S_OK.

const D3DERR_NOTAVAILABLE: u32 = 0x8876_086A;
const D3DERR_INVALIDCALL: u32 = 0x8876_086C;

const HAL: u32 = 1;
const REF: u32 = 2;

fn setup() -> (emu_core::Machine, u32) {
    let mut m = emu_core::Machine::new().unwrap();
    let d3d8 = m
        .create_com_object("IDirect3D8", emu_d3d8::IDIRECT3D8, vec![0; 4])
        .unwrap();
    (m, d3d8)
}

fn call(m: &mut emu_core::Machine, this: u32, index: usize, args: [u32; 8]) -> (u32, u32) {
    emu_core::d3d8::dispatch(m, "IDirect3D8", index, this, &args).unwrap()
}

#[test]
fn check_device_type_valida() {
    let (mut m, d3d8) = setup();
    // Combinações que o emulador suporta (formatos de display).
    assert_eq!(
        call(&mut m, d3d8, 9, [0, HAL, 22, 22, 1, 0, 0, 0]).0,
        0,
        "X8R8G8B8/X8R8G8B8 windowed"
    );
    assert_eq!(call(&mut m, d3d8, 9, [0, HAL, 21, 22, 1, 0, 0, 0]).0, 0);
    assert_eq!(call(&mut m, d3d8, 9, [0, HAL, 22, 21, 1, 0, 0, 0]).0, 0);
    assert_eq!(
        call(&mut m, d3d8, 9, [0, HAL, 23, 23, 0, 0, 0, 0]).0,
        0,
        "R5G6B5 fullscreen"
    );
    // Adaptador inválido / tipo inválido / formato UNKNOWN.
    assert_eq!(
        call(&mut m, d3d8, 9, [1, HAL, 22, 22, 1, 0, 0, 0]).0,
        D3DERR_INVALIDCALL,
        "adaptador 1 não existe"
    );
    assert_eq!(
        call(&mut m, d3d8, 9, [0, REF, 22, 22, 1, 0, 0, 0]).0,
        D3DERR_NOTAVAILABLE,
        "REF não é suportado"
    );
    assert_eq!(
        call(&mut m, d3d8, 9, [0, HAL, 0, 22, 1, 0, 0, 0]).0,
        D3DERR_INVALIDCALL,
        "adapterfmt UNKNOWN"
    );
    assert_eq!(
        call(&mut m, d3d8, 9, [0, HAL, 22, 0, 1, 0, 0, 0]).0,
        D3DERR_INVALIDCALL,
        "backbufferfmt UNKNOWN"
    );
    // Formatos que não são de display.
    assert_eq!(
        call(&mut m, d3d8, 9, [0, HAL, 28, 22, 1, 0, 0, 0]).0,
        D3DERR_NOTAVAILABLE,
        "A8 não é formato de display"
    );
    assert_eq!(
        call(&mut m, d3d8, 9, [0, HAL, 22, 70, 1, 0, 0, 0]).0,
        D3DERR_NOTAVAILABLE,
        "D16 não é formato de back buffer"
    );
}

#[test]
fn check_device_format_valida() {
    let (mut m, d3d8) = setup();
    // Render target.
    assert_eq!(
        call(&mut m, d3d8, 10, [0, HAL, 22, 1, 1, 22, 0, 0]).0,
        0,
        "X8R8G8B8 como render target"
    );
    assert_eq!(call(&mut m, d3d8, 10, [0, HAL, 22, 1, 1, 21, 0, 0]).0, 0);
    assert_eq!(
        call(&mut m, d3d8, 10, [0, HAL, 22, 1, 1, 80, 0, 0]).0,
        D3DERR_NOTAVAILABLE,
        "D16 não é render target"
    );
    // Depth/stencil.
    assert_eq!(
        call(&mut m, d3d8, 10, [0, HAL, 22, 2, 1, 80, 0, 0]).0,
        0,
        "D16 como depth"
    );
    assert_eq!(call(&mut m, d3d8, 10, [0, HAL, 22, 2, 1, 75, 0, 0]).0, 0);
    assert_eq!(call(&mut m, d3d8, 10, [0, HAL, 22, 2, 1, 77, 0, 0]).0, 0);
    assert_eq!(
        call(&mut m, d3d8, 10, [0, HAL, 22, 2, 1, 71, 0, 0]).0,
        D3DERR_NOTAVAILABLE,
        "D32 não é depth (D8VK §5.1)"
    );
    assert_eq!(
        call(&mut m, d3d8, 10, [0, HAL, 22, 2, 1, 73, 0, 0]).0,
        D3DERR_NOTAVAILABLE,
        "D15S1 não é depth"
    );
    assert_eq!(
        call(&mut m, d3d8, 10, [0, HAL, 22, 2, 1, 79, 0, 0]).0,
        D3DERR_NOTAVAILABLE,
        "D24X4S4 não é depth"
    );
    // Textura (inclui DXT1).
    assert_eq!(call(&mut m, d3d8, 10, [0, HAL, 22, 0, 3, 21, 0, 0]).0, 0);
    assert_eq!(
        call(&mut m, d3d8, 10, [0, HAL, 22, 0, 3, 827611204, 0, 0]).0,
        0,
        "DXT1 como textura"
    );
    assert_eq!(
        call(&mut m, d3d8, 10, [0, HAL, 22, 0, 3, 20, 0, 0]).0,
        D3DERR_NOTAVAILABLE,
        "R8G8B8 não é formato de textura do backend"
    );
    // Vertex/index buffer.
    assert_eq!(
        call(&mut m, d3d8, 10, [0, HAL, 22, 0, 6, 100, 0, 0]).0,
        0,
        "VERTEXDATA"
    );
    assert_eq!(
        call(&mut m, d3d8, 10, [0, HAL, 22, 0, 6, 21, 0, 0]).0,
        D3DERR_NOTAVAILABLE
    );
    assert_eq!(
        call(&mut m, d3d8, 10, [0, HAL, 22, 0, 7, 101, 0, 0]).0,
        0,
        "INDEX16"
    );
    assert_eq!(
        call(&mut m, d3d8, 10, [0, HAL, 22, 0, 7, 102, 0, 0]).0,
        0,
        "INDEX32"
    );
    assert_eq!(
        call(&mut m, d3d8, 10, [0, HAL, 22, 0, 7, 21, 0, 0]).0,
        D3DERR_NOTAVAILABLE
    );
    // Chamadas inválidas.
    assert_eq!(
        call(&mut m, d3d8, 10, [1, HAL, 22, 0, 3, 21, 0, 0]).0,
        D3DERR_INVALIDCALL
    );
    assert_eq!(
        call(&mut m, d3d8, 10, [0, HAL, 22, 0, 3, 0, 0, 0]).0,
        D3DERR_INVALIDCALL,
        "formato UNKNOWN"
    );
    assert_eq!(
        call(&mut m, d3d8, 10, [0, HAL, 0, 0, 3, 21, 0, 0]).0,
        D3DERR_INVALIDCALL,
        "adapterfmt UNKNOWN"
    );
}

#[test]
fn check_device_multisample_type_valida() {
    let (mut m, d3d8) = setup();
    // Só D3DMULTISAMPLE_NONE (0) — sem multisampling.
    assert_eq!(
        call(&mut m, d3d8, 11, [0, HAL, 22, 1, 0, 0, 0, 0]).0,
        0,
        "NONE é suportado"
    );
    assert_eq!(
        call(&mut m, d3d8, 11, [0, HAL, 22, 1, 2, 0, 0, 0]).0,
        D3DERR_NOTAVAILABLE,
        "2 samples não é suportado"
    );
    assert_eq!(
        call(&mut m, d3d8, 11, [0, HAL, 22, 1, 4, 0, 0, 0]).0,
        D3DERR_NOTAVAILABLE,
        "4 samples não é suportado"
    );
    assert_eq!(
        call(&mut m, d3d8, 11, [1, HAL, 22, 1, 0, 0, 0, 0]).0,
        D3DERR_INVALIDCALL
    );
    assert_eq!(
        call(&mut m, d3d8, 11, [0, REF, 22, 1, 0, 0, 0, 0]).0,
        D3DERR_NOTAVAILABLE
    );
    assert_eq!(
        call(&mut m, d3d8, 11, [0, HAL, 0, 1, 0, 0, 0, 0]).0,
        D3DERR_INVALIDCALL
    );
    assert_eq!(
        call(&mut m, d3d8, 11, [0, HAL, 28, 1, 0, 0, 0, 0]).0,
        D3DERR_NOTAVAILABLE,
        "A8 não é formato de display"
    );
}
