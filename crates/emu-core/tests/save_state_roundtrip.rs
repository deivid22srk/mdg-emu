//! Round-trip de savestate (ACHADO-045, Fase 5): roda, salva, continua,
//! recarrega e continua de novo — a trajetória tem que ser idêntica.
//! Também: corrupção vira erro tipado sem tocar na máquina, VFS/threads/
//! COM restauram, e o relógio de parede não salta na pausa/load.
//!
//! Os testes deste binário compartilham globais (mixer/input/DEV_STATE)
//! via save/load, então rodam serializados por um lock.

use std::sync::Mutex;

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

/// Programa: eax += 3, ecx++, counter++ em loop até ecx = 1_000_000.
fn machine_loop() -> emu_core::Machine {
    let mut m = emu_core::Machine::new().unwrap();
    let code: &[u8] = &[
        0xB8, 0, 0, 0, 0, // mov eax, 0
        0xB9, 0, 0, 0, 0, // mov ecx, 0
        0x83, 0xC0, 0x03, // loop: add eax, 3
        0x41, // inc ecx
        0xFF, 0x05, 0x00, 0x10, 0x30, 0x00, // inc dword [0x00301000]
        0x81, 0xF9, 0x40, 0x42, 0x0F, 0x00, // cmp ecx, 1000000
        0x75, 0xEE, // jne loop
        0xF4, // hlt
    ];
    m.mem
        .map_region(
            0x1000,
            0x1000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    m.mem.write(0x1000, code).unwrap();
    m.mem
        .map_region(
            0x0030_1000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, 0x0030_0800);
    m
}

fn run_budget(m: &mut emu_core::Machine, budget: u64) {
    match m.run(budget) {
        Ok(_) => {}
        Err(e) if format!("{e}").contains("orçamento") => {}
        Err(e) => panic!("run falhou: {e}"),
    }
}

fn counter(m: &emu_core::Machine) -> u32 {
    m.mem.read_u32(0x0030_1000).unwrap()
}

#[test]
fn roundtrip_execucao_identica() {
    let _g = serial();
    let mut m = machine_loop();
    run_budget(&mut m, 2_000);
    let save_a = m.save_state().unwrap();
    let (eax_a, ecx_a, counter_a, insn_a) =
        (m.regs.eax, m.regs.ecx, counter(&m), m.instructions);
    assert!(counter_a > 0, "o loop rodou antes do save");

    run_budget(&mut m, 5_000);
    let (eax_b, ecx_b, counter_b, insn_b) =
        (m.regs.eax, m.regs.ecx, counter(&m), m.instructions);
    assert!(counter_b > counter_a);

    // Recarrega A: estado volta exatamente.
    m.load_state(&save_a).unwrap();
    assert_eq!(m.regs.eax, eax_a);
    assert_eq!(m.regs.ecx, ecx_a);
    assert_eq!(counter(&m), counter_a);
    assert_eq!(m.instructions, insn_a);

    // Continua o mesmo tanto: trajetória idêntica à primeira.
    run_budget(&mut m, 5_000);
    assert_eq!(m.regs.eax, eax_b);
    assert_eq!(m.regs.ecx, ecx_b);
    assert_eq!(counter(&m), counter_b);
    assert_eq!(m.instructions, insn_b);
}

#[test]
fn roundtrip_em_maquina_nova() {
    let _g = serial();
    let mut m = machine_loop();
    run_budget(&mut m, 3_000);
    let save = m.save_state().unwrap();
    run_budget(&mut m, 4_000);
    let expected = (m.regs.eax, counter(&m), m.instructions);

    // Máquina nova, sem load_pe/start: o savestate carrega tudo
    // (memória, thunks, threads) e a execução continua.
    let mut m2 = emu_core::Machine::new().unwrap();
    m2.load_state(&save).unwrap();
    run_budget(&mut m2, 4_000);
    assert_eq!((m2.regs.eax, counter(&m2), m2.instructions), expected);
}

#[test]
fn corrupcao_erro_tipado_sem_tocar_na_maquina() {
    let _g = serial();
    let mut m = machine_loop();
    run_budget(&mut m, 2_000);
    let save = m.save_state().unwrap();
    run_budget(&mut m, 2_000);
    let (eax, cnt, insn) = (m.regs.eax, counter(&m), m.instructions);

    // Truncado, flip no payload, magic e versão errados.
    assert!(m.load_state(&save[..save.len() / 2]).is_err());
    let mut bad = save.clone();
    let last = bad.len() - 1;
    bad[last] ^= 0xFF;
    assert!(m.load_state(&bad).is_err());
    let mut bad = save.clone();
    bad[0] = b'X';
    assert!(m.load_state(&bad).is_err());
    let mut bad = save.clone();
    bad[4] = 99; // format_version
    let e = m.load_state(&bad).unwrap_err();
    assert!(format!("{e}").contains("versão"), "erro claro: {e}");
    assert!(m.load_state(&[]).is_err());
    assert!(m.load_state(&[0u8; 64]).is_err());

    // Nada mudou.
    assert_eq!(m.regs.eax, eax);
    assert_eq!(counter(&m), cnt);
    assert_eq!(m.instructions, insn);
    // E o save bom continua carregando.
    m.load_state(&save).unwrap();
    assert!(counter(&m) < cnt);
}

#[test]
fn vfs_posicao_e_handle_restauram() {
    let _g = serial();
    let dir = std::env::temp_dir().join(format!(
        "mdg-fase5-vfs-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("dados.bin"), b"0123456789abcdef").unwrap();

    let mut m = machine_loop();
    m.files.set_root(dir.clone());
    let h = m.files.open("dados.bin", false, false, false);
    assert_ne!(h, 0);
    assert_eq!(m.files.read(h, 4).unwrap(), b"0123");
    let save = m.save_state().unwrap();

    // Avança e fecha na trajetória "errada".
    assert_eq!(m.files.read(h, 8).unwrap(), b"456789ab");
    assert!(m.files.close(h));

    m.load_state(&save).unwrap();
    // Handle vivo de novo, na posição do save.
    assert_eq!(m.files.tell(h), Some(4));
    assert_eq!(m.files.read(h, 4).unwrap(), b"4567");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn com_e_d3d8_restauram_e_reupload_gpu() {
    let _g = serial();
    let mut m = machine_loop();
    // Buffer de pixels de uma textura 4x4 A8R8G8B8 (fmt 21).
    let bits = m.guest_alloc(64, 16);
    m.mem.write(bits, &[0xAB; 64]).unwrap();
    m.gpu = Some(Box::new(emu_gpu::NullGpu::new()));
    let tex = m
        .create_com_object(
            "IDirect3DTexture8",
            emu_d3d8::IDIRECT3DTEXTURE8,
            vec![4, 4, 1, 21, 777, 1, bits, 64, 0, 0, 0, 0, 0, 1, 0],
        )
        .unwrap();
    m.bound_textures[0] = Some(tex);
    m.transform_world[0] = 2.5;
    m.current_fvf = 0x144;
    let save = m.save_state().unwrap();

    // Muta tudo.
    m.bound_textures[0] = None;
    m.transform_world[0] = 9.0;
    m.current_fvf = 0;
    m.com.objects.clear();

    m.load_state(&save).unwrap();
    assert_eq!(m.bound_textures[0], Some(tex));
    assert_eq!(m.transform_world[0], 2.5);
    assert_eq!(m.current_fvf, 0x144);
    let obj = m.com.by_this(tex).expect("textura restaurada");
    assert_eq!(obj.kind, "IDirect3DTexture8");
    // Re-upload: o id velho (777, de outro backend) foi substituído
    // por um recurso criado neste backend e has_gpu continua 1.
    assert_eq!(obj.data[5], 1, "has_gpu após re-upload");
    assert_ne!(obj.data[4], 777, "gpu id recriado no load");
}

#[test]
fn relogio_pausa_e_load_sem_salto() {
    let _g = serial();
    let mut m = machine_loop();
    m.set_wallclock(true);
    run_budget(&mut m, 1_000);
    let t0 = m.now_micros();
    m.pause_wallclock();
    std::thread::sleep(std::time::Duration::from_millis(60));
    // Sem congelar/reancorar, o relógio teria saltado ~60 ms.
    m.reanchor_wallclock();
    let t1 = m.now_micros();
    assert!(
        t1 - t0 < 20_000,
        "pausa não entra no relógio do guest: salto de {} us",
        t1 - t0
    );

    // Save, espera, load: o instante restaurado é o do save.
    let save = m.save_state().unwrap();
    let t_save = m.now_micros();
    std::thread::sleep(std::time::Duration::from_millis(60));
    m.load_state(&save).unwrap();
    let t_load = m.now_micros();
    assert!(
        t_load.abs_diff(t_save) < 20_000,
        "load reancora: save={t_save} load={t_load}"
    );
}

#[test]
fn arquivo_save_load() {
    let _g = serial();
    let mut m = machine_loop();
    run_budget(&mut m, 1_500);
    let path = std::env::temp_dir().join(format!(
        "mdg-fase5-{}.mgst",
        std::process::id()
    ));
    m.save_state_to(&path).unwrap();
    let cnt = counter(&m);
    run_budget(&mut m, 1_500);
    assert!(counter(&m) > cnt);
    m.load_state_from(&path).unwrap();
    assert_eq!(counter(&m), cnt);
    let _ = std::fs::remove_file(&path);
    // Arquivo ausente = erro tipado.
    assert!(m.load_state_from(&path).is_err());
}
