//! Teste de integração: a camada D3D8 do `Machine` conversa com o `GpuBackend`.
//!
//! Usa o backend de GPU **nulo** (sem GPU real) e dispara `Clear`/`Present`
//! como os jogos fazem, verificando que os comandos chegam ao backend.

use emu_api::memory::GuestMemory;

#[test]
fn d3d8_clear_chega_no_backend() {
    let mut m = emu_core::Machine::new().unwrap();
    m.gpu = Some(Box::new(emu_gpu::NullGpu::new()));
    m.gpu.as_mut().unwrap().init().unwrap();

    // Monta a pilha como quem chama `Clear(this, 0, 0, D3DCLEAR_TARGET, cor, 1.0, 0)`.
    // `args[3]` = cor (0xFF3366CC = ARGB azul).
    let stack = 0x3000_0000u32;
    m.mem
        .map_region(
            stack - 0x1000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    let color: u32 = 0xFF33_66CC;
    let args: [u32; 8] = [0, 0, 1 /*D3DCLEAR_TARGET*/, color, 0, 0, 0, 0];
    let mut sp = stack;
    for a in args.iter().rev() {
        sp -= 4;
        m.mem.write_u32(sp, *a).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap(); // retorno
    m.regs.esp = sp;

    // `this` = um objeto COM de device (basta um ponteiro qualquer no ecx).
    let this = 0x1000_0000u32;
    m.regs.ecx = this;

    // Dispara o slot 36 (Clear) canônico do IDirect3DDevice8.
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 36, this, &args).unwrap();
    assert_eq!(ret, 0, "Clear deve retornar D3D_OK");
    assert_eq!(
        n, 6,
        "Clear tem 6 argumentos (Count, pRects, Flags, Color, Z, Stencil)"
    );

    // A cor de limpeza foi registrada e convertida de ARGB para floats.
    let c = m.last_clear.expect("Clear deveria registrar a cor");
    assert!((c.r - 0.2).abs() < 0.01, "r ~ 0x33/255");
    assert!((c.g - 0.4).abs() < 0.02, "g ~ 0x66/255");
    assert!((c.b - 0.8).abs() < 0.01, "b ~ 0xCC/255");
    assert!((c.a - 1.0).abs() < 0.01);

    // Present (slot 15) marca o quadro pendente.
    let (_ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 15, this, &args).unwrap();
    assert!(m.present_pending);

    // O gpu nulo reporta recursos funcionais.
    assert_eq!(m.gpu.as_ref().unwrap().name(), "null");
}

#[test]
fn d3d8_create_texture_slot20_preenche_o_out_param() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    m.mem
        .map_region(
            out,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    let args = [0, 0, 0, 0, 21, 1, out, 0];

    let (ret, cleaned) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 20, 0, &args).unwrap();

    assert_eq!(ret, 0, "CreateTexture deve retornar D3D_OK");
    assert_eq!(cleaned, 7, "CreateTexture D3D8 recebe sete argumentos");
    assert_ne!(
        m.mem.read_u32(out).unwrap(),
        0,
        "CreateTexture deve preencher ppTexture para o parser RenderWare"
    );
}

#[test]
fn d3d8_get_target_slots32_33_preenchem_superficies() {
    let mut m = emu_core::Machine::new().unwrap();
    let out = 0x3000_0000;
    m.mem
        .map_region(
            out,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();

    for slot in [32, 33] {
        m.mem.write_u32(out, 0).unwrap();
        let args = [out, 0, 0, 0, 0, 0, 0, 0];
        let (ret, cleaned) =
            emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", slot, 0, &args).unwrap();
        assert_eq!(ret, 0, "slot {slot} deve retornar D3D_OK");
        assert_eq!(cleaned, 1, "slot {slot} recebe um argumento");
        assert_ne!(
            m.mem.read_u32(out).unwrap(),
            0,
            "slot {slot} deve preencher o ponteiro de superfície"
        );
    }
}

#[test]
fn d3d8_texture_renderware_record_tem_superficie_level0() {
    let mut m = emu_core::Machine::new().unwrap();
    let record = 0x3000_0000;
    m.mem
        .map_region(
            record,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.mem.write_u32(record + 8, 1).unwrap();
    m.mem.write_u32(record + 0x18, 0xff).unwrap();
    let args = [0, 0, 0, 0, 21, 1, record, 0];

    emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 20, 0, &args).unwrap();

    assert_ne!(m.mem.read_u32(record).unwrap(), 0, "texture");
    assert_ne!(m.mem.read_u32(record + 0x0c).unwrap(), 0, "surface nível 0");
}

#[test]
fn d3d8_surface_lockrect_entrega_buffer_guest() {
    let mut m = emu_core::Machine::new().unwrap();
    let locked = 0x3000_0000;
    m.mem
        .map_region(
            locked,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    let surface = m
        .create_com_object(
            "IDirect3DSurface8",
            emu_d3d8::IDIRECT3DSURFACE8,
            vec![64, 64, 0, 0],
        )
        .unwrap();
    let args = [locked, 0, 0, 0, 0, 0, 0, 0];

    let (ret, cleaned) =
        emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 9, surface, &args).unwrap();

    assert_eq!(ret, 0);
    assert_eq!(cleaned, 3);
    assert_eq!(m.mem.read_u32(locked).unwrap(), 64 * 4);
    let bits = m.mem.read_u32(locked + 4).unwrap();
    assert_ne!(bits, 0);
    m.mem
        .write_u32(bits + (64 * 64 * 4) - 4, 0xDEAD_BEEF)
        .unwrap();

    emu_core::d3d8::dispatch(&mut m, "IDirect3DSurface8", 9, surface, &args).unwrap();
    assert_eq!(
        m.mem.read_u32(locked + 4).unwrap(),
        bits,
        "LockRect deve reutilizar o buffer e não consumir heap em cada chamada"
    );
    assert_eq!(m.d3d8_lockrect_capacity, 4 * 1024 * 1024);
}
