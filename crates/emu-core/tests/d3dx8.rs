//! Teste de integração: módulo HLE `d3dx8.dll` — as 7 funções de
//! matemática pura (D3DXMatrixIdentity/Multiply/LookAtLH/
//! PerspectiveFovLH/OrthoOffCenterLH, D3DXVec3Normalize/TransformCoord).
//!
//! Os valores esperados são os das fórmulas do D3DX8 (Microsoft Learn /
//! Wine); o teste da ortho ainda cruza com o fallback inline de
//! `d3d8.rs` (`ortho_screen_to_ndc`). O teste de registro confere que o
//! módulo está no `Machine::new` (via `m.hle.resolve`); os demais
//! invocam o handler direto via `emu_core::d3d8::d3dx8_module()`.

use emu_api::memory::GuestMemory;

const SCRATCH: u32 = 0x1000_0000;
const STACK_TOP: u32 = 0x0030_0000;
const OUT_ADDR: u32 = SCRATCH + 0x100;
const A_ADDR: u32 = SCRATCH + 0x200;
const B_ADDR: u32 = SCRATCH + 0x300;

fn setup() -> emu_core::Machine {
    let mut m = emu_core::Machine::new().unwrap();
    m.mem
        .map_region(
            SCRATCH,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.mem
        .map_region(
            0x1000,
            0x1000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    m.mem.write(0x1000, &[0x90]).unwrap(); // nop
    m.mem
        .map_region(
            0x0020_0000,
            0x10_0000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, STACK_TOP);
    m
}

/// Chama uma função do módulo `d3dx8.dll` com os args na pilha (stdcall).
/// Devolve o valor de retorno (o D3DX devolve `pOut`).
fn call_d3dx(m: &mut emu_core::Machine, func: &str, args: &[u32]) -> u32 {
    let mut sp = STACK_TOP;
    for v in args.iter().rev() {
        sp -= 4;
        m.mem.write_u32(sp, *v).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let module = emu_core::d3d8::d3dx8_module();
    let f = module
        .functions
        .iter()
        .find(|f| f.name == func)
        .unwrap_or_else(|| panic!("função {func} não encontrada no módulo d3dx8"));
    (f.handler)(m).unwrap()
}

fn write_matrix(m: &mut emu_core::Machine, addr: u32, v: &[f32; 16]) {
    let mut bytes = [0u8; 64];
    for i in 0..16 {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&v[i].to_le_bytes());
    }
    m.mem.write(addr, &bytes).unwrap();
}

fn read_matrix(m: &emu_core::Machine, addr: u32) -> [f32; 16] {
    let mut bytes = [0u8; 64];
    m.mem.read(addr, &mut bytes).unwrap();
    let mut out = [0f32; 16];
    for i in 0..16 {
        out[i] = f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
    }
    out
}

fn write_vec3(m: &mut emu_core::Machine, addr: u32, v: &[f32; 3]) {
    let mut bytes = [0u8; 12];
    for i in 0..3 {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&v[i].to_le_bytes());
    }
    m.mem.write(addr, &bytes).unwrap();
}

fn read_vec3(m: &emu_core::Machine, addr: u32) -> [f32; 3] {
    let mut bytes = [0u8; 12];
    m.mem.read(addr, &mut bytes).unwrap();
    [
        f32::from_le_bytes(bytes[0..4].try_into().unwrap()),
        f32::from_le_bytes(bytes[4..8].try_into().unwrap()),
        f32::from_le_bytes(bytes[8..12].try_into().unwrap()),
    ]
}

fn assert_matrix_approx(got: &[f32; 16], want: &[f32; 16], eps: f32) {
    for i in 0..16 {
        assert!(
            (got[i] - want[i]).abs() < eps,
            "matriz[{i}]: obtido {}, esperado {}",
            got[i],
            want[i]
        );
    }
}

fn assert_vec3_approx(got: &[f32; 3], want: &[f32; 3], eps: f32) {
    for i in 0..3 {
        assert!(
            (got[i] - want[i]).abs() < eps,
            "vetor[{i}]: obtido {}, esperado {}",
            got[i],
            want[i]
        );
    }
}

#[test]
fn d3dx_matrix_identity_escreve_identidade_e_devolve_pout() {
    let mut m = setup();
    let ret = call_d3dx(&mut m, "D3DXMatrixIdentity", &[OUT_ADDR]);
    assert_eq!(ret, OUT_ADDR, "D3DXMatrixIdentity devolve pOut");
    assert_matrix_approx(
        &read_matrix(&m, OUT_ADDR),
        &[
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 0.0, 0.0, 1.0,
        ],
        1e-6,
    );
}

#[test]
fn d3dx_matrix_multiply_translacao_vezes_escala() {
    let mut m = setup();
    // M1 = translação (1,2,3); M2 = escala (2,3,4).
    let m1 = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        1.0, 2.0, 3.0, 1.0,
    ];
    let m2 = [
        2.0, 0.0, 0.0, 0.0, //
        0.0, 3.0, 0.0, 0.0, //
        0.0, 0.0, 4.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    write_matrix(&mut m, A_ADDR, &m1);
    write_matrix(&mut m, B_ADDR, &m2);
    let ret = call_d3dx(&mut m, "D3DXMatrixMultiply", &[OUT_ADDR, A_ADDR, B_ADDR]);
    assert_eq!(ret, OUT_ADDR, "D3DXMatrixMultiply devolve pOut");
    assert_matrix_approx(
        &read_matrix(&m, OUT_ADDR),
        &[
            2.0, 0.0, 0.0, 0.0, //
            0.0, 3.0, 0.0, 0.0, //
            0.0, 0.0, 4.0, 0.0, //
            2.0, 6.0, 12.0, 1.0,
        ],
        1e-6,
    );
}

#[test]
fn d3dx_matrix_look_at_lh_camera_no_eixo_z() {
    let mut m = setup();
    // eye=(0,0,-5), at=(0,0,0), up=(0,1,0): câmera olhando +Z.
    write_vec3(&mut m, A_ADDR, &[0.0, 0.0, -5.0]);
    write_vec3(&mut m, B_ADDR, &[0.0, 0.0, 0.0]);
    let up_addr = SCRATCH + 0x400;
    write_vec3(&mut m, up_addr, &[0.0, 1.0, 0.0]);
    let ret = call_d3dx(
        &mut m,
        "D3DXMatrixLookAtLH",
        &[OUT_ADDR, A_ADDR, B_ADDR, up_addr],
    );
    assert_eq!(ret, OUT_ADDR, "D3DXMatrixLookAtLH devolve pOut");
    assert_matrix_approx(
        &read_matrix(&m, OUT_ADDR),
        &[
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 0.0, 5.0, 1.0,
        ],
        1e-6,
    );
}

#[test]
fn d3dx_matrix_perspective_fov_lh_90_graus() {
    let mut m = setup();
    // fovy=90°, aspect=1, zn=1, zf=10: h=1, w=1, zf/(zf-zn)=10/9.
    let fovy = (std::f32::consts::FRAC_PI_2).to_bits();
    let aspect = 1.0f32.to_bits();
    let zn = 1.0f32.to_bits();
    let zf = 10.0f32.to_bits();
    let ret = call_d3dx(
        &mut m,
        "D3DXMatrixPerspectiveFovLH",
        &[OUT_ADDR, fovy, aspect, zn, zf],
    );
    assert_eq!(ret, OUT_ADDR, "D3DXMatrixPerspectiveFovLH devolve pOut");
    assert_matrix_approx(
        &read_matrix(&m, OUT_ADDR),
        &[
            1.0,
            0.0,
            0.0,
            0.0, //
            0.0,
            1.0,
            0.0,
            0.0, //
            0.0,
            0.0,
            10.0 / 9.0,
            1.0, //
            0.0,
            0.0,
            -10.0 / 9.0,
            0.0,
        ],
        1e-6,
    );
}

#[test]
fn d3dx_matrix_ortho_off_center_lh_coincide_com_fallback_inline() {
    let mut m = setup();
    // OrthoOffCenterLH(0, 1024, 0, 768, 0, 1) — a mesma matriz que o
    // fallback inline `ortho_screen_to_ndc(1024, 768)` de d3d8.rs usa.
    let args = [
        OUT_ADDR,
        0.0f32.to_bits(),
        1024.0f32.to_bits(),
        0.0f32.to_bits(),
        768.0f32.to_bits(),
        0.0f32.to_bits(),
        1.0f32.to_bits(),
    ];
    let ret = call_d3dx(&mut m, "D3DXMatrixOrthoOffCenterLH", &args);
    assert_eq!(ret, OUT_ADDR, "D3DXMatrixOrthoOffCenterLH devolve pOut");
    assert_matrix_approx(
        &read_matrix(&m, OUT_ADDR),
        &[
            2.0 / 1024.0,
            0.0,
            0.0,
            0.0, //
            0.0,
            2.0 / 768.0,
            0.0,
            0.0, //
            0.0,
            0.0,
            1.0,
            0.0, //
            -1.0,
            -1.0,
            0.0,
            1.0,
        ],
        1e-6,
    );
}

#[test]
fn d3dx_vec3_normalize_normaliza_e_zero_vira_zero() {
    let mut m = setup();
    write_vec3(&mut m, A_ADDR, &[3.0, 4.0, 0.0]);
    let ret = call_d3dx(&mut m, "D3DXVec3Normalize", &[OUT_ADDR, A_ADDR]);
    assert_eq!(ret, OUT_ADDR, "D3DXVec3Normalize devolve pOut");
    assert_vec3_approx(&read_vec3(&m, OUT_ADDR), &[0.6, 0.8, 0.0], 1e-6);
    // Vetor nulo → (0,0,0), sem divisão por zero.
    write_vec3(&mut m, A_ADDR, &[0.0, 0.0, 0.0]);
    let ret = call_d3dx(&mut m, "D3DXVec3Normalize", &[OUT_ADDR, A_ADDR]);
    assert_eq!(ret, OUT_ADDR);
    assert_vec3_approx(&read_vec3(&m, OUT_ADDR), &[0.0, 0.0, 0.0], 1e-6);
}

#[test]
fn d3dx_vec3_transform_coord_translacao_e_divisao_por_w() {
    let mut m = setup();
    // Translação (10,20,30): (1,2,3) → (11,22,33).
    let transl = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        10.0, 20.0, 30.0, 1.0,
    ];
    write_vec3(&mut m, A_ADDR, &[1.0, 2.0, 3.0]);
    write_matrix(&mut m, B_ADDR, &transl);
    let ret = call_d3dx(
        &mut m,
        "D3DXVec3TransformCoord",
        &[OUT_ADDR, A_ADDR, B_ADDR],
    );
    assert_eq!(ret, OUT_ADDR, "D3DXVec3TransformCoord devolve pOut");
    assert_vec3_approx(&read_vec3(&m, OUT_ADDR), &[11.0, 22.0, 33.0], 1e-6);
    // Divisão por w: M com m[11]=1 (z contribui para w): (2,4,2) → w=3.
    let persp = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 1.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    write_vec3(&mut m, A_ADDR, &[2.0, 4.0, 2.0]);
    write_matrix(&mut m, B_ADDR, &persp);
    let ret = call_d3dx(
        &mut m,
        "D3DXVec3TransformCoord",
        &[OUT_ADDR, A_ADDR, B_ADDR],
    );
    assert_eq!(ret, OUT_ADDR);
    assert_vec3_approx(
        &read_vec3(&m, OUT_ADDR),
        &[2.0 / 3.0, 4.0 / 3.0, 2.0 / 3.0],
        1e-6,
    );
}

