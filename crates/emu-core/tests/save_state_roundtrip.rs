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

/// Reempacota um savestate adulterando um componente (CRC
/// recalculado pelo `pack`): é o arquivo que passa no contêiner e
/// só pode ser barrado pela pré-validação do decode.
fn tamper(save: &[u8], comp_id: u32, f: impl Fn(&mut Vec<u8>)) -> Vec<u8> {
    let comps = emu_state::unpack(save).unwrap();
    let payloads: Vec<(u32, u32, Vec<u8>)> = comps
        .iter()
        .map(|c| {
            let mut payload = c.payload.to_vec();
            if c.id == comp_id {
                f(&mut payload);
            }
            (c.id, c.version, payload)
        })
        .collect();
    let components: Vec<emu_state::Component<'_>> = payloads
        .iter()
        .map(|(id, version, payload)| emu_state::Component {
            id: *id,
            version: *version,
            payload,
        })
        .collect();
    emu_state::pack(&components).unwrap()
}

#[test]
fn relogio_save_load_pausado_sem_salto() {
    let _g = serial();
    let mut m = machine_loop();
    m.set_wallclock(true);
    run_budget(&mut m, 1_000);
    // Fluxo do drawer: pausa, espera (usuário no menu), salva.
    m.pause_wallclock();
    let t_pause = m.now_micros();
    std::thread::sleep(std::time::Duration::from_millis(60));
    assert_eq!(m.now_micros(), t_pause, "relógio congelado na pausa");
    let save = m.save_state().unwrap();
    assert_eq!(m.now_micros(), t_pause, "save pausado não inclui a pausa");
    // Espera mais e carrega ainda pausado: nasce congelado no
    // instante do save e não anda até o resume.
    std::thread::sleep(std::time::Duration::from_millis(60));
    m.load_state(&save).unwrap();
    assert_eq!(m.now_micros(), t_pause, "load pausado preserva a pausa");
    std::thread::sleep(std::time::Duration::from_millis(60));
    assert_eq!(m.now_micros(), t_pause, "segue congelado após o load");
    m.reanchor_wallclock();
    let t_resume = m.now_micros();
    assert!(
        t_resume - t_pause < 20_000,
        "resume sem salto: {} us",
        t_resume - t_pause
    );
    std::thread::sleep(std::time::Duration::from_millis(30));
    assert!(m.now_micros() > t_resume, "relógio volta a andar");
}

#[test]
fn payload_adulterado_crc_recalculado_sem_tocar_na_maquina() {
    let _g = serial();
    let mut m = machine_loop();
    run_budget(&mut m, 2_000);
    let save = m.save_state().unwrap();
    run_budget(&mut m, 2_000);
    let (eax, cnt, insn) = (m.regs.eax, counter(&m), m.instructions);

    // Arena (comp 1): tipo de página inválido na primeira página.
    let bad = tamper(&save, 1, |p| {
        // [arena_len u32][count u32][idx u32][perm u8][epoch u32][kind u8]
        p[17] = 9;
    });
    assert!(m.load_state(&bad).is_err(), "arena adulterada recusada");
    // Arena com sobra de bytes (antes só falhava após trocar a arena).
    let bad = tamper(&save, 1, |p| {
        let arena_len = u32::from_le_bytes(p[0..4].try_into().unwrap());
        p[0..4].copy_from_slice(&(arena_len + 1).to_le_bytes());
        p.insert(4 + arena_len as usize, 0xAA);
    });
    assert!(m.load_state(&bad).is_err(), "arena com sobra recusada");
    // Input (comp 7): payload de input truncado em 1 byte.
    let bad = tamper(&save, 7, |p| {
        let mixer_len = u32::from_le_bytes(p[0..4].try_into().unwrap()) as usize;
        let at = 4 + mixer_len;
        let input_len = u32::from_le_bytes(p[at..at + 4].try_into().unwrap());
        p[at..at + 4].copy_from_slice(&(input_len - 1).to_le_bytes());
        p.remove(at + 4 + (input_len as usize) - 1);
    });
    assert!(m.load_state(&bad).is_err(), "input adulterado recusado");

    // Nada mudou em nenhum dos três casos.
    assert_eq!(m.regs.eax, eax);
    assert_eq!(counter(&m), cnt);
    assert_eq!(m.instructions, insn);
    m.load_state(&save).unwrap();
    assert!(counter(&m) < cnt);
}

