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

    // Dispara o método 38 (Clear) do IDirect3DDevice8.
    let (ret, n) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 38, this, &args).unwrap();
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

    // Present (método 17) marca o quadro pendente.
    let (_ret, _) = emu_core::d3d8::dispatch(&mut m, "IDirect3DDevice8", 17, this, &args).unwrap();
    assert!(m.present_pending);

    // O gpu nulo reporta recursos funcionais.
    assert_eq!(m.gpu.as_ref().unwrap().name(), "null");
}