#[test]
fn d3dx_ponteiro_null_devolve_erro() {
    let mut m = setup();
    let module = emu_core::d3d8::d3dx8_module();
    let f = module
        .functions
        .iter()
        .find(|f| f.name == "D3DXMatrixIdentity")
        .unwrap();
    let mut sp = STACK_TOP;
    sp -= 4;
    m.mem.write_u32(sp, 0).unwrap(); // pOut = NULL
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    assert!(
        (f.handler)(&mut m).is_err(),
        "pOut NULL deve devolver erro, não escrever em 0"
    );
}

/// O módulo está registrado no `Machine::new`: um jogo que importa
/// `d3dx8.dll` resolve as 12 funções via `m.hle.resolve`.
#[test]
fn d3dx_modulo_registrado_no_machine() {
    let m = setup();
    for func in [
        "D3DXMatrixIdentity",
        "D3DXMatrixMultiply",
        "D3DXMatrixLookAtLH",
        "D3DXMatrixPerspectiveFovLH",
        "D3DXMatrixOrthoOffCenterLH",
        "D3DXVec3Normalize",
        "D3DXVec3TransformCoord",
        "D3DXCreateTexture",
        "D3DXCreateTextureFromFile",
        "D3DXCreateTextureFromFileInMemory",
        "D3DXCreateBuffer",
        "D3DXLoadSurfaceFromFile",
    ] {
        let f = m
            .hle
            .resolve("d3dx8.dll", func)
            .unwrap_or_else(|| panic!("{func} não resolvido no HLE"));
        assert_eq!(f.dll, "d3dx8.dll");
    }
}