/// Backend que registra destroys (colisão de id entre sessões).
struct RecordingGpu {
    next: u32,
    destroyed: std::rc::Rc<std::cell::RefCell<Vec<u32>>>,
}

impl emu_api::gpu::GpuBackend for RecordingGpu {
    fn init(&mut self) -> emu_api::EmuResult<String> {
        Ok("recording".into())
    }
    fn create_texture(
        &mut self,
        _desc: emu_api::gpu::TextureDesc,
    ) -> emu_api::EmuResult<emu_api::gpu::GpuResource> {
        let r = emu_api::gpu::GpuResource(self.next);
        self.next += 1;
        Ok(r)
    }
    fn create_buffer(
        &mut self,
        _desc: emu_api::gpu::BufferDesc,
    ) -> emu_api::EmuResult<emu_api::gpu::GpuResource> {
        let r = emu_api::gpu::GpuResource(self.next);
        self.next += 1;
        Ok(r)
    }
    fn create_pipeline(
        &mut self,
        _key: &emu_api::gpu::PipelineKey,
    ) -> emu_api::EmuResult<emu_api::gpu::GpuPipeline> {
        let p = emu_api::gpu::GpuPipeline(self.next);
        self.next += 1;
        Ok(p)
    }
    fn submit(&mut self, _cmd: emu_api::gpu::GpuCommand) -> emu_api::EmuResult<()> {
        Ok(())
    }
    fn flush(&mut self) -> emu_api::EmuResult<()> {
        Ok(())
    }
    fn resize(&mut self, _extent: emu_api::gpu::Extent2D) -> emu_api::EmuResult<()> {
        Ok(())
    }
    fn readback(&mut self) -> emu_api::EmuResult<Vec<u8>> {
        Ok(Vec::new())
    }
    fn destroy(&mut self, res: emu_api::gpu::GpuResource) -> emu_api::EmuResult<()> {
        self.destroyed.borrow_mut().push(res.0);
        Ok(())
    }
    fn name(&self) -> &'static str {
        "recording"
    }
}

#[test]
fn gpu_id_do_save_nao_destruido_neste_backend() {
    let _g = serial();
    let destroyed = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut m = machine_loop();
    let bits = m.guest_alloc(64, 16);
    m.mem.write(bits, &[0xAB; 64]).unwrap();
    // Backend atual já tem um recurso VIVO com id 777; o save traz
    // uma textura cujo gpu id (da sessão do save) também é 777.
    m.gpu = Some(Box::new(RecordingGpu {
        next: 777,
        destroyed: destroyed.clone(),
    }));
    let live = m
        .gpu
        .as_mut()
        .unwrap()
        .create_texture(emu_api::gpu::TextureDesc {
            format: emu_api::gpu::TextureFormat::A8R8G8B8,
            extent: emu_api::gpu::Extent2D {
                width: 4,
                height: 4,
            },
            levels: 1,
            usage: emu_api::gpu::TextureUsage::Sampled,
            faces: 1,
            depth: 1,
        })
        .unwrap();
    assert_eq!(live.0, 777);
    let tex = m
        .create_com_object(
            "IDirect3DTexture8",
            emu_d3d8::IDIRECT3DTEXTURE8,
            vec![4, 4, 1, 21, 777, 1, bits, 64, 0, 0, 0, 0, 0, 1, 0],
        )
        .unwrap();
    m.render_target = Some(emu_api::gpu::GpuResource(777));
    let save = m.save_state().unwrap();

    m.load_state(&save).unwrap();
    assert!(
        !destroyed.borrow().contains(&777),
        "id gravado não pode ser destruído neste backend: {:?}",
        destroyed.borrow()
    );
    let obj = m.com.by_this(tex).expect("textura restaurada");
    assert_ne!(obj.data[4], 777, "gpu id recriado");
    assert_eq!(m.render_target, None, "render_target cru removido");
    let first_restored = obj.data[4];

    // Segundo load: destrói o que o restore anterior criou (nosso),
    // continua sem tocar no 777 vivo.
    m.load_state(&save).unwrap();
    assert!(destroyed.borrow().contains(&first_restored));
    assert!(!destroyed.borrow().contains(&777));
}

