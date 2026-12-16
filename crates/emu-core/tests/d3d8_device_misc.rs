//! Teste de integração: D3D8 lote 4 — `TestCooperativeLevel`,
//! `ResourceManagerDiscardBytes`, cursor (`SetCursorProperties` /
//! `SetCursorPosition` / `ShowCursor`), `ProcessVertices`,
//! `DrawRectPatch` / `DrawTriPatch` / `DeletePatch`,
//! `RegisterSoftwareDevice` / `GetAdapterMonitor`, `PreLoad` /
//! `AddDirtyRect` / `AddDirtyBox` (no-op por design documentado).

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const OUT: u32 = 0x3000_0000;
const D3DERR_INVALIDCALL: u32 = 0x8876_086C;

fn map_mem(m: &mut emu_core::Machine, addr: u32, size: usize) {
    m.mem
        .map_region(
            addr,
            size,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
}

fn create_device(m: &mut emu_core::Machine, out: u32) -> u32 {
    let args: [u32; 8] = [0, 1, 0, 0, 0, out, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(m, "IDirect3D8", 15, 0, &args).unwrap();
    assert_eq!(ret, 0, "CreateDevice deve retornar D3D_OK");
    assert_eq!(n, 6);
    let dev = m.mem.read_u32(out).unwrap();
    assert_ne!(dev, 0);
    dev
}

fn dev_call(m: &mut emu_core::Machine, slot: usize, this: u32, args: [u32; 8]) -> (u32, u32) {
    emu_core::d3d8::dispatch(m, "IDirect3DDevice8", slot, this, &args).unwrap()
}

fn create_vb(m: &mut emu_core::Machine, len: u32, fvf: u32, out: u32) -> (u32, u32) {
    let args: [u32; 8] = [len, 0, fvf, 1, out, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(m, "IDirect3DDevice8", 23, 0, &args).unwrap();
    assert_eq!((ret, n), (0, 5));
    let this = m.mem.read_u32(out).unwrap();
    assert_ne!(this, 0);
    (this, m.com_data(this, 0))
}

fn write_f32s(m: &mut emu_core::Machine, addr: u32, vals: &[f32]) {
    let mut buf = Vec::with_capacity(vals.len() * 4);
    for v in vals {
        buf.extend_from_slice(&v.to_bits().to_le_bytes());
    }
    m.mem.write(addr, &buf).unwrap();
}

fn write_u32s(m: &mut emu_core::Machine, addr: u32, vals: &[u32]) {
    let mut buf = Vec::with_capacity(vals.len() * 4);
    for v in vals {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    m.mem.write(addr, &buf).unwrap();
}

fn read_f32s(m: &emu_core::Machine, addr: u32, n: usize) -> Vec<f32> {
    let mut buf = vec![0u8; n * 4];
    m.mem.read(addr, &mut buf).unwrap();
    buf.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

fn set_transform(m: &mut emu_core::Machine, dev: u32, state: u32, mat: [f32; 16]) {
    let addr = OUT + 0x800;
    write_f32s(m, addr, &mat);
    let (ret, n) = dev_call(m, 37, dev, [state, addr, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ret, n), (0, 2));
}

fn identity() -> [f32; 16] {
    let mut m = [0f32; 16];
    m[0] = 1.0;
    m[5] = 1.0;
    m[10] = 1.0;
    m[15] = 1.0;
    m
}

#[test]
fn d3d8_cooperative_level_resource_manager_cursor_monitor() {
    let mut m = emu_core::Machine::new().unwrap();
    map_mem(&mut m, OUT, 0x1000);
    let dev = create_device(&mut m, OUT + 0x100);

    // TestCooperativeLevel: D3D_OK (o device nunca é perdido).
    assert_eq!(dev_call(&mut m, 3, dev, [0; 8]), (0, 0));
    // ResourceManagerDiscardBytes: D3D_OK.
    assert_eq!(
        dev_call(&mut m, 5, dev, [1024, 0, 0, 0, 0, 0, 0, 0]),
        (0, 1)
    );

    // Cursor: hotspot/superfície guardados; posição guardada; ShowCursor
    // devolve a visibilidade ANTERIOR (nasce escondido).
    assert_eq!(
        dev_call(&mut m, 10, dev, [3, 4, 0x1234, 0, 0, 0, 0, 0]),
        (0, 3)
    );
    assert_eq!(m.com_data(dev, 6), 3);
    assert_eq!(m.com_data(dev, 7), 4);
    assert_eq!(m.com_data(dev, 8), 0x1234);
    assert_eq!(
        dev_call(&mut m, 11, dev, [100, 200, 0, 0, 0, 0, 0, 0]),
        (0, 3)
    );
    assert_eq!(m.com_data(dev, 9), 100);
    assert_eq!(m.com_data(dev, 10), 200);
    assert_eq!(dev_call(&mut m, 12, dev, [1, 0, 0, 0, 0, 0, 0, 0]), (0, 1));
    assert_eq!(dev_call(&mut m, 12, dev, [1, 0, 0, 0, 0, 0, 0, 0]), (1, 1));
    assert_eq!(dev_call(&mut m, 12, dev, [0, 0, 0, 0, 0, 0, 0, 0]), (1, 1));
    assert_eq!(dev_call(&mut m, 12, dev, [0, 0, 0, 0, 0, 0, 0, 0]), (0, 1));

    // GetAdapterMonitor: handle constante 1.
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3D8", 14, 0, &[0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!((ret, n), (1, 1));
    // RegisterSoftwareDevice: NULL é INVALIDCALL; válido guarda o callback.
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3D8", 3, 0, &[0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!((ret, n), (D3DERR_INVALIDCALL, 1));
    let (ret, n) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3D8", 3, 0, &[0x5678, 0, 0, 0, 0, 0, 0, 0])
            .unwrap();
    assert_eq!((ret, n), (0, 1));
}

#[test]
fn d3d8_preload_add_dirty_rect_box_noop_by_design() {
    let mut m = emu_core::Machine::new().unwrap();
    map_mem(&mut m, OUT, 0x1000);
    let _dev = create_device(&mut m, OUT + 0x100);

    // Textura 2D 64x64 A8R8G8B8 (fmt 22), 1 nível, pool MANAGED (1).
    let args: [u32; 8] = [64, 64, 1, 0, 22, 1, OUT + 0x200, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 20, 0, &args).unwrap();
    assert_eq!((ret, n), (0, 7));
    let tex = m.mem.read_u32(OUT + 0x200).unwrap();
    assert_ne!(tex, 0);
    // PreLoad / AddDirtyRect: S_OK por design (upload acontece no Unlock).
    assert_eq!(
        emu_core::d3d8::dispatch(&mut m, "IDirect3DTexture8", 9, tex, &[0u32; 8]).unwrap(),
        (0, 0)
    );
    assert_eq!(
        emu_core::d3d8::dispatch(
            &mut m,
            "IDirect3DTexture8",
            18,
            tex,
            &[OUT + 0x300, 0, 0, 0, 0, 0, 0, 0]
        )
        .unwrap(),
        (0, 1)
    );
    // Cubo: AddDirtyRect(face, pRect) — 2 args.
    let args: [u32; 8] = [64, 1, 0, 22, 1, OUT + 0x200, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 22, 0, &args).unwrap();
    assert_eq!((ret, n), (0, 6));
    let cube = m.mem.read_u32(OUT + 0x200).unwrap();
    assert_ne!(cube, 0);
    assert_eq!(
        emu_core::d3d8::dispatch(&mut m, "IDirect3DCubeTexture8", 9, cube, &[0u32; 8]).unwrap(),
        (0, 0)
    );
    assert_eq!(
        emu_core::d3d8::dispatch(
            &mut m,
            "IDirect3DCubeTexture8",
            18,
            cube,
            &[0, OUT + 0x300, 0, 0, 0, 0, 0, 0]
        )
        .unwrap(),
        (0, 2)
    );
    // Volume: AddDirtyBox(pBox) — 1 arg.
    let args: [u32; 8] = [64, 64, 16, 1, 0, 22, 1, OUT + 0x200];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 21, 0, &args).unwrap();
    assert_eq!((ret, n), (0, 8));
    let vol = m.mem.read_u32(OUT + 0x200).unwrap();
    assert_ne!(vol, 0);
    assert_eq!(
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVolumeTexture8", 9, vol, &[0u32; 8]).unwrap(),
        (0, 0)
    );
    assert_eq!(
        emu_core::d3d8::dispatch(
            &mut m,
            "IDirect3DVolumeTexture8",
            18,
            vol,
            &[OUT + 0x300, 0, 0, 0, 0, 0, 0, 0]
        )
        .unwrap(),
        (0, 1)
    );
    // VB / IB: PreLoad — S_OK por design.
    let (vb, _) = create_vb(&mut m, 64, 0x142, OUT + 0x200);
    assert_eq!(
        emu_core::d3d8::dispatch(&mut m, "IDirect3DVertexBuffer8", 9, vb, &[0u32; 8]).unwrap(),
        (0, 0)
    );
    let args: [u32; 8] = [64, 0, 101, 1, OUT + 0x200, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 24, 0, &args).unwrap();
    assert_eq!((ret, n), (0, 5));
    let ib = m.mem.read_u32(OUT + 0x200).unwrap();
    assert_ne!(ib, 0);
    assert_eq!(
        emu_core::d3d8::dispatch(&mut m, "IDirect3DIndexBuffer8", 9, ib, &[0u32; 8]).unwrap(),
        (0, 0)
    );
}

#[test]
fn d3d8_process_vertices_xyz_to_xyz_and_xyzrhw() {
    let mut m = emu_core::Machine::new().unwrap();
    map_mem(&mut m, OUT, 0x1000);
    let dev = create_device(&mut m, OUT + 0x100);

    // world/view = identidade; projection = escala x2 em X.
    let mut proj = identity();
    proj[0] = 2.0;
    set_transform(&mut m, dev, 256, identity()); // WORLD
    set_transform(&mut m, dev, 2, identity()); // VIEW
    set_transform(&mut m, dev, 3, proj); // PROJECTION

    // Fonte: 3 vértices 0x102 (XYZ+TEX1, 20 bytes): (1,2,3) uv(0.25,0.5),
    // (0,0,0) uv(0,0), (-1,5,-2) uv(1,1).
    let (src, src_addr) = create_vb(&mut m, 60, 0x102, OUT + 0x200);
    write_f32s(
        &mut m,
        src_addr,
        &[
            1.0, 2.0, 3.0, 0.25, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 5.0, -2.0, 1.0, 1.0,
        ],
    );
    // SetStreamSource(0, src, stride=20).
    assert_eq!(
        dev_call(&mut m, 83, dev, [0, src, 20, 0, 0, 0, 0, 0]),
        (0, 3)
    );

    // Destino 0x102: mesma FVF — posição transformada, UV copiada.
    let (dst, dst_addr) = create_vb(&mut m, 60, 0x102, OUT + 0x200);
    assert_eq!(
        dev_call(&mut m, 74, dev, [0, 0, 3, dst, 0, 0, 0, 0]),
        (0, 5)
    );
    let v = read_f32s(&m, dst_addr, 15);
    assert_eq!(v[0..3], [2.0, 2.0, 3.0]);
    assert_eq!(v[3..5], [0.25, 0.5]);
    assert_eq!(v[5..8], [0.0, 0.0, 0.0]);
    assert_eq!(v[10..13], [-2.0, 5.0, -2.0]);
    assert_eq!(v[13..15], [1.0, 1.0]);

    // Destino 0x144 (XYZRHW+DIFFUSE+TEX1, 28 bytes) a partir da fonte
    // 0x142 (XYZ+DIFFUSE+TEX1, 24 bytes): rhw=1.0, difusa e UV copiadas.
    let (src2, src2_addr) = create_vb(&mut m, 48, 0x142, OUT + 0x200);
    // 2 vértices: (1,1,1) difusa 0xFF112233 uv(0.5,0.25); (2,0,0) difusa
    // 0xFF445566 uv(0,1).
    write_f32s(&mut m, src2_addr, &[1.0, 1.0, 1.0]);
    m.mem.write_u32(src2_addr + 12, 0xFF11_2233).unwrap();
    write_f32s(&mut m, src2_addr + 16, &[0.5, 0.25]);
    write_f32s(&mut m, src2_addr + 24, &[2.0, 0.0, 0.0]);
    m.mem.write_u32(src2_addr + 36, 0xFF44_5566).unwrap();
    write_f32s(&mut m, src2_addr + 40, &[0.0, 1.0]);
    assert_eq!(
        dev_call(&mut m, 83, dev, [0, src2, 24, 0, 0, 0, 0, 0]),
        (0, 3)
    );
    let (dst2, dst2_addr) = create_vb(&mut m, 56, 0x144, OUT + 0x200);
    assert_eq!(
        dev_call(&mut m, 74, dev, [0, 0, 2, dst2, 0, 0, 0, 0]),
        (0, 5)
    );
    let v = read_f32s(&m, dst2_addr, 14);
    assert_eq!(v[0..4], [2.0, 1.0, 1.0, 1.0]); // x2, y, z, rhw=1
    assert_eq!(m.mem.read_u32(dst2_addr + 16).unwrap(), 0xFF11_2233);
    assert_eq!(v[5..7], [0.5, 0.25]);
    assert_eq!(v[7..11], [4.0, 0.0, 0.0, 1.0]);
    assert_eq!(m.mem.read_u32(dst2_addr + 44).unwrap(), 0xFF44_5566);
    assert_eq!(v[12..14], [0.0, 1.0]);

    // DONOTCOPYDATA: só a posição muda; o resto do destino fica intacto.
    write_f32s(&mut m, dst2_addr, &[9.0, 9.0, 9.0, 9.0, 9.0, 9.0, 9.0]);
    m.mem.write_u32(dst2_addr + 16, 0xDEAD_BEEF).unwrap();
    assert_eq!(
        dev_call(&mut m, 74, dev, [0, 0, 1, dst2, 1, 0, 0, 0]),
        (0, 5)
    );
    let v = read_f32s(&m, dst2_addr, 7);
    assert_eq!(v[0..4], [2.0, 1.0, 1.0, 1.0]);
    // O float 4 é a difusa (0xDEADBEEF, intacta); os floats 5..7 são u,v.
    assert_eq!(m.mem.read_u32(dst2_addr + 16).unwrap(), 0xDEAD_BEEF);
    assert_eq!(v[5..7], [9.0, 9.0]);

    // Erros: sem stream source / destino NULL / fora do intervalo / flag.
    let mut m2 = emu_core::Machine::new().unwrap();
    map_mem(&mut m2, OUT, 0x1000);
    let dev2 = create_device(&mut m2, OUT + 0x100);
    let (dst3, _) = create_vb(&mut m2, 60, 0x102, OUT + 0x200);
    assert_eq!(
        dev_call(&mut m2, 74, dev2, [0, 0, 1, dst3, 0, 0, 0, 0]).0,
        D3DERR_INVALIDCALL
    );
    assert_eq!(
        dev_call(&mut m, 74, dev, [0, 0, 1, 0, 0, 0, 0, 0]).0,
        D3DERR_INVALIDCALL
    );
    assert_eq!(
        dev_call(&mut m, 74, dev, [0, 0, 4, dst, 0, 0, 0, 0]).0,
        D3DERR_INVALIDCALL
    );
    assert_eq!(
        dev_call(&mut m, 74, dev, [0, 0, 1, dst, 2, 0, 0, 0]).0,
        D3DERR_INVALIDCALL
    );
    assert_eq!(
        dev_call(&mut m, 74, dev, [2, 0, 2, dst, 0, 0, 0, 0]).0,
        D3DERR_INVALIDCALL
    );
}

#[test]
fn d3d8_draw_patch_validates_and_delete_patch() {
    let mut m = emu_core::Machine::new().unwrap();
    m.gpu = Some(Box::new(emu_gpu::NullGpu::new()));
    m.gpu.as_mut().unwrap().init().unwrap();
    map_mem(&mut m, OUT, 0x1000);
    let dev = create_device(&mut m, OUT + 0x100);
    // VB 0x142 com 16 vértices de controle (grade 4x4 plana) + stream
    // source + SetVertexShader(0x142): o patch tessela de verdade.
    let (vb, vb_addr) = create_vb(&mut m, 16 * 24, 0x142, OUT + 0x200);
    for j in 0..4 {
        for i in 0..4 {
            let a = vb_addr + ((j * 4 + i) * 24) as u32;
            let words = [
                (i as f32).to_bits(),
                (j as f32).to_bits(),
                0f32.to_bits(),
                0xFFFF_FFFF,
                (i as f32).to_bits(),
                (j as f32).to_bits(),
            ];
            for (k, w) in words.iter().enumerate() {
                m.mem.write_u32(a + k as u32 * 4, *w).unwrap();
            }
        }
    }
    let ss: [u32; 8] = [0, vb, 24, 0, 0, 0, 0, 0];
    assert_eq!(dev_call(&mut m, 83, dev, ss), (0, 3));
    assert_eq!(
        dev_call(&mut m, 76, dev, [0x142, 0, 0, 0, 0, 0, 0, 0]),
        (0, 1)
    );
    // pNumSegs (2 floats) + infos válidas → D3D_OK e desenha.
    write_f32s(&mut m, OUT + 0x300, &[4.0, 4.0]);
    write_u32s(&mut m, OUT + 0x400, &[0, 0, 4, 4, 4, 0, 3]); // rect
    write_u32s(&mut m, OUT + 0x500, &[0, 10, 0, 3]); // tri
    let draws_before = m.counters.draws;
    assert_eq!(
        dev_call(
            &mut m,
            94,
            dev,
            [0, OUT + 0x300, OUT + 0x400, 0, 0, 0, 0, 0]
        ),
        (0, 3)
    );
    assert_eq!(
        dev_call(
            &mut m,
            95,
            dev,
            [0, OUT + 0x300, OUT + 0x500, 0, 0, 0, 0, 0]
        ),
        (0, 3)
    );
    assert_eq!(m.counters.draws, draws_before + 2, "os patches desenham");
    // NULL → INVALIDCALL.
    assert_eq!(
        dev_call(&mut m, 94, dev, [0, 0, OUT + 0x400, 0, 0, 0, 0, 0]).0,
        D3DERR_INVALIDCALL
    );
    assert_eq!(
        dev_call(&mut m, 95, dev, [0, OUT + 0x300, 0, 0, 0, 0, 0, 0]).0,
        D3DERR_INVALIDCALL
    );
    // Info zerada (grade 0x0) → INVALIDCALL, não D3D_OK.
    write_u32s(&mut m, OUT + 0x400, &[0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(
        dev_call(
            &mut m,
            94,
            dev,
            [0, OUT + 0x300, OUT + 0x400, 0, 0, 0, 0, 0]
        )
        .0,
        D3DERR_INVALIDCALL
    );
    // DeletePatch: 1 arg (a assinatura real) — D3D_OK.
    assert_eq!(dev_call(&mut m, 96, dev, [7, 0, 0, 0, 0, 0, 0, 0]), (0, 1));
}