// ---------------------------------------------------------------------------
// Textura/buffer/superfície (lote D3DX8 do round 4).
// ---------------------------------------------------------------------------

use emu_api::hle::HleContext;

const D3DERR_INVALIDCALL: u32 = 0x8876_086C;
const D3DXERR_INVALIDDATA: u32 = 0x8876_088C;

fn create_device(m: &mut emu_core::Machine) -> u32 {
    let args: [u32; 8] = [0, 1, 0, 0, 0, OUT_ADDR, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(m, "IDirect3D8", 15, 0, &args).unwrap();
    assert_eq!((ret, n), (0, 6));
    let dev = m.mem.read_u32(OUT_ADDR).unwrap();
    assert_ne!(dev, 0);
    dev
}

/// BMP 24 bpp: `rows_bottom_up` tem `h*w` pixels `[B, G, R]` na ordem do
/// arquivo (linha de baixo primeiro).
fn bmp24(w: u32, h: u32, rows_bottom_up: &[[u8; 3]]) -> Vec<u8> {
    let stride = (w as usize * 3).div_ceil(4) * 4;
    let data_size = stride * h as usize;
    let mut v = Vec::new();
    v.extend_from_slice(b"BM");
    v.extend_from_slice(&(54u32 + data_size as u32).to_le_bytes());
    v.extend_from_slice(&[0u8; 4]);
    v.extend_from_slice(&54u32.to_le_bytes());
    v.extend_from_slice(&40u32.to_le_bytes());
    v.extend_from_slice(&(w as i32).to_le_bytes());
    v.extend_from_slice(&(h as i32).to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&24u16.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(&(data_size as u32).to_le_bytes());
    v.extend_from_slice(&[0u8; 16]);
    for row in 0..h as usize {
        for col in 0..w as usize {
            v.extend_from_slice(&rows_bottom_up[row * w as usize + col]);
        }
        v.extend(std::iter::repeat_n(0u8, stride - w as usize * 3));
    }
    v
}

/// BMP 32 bpp: pixels `[B, G, R, A]` na ordem do arquivo.
fn bmp32(w: u32, h: u32, rows_bottom_up: &[[u8; 4]]) -> Vec<u8> {
    let data_size = (w * h * 4) as usize;
    let mut v = Vec::new();
    v.extend_from_slice(b"BM");
    v.extend_from_slice(&(54u32 + data_size as u32).to_le_bytes());
    v.extend_from_slice(&[0u8; 4]);
    v.extend_from_slice(&54u32.to_le_bytes());
    v.extend_from_slice(&40u32.to_le_bytes());
    v.extend_from_slice(&(w as i32).to_le_bytes());
    v.extend_from_slice(&(h as i32).to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&32u16.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(&(data_size as u32).to_le_bytes());
    v.extend_from_slice(&[0u8; 16]);
    for px in rows_bottom_up {
        v.extend_from_slice(px);
    }
    v
}

/// BMP 8 bpp paletizado: `palette` tem `n` entradas `[B, G, R, 0]`.
fn bmp8(w: u32, h: u32, palette: &[[u8; 4]], indices_bottom_up: &[u8]) -> Vec<u8> {
    let stride = (w as usize).div_ceil(4) * 4;
    let data_size = stride * h as usize;
    let header = 54 + palette.len() * 4;
    let mut v = Vec::new();
    v.extend_from_slice(b"BM");
    v.extend_from_slice(&((header + data_size) as u32).to_le_bytes());
    v.extend_from_slice(&[0u8; 4]);
    v.extend_from_slice(&(header as u32).to_le_bytes());
    v.extend_from_slice(&40u32.to_le_bytes());
    v.extend_from_slice(&(w as i32).to_le_bytes());
    v.extend_from_slice(&(h as i32).to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&8u16.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(&(data_size as u32).to_le_bytes());
    v.extend_from_slice(&[0u8; 8]);
    v.extend_from_slice(&(palette.len() as u32).to_le_bytes());
    v.extend_from_slice(&[0u8; 4]);
    for entry in palette {
        v.extend_from_slice(entry);
    }
    for row in 0..h as usize {
        for col in 0..w as usize {
            v.push(indices_bottom_up[row * w as usize + col]);
        }
        v.extend(std::iter::repeat_n(0u8, stride - w as usize));
    }
    v
}

/// DDS DXT1 de um bloco 4x4: `c0`/`c1` em 565, índices (2 bits/px).
fn dds_dxt1(w: u32, h: u32, c0: u16, c1: u16, indices: u32) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(b"DDS ");
    v.extend_from_slice(&124u32.to_le_bytes());
    v.extend_from_slice(&0x1007u32.to_le_bytes()); // flags
    v.extend_from_slice(&h.to_le_bytes());
    v.extend_from_slice(&w.to_le_bytes());
    v.extend_from_slice(&8u32.to_le_bytes()); // pitch/linear size
    v.extend_from_slice(&0u32.to_le_bytes()); // depth
    v.extend_from_slice(&1u32.to_le_bytes()); // mipmaps
    v.extend_from_slice(&[0u8; 44]); // reserved
    v.extend_from_slice(&32u32.to_le_bytes()); // pfSize
    v.extend_from_slice(&0x4u32.to_le_bytes()); // DDPF_FOURCC
    v.extend_from_slice(b"DXT1");
    v.extend_from_slice(&[0u8; 20]); // bitCount + masks
    v.extend_from_slice(&[0u8; 20]); // caps + reserved
    v.extend_from_slice(&c0.to_le_bytes());
    v.extend_from_slice(&c1.to_le_bytes());
    v.extend_from_slice(&indices.to_le_bytes());
    v
}

#[test]
fn d3dx_create_texture_validates_and_creates() {
    let mut m = setup();
    let dev = create_device(&mut m);
    // 64x64 A8R8G8B8, 1 nível, pool MANAGED.
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXCreateTexture",
            &[dev, 64, 64, 1, 0, 21, 1, OUT_ADDR]
        ),
        0
    );
    let tex = m.mem.read_u32(OUT_ADDR).unwrap();
    assert_ne!(tex, 0);
    assert_eq!(m.com_data(tex, 0), 64);
    assert_eq!(m.com_data(tex, 1), 64);
    assert_eq!(m.com_data(tex, 2), 1);
    assert_eq!(m.com_data(tex, 3), 21);
    assert_ne!(m.com_data(tex, 6), 0);
    // MipLevels=0 pede a cadeia completa (64x64 -> 7 níveis).
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXCreateTexture",
            &[dev, 64, 64, 0, 0, 22, 1, OUT_ADDR]
        ),
        0
    );
    let tex = m.mem.read_u32(OUT_ADDR).unwrap();
    assert_eq!(m.com_data(tex, 2), 7);
    // Erros.
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXCreateTexture",
            &[0, 64, 64, 1, 0, 21, 1, OUT_ADDR]
        ),
        D3DERR_INVALIDCALL
    );
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXCreateTexture",
            &[dev, 0, 64, 1, 0, 21, 1, OUT_ADDR]
        ),
        D3DERR_INVALIDCALL
    );
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXCreateTexture",
            &[dev, 64, 64, 1, 0, 999, 1, OUT_ADDR]
        ),
        D3DERR_INVALIDCALL
    );
    assert_eq!(
        call_d3dx(&mut m, "D3DXCreateTexture", &[dev, 64, 64, 1, 0, 21, 1, 0]),
        D3DERR_INVALIDCALL
    );
}

