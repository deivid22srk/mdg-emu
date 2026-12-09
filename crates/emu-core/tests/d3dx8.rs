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
    let ret = call_d3dx(
        &mut m,
        "D3DXMatrixMultiply",
        &[OUT_ADDR, A_ADDR, B_ADDR],
    );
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
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 10.0 / 9.0, 1.0, //
            0.0, 0.0, -10.0 / 9.0, 0.0,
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
            2.0 / 1024.0, 0.0, 0.0, 0.0, //
            0.0, 2.0 / 768.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            -1.0, -1.0, 0.0, 1.0,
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
/// `d3dx8.dll` resolve as 7 funções via `m.hle.resolve` (o registro
/// esperou o TEMP-DIAG-MENU4 do Madagascar sair do `lib.rs`).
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
    ] {
        let f = m
            .hle
            .resolve("d3dx8.dll", func)
            .unwrap_or_else(|| panic!("{func} não resolvido no HLE"));
        assert_eq!(f.dll, "d3dx8.dll");
    }
    // Os 5 exports de textura/buffer/superfície NÃO existem (ainda).
    assert!(
        m.hle.resolve("d3dx8.dll", "D3DXCreateTexture").is_none(),
        "D3DXCreateTexture não deve resolver (não implementado)"
    );
}