/// Chama um handler HLE com os argumentos na pilha ([ret][args...]).
fn call_hle(m: &mut emu_core::Machine, dll: &str, name: &str, args: &[u32]) -> u32 {
    let mut sp = 0x0030_1800u32;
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

#[test]
fn globais_hle_e_tsc_restauram() {
    let _g = serial();
    let mut m = machine_loop();
    // TIMER_PERIODS: período único do teste, limpo antes.
    while call_hle(&mut m, "winmm.dll", "timeEndPeriod", &[37]) == 0 {}
    assert_eq!(call_hle(&mut m, "winmm.dll", "timeBeginPeriod", &[37]), 0);
    m.interp.set_tsc_ticks(123_456_789_000);
    let save = m.save_state().unwrap();

    // Trajetória descartada: encerra o período e mexe no TSC.
    assert_eq!(call_hle(&mut m, "winmm.dll", "timeEndPeriod", &[37]), 0);
    assert_eq!(call_hle(&mut m, "winmm.dll", "timeEndPeriod", &[37]), 97);
    m.interp.set_tsc_ticks(999);

    m.load_state(&save).unwrap();
    // O período voltou (o load não herda o global descartado)...
    assert_eq!(call_hle(&mut m, "winmm.dll", "timeEndPeriod", &[37]), 0);
    assert_eq!(call_hle(&mut m, "winmm.dll", "timeEndPeriod", &[37]), 97);
    // ...e o TSC continua do valor do save, sem zerar.
    let ticks = m.interp.tsc_ticks();
    assert!(
        (123_456_789_000..123_456_789_000 + 3_000_000_000).contains(&ticks),
        "tsc restaurado: {ticks}"
    );
}

#[test]
fn relogio_deterministico_restaura_clock_exato() {
    let _g = serial();
    let mut m = machine_loop();
    run_budget(&mut m, 3_000);
    // No determinístico o now vem de instructions/3 e clock_micros
    // pode estar abaixo dele; o load não pode dobrar o now no
    // clock_micros (mudava a semântica do Sleep e a trajetória).
    let (clock, now) = (m.clock_micros, m.now_micros());
    let save = m.save_state().unwrap();
    run_budget(&mut m, 3_000);
    m.load_state(&save).unwrap();
    assert_eq!(m.clock_micros, clock);
    assert_eq!(m.now_micros(), now);
}

#[test]
fn savestate_antigo_dsbuf_26_slots_ganha_pad_e_lock_funciona() {
    let _g = serial();
    let mut m = machine_loop();
    // Buffer como um save antigo gravava: 26 slots (antes de
    // pushed/lock por buffer, slots 26..=29). Slot 3 = dwBufferBytes.
    let mut data = vec![0u32; 26];
    data[3] = 44100;
    let buf = m
        .create_com_object(
            "IDirectSoundBuffer8",
            emu_core::IDIRECTSOUNDBUFFER8,
            data,
        )
        .unwrap();
    let save = m.save_state().unwrap();

    let mut m2 = emu_core::Machine::new().unwrap();
    m2.load_state(&save).unwrap();
    let obj = m2.com.by_this(buf).expect("buffer restaurado");
    assert_eq!(obj.data.len(), 30, "pad dos slots novos no load");
    assert_eq!(&obj.data[26..30], &[0, 0, 0, 0], "slots novos zerados");
    assert_eq!(obj.data[3], 44100, "slots antigos preservados");

    // O sintoma sem o pad: Lock devolvia bloco 0 (a escrita em
    // DSBUF_LOCK_PTR era descartada e a releitura dava 0).
    // machine_loop mapeou 0x0030_1000 (scratch de saída).
    let out = 0x0030_1000u32;
    let (ret, n) = emu_core::d3d8::dispatch(
        &mut m2,
        "IDirectSoundBuffer8",
        11, // Lock
        buf,
        &[0, 4096, out, out + 4, out + 8, out + 12, 0, 0],
    )
    .unwrap();
    assert_eq!((ret, n), (0, 7));
    assert_ne!(m2.mem.read_u32(out).unwrap(), 0, "Lock devolve bloco real");
    assert_eq!(m2.mem.read_u32(out + 4).unwrap(), 4096);
}