#[test]
fn d3dx_create_buffer_round_trip() {
    let mut m = setup();
    assert_eq!(call_d3dx(&mut m, "D3DXCreateBuffer", &[256, OUT_ADDR]), 0);
    let buf = m.mem.read_u32(OUT_ADDR).unwrap();
    assert_ne!(buf, 0);
    // GetBufferPointer (3) / GetBufferSize (4).
    let args: [u32; 8] = [0; 8];
    let (ptr, n) = emu_core::d3d8::dispatch(&mut m, "ID3DXBuffer", 3, buf, &args).unwrap();
    assert_eq!(n, 0);
    assert_ne!(ptr, 0);
    let (size, _) = emu_core::d3d8::dispatch(&mut m, "ID3DXBuffer", 4, buf, &args).unwrap();
    assert_eq!(size, 256);
    // O buffer é gravável pelo guest.
    m.mem.write_u32(ptr, 0xDEAD_BEEF).unwrap();
    assert_eq!(m.mem.read_u32(ptr).unwrap(), 0xDEAD_BEEF);
    // QueryInterface com IID_IUnknown devolve S_OK.
    m.mem
        .write(
            SCRATCH + 0x400,
            &[0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46],
        )
        .unwrap();
    let args: [u32; 8] = [SCRATCH + 0x400, OUT_ADDR, 0, 0, 0, 0, 0, 0];
    let (hr, n) = emu_core::d3d8::dispatch(&mut m, "ID3DXBuffer", 0, buf, &args).unwrap();
    assert_eq!((hr, n), (0, 2));
    assert_eq!(m.mem.read_u32(OUT_ADDR).unwrap(), buf);
    // Erros.
    assert_eq!(
        call_d3dx(&mut m, "D3DXCreateBuffer", &[0, OUT_ADDR]),
        D3DERR_INVALIDCALL
    );
    assert_eq!(
        call_d3dx(&mut m, "D3DXCreateBuffer", &[256, 0]),
        D3DERR_INVALIDCALL
    );
}

