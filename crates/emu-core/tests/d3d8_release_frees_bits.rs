//! Teste de integração: `Release` liberta os bits do guest (F12).
//!
//! Antes, o `Release` centralizado só zerava o refcount e os bits de
//! textura/superfície/VB/IB ficavam vivos para sempre no heap do guest:
//! o Bob Esponja cria/liberta superfícies e texturas em loop na tela de
//! loading e o heap ia 75 MB -> 523 MB até estourar os 512 MB
//! (`sem memória para o buffer temporário de LockRect`).
//!
//! O objeto NÃO é removido do registro (o Antz quebra se remover — o
//! jogo chama métodos em objetos já liberados); só os bits voltam à
//! free-list do `guest_alloc`. Segurança zumbi: `LockRect`/`LockBox`/
//! `Lock` realocam os bits sob demanda quando o objeto é revivido
//! (`AddRef` depois do `Release`).

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const OUT: u32 = 0x3000_0000;
const FMT_A8R8G8B8: u32 = 21;

fn map_mem(m: &mut emu_core::Machine, addr: u32, size: usize) {
    m.mem
        .map_region(
            addr,
            size,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
}

fn create_device(m: &mut emu_core::Machine) -> u32 {
    let out = OUT;
    let args: [u32; 8] = [0, 1, 0, 0, 0, out, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(m, "IDirect3D8", 15, 0, &args).unwrap();
    assert_eq!(ret, 0, "CreateDevice deve retornar D3D_OK");
    assert_eq!(n, 6);
    let dev = m.mem.read_u32(out).unwrap();
    assert_ne!(dev, 0);
    dev
}

fn create_texture(m: &mut emu_core::Machine, dev: u32, w: u32, h: u32) -> u32 {
    let out = OUT + 0x100;
    let args: [u32; 8] = [w, h, 1, 0, FMT_A8R8G8B8, 1, out, 0];
    let (ret, n) = emu_core::d3d8::dispatch(m, "IDirect3DDevice8", 20, dev, &args).unwrap();
    assert_eq!((ret, n), (0, 7));
    let tex = m.mem.read_u32(out).unwrap();
    assert_ne!(tex, 0);
    tex
}

fn create_image_surface(m: &mut emu_core::Machine, dev: u32, w: u32, h: u32) -> u32 {
    let out = OUT + 0x200;
    let args: [u32; 8] = [w, h, FMT_A8R8G8B8, out, 0, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(m, "IDirect3DDevice8", 27, dev, &args).unwrap();
    assert_eq!((ret, n), (0, 4));
    let surf = m.mem.read_u32(out).unwrap();
    assert_ne!(surf, 0);
    surf
}

fn create_vb(m: &mut emu_core::Machine, dev: u32, len: u32) -> u32 {
    let out = OUT + 0x300;
    let args: [u32; 8] = [len, 0, 0, 1, out, 0, 0, 0];
    let (ret, n) = emu_core::d3d8::dispatch(m, "IDirect3DDevice8", 23, dev, &args).unwrap();
    assert_eq!((ret, n), (0, 5));
    let vb = m.mem.read_u32(out).unwrap();
    assert_ne!(vb, 0);
    vb
}

fn release(m: &mut emu_core::Machine, kind: &str, this: u32) -> u32 {
    let (ret, n) = emu_core::d3d8::dispatch(m, kind, 2, this, &[0; 8]).unwrap();
    assert_eq!(n, 0);
    ret
}

fn addref(m: &mut emu_core::Machine, kind: &str, this: u32) -> u32 {
    let (ret, n) = emu_core::d3d8::dispatch(m, kind, 1, this, &[0; 8]).unwrap();
    assert_eq!(n, 0);
    ret
}

#[test]
fn release_texture_frees_bits_and_reuses_block() {
    let mut m = emu_core::Machine::new().unwrap();
    map_mem(&mut m, OUT, 0x1000);
    let dev = create_device(&mut m);

    let tex = create_texture(&mut m, dev, 256, 256);
    let bits = m.com_data(tex, 6);
    let size = m.com_data(tex, 7);
    assert_ne!(bits, 0, "textura nasce com bits");
    assert_eq!(size, 256 * 256 * 4, "256x256 A8R8G8B8 = 256 KiB");
    assert!(m.alloc_sizes.contains_key(&bits), "bits vivos no heap");

    assert_eq!(release(&mut m, "IDirect3DTexture8", tex), 0);
    assert_eq!(m.com_data(tex, 6), 0, "bits zerados no Release");
    assert_eq!(m.com_data(tex, 7), 0, "tamanho zerado no Release");
    assert!(
        !m.alloc_sizes.contains_key(&bits),
        "bloco devolvido à free-list"
    );

    // O próximo CreateTexture do mesmo tamanho reutiliza o bloco.
    let tex2 = create_texture(&mut m, dev, 256, 256);
    assert_eq!(
        m.com_data(tex2, 6),
        bits,
        "free-list reutiliza o bloco libertado"
    );
}

#[test]
fn release_image_surface_frees_bits() {
    let mut m = emu_core::Machine::new().unwrap();
    map_mem(&mut m, OUT, 0x1000);
    let dev = create_device(&mut m);

    // 800x600 A8R8G8B8 = 1.920.000 bytes — o bloco que dominava o heap
    // do Bob Esponja (49x vivo em 4B).
    let surf = create_image_surface(&mut m, dev, 800, 600);
    let bits = m.com_data(surf, 5);
    assert_ne!(bits, 0, "superfície nasce com bits");
    assert_eq!(m.alloc_sizes.get(&bits), Some(&1_920_000));
    assert_eq!(release(&mut m, "IDirect3DSurface8", surf), 0);
    assert_eq!(m.com_data(surf, 5), 0, "bits zerados no Release");
    assert!(
        !m.alloc_sizes.contains_key(&bits),
        "bloco devolvido à free-list"
    );

    let surf2 = create_image_surface(&mut m, dev, 800, 600);
    assert_eq!(m.com_data(surf2, 5), bits, "bloco reutilizado");
}

#[test]
fn release_vertex_buffer_frees_bits_and_lock_reallocs() {
    let mut m = emu_core::Machine::new().unwrap();
    map_mem(&mut m, OUT, 0x1000);
    let dev = create_device(&mut m);

    let vb = create_vb(&mut m, dev, 1024);
    let base = m.com_data(vb, 0);
    assert_ne!(base, 0, "VB nasce com buffer");
    assert_eq!(release(&mut m, "IDirect3DVertexBuffer8", vb), 0);
    assert_eq!(m.com_data(vb, 0), 0, "base zerada no Release");
    assert!(!m.alloc_sizes.contains_key(&base), "bloco devolvido");

    // Zumbi: Lock depois do Release realoca e devolve ponteiro válido.
    let out = OUT + 0x400;
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DVertexBuffer8",
        11,
        vb,
        &[0, 0, out, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (0, 4));
    let ptr = m.mem.read_u32(out).unwrap();
    assert_ne!(ptr, 0, "Lock realoca o buffer do VB revivido");
    assert_ne!(m.com_data(vb, 0), 0);
}

#[test]
fn release_texture_then_addref_lockrect_reallocs() {
    let mut m = emu_core::Machine::new().unwrap();
    map_mem(&mut m, OUT, 0x1000);
    let dev = create_device(&mut m);

    let tex = create_texture(&mut m, dev, 64, 64);
    let bits = m.com_data(tex, 6);
    assert_ne!(bits, 0);
    assert_eq!(release(&mut m, "IDirect3DTexture8", tex), 0);
    assert_eq!(addref(&mut m, "IDirect3DTexture8", tex), 1, "revive");

    // LockRect na textura revivida realoca os bits (não devolve pBits=0).
    let out = OUT + 0x500;
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DTexture8",
        16,
        tex,
        &[0, out, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (0, 4));
    let pbits = m.mem.read_u32(out + 4).unwrap();
    assert_ne!(pbits, 0, "LockRect realoca os bits da textura revivida");
    assert_eq!(m.com_data(tex, 6), pbits);
    assert_eq!(m.com_data(tex, 7), 64 * 64 * 4);
}

#[test]
fn release_surface_level_does_not_free_parent_texture_bits() {
    let mut m = emu_core::Machine::new().unwrap();
    map_mem(&mut m, OUT, 0x1000);
    let dev = create_device(&mut m);

    let tex = create_texture(&mut m, dev, 128, 128);
    let bits = m.com_data(tex, 6);
    let size = m.com_data(tex, 7);
    assert_ne!(bits, 0);

    // GetSurfaceLevel(0) — a superfície partilha o buffer da textura.
    let out = OUT + 0x600;
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DTexture8",
        15,
        tex,
        &[0, out, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (0, 2));
    let surf = m.mem.read_u32(out).unwrap();
    assert_ne!(surf, 0);
    assert_eq!(m.com_data(surf, 2), tex, "superfície filha da textura");
    assert_eq!(m.com_data(surf, 5), bits, "partilha o buffer");

    // Libertar a superfície NÃO liberta os bits da textura.
    assert_eq!(release(&mut m, "IDirect3DSurface8", surf), 0);
    assert_eq!(m.com_data(tex, 6), bits, "bits da textura intactos");
    assert_eq!(m.com_data(tex, 7), size);
    assert!(m.alloc_sizes.contains_key(&bits));

    // Libertar a textura liberta os bits e invalida a filha.
    assert_eq!(release(&mut m, "IDirect3DTexture8", tex), 0);
    assert_eq!(m.com_data(tex, 6), 0);
    assert!(!m.alloc_sizes.contains_key(&bits));
    assert_eq!(m.com_data(surf, 5), 0, "filha invalidada");
}

#[test]
fn double_release_does_not_double_free() {
    let mut m = emu_core::Machine::new().unwrap();
    map_mem(&mut m, OUT, 0x1000);
    let dev = create_device(&mut m);

    let tex = create_texture(&mut m, dev, 32, 32);
    let bits = m.com_data(tex, 6);
    assert_eq!(release(&mut m, "IDirect3DTexture8", tex), 0);
    // Segundo Release (refcount já 0): não faz nada, não quebra.
    assert_eq!(release(&mut m, "IDirect3DTexture8", tex), 0);
    assert_eq!(m.com_data(tex, 6), 0);
    assert!(!m.alloc_sizes.contains_key(&bits));
    // O bloco continua reutilizável.
    let tex2 = create_texture(&mut m, dev, 32, 32);
    assert_eq!(m.com_data(tex2, 6), bits);
}