#[test]
fn d3dx_create_texture_from_file_in_memory_bmp24() {
    let mut m = setup();
    let dev = create_device(&mut m);
    // 2x2, 24 bpp, bottom-up: linha de baixo = vermelho, verde;
    // linha de cima = azul, branco. (BMP guarda B,G,R.)
    let bmp = bmp24(
        2,
        2,
        &[
            [0, 0, 255],     // vermelho (baixo-esquerda)
            [0, 255, 0],     // verde (baixo-direita)
            [255, 0, 0],     // azul (cima-esquerda)
            [255, 255, 255], // branco (cima-direita)
        ],
    );
    m.mem.write(A_ADDR, &bmp).unwrap();
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXCreateTextureFromFileInMemory",
            &[dev, A_ADDR, bmp.len() as u32, OUT_ADDR]
        ),
        0
    );
    let tex = m.mem.read_u32(OUT_ADDR).unwrap();
    assert_ne!(tex, 0);
    assert_eq!(m.com_data(tex, 0), 2);
    assert_eq!(m.com_data(tex, 1), 2);
    assert_eq!(m.com_data(tex, 3), 22); // X8R8G8B8
    let bits = m.com_data(tex, 6);
    assert_ne!(bits, 0);
    // Top-down: azul, branco, vermelho, verde.
    assert_eq!(m.mem.read_u32(bits).unwrap(), 0xFF00_00FF);
    assert_eq!(m.mem.read_u32(bits + 4).unwrap(), 0xFFFF_FFFF);
    assert_eq!(m.mem.read_u32(bits + 8).unwrap(), 0xFFFF_0000);
    assert_eq!(m.mem.read_u32(bits + 12).unwrap(), 0xFF00_FF00);
    // Lixo não é imagem.
    m.mem.write(A_ADDR, b"not an image at all").unwrap();
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXCreateTextureFromFileInMemory",
            &[dev, A_ADDR, 19, OUT_ADDR]
        ),
        D3DXERR_INVALIDDATA
    );
}

#[test]
fn d3dx_create_texture_from_file_in_memory_bmp32_and_8bpp() {
    let mut m = setup();
    let dev = create_device(&mut m);
    // 32 bpp 1x1: BGRA (10, 20, 30, 40) -> 0x281E140A, formato A8R8G8B8.
    let bmp = bmp32(1, 1, &[[10, 20, 30, 40]]);
    m.mem.write(A_ADDR, &bmp).unwrap();
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXCreateTextureFromFileInMemory",
            &[dev, A_ADDR, bmp.len() as u32, OUT_ADDR]
        ),
        0
    );
    let tex = m.mem.read_u32(OUT_ADDR).unwrap();
    assert_eq!(m.com_data(tex, 3), 21);
    assert_eq!(m.mem.read_u32(m.com_data(tex, 6)).unwrap(), 0x281E_140A);
    // 8 bpp 2x1: paleta [preto, vermelho], índices [0, 1].
    let bmp = bmp8(2, 1, &[[0, 0, 0, 0], [0, 0, 255, 0]], &[0, 1]);
    m.mem.write(A_ADDR, &bmp).unwrap();
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXCreateTextureFromFileInMemory",
            &[dev, A_ADDR, bmp.len() as u32, OUT_ADDR]
        ),
        0
    );
    let tex = m.mem.read_u32(OUT_ADDR).unwrap();
    assert_eq!(m.com_data(tex, 3), 22);
    let bits = m.com_data(tex, 6);
    assert_eq!(m.mem.read_u32(bits).unwrap(), 0xFF00_0000);
    assert_eq!(m.mem.read_u32(bits + 4).unwrap(), 0xFFFF_0000);
}

#[test]
fn d3dx_create_texture_from_file_in_memory_dxt1() {
    let mut m = setup();
    let dev = create_device(&mut m);
    // DXT1 4x4: c0 = vermelho 565 (0xF800), c1 = azul 565 (0x001F),
    // índices todos 0 -> todos os pixels são c0 (vermelho).
    let dds = dds_dxt1(4, 4, 0xF800, 0x001F, 0);
    m.mem.write(A_ADDR, &dds).unwrap();
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXCreateTextureFromFileInMemory",
            &[dev, A_ADDR, dds.len() as u32, OUT_ADDR]
        ),
        0
    );
    let tex = m.mem.read_u32(OUT_ADDR).unwrap();
    assert_eq!(m.com_data(tex, 3), 21); // descomprimido para A8R8G8B8
    let bits = m.com_data(tex, 6);
    for i in 0..16 {
        assert_eq!(m.mem.read_u32(bits + i * 4).unwrap(), 0xFFFF_0000);
    }
}

#[test]
fn d3dx_create_texture_from_file_vfs() {
    let mut m = setup();
    let dev = create_device(&mut m);
    let dir = std::env::temp_dir().join("mdgemu-d3dx-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let bmp = bmp24(
        2,
        2,
        &[[0, 0, 255], [0, 255, 0], [255, 0, 0], [255, 255, 255]],
    );
    std::fs::write(dir.join("tex.bmp"), &bmp).unwrap();
    m.files.set_root(dir.clone());
    m.mem.write(SCRATCH + 0x400, b"tex.bmp\0").unwrap();
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXCreateTextureFromFile",
            &[dev, SCRATCH + 0x400, OUT_ADDR]
        ),
        0
    );
    let tex = m.mem.read_u32(OUT_ADDR).unwrap();
    assert_ne!(tex, 0);
    assert_eq!(m.com_data(tex, 3), 22);
    assert_eq!(m.mem.read_u32(m.com_data(tex, 6)).unwrap(), 0xFF00_00FF);
    // Arquivo inexistente -> D3DXERR_INVALIDDATA.
    m.mem.write(SCRATCH + 0x400, b"nope.bmp\0").unwrap();
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXCreateTextureFromFile",
            &[dev, SCRATCH + 0x400, OUT_ADDR]
        ),
        D3DXERR_INVALIDDATA
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn d3dx_load_surface_from_file() {
    let mut m = setup();
    let dev = create_device(&mut m);
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXCreateTexture",
            &[dev, 2, 2, 1, 0, 21, 1, OUT_ADDR]
        ),
        0
    );
    let tex = m.mem.read_u32(OUT_ADDR).unwrap();
    // GetSurfaceLevel(0, ppSurface) — slot 15 da textura.
    let args: [u32; 8] = [0, SCRATCH + 0x500, 0, 0, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DTexture8", 15, tex, &args).unwrap();
    assert_eq!((ret, n), (0, 2));
    let surf = m.mem.read_u32(SCRATCH + 0x500).unwrap();
    assert_ne!(surf, 0);
    assert_eq!(m.com_kind(surf).as_deref(), Some("IDirect3DSurface8"));
    // O arquivo vai pelo VFS: escreve no temp dir e aponta a raiz.
    let dir = std::env::temp_dir().join("mdgemu-d3dx-test2");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let bmp = bmp24(
        2,
        2,
        &[[0, 0, 255], [0, 255, 0], [255, 0, 0], [255, 255, 255]],
    );
    std::fs::write(dir.join("s.bmp"), &bmp).unwrap();
    m.files.set_root(dir.clone());
    m.mem.write(SCRATCH + 0x400, b"s.bmp\0").unwrap();
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXLoadSurfaceFromFile",
            &[surf, 0, SCRATCH + 0x400]
        ),
        0
    );
    let bits = m.com_data(surf, 5);
    assert_eq!(m.mem.read_u32(bits).unwrap(), 0xFF00_00FF); // azul
    assert_eq!(m.mem.read_u32(bits + 4).unwrap(), 0xFFFF_FFFF); // branco
    assert_eq!(m.mem.read_u32(bits + 8).unwrap(), 0xFFFF_0000); // vermelho
    assert_eq!(m.mem.read_u32(bits + 12).unwrap(), 0xFF00_FF00); // verde
                                                                 // Com retângulo de origem (1,0,2,1): o pixel de cima-direita
                                                                 // (branco) é copiado para a ORIGEM do destino (pDestRect NULL);
                                                                 // o resto fica intacto.
    for i in 0..4 {
        m.mem.write_u32(bits + i * 4, 0xDEAD_BEEF).unwrap();
    }
    // RECT (left, top, right, bottom) em SCRATCH+0x600.
    m.mem.write_u32(SCRATCH + 0x600, 1).unwrap();
    m.mem.write_u32(SCRATCH + 0x604, 0).unwrap();
    m.mem.write_u32(SCRATCH + 0x608, 2).unwrap();
    m.mem.write_u32(SCRATCH + 0x60C, 1).unwrap();
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXLoadSurfaceFromFile",
            &[surf, SCRATCH + 0x600, SCRATCH + 0x400]
        ),
        0
    );
    assert_eq!(m.mem.read_u32(bits).unwrap(), 0xFFFF_FFFF);
    assert_eq!(m.mem.read_u32(bits + 8).unwrap(), 0xDEAD_BEEF);
    assert_eq!(m.mem.read_u32(bits + 12).unwrap(), 0xDEAD_BEEF);
    // Imagem maior que a superfície -> D3DXERR_INVALIDDATA.
    let big = bmp24(4, 4, &[[0, 0, 0]; 16]);
    std::fs::write(dir.join("big.bmp"), &big).unwrap();
    m.mem.write(SCRATCH + 0x400, b"big.bmp\0").unwrap();
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXLoadSurfaceFromFile",
            &[surf, 0, SCRATCH + 0x400]
        ),
        D3DXERR_INVALIDDATA
    );
    // Erros: superfície NULL / objeto que não é superfície.
    assert_eq!(
        call_d3dx(&mut m, "D3DXLoadSurfaceFromFile", &[0, 0, SCRATCH + 0x400]),
        D3DERR_INVALIDCALL
    );
    assert_eq!(
        call_d3dx(
            &mut m,
            "D3DXLoadSurfaceFromFile",
            &[tex, 0, SCRATCH + 0x400]
        ),
        D3DERR_INVALIDCALL
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// BMP 24bpp 4x4 com quadrantes distintos (top-down): TL=vermelho,
/// TR=verde, BL=azul, BR=branco.
fn bmp_4x4_quadrants() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&(54u32 + 48).to_le_bytes());
    b.extend_from_slice(&[0u8; 4]);
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&4i32.to_le_bytes());
    b.extend_from_slice(&4i32.to_le_bytes()); // height > 0 = bottom-up
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&24u16.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&48u32.to_le_bytes());
    b.extend_from_slice(&[0u8; 16]);
    let red = [0x00u8, 0x00, 0xFF];
    let green = [0x00, 0xFF, 0x00];
    let blue = [0xFF, 0x00, 0x00];
    let white = [0xFF, 0xFF, 0xFF];
    for row in 0..4 {
        // File rows 0-1 = imagem bottom (azul/branco); 2-3 = top (vermelho/verde).
        let (l, r) = if row < 2 { (blue, white) } else { (red, green) };
        for _ in 0..2 {
            b.extend_from_slice(&l);
        }
        for _ in 0..2 {
            b.extend_from_slice(&r);
        }
    }
    b
}

#[test]
fn d3dx_create_texture_from_file_in_memory_gera_mipmaps() {
    let mut m = setup();
    m.gpu = Some(Box::new(emu_gpu::NullGpu::new()));
    m.gpu.as_mut().unwrap().init().unwrap();
    let bmp = bmp_4x4_quadrants();
    let bmp_addr = SCRATCH + 0x800;
    m.mem.write(bmp_addr, &bmp).unwrap();
    let uploads_before = m.counters.tex_uploads;
    // device != 0 (o handler rejeita NULL); qualquer endereço serve —
    // a textura só o guarda em data[8].
    let ret = call_d3dx(
        &mut m,
        "D3DXCreateTextureFromFileInMemory",
        &[0x1000_0000, bmp_addr, bmp.len() as u32, OUT_ADDR],
    );
    assert_eq!(
        ret, 0,
        "D3DXCreateTextureFromFileInMemory deve retornar S_OK"
    );
    let tex = m.mem.read_u32(OUT_ADDR).unwrap();
    assert_ne!(tex, 0);
    assert_eq!(m.com_data(tex, 0), 4, "w");
    assert_eq!(m.com_data(tex, 1), 4, "h");
    assert_eq!(m.com_data(tex, 2), 3, "4x4 tem 3 níveis (4, 2, 1)");
    assert_eq!(m.com_data(tex, 3), 22, "BMP 24bpp -> X8R8G8B8");
    let bits = m.com_data(tex, 6);
    let bits_size = m.com_data(tex, 7);
    assert_eq!(bits_size, 64 + 16 + 4, "cadeia completa no buffer");
    assert_ne!(bits, 0);
    // Nível 0: pixel (0,0) vermelho (X8R8G8B8 LE).
    let mut px = [0u8; 4];
    m.mem.read(bits, &mut px).unwrap();
    assert_eq!(px, [0x00, 0x00, 0xFF, 0xFF], "nível 0 (0,0) vermelho");
    // Nível 1 (offset 64): 2x2 = quadrantes.
    let mut l1 = [0u8; 16];
    m.mem.read(bits + 64, &mut l1).unwrap();
    assert_eq!(&l1[0..4], &[0x00, 0x00, 0xFF, 0xFF], "nível 1 TL vermelho");
    assert_eq!(&l1[4..8], &[0x00, 0xFF, 0x00, 0xFF], "nível 1 TR verde");
    assert_eq!(&l1[8..12], &[0xFF, 0x00, 0x00, 0xFF], "nível 1 BL azul");
    assert_eq!(&l1[12..16], &[0xFF, 0xFF, 0xFF, 0xFF], "nível 1 BR branco");
    // Nível 2 (offset 80): 1x1 = média de tudo.
    let mut l2 = [0u8; 4];
    m.mem.read(bits + 80, &mut l2).unwrap();
    assert_eq!(l2, [0x80, 0x80, 0x80, 0xFF], "nível 2 média");
    // Um upload por nível.
    assert_eq!(m.counters.tex_uploads, uploads_before + 3);
}
