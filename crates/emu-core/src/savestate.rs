//! Savestates do `Machine` (ACHADO-045, Fase 5).
//!
//! Componentes na ordem do plano — memória→CPU→relógio→threads→VFS→
//! D3D8→áudio/input — cada um com `snapshot_version` próprio dentro do
//! contêiner `MGST` (`emu-state`). O load decodifica e valida TODOS os
//! componentes antes de tocar no estado vivo: arquivo corrompido,
//! truncado ou de outra versão devolve erro tipado e a máquina segue
//! exatamente como estava.
//!
//! O que NÃO entra (declarado em `docs/roadmap-fase5.md`): estado de
//! diagnóstico (trace/watch/pump/histogramas/verify), caches derivados
//! (JIT — blocos recompilam; épocas de página são restauradas),
//! `wall_anchor`/`Instant` (reancorado no load), caminho do registro
//! e raiz do VFS no host (sessão atual), e o backend GPU em si (os
//! recursos são recriados e re-enviados dos buffers do guest —
//! `d3d8::restore_gpu_resources`).
//!
//! Save/load só em fronteira de fatia (entre chamadas a `run`), nunca
//! no meio de um handler HLE: é onde CLI/JNI chamam.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use emu_api::cpu::Registers;
use emu_api::gpu::{Blend, ClearColor};
use emu_api::hle::HandleTag;
use emu_api::hle::HleContext;
use emu_api::snapshot::{Snapshot, SnapshotReader, SnapshotWriter};
use emu_api::{Address, EmuError, EmuResult};
use emu_state::{
    read_bool, read_count, read_f32, read_i32, read_opt_u32, read_str, read_vec, write_bool,
    write_count, write_f32, write_i32, write_opt_u32, write_str, write_vec, Component,
    Deserializer, Serializer,
};

use crate::com::{try_intern, ComObject};
use crate::{
    CsState, FileView, GuestModule, IndexSource, Machine, RenderCounters, StreamSource,
    SyncObject, ThreadCtx, TimeEvent, TimerKind, UserTimer,
};

const COMP_MEMORY: u32 = 1;
const COMP_CPU: u32 = 2;
const COMP_CLOCK: u32 = 3;
const COMP_THREADS: u32 = 4;
const COMP_VFS: u32 = 5;
const COMP_D3D8: u32 = 6;
const COMP_AUDIO_INPUT: u32 = 7;
const COMP_VERSION: u32 = 1;

/// Versão gravada por componente. CPU/threads/VFS estão na v2
/// (rodada 2 da Fase 5: TSC, globais HLE, caminhos relativos); o
/// load aceita v1 nesses (sem TSC/globais; VFS absoluto validado;
/// D3D8 v1 sem matrizes WORLD1..3/TEXTURE da Fase 3) e só a v1
/// nos demais.
fn comp_version(id: u32) -> u32 {
    match id {
        COMP_CPU | COMP_THREADS | COMP_VFS | COMP_D3D8 => 2,
        _ => COMP_VERSION,
    }
}

fn err(msg: impl Into<String>) -> EmuError {
    EmuError::Io(format!("savestate: {}", msg.into()))
}

fn sorted_map<'a, K: Ord, V>(map: &'a HashMap<K, V>) -> Vec<(&'a K, &'a V)> {
    let mut v: Vec<(&K, &V)> = map.iter().collect();
    v.sort_by(|a, b| a.0.cmp(b.0));
    v
}

fn write_msg_queue(
    w: &mut dyn SnapshotWriter,
    q: &VecDeque<(u32, u32, u32, u32)>,
) -> EmuResult<()> {
    write_count(w, q.len())?;
    for (a, b, c, d) in q {
        w.write_u32(*a)?;
        w.write_u32(*b)?;
        w.write_u32(*c)?;
        w.write_u32(*d)?;
    }
    Ok(())
}

fn read_msg_queue(
    r: &mut dyn SnapshotReader,
) -> EmuResult<VecDeque<(u32, u32, u32, u32)>> {
    let n = read_count(r, 1 << 20, "fila de mensagens")?;
    let mut q = VecDeque::with_capacity(n);
    for _ in 0..n {
        q.push_back((r.read_u32()?, r.read_u32()?, r.read_u32()?, r.read_u32()?));
    }
    Ok(q)
}

fn handle_tag_id(tag: HandleTag) -> u8 {
    match tag {
        HandleTag::StdIn => 0,
        HandleTag::StdOut => 1,
        HandleTag::StdErr => 2,
        HandleTag::File => 3,
        HandleTag::Event => 4,
        HandleTag::Mutex => 5,
        HandleTag::Semaphore => 6,
        HandleTag::Other => 7,
    }
}

fn handle_tag_from(id: u8) -> EmuResult<HandleTag> {
    Ok(match id {
        0 => HandleTag::StdIn,
        1 => HandleTag::StdOut,
        2 => HandleTag::StdErr,
        3 => HandleTag::File,
        4 => HandleTag::Event,
        5 => HandleTag::Mutex,
        6 => HandleTag::Semaphore,
        7 => HandleTag::Other,
        v => return Err(err(format!("HandleTag inválido: {v}"))),
    })
}

fn blend_id(b: Blend) -> u8 {
    match b {
        Blend::Zero => 0,
        Blend::One => 1,
        Blend::SrcAlpha => 2,
        Blend::InvSrcAlpha => 3,
        Blend::SrcColor => 4,
        Blend::InvSrcColor => 5,
        Blend::DstAlpha => 6,
        Blend::InvDstAlpha => 7,
        Blend::DstColor => 8,
        Blend::InvDstColor => 9,
        Blend::SrcAlphaSat => 10,
        Blend::BothSrcAlpha => 11,
        Blend::BothInvSrcAlpha => 12,
    }
}

fn blend_from(id: u8) -> EmuResult<Blend> {
    Ok(match id {
        0 => Blend::Zero,
        1 => Blend::One,
        2 => Blend::SrcAlpha,
        3 => Blend::InvSrcAlpha,
        4 => Blend::SrcColor,
        5 => Blend::InvSrcColor,
        6 => Blend::DstAlpha,
        7 => Blend::InvDstAlpha,
        8 => Blend::DstColor,
        9 => Blend::InvDstColor,
        10 => Blend::SrcAlphaSat,
        11 => Blend::BothSrcAlpha,
        12 => Blend::BothInvSrcAlpha,
        v => return Err(err(format!("Blend inválido: {v}"))),
    })
}

impl Machine {
    /// Serializa o estado completo p/ bytes `MGST` (ver módulo).
    pub fn save_state(&mut self) -> EmuResult<Vec<u8>> {
        // O contexto vivo da thread corrente só é copiado p/ threads[]
        // na troca de thread (save deferido no escalonador): sem isto
        // o componente THREADS serializaria regs/FPU defasados dela.
        self.save_cur_ctx();
        if let Some(gpu) = self.gpu.as_mut() {
            // Drena comandos pendentes antes da foto (contrato do
            // `GpuBackend::flush`: "usado antes de savestate").
            let _ = gpu.flush();
        }
        let payloads = [
            (COMP_MEMORY, self.save_memory()?),
            (COMP_CPU, self.save_cpu()?),
            (COMP_CLOCK, self.save_clock()?),
            (COMP_THREADS, self.save_threads()?),
            (COMP_VFS, self.save_vfs()?),
            (COMP_D3D8, self.save_d3d8()?),
            (COMP_AUDIO_INPUT, self.save_audio_input()?),
        ];
        let components: Vec<Component<'_>> = payloads
            .iter()
            .map(|(id, payload)| Component {
                id: *id,
                version: comp_version(*id),
                payload,
            })
            .collect();
        emu_state::pack(&components)
    }

    /// Grava o savestate num arquivo (escrita atômica via `.tmp` +
    /// rename: um crash no meio não deixa arquivo truncado no slot).
    pub fn save_state_to(&mut self, path: &std::path::Path) -> EmuResult<()> {
        let bytes = self.save_state()?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| err(format!("criar {}: {e}", parent.display())))?;
            }
        }
        let tmp = path.with_extension("mgst.tmp");
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)
                .map_err(|e| err(format!("escrever {}: {e}", tmp.display())))?;
            f.write_all(&bytes)
                .map_err(|e| err(format!("escrever {}: {e}", tmp.display())))?;
            // fsync antes do rename: sem ele um crash/queda de
            // energia pode deixar o slot renomeado com conteúdo
            // zerado/truncado (rename atômico não é durável).
            f.sync_all()
                .map_err(|e| err(format!("fsync {}: {e}", tmp.display())))?;
        }
        std::fs::rename(&tmp, path)
            .map_err(|e| err(format!("renomear p/ {}: {e}", path.display())))?;
        // fsync do diretório p/ o rename em si ser durável.
        #[cfg(unix)]
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                if let Ok(dir) = std::fs::File::open(parent) {
                    let _ = dir.sync_all();
                }
            }
        }
        Ok(())
    }

    /// Carrega um savestate de bytes `MGST`. Valida/decodifica tudo
    /// antes de aplicar; em erro a máquina não muda.
    pub fn load_state(&mut self, data: &[u8]) -> EmuResult<()> {
        let components = emu_state::unpack(data)?;
        let get = |id: u32, name: &str| emu_state::require(&components, id, comp_version(id), name);
        // Componentes com v1 aceita (saves da rodada 1): devolve
        // payload + versão p/ o decode saber o que falta.
        let get_v = |id: u32, name: &str| -> EmuResult<(&[u8], u32)> {
            let c = components
                .iter()
                .find(|c| c.id == id)
                .ok_or_else(|| err(format!("componente obrigatório ausente: {name} (id {id})")))?;
            if c.version != 1 && c.version != comp_version(id) {
                return Err(err(format!(
                    "componente {name} na versão {} (esperada {}); \
                     savestate de outra versão do emulador",
                    c.version,
                    comp_version(id)
                )));
            }
            Ok((c.payload, c.version))
        };
        // Decodifica e pré-valida TODOS os componentes primeiro
        // (arena e payloads de áudio/input inclusos): payload
        // adulterado com CRC recalculado falha aqui, com a máquina
        // intacta — nada é aplicado pela metade.
        let memory = decode_memory(get(COMP_MEMORY, "memória")?)?;
        let (cpu_payload, cpu_version) = get_v(COMP_CPU, "cpu")?;
        let cpu = decode_cpu(cpu_payload, cpu_version)?;
        let clock = decode_clock(get(COMP_CLOCK, "relógio")?)?;
        let (threads_payload, threads_version) = get_v(COMP_THREADS, "threads")?;
        let threads = decode_threads(threads_payload, threads_version)?;
        let (vfs_payload, vfs_version) = get_v(COMP_VFS, "vfs")?;
        let vfs = decode_vfs(vfs_payload, self, vfs_version)?;
        let (d3d8_payload, d3d8_version) = get_v(COMP_D3D8, "d3d8")?;
        let d3d8 = decode_d3d8(d3d8_payload, d3d8_version)?;
        let audio_input = decode_audio_input(get(COMP_AUDIO_INPUT, "áudio/input")?)?;

        // Aplica na ordem do plano. A partir daqui nada falha (arena
        // pré-validada na decodificação; o VFS já reabriu os
        // arquivos — ver `decode_vfs`).
        self.apply_memory(memory)?;
        self.apply_cpu(cpu);
        self.apply_clock(clock);
        self.apply_threads(threads);
        self.apply_vfs(vfs);
        self.apply_d3d8(d3d8);
        self.apply_audio_input(audio_input);
        // JIT: blocos compilados apontam p/ a trajetória antiga; as
        // épocas restauradas invalidariam por página, mas um bloco de
        // página não-escrita continuaria válido com código igual — o
        // conteúdo é o mesmo, então é seguro; mesmo assim invalidamos
        // tudo p/ não depender dessa sutileza (custo: recompilar).
        if let Some(jit) = self.jit.as_mut() {
            jit.invalidate();
        }
        self.thunk_cache_eip = 0;
        self.thunk_cache_val = None;
        self.xform_cache_valid = false;
        self.wv_cache_valid = false;
        Ok(())
    }

    /// Carrega um savestate de arquivo.
    pub fn load_state_from(&mut self, path: &std::path::Path) -> EmuResult<()> {
        let data = std::fs::read(path)
            .map_err(|e| err(format!("ler {}: {e}", path.display())))?;
        self.load_state(&data)
    }

    /// Reancora o relógio de parede no instante atual sem salto p/ o
    /// guest (ACHADO-046): o tempo de pausa não entra no relógio do
    /// jogo. Sem efeito no modo determinístico. Também zera a
    /// dilatação anti-espiral e o ritmo de Present (deadlines velhas
    /// disparariam em cascata ao retomar).
    /// Congela o instante guest no início da pausa (ACHADO-046).
    /// Chamado quando o loop entra em pausa; sem ele, o resume não
    /// saberia em que instante o jogo parou.
    pub fn pause_wallclock(&mut self) {
        if self.wallclock && self.wall_paused_at.is_none() {
            self.wall_paused_at = Some(self.now_micros());
        }
    }

    pub fn reanchor_wallclock(&mut self) {
        if !self.wallclock {
            self.wall_paused_at = None;
            return;
        }
        // Retoma do instante congelado na pausa; sem pausa registrada
        // (ex.: foco perdido sem passar pelo loop), reancora no agora.
        let now = self.wall_paused_at.take().unwrap_or_else(|| self.now_micros());
        self.wall_anchor = Some((std::time::Instant::now(), now));
        self.antispiral_anchor_micros = None;
        self.antispiral_lag_micros = 0;
        self.present_next = None;
        self.present_work_ema_micros = 0;
        self.present_last_end = None;
    }

    /// Pressão de memória (ACHADO-046, `onTrimMemory`): solta caches
    /// derivados/reconstruíveis. `level` é o do Android
    /// (`ComponentCallbacks2`); níveis baixos só soltam o barato.
    pub fn trim_memory(&mut self, level: i32) {
        self.upload_scratch.clear();
        self.upload_scratch.shrink_to_fit();
        self.state_hash_cache.clear();
        self.verify_snap_pages.clear();
        self.verify_snap_pages.shrink_to_fit();
        self.verify_snap_buf.clear();
        self.verify_snap_buf.shrink_to_fit();
        self.verify_post_buf.clear();
        self.verify_post_buf.shrink_to_fit();
        if let Some(gpu) = self.gpu.as_mut() {
            gpu.trim_memory(level);
        }
        if level >= 15 {
            // TRIM_MEMORY_RUNNING_CRITICAL+: caches de diagnóstico e
            // blocos JIT (recompilam sob demanda) também saem.
            self.op_stats.clear();
            self.eip_hist.clear();
            self.ret_hist.clear();
            self.frame_hist.clear();
            self.present_ret_hist.clear();
            if let Some(jit) = self.jit.as_mut() {
                jit.invalidate();
            }
        }
    }

    // --- 1. Memória (+ loader/heap/handles) ---------------------------

    fn save_memory(&self) -> EmuResult<Vec<u8>> {
        let mut w = Serializer::new();
        // Payload da arena prefixado por tamanho: o decode separa sem
        // aplicar (validação de todos os componentes antes do apply).
        let mut arena = Serializer::new();
        self.mem.save(&mut arena)?;
        let arena = arena.into_bytes();
        w.write_u32(arena.len() as u32)?;
        w.write_bytes(&arena)?;
        w.write_u32(self.heap_cursor)?;
        w.write_u32(self.heap_limit)?;
        w.write_u32(self.teb_base)?;
        w.write_u32(self.main_base)?;
        w.write_u32(self.cmd_line_ptr)?;
        write_str(&mut w, &self.module_path)?;
        write_str(&mut w, &self.cmdline_args)?;
        w.write_u32(self.display.0)?;
        w.write_u32(self.display.1)?;
        write_count(&mut w, self.alloc_sizes.len())?;
        for (addr, size) in sorted_map(&self.alloc_sizes) {
            w.write_u32(*addr)?;
            w.write_u32(*size)?;
        }
        write_count(&mut w, self.free_blocks.len())?;
        for (addr, size) in &self.free_blocks {
            w.write_u32(*addr)?;
            w.write_u32(*size)?;
        }
        // Loader: thunks (endereços referenciados pela IAT/vtables),
        // módulos do guest, imports de dados e libs carregadas.
        let thunks = self.thunks.entries();
        write_count(&mut w, thunks.len())?;
        for (addr, dll, func) in &thunks {
            w.write_u32(*addr)?;
            write_str(&mut w, dll)?;
            write_str(&mut w, func)?;
        }
        write_count(&mut w, self.guest_modules.len())?;
        for m in &self.guest_modules {
            write_str(&mut w, &m.name)?;
            w.write_u32(m.base)?;
            w.write_u32(m.size_of_image)?;
            w.write_u32(m.entry_point)?;
            write_count(&mut w, m.exports.len())?;
            for (name, addr) in sorted_map(&m.exports) {
                write_str(&mut w, name)?;
                w.write_u32(*addr)?;
            }
        }
        write_count(&mut w, self.data_imports.len())?;
        for (name, addr) in sorted_map(&self.data_imports) {
            write_str(&mut w, name)?;
            w.write_u32(*addr)?;
        }
        write_count(&mut w, self.loaded_libs.len())?;
        for (handle, name) in sorted_map(&self.loaded_libs) {
            w.write_u32(*handle)?;
            write_str(&mut w, name)?;
        }
        // Handles genéricos + janela principal + fila de mensagens.
        write_count(&mut w, self.handles.len())?;
        for (handle, tag) in &self.handles {
            w.write_u32(*handle)?;
            w.write_u8(handle_tag_id(*tag))?;
        }
        w.write_u32(self.next_handle)?;
        w.write_u32(self.last_error)?;
        write_opt_u32(&mut w, self.exit_code)?;
        write_vec(&mut w, &self.stdout)?;
        w.write_u32(self.main_hwnd)?;
        w.write_u32(self.wndproc)?;
        write_opt_u32(&mut w, self.dialog_result)?;
        write_opt_u32(&mut w, self.pending_activate_hwnd)?;
        write_bool(&mut w, self.pending_activate_done)?;
        write_msg_queue(&mut w, &self.msg_queue)?;
        Ok(w.into_bytes())
    }

    fn apply_memory(&mut self, s: MemoryState) -> EmuResult<()> {
        // A arena foi decodificada p/ um payload próprio; o `load`
        // dela valida de novo e só então troca o mapa.
        let mut r = Deserializer::new(&s.arena_payload);
        self.mem.load(&mut r)?;
        r.finish("memória")?;
        self.heap_cursor = s.heap_cursor;
        self.heap_limit = s.heap_limit;
        self.teb_base = s.teb_base;
        self.main_base = s.main_base;
        self.cmd_line_ptr = s.cmd_line_ptr;
        self.module_path = s.module_path;
        self.cmdline_args = s.cmdline_args;
        self.display = s.display;
        self.alloc_sizes = s.alloc_sizes;
        self.free_blocks = s.free_blocks;
        self.thunks.restore(s.thunks);
        self.guest_modules = s.guest_modules;
        self.data_imports = s.data_imports;
        self.loaded_libs = s.loaded_libs;
        self.handles = s.handles;
        self.next_handle = s.next_handle;
        self.last_error = s.last_error;
        self.exit_code = s.exit_code;
        self.stdout = s.stdout;
        self.main_hwnd = s.main_hwnd;
        self.wndproc = s.wndproc;
        self.dialog_result = s.dialog_result;
        self.pending_activate_hwnd = s.pending_activate_hwnd;
        self.pending_activate_done = s.pending_activate_done;
        self.msg_queue = s.msg_queue;
        Ok(())
    }

    // --- 2. CPU --------------------------------------------------------

    fn save_cpu(&self) -> EmuResult<Vec<u8>> {
        let mut w = Serializer::new();
        self.regs.save(&mut w)?;
        self.interp.fpu.save(&mut w)?;
        // v2: ticks do TSC (rdtsc). Sem isto o load zerava o
        // contador e deltas guardados pelo guest saltavam.
        w.write_u64(self.interp.tsc_ticks())?;
        Ok(w.into_bytes())
    }

    fn apply_cpu(&mut self, s: CpuState) {
        self.regs = s.regs;
        self.interp.fpu = s.fpu;
        match s.tsc_ticks {
            // Continua do valor do save: o tempo entre save e load
            // não entra, e nenhum delta do guest salta.
            Some(ticks) => self.interp.set_tsc_ticks(ticks),
            // Save v1 (sem TSC): preserva os ticks correntes.
            None => self.interp.reset_tsc(),
        }
    }

    // --- 3. Relógio -----------------------------------------------------

    fn save_clock(&self) -> EmuResult<Vec<u8>> {
        let mut w = Serializer::new();
        // O instante do guest (com dilatação aplicada): é o que o jogo
        // observa. `wall_anchor` não é serializável — reancora no load.
        w.write_u64(self.now_micros())?;
        w.write_u64(self.clock_micros)?;
        w.write_u64(self.instructions)?;
        w.write_u64(self.guest_insn)?;
        w.write_u64(self.frames)?;
        write_bool(&mut w, self.wallclock)?;
        w.write_u64(self.clock_div)?;
        w.write_u64(self.present_interval_micros)?;
        w.write_u64(self.antispiral_lag_micros)?;
        write_bool(&mut w, self.antispiral_anchor_micros.is_some())?;
        w.write_u64(self.antispiral_anchor_micros.unwrap_or(0))?;
        w.write_u64(self.antispiral_clamps)?;
        Ok(w.into_bytes())
    }

    fn apply_clock(&mut self, s: ClockState) {
        self.clock_micros = s.clock_micros;
        self.instructions = s.instructions;
        self.guest_insn = s.guest_insn;
        self.frames = s.frames;
        self.clock_div = s.clock_div.max(1);
        self.present_interval_micros = s.present_interval_micros;
        self.antispiral_clamps = s.antispiral_clamps;
        // Dilatação: recomeça limpa ancorada no instante restaurado —
        // o guest não vê salto nem dívida de acumulador do save.
        self.antispiral_lag_micros = 0;
        self.antispiral_anchor_micros = None;
        self.present_next = None;
        self.present_work_ema_micros = 0;
        self.present_last_end = None;
        // Modo parede: o da sessão atual manda (Android = parede,
        // headless = determinístico); a âncora nasce no instante do
        // save. No determinístico, `clock_micros`/`instructions`
        // restaurados reproduzem o mesmo `now_micros`.
        // Load durante a pausa (drawer) preserva a pausa: o relógio
        // restaurado nasce congelado no instante do save e só anda
        // no resume. Sem isto ele avançava durante o resto da pausa
        // e o guest via o salto ao retomar.
        let was_paused = self.wall_paused_at.is_some();
        if self.wallclock {
            self.wall_anchor = Some((std::time::Instant::now(), s.now_micros));
            self.wall_paused_at = was_paused.then_some(s.now_micros);
        } else {
            self.wall_anchor = None;
            self.wall_paused_at = None;
            // Determinístico→determinístico: restaura `clock_micros`
            // EXATO. Dobrar o `now` nele (max) mudava a semântica do
            // Sleep: contínuo, `clock_micros` fica abaixo de
            // `instructions/3` e o `+= micros` do Sleep é absorvido
            // pelo max; após o load ele nascia igual ao now e cada
            // Sleep passava a adiantar o relógio de verdade —
            // trajetória real divergia (Antz 400M: 823 frames
            // contínuo vs 709 via save/load). Só quando o save era
            // de parede o instante precisa ser dobrado.
            if s.wallclock_saved {
                self.clock_micros = self.clock_micros.max(s.now_micros);
            }
        }
    }

    // --- 4. Threads ------------------------------------------------------

    fn save_threads(&self) -> EmuResult<Vec<u8>> {
        let mut w = Serializer::new();
        write_count(&mut w, self.threads.len())?;
        for t in &self.threads {
            write_thread(&mut w, t)?;
        }
        write_count(&mut w, self.cur_thread)?;
        write_bool(&mut w, self.thread_yield)?;
        w.write_u64(self.sched_switches)?;
        w.write_u32(self.next_thread_handle)?;
        w.write_u32(self.next_tid)?;
        w.write_u32(self.thread_stack_cursor)?;
        w.write_u32(self.thread_teb_cursor)?;
        w.write_u32(self.next_sync_handle)?;
        write_count(&mut w, self.tls.len())?;
        for v in &self.tls {
            w.write_u32(*v)?;
        }
        write_count(&mut w, self.sync_objects.len())?;
        for o in &self.sync_objects {
            w.write_u32(o.handle)?;
            w.write_u8(o.kind)?;
            write_i32(&mut w, o.count)?;
            write_bool(&mut w, o.manual_reset)?;
            write_i32(&mut w, o.max_count)?;
            write_opt_u32(&mut w, o.owner)?;
            w.write_u32(o.recursion)?;
            write_bool(&mut w, o.abandoned)?;
        }
        write_count(&mut w, self.named_sync.len())?;
        for (name, handle) in sorted_map(&self.named_sync) {
            write_str(&mut w, name)?;
            w.write_u32(*handle)?;
        }
        write_count(&mut w, self.named_objects.len())?;
        for name in &self.named_objects {
            write_str(&mut w, name)?;
        }
        write_count(&mut w, self.critical_sections.len())?;
        for (addr, cs) in sorted_map(&self.critical_sections) {
            w.write_u32(*addr)?;
            write_opt_u32(&mut w, cs.owner)?;
            w.write_u32(cs.recursion)?;
            w.write_u32(cs.spin_count)?;
        }
        write_count(&mut w, self.timers.len())?;
        for t in &self.timers {
            w.write_u32(t.id)?;
            w.write_u32(t.delay_ms)?;
            w.write_u32(t.callback)?;
            w.write_u32(t.user)?;
            write_bool(&mut w, t.periodic)?;
            w.write_u8(match t.kind {
                TimerKind::Function => 0,
                TimerKind::EventSet => 1,
                TimerKind::EventPulse => 2,
            })?;
            w.write_u64(t.next_fire)?;
            w.write_u64(t.created_frame)?;
        }
        w.write_u32(self.next_timer_id)?;
        write_count(&mut w, self.user_timers.len())?;
        for t in &self.user_timers {
            w.write_u32(t.hwnd)?;
            w.write_u32(t.id)?;
            w.write_u32(t.elapse_ms)?;
            w.write_u32(t.func)?;
            w.write_u32(t.owner_thread)?;
            w.write_u64(t.next_deadline_micros)?;
        }
        w.write_u32(self.next_user_timer_id)?;
        write_count(&mut w, self.hwnd_owners.len())?;
        for (hwnd, owner) in sorted_map(&self.hwnd_owners) {
            w.write_u32(*hwnd)?;
            w.write_u32(*owner)?;
        }
        w.write_u32(self.unhandled_filter)?;
        w.write_u64(self.anti_deadlock_wakes)?;
        write_bool(&mut w, self.next_sleep_alertable)?;
        w.write_u64(self.dsound_notify_last_poll)?;
        w.write_u64(self.audio_frames_pushed)?;
        w.write_u64(self.audio_pushes)?;
        // v2: globais HLE de processo (COM/WSA/GUID/timer/WGL) —
        // fora do save, o load herdava os da trajetória descartada.
        let g = crate::hle_globals_snapshot();
        w.write_u32(g.com_init)?;
        w.write_u32(g.wsa_init)?;
        w.write_u32(g.guid_seq)?;
        write_count(&mut w, g.timer_periods.len())?;
        for (period, n) in &g.timer_periods {
            w.write_u32(*period)?;
            w.write_u32(*n)?;
        }
        write_count(&mut w, g.wgl_pixel_formats.len())?;
        for (dc, fmt) in &g.wgl_pixel_formats {
            w.write_u32(*dc)?;
            w.write_u32(*fmt)?;
        }
        Ok(w.into_bytes())
    }

    fn apply_threads(&mut self, s: ThreadsState) {
        self.threads = s.threads;
        self.cur_thread = s.cur_thread.min(self.threads.len().saturating_sub(1));
        self.thread_yield = s.thread_yield;
        self.sched_switches = s.sched_switches;
        self.next_thread_handle = s.next_thread_handle;
        self.next_tid = s.next_tid;
        self.thread_stack_cursor = s.thread_stack_cursor;
        self.thread_teb_cursor = s.thread_teb_cursor;
        self.next_sync_handle = s.next_sync_handle;
        self.tls = s.tls;
        self.sync_objects = s.sync_objects;
        self.named_sync = s.named_sync;
        self.named_objects = s.named_objects;
        self.critical_sections = s.critical_sections;
        self.timers = s.timers;
        self.next_timer_id = s.next_timer_id;
        self.user_timers = s.user_timers;
        self.next_user_timer_id = s.next_user_timer_id;
        self.hwnd_owners = s.hwnd_owners;
        self.unhandled_filter = s.unhandled_filter;
        self.anti_deadlock_wakes = s.anti_deadlock_wakes;
        self.next_sleep_alertable = s.next_sleep_alertable;
        self.dsound_notify_last_poll = s.dsound_notify_last_poll;
        self.audio_frames_pushed = s.audio_frames_pushed;
        self.audio_pushes = s.audio_pushes;
        if let Some(g) = s.hle_globals {
            crate::hle_globals_apply(g);
        }
    }

    // --- 5. VFS -----------------------------------------------------------

    fn save_vfs(&self) -> EmuResult<Vec<u8>> {
        let mut w = Serializer::new();
        let mut files = Serializer::new();
        self.files.save(&mut files)?;
        let files = files.into_bytes();
        w.write_u32(files.len() as u32)?;
        w.write_bytes(&files)?;
        write_count(&mut w, self.file_mappings.len())?;
        for (mapping, file) in sorted_map(&self.file_mappings) {
            w.write_u32(*mapping)?;
            w.write_u32(*file)?;
        }
        write_count(&mut w, self.file_views.len())?;
        for v in &self.file_views {
            w.write_u32(v.addr)?;
            w.write_u32(v.mapping)?;
            w.write_u32(v.file_handle)?;
            w.write_u64(v.offset)?;
            w.write_u32(v.len)?;
            write_bool(&mut w, v.writable)?;
        }
        write_count(&mut w, self.anon_mappings.len())?;
        for (handle, backing) in sorted_map(&self.anon_mappings) {
            w.write_u32(*handle)?;
            write_vec(&mut w, backing)?;
        }
        write_count(&mut w, self.mapping_sizes.len())?;
        for (handle, size) in sorted_map(&self.mapping_sizes) {
            w.write_u32(*handle)?;
            w.write_u64(*size)?;
        }
        write_count(&mut w, self.mapping_protect.len())?;
        for (handle, protect) in sorted_map(&self.mapping_protect) {
            w.write_u32(*handle)?;
            w.write_u32(*protect)?;
        }
        let mut closed: Vec<u32> = self.closed_mappings.iter().copied().collect();
        closed.sort_unstable();
        write_count(&mut w, closed.len())?;
        for h in closed {
            w.write_u32(h)?;
        }
        let mut closed_files: Vec<u32> =
            self.closed_file_handles.iter().copied().collect();
        closed_files.sort_unstable();
        write_count(&mut w, closed_files.len())?;
        for h in closed_files {
            w.write_u32(h)?;
        }
        write_count(&mut w, self.open_file_shares.len())?;
        for (handle, path, access, share) in &self.open_file_shares {
            w.write_u32(*handle)?;
            write_str(&mut w, path)?;
            w.write_u32(*access)?;
            w.write_u32(*share)?;
        }
        w.write_u32(self.next_mapping)?;
        // Registro virtual (valores; o caminho de persistência é da
        // sessão atual e não entra).
        write_count(&mut w, self.registry.len())?;
        for (key, (ty, bytes)) in sorted_map(&self.registry) {
            write_str(&mut w, key)?;
            w.write_u32(*ty)?;
            write_vec(&mut w, bytes)?;
        }
        write_count(&mut w, self.registry_handles.len())?;
        for (handle, path) in &self.registry_handles {
            w.write_u32(*handle)?;
            write_str(&mut w, path)?;
        }
        let mut keys: Vec<&String> = self.registry_keys.iter().collect();
        keys.sort();
        write_count(&mut w, keys.len())?;
        for k in keys {
            write_str(&mut w, k)?;
        }
        write_count(&mut w, self.registry_key_case.len())?;
        for (k, v) in sorted_map(&self.registry_key_case) {
            write_str(&mut w, k)?;
            write_str(&mut w, v)?;
        }
        write_count(&mut w, self.registry_value_case.len())?;
        for (k, v) in sorted_map(&self.registry_value_case) {
            write_str(&mut w, k)?;
            write_str(&mut w, v)?;
        }
        w.write_u32(self.next_reg_handle)?;
        Ok(w.into_bytes())
    }

    fn apply_vfs(&mut self, s: VfsState) {
        self.files = s.files;
        self.file_mappings = s.file_mappings;
        self.file_views = s.file_views;
        self.anon_mappings = s.anon_mappings;
        self.mapping_sizes = s.mapping_sizes;
        self.mapping_protect = s.mapping_protect;
        self.closed_mappings = s.closed_mappings;
        self.closed_file_handles = s.closed_file_handles;
        self.open_file_shares = s.open_file_shares;
        self.next_mapping = s.next_mapping;
        self.registry = s.registry;
        self.registry_handles = s.registry_handles;
        self.registry_keys = s.registry_keys;
        self.registry_key_case = s.registry_key_case;
        self.registry_value_case = s.registry_value_case;
        self.next_reg_handle = s.next_reg_handle;
    }

    // --- 6. D3D8 (+ COM/DirectSound/DirectInput) -------------------------

    fn save_d3d8(&self) -> EmuResult<Vec<u8>> {
        let mut w = Serializer::new();
        w.write_u32(self.com.next_id())?;
        write_count(&mut w, self.com.objects.len())?;
        for o in &self.com.objects {
            w.write_u32(o.id)?;
            write_str(&mut w, o.kind)?;
            w.write_u32(o.this)?;
            w.write_u32(o.refcount)?;
            write_count(&mut w, o.methods.len())?;
            for m in &o.methods {
                write_str(&mut w, m)?;
            }
            write_count(&mut w, o.data.len())?;
            for v in &o.data {
                w.write_u32(*v)?;
            }
        }
        crate::d3d8::snapshot_globals_save(self, &mut w)?;
        // Estado do device no Machine.
        write_opt_u32(&mut w, self.render_target.map(|r| r.0))?;
        write_bool(&mut w, self.last_clear.is_some())?;
        let clear = self.last_clear.unwrap_or_default();
        write_f32(&mut w, clear.r)?;
        write_f32(&mut w, clear.g)?;
        write_f32(&mut w, clear.b)?;
        write_f32(&mut w, clear.a)?;
        write_bool(&mut w, self.present_pending)?;
        w.write_u32(self.d3d8_lockrect_buffer)?;
        w.write_u32(self.d3d8_lockrect_capacity)?;
        w.write_u32(self.d3d8_audio_buffer)?;
        w.write_u32(self.d3d8_audio_capacity)?;
        write_bool(&mut w, self.stream_source.is_some())?;
        let ss = self.stream_source.unwrap_or(StreamSource { vb: 0, stride: 0 });
        w.write_u32(ss.vb)?;
        w.write_u32(ss.stride)?;
        write_bool(&mut w, self.index_buffer.is_some())?;
        let ib = self.index_buffer.unwrap_or(IndexSource { ib: 0, base_vertex: 0 });
        w.write_u32(ib.ib)?;
        w.write_u32(ib.base_vertex)?;
        for tex in &self.bound_textures {
            write_opt_u32(&mut w, *tex)?;
        }
        write_bool(&mut w, self.blend_enable)?;
        w.write_u8(blend_id(self.blend_src))?;
        w.write_u8(blend_id(self.blend_dst))?;
        write_bool(&mut w, self.tex_lock.is_some())?;
        let (a, b, c, d) = self.tex_lock.unwrap_or((0, 0, 0, 0));
        w.write_u32(a)?;
        w.write_u32(b)?;
        w.write_u32(c)?;
        w.write_u32(d)?;
        w.write_u32(self.current_fvf)?;
        for m in [
            &self.transform_world,
            &self.transform_view,
            &self.transform_projection,
        ] {
            for v in m {
                write_f32(&mut w, *v)?;
            }
        }
        w.write_u32(self.viewport.0)?;
        w.write_u32(self.viewport.1)?;
        w.write_u32(self.viewport.2)?;
        w.write_u32(self.viewport.3)?;
        write_f32(&mut w, self.viewport.4)?;
        write_f32(&mut w, self.viewport.5)?;
        write_counters(&mut w, &self.counters)?;
        Ok(w.into_bytes())
    }

    fn apply_d3d8(&mut self, s: D3d8State) {
        // Globais primeiro (removem as entradas da trajetória antiga
        // usando os objetos ainda vivos), depois o registro COM novo.
        crate::d3d8::snapshot_globals_apply(self, s.globals);
        self.com.restore(s.objects, s.next_com_id);
        // O render_target gravado é um id cru do backend do save:
        // restaurá-lo apontaria p/ um recurso alheio neste backend
        // (colisão entre sessões). Remove — o próximo
        // SetRenderTarget do guest redefine; até lá vale o back
        // buffer. (O campo segue no formato p/ compatibilidade.)
        let _ = s.render_target;
        self.render_target = None;
        self.last_clear = s.last_clear;
        self.present_pending = s.present_pending;
        self.d3d8_lockrect_buffer = s.d3d8_lockrect_buffer;
        self.d3d8_lockrect_capacity = s.d3d8_lockrect_capacity;
        self.d3d8_audio_buffer = s.d3d8_audio_buffer;
        self.d3d8_audio_capacity = s.d3d8_audio_capacity;
        self.stream_source = s.stream_source;
        self.index_buffer = s.index_buffer;
        self.bound_textures = s.bound_textures;
        self.blend_enable = s.blend_enable;
        self.blend_src = s.blend_src;
        self.blend_dst = s.blend_dst;
        self.tex_lock = s.tex_lock;
        self.current_fvf = s.current_fvf;
        self.transform_world = s.transform_world;
        self.transform_view = s.transform_view;
        self.transform_projection = s.transform_projection;
        self.viewport = s.viewport;
        self.counters = s.counters;
        // Re-upload GPU dos buffers do guest (ou zera has_gpu sem GPU).
        crate::d3d8::restore_gpu_resources(self);
    }

    // --- 7. Áudio/input ----------------------------------------------------

    fn save_audio_input(&self) -> EmuResult<Vec<u8>> {
        let mut w = Serializer::new();
        let mut mixer = Serializer::new();
        emu_audio::mixer_snapshot_save(&mut mixer)?;
        let mixer = mixer.into_bytes();
        w.write_u32(mixer.len() as u32)?;
        w.write_bytes(&mixer)?;
        let mut input = Serializer::new();
        emu_input::snapshot_save(&mut input)?;
        let input = input.into_bytes();
        w.write_u32(input.len() as u32)?;
        w.write_bytes(&input)?;
        write_bool(&mut w, self.mouse_prev_pos.is_some())?;
        let (x, y) = self.mouse_prev_pos.unwrap_or((0, 0));
        write_i32(&mut w, x)?;
        write_i32(&mut w, y)?;
        write_bool(&mut w, self.mouse_last_down.is_some())?;
        let (tick, x, y) = self.mouse_last_down.unwrap_or((0, 0, 0));
        w.write_u32(tick)?;
        write_i32(&mut w, x)?;
        write_i32(&mut w, y)?;
        Ok(w.into_bytes())
    }
}

impl Machine {
    fn apply_audio_input(&mut self, s: AudioInputState) {
        // Mixer/input pré-validados na decodificação com consumo
        // exato: reaplicar o mesmo payload não pode falhar.
        let mut r = Deserializer::new(&s.mixer_payload);
        let _ = emu_audio::mixer_snapshot_load(&mut r);
        let mut r = Deserializer::new(&s.input_payload);
        let _ = emu_input::snapshot_load(&mut r);
        self.mouse_prev_pos = s.mouse_prev_pos;
        self.mouse_last_down = s.mouse_last_down;
    }
}

// --- Threads: escrita/leitura de um ThreadCtx -------------------------------

fn write_thread(w: &mut dyn SnapshotWriter, t: &ThreadCtx) -> EmuResult<()> {
    w.write_u32(t.handle)?;
    t.regs.save(w)?;
    w.write_u8(t.state)?;
    w.write_u32(t.suspend_count)?;
    w.write_u32(t.stack_base)?;
    w.write_u32(t.sentinel)?;
    w.write_u32(t.wait_handle)?;
    w.write_u64(t.wait_deadline_micros)?;
    w.write_u64(t.wait_blocked_at_switch)?;
    w.write_u64(t.last_ran_at_switch)?;
    w.write_u32(t.teb)?;
    w.write_u32(t.tid)?;
    write_opt_u32(w, t.exit_code)?;
    write_i32(w, t.priority)?;
    t.fpu.save(w)?;
    write_msg_queue(w, &t.msg_queue)?;
    write_count(w, t.apc_queue.len())?;
    for (routine, args) in &t.apc_queue {
        w.write_u32(*routine)?;
        write_count(w, args.len())?;
        for a in args {
            w.write_u32(*a)?;
        }
    }
    write_bool(w, t.apc_pending_delivery)?;
    write_count(w, t.wait_handles.len())?;
    for h in &t.wait_handles {
        w.write_u32(*h)?;
    }
    write_bool(w, t.wait_all)?;
    write_bool(w, t.wait_alertable)?;
    write_opt_u32(w, t.wait_msg_mask)?;
    write_bool(w, t.wait_msg_input_available)?;
    write_count(w, t.wait_msg_snapshot.len())?;
    for (a, b, c, d) in &t.wait_msg_snapshot {
        w.write_u32(*a)?;
        w.write_u32(*b)?;
        w.write_u32(*c)?;
        w.write_u32(*d)?;
    }
    write_bool(w, t.wait_preserve_eax)?;
    write_bool(w, t.pending_get_msg.is_some())?;
    let (a, b, c, d) = t.pending_get_msg.unwrap_or((0, 0, 0, 0));
    w.write_u32(a)?;
    w.write_u32(b)?;
    w.write_u32(c)?;
    w.write_u32(d)?;
    write_opt_u32(w, t.cs_wait)?;
    w.write_u32(t.stack_size)?;
    Ok(())
}

fn read_thread(r: &mut dyn SnapshotReader) -> EmuResult<ThreadCtx> {
    let handle = r.read_u32()?;
    let mut regs = Registers::default();
    regs.load(r)?;
    let state = r.read_u8()?;
    if state > 2 {
        return Err(err(format!("estado de thread inválido: {state}")));
    }
    let suspend_count = r.read_u32()?;
    let stack_base = r.read_u32()?;
    let sentinel = r.read_u32()?;
    let wait_handle = r.read_u32()?;
    let wait_deadline_micros = r.read_u64()?;
    let wait_blocked_at_switch = r.read_u64()?;
    let last_ran_at_switch = r.read_u64()?;
    let teb = r.read_u32()?;
    let tid = r.read_u32()?;
    let exit_code = read_opt_u32(r)?;
    let priority = read_i32(r)?;
    let mut fpu = emu_cpu::x87::Fpu::default();
    fpu.load(r)?;
    let msg_queue = read_msg_queue(r)?;
    let n_apc = read_count(r, 65536, "APCs")?;
    let mut apc_queue = Vec::with_capacity(n_apc);
    for _ in 0..n_apc {
        let routine = r.read_u32()?;
        let n_args = read_count(r, 1024, "args de APC")?;
        let mut args = Vec::with_capacity(n_args);
        for _ in 0..n_args {
            args.push(r.read_u32()?);
        }
        apc_queue.push((routine, args));
    }
    let apc_pending_delivery = read_bool(r)?;
    let n_wait = read_count(r, 4096, "wait handles")?;
    let mut wait_handles = Vec::with_capacity(n_wait);
    for _ in 0..n_wait {
        wait_handles.push(r.read_u32()?);
    }
    let wait_all = read_bool(r)?;
    let wait_alertable = read_bool(r)?;
    let wait_msg_mask = read_opt_u32(r)?;
    let wait_msg_input_available = read_bool(r)?;
    let n_snap = read_count(r, 1 << 20, "snapshot de MsgWait")?;
    let mut wait_msg_snapshot = Vec::with_capacity(n_snap);
    for _ in 0..n_snap {
        wait_msg_snapshot.push((
            r.read_u32()?,
            r.read_u32()?,
            r.read_u32()?,
            r.read_u32()?,
        ));
    }
    let wait_preserve_eax = read_bool(r)?;
    let has_pending = read_bool(r)?;
    let pending = (r.read_u32()?, r.read_u32()?, r.read_u32()?, r.read_u32()?);
    let cs_wait = read_opt_u32(r)?;
    let stack_size = r.read_u32()?;
    Ok(ThreadCtx {
        handle,
        regs,
        state,
        suspend_count,
        stack_base,
        sentinel,
        wait_handle,
        wait_deadline_micros,
        wait_blocked_at_switch,
        last_ran_at_switch,
        teb,
        tid,
        exit_code,
        priority,
        fpu,
        msg_queue,
        apc_queue,
        apc_pending_delivery,
        wait_handles,
        wait_all,
        wait_alertable,
        wait_msg_mask,
        wait_msg_input_available,
        wait_msg_snapshot,
        wait_preserve_eax,
        pending_get_msg: has_pending.then_some(pending),
        cs_wait,
        stack_size,
    })
}

// --- Contadores de render ----------------------------------------------------

macro_rules! counters_fields {
    ($m:ident) => {
        $m!(
            clear, begin_scene, end_scene, present, draws, primitives, draw_slot70,
            draw_slot71, draw_slot72, draw_slot73, draw_emit, draw_drop_bad_prim,
            draw_drop_no_stream, draw_drop_vb_zero, draw_drop_no_gpu_res,
            draw_drop_no_gpu, draw_submits, draw_submit_no_ib, draw_update_buf,
            draw_first_vb_nonzero, tex_create, tex_update_texture, tex_lockrect,
            tex_unlockrect, tex_get_surface_level, tex_get_level_desc, surf_lockrect,
            surf_unlockrect, set_texture, set_texture_nonnull, tex_stage_state,
            rs_blend_enable, rs_srcblend, rs_dstblend, draw_tex_bound, tex_uploads,
            upload_zero_copy, upload_zero_copy_bytes, copyrects_blit,
            set_vertex_shader, draw_up_submitted, draw_up_no_fvf,
            draw_up_fvf_fallback, draw_up_drop, draw_up_vb_grow, set_transform_world,
            set_transform_view, set_transform_projection, set_transform_other,
            transform_fallback, set_viewport, get_viewport
        )
    };
}

fn write_counters(w: &mut dyn SnapshotWriter, c: &RenderCounters) -> EmuResult<()> {
    macro_rules! write_fields {
        ($($f:ident),+) => {
            $( w.write_u64(c.$f)?; )+
        };
    }
    counters_fields!(write_fields);
    Ok(())
}

fn read_counters(r: &mut dyn SnapshotReader) -> EmuResult<RenderCounters> {
    let mut c = RenderCounters::default();
    macro_rules! read_fields {
        ($($f:ident),+) => {
            $( c.$f = r.read_u64()?; )+
        };
    }
    counters_fields!(read_fields);
    Ok(c)
}

// --- Estados decodificados ---------------------------------------------------

struct MemoryState {
    arena_payload: Vec<u8>,
    heap_cursor: u32,
    heap_limit: u32,
    teb_base: u32,
    main_base: u32,
    cmd_line_ptr: u32,
    module_path: String,
    cmdline_args: String,
    display: (u32, u32),
    alloc_sizes: HashMap<u32, u32>,
    free_blocks: BTreeMap<u32, u32>,
    thunks: Vec<(Address, String, String)>,
    guest_modules: Vec<GuestModule>,
    data_imports: HashMap<String, u32>,
    loaded_libs: HashMap<u32, String>,
    handles: Vec<(u32, HandleTag)>,
    next_handle: u32,
    last_error: u32,
    exit_code: Option<u32>,
    stdout: Vec<u8>,
    main_hwnd: u32,
    wndproc: u32,
    dialog_result: Option<u32>,
    pending_activate_hwnd: Option<u32>,
    pending_activate_done: bool,
    msg_queue: VecDeque<(u32, u32, u32, u32)>,
}

fn decode_memory(payload: &[u8]) -> EmuResult<MemoryState> {
    // O payload da arena é prefixado pelo seu tamanho p/ decodificar o
    // resto sem aplicar a arena ainda.
    let mut r = Deserializer::new(payload);
    // A arena se autodescreve (contagem de páginas + entradas): para
    // separar, regravamos via um reader que conta bytes consumidos —
    // mais simples: o save grava o tamanho antes (ver abaixo).
    let arena_len = r.read_u32()? as usize;
    let arena_payload = r.read_bytes(arena_len)?;
    let heap_cursor = r.read_u32()?;
    let heap_limit = r.read_u32()?;
    let teb_base = r.read_u32()?;
    let main_base = r.read_u32()?;
    let cmd_line_ptr = r.read_u32()?;
    let module_path = read_str(&mut r)?;
    let cmdline_args = read_str(&mut r)?;
    let display = (r.read_u32()?, r.read_u32()?);
    let n = read_count(&mut r, 1 << 22, "alloc_sizes")?;
    let mut alloc_sizes = HashMap::with_capacity(n);
    for _ in 0..n {
        let a = r.read_u32()?;
        let s = r.read_u32()?;
        alloc_sizes.insert(a, s);
    }
    let n = read_count(&mut r, 1 << 22, "free_blocks")?;
    let mut free_blocks = BTreeMap::new();
    for _ in 0..n {
        let a = r.read_u32()?;
        let s = r.read_u32()?;
        free_blocks.insert(a, s);
    }
    let n = read_count(&mut r, 1 << 20, "thunks")?;
    let mut thunks = Vec::with_capacity(n);
    for _ in 0..n {
        let addr = r.read_u32()?;
        let dll = read_str(&mut r)?;
        let func = read_str(&mut r)?;
        thunks.push((addr, dll, func));
    }
    let n = read_count(&mut r, 4096, "módulos do guest")?;
    let mut guest_modules = Vec::with_capacity(n);
    for _ in 0..n {
        let name = read_str(&mut r)?;
        let base = r.read_u32()?;
        let size_of_image = r.read_u32()?;
        let entry_point = r.read_u32()?;
        let ne = read_count(&mut r, 1 << 20, "exports")?;
        let mut exports = HashMap::with_capacity(ne);
        for _ in 0..ne {
            let ename = read_str(&mut r)?;
            let addr = r.read_u32()?;
            exports.insert(ename, addr);
        }
        guest_modules.push(GuestModule {
            name,
            base,
            size_of_image,
            entry_point,
            exports,
        });
    }
    let n = read_count(&mut r, 65536, "data imports")?;
    let mut data_imports = HashMap::with_capacity(n);
    for _ in 0..n {
        let name = read_str(&mut r)?;
        let addr = r.read_u32()?;
        data_imports.insert(name, addr);
    }
    let n = read_count(&mut r, 65536, "loaded libs")?;
    let mut loaded_libs = HashMap::with_capacity(n);
    for _ in 0..n {
        let handle = r.read_u32()?;
        let name = read_str(&mut r)?;
        loaded_libs.insert(handle, name);
    }
    let n = read_count(&mut r, 1 << 20, "handles")?;
    let mut handles = Vec::with_capacity(n);
    for _ in 0..n {
        let handle = r.read_u32()?;
        let tag = handle_tag_from(r.read_u8()?)?;
        handles.push((handle, tag));
    }
    let next_handle = r.read_u32()?;
    let last_error = r.read_u32()?;
    let exit_code = read_opt_u32(&mut r)?;
    let stdout = read_vec(&mut r)?;
    let main_hwnd = r.read_u32()?;
    let wndproc = r.read_u32()?;
    let dialog_result = read_opt_u32(&mut r)?;
    let pending_activate_hwnd = read_opt_u32(&mut r)?;
    let pending_activate_done = read_bool(&mut r)?;
    let msg_queue = read_msg_queue(&mut r)?;
    r.finish("memória")?;
    // Pré-valida a arena na decodificação (estrutura completa, sem
    // aplicar nem copiar conteúdo): payload adulterado com CRC
    // recalculado falha aqui, antes de qualquer apply — inclusive
    // sobra de bytes, que antes só era detectada depois de a arena
    // viva já ter sido trocada.
    {
        let mut ar = Deserializer::new(&arena_payload);
        emu_mem::GuestArena::validate_snapshot(&mut ar)?;
        ar.finish("memória/arena")?;
    }
    Ok(MemoryState {
        arena_payload,
        heap_cursor,
        heap_limit,
        teb_base,
        main_base,
        cmd_line_ptr,
        module_path,
        cmdline_args,
        display,
        alloc_sizes,
        free_blocks,
        thunks,
        guest_modules,
        data_imports,
        loaded_libs,
        handles,
        next_handle,
        last_error,
        exit_code,
        stdout,
        main_hwnd,
        wndproc,
        dialog_result,
        pending_activate_hwnd,
        pending_activate_done,
        msg_queue,
    })
}

struct CpuState {
    regs: Registers,
    fpu: emu_cpu::x87::Fpu,
    /// Ticks do TSC (v2); `None` em save v1.
    tsc_ticks: Option<u64>,
}

fn decode_cpu(payload: &[u8], version: u32) -> EmuResult<CpuState> {
    let mut r = Deserializer::new(payload);
    let mut regs = Registers::default();
    regs.load(&mut r)?;
    let mut fpu = emu_cpu::x87::Fpu::default();
    fpu.load(&mut r)?;
    let tsc_ticks = if version >= 2 {
        Some(r.read_u64()?)
    } else {
        None
    };
    r.finish("cpu")?;
    Ok(CpuState {
        regs,
        fpu,
        tsc_ticks,
    })
}

struct ClockState {
    now_micros: u64,
    clock_micros: u64,
    instructions: u64,
    guest_insn: u64,
    frames: u64,
    wallclock_saved: bool,
    clock_div: u64,
    present_interval_micros: u64,
    antispiral_lag_micros: u64,
    antispiral_anchor_micros: Option<u64>,
    antispiral_clamps: u64,
}

fn decode_clock(payload: &[u8]) -> EmuResult<ClockState> {
    let mut r = Deserializer::new(payload);
    let s = ClockState {
        now_micros: r.read_u64()?,
        clock_micros: r.read_u64()?,
        instructions: r.read_u64()?,
        guest_insn: r.read_u64()?,
        frames: r.read_u64()?,
        wallclock_saved: read_bool(&mut r)?,
        clock_div: r.read_u64()?,
        present_interval_micros: r.read_u64()?,
        antispiral_lag_micros: r.read_u64()?,
        antispiral_anchor_micros: {
            let has = read_bool(&mut r)?;
            let v = r.read_u64()?;
            has.then_some(v)
        },
        antispiral_clamps: r.read_u64()?,
    };
    r.finish("relógio")?;
    let _ = (s.antispiral_lag_micros, s.antispiral_anchor_micros);
    Ok(s)
}

struct ThreadsState {
    threads: Vec<ThreadCtx>,
    cur_thread: usize,
    thread_yield: bool,
    sched_switches: u64,
    next_thread_handle: u32,
    next_tid: u32,
    thread_stack_cursor: u32,
    thread_teb_cursor: u32,
    next_sync_handle: u32,
    tls: Vec<u32>,
    sync_objects: Vec<SyncObject>,
    named_sync: HashMap<String, u32>,
    named_objects: Vec<String>,
    critical_sections: HashMap<u32, CsState>,
    timers: Vec<TimeEvent>,
    next_timer_id: u32,
    user_timers: Vec<UserTimer>,
    next_user_timer_id: u32,
    hwnd_owners: HashMap<u32, u32>,
    unhandled_filter: u32,
    anti_deadlock_wakes: u64,
    next_sleep_alertable: bool,
    dsound_notify_last_poll: u64,
    audio_frames_pushed: u64,
    audio_pushes: u64,
    /// Globais HLE (v2); `None` em save v1 (mantém os correntes).
    hle_globals: Option<crate::HleGlobals>,
}

fn decode_threads(payload: &[u8], version: u32) -> EmuResult<ThreadsState> {
    let mut r = Deserializer::new(payload);
    let n = read_count(&mut r, 4096, "threads")?;
    if n == 0 {
        return Err(err("savestate sem thread principal"));
    }
    let mut threads = Vec::with_capacity(n);
    for _ in 0..n {
        threads.push(read_thread(&mut r)?);
    }
    let cur_thread = read_count(&mut r, 4096, "cur_thread")?;
    let thread_yield = read_bool(&mut r)?;
    let sched_switches = r.read_u64()?;
    let next_thread_handle = r.read_u32()?;
    let next_tid = r.read_u32()?;
    let thread_stack_cursor = r.read_u32()?;
    let thread_teb_cursor = r.read_u32()?;
    let next_sync_handle = r.read_u32()?;
    let n = read_count(&mut r, 65536, "tls")?;
    let mut tls = Vec::with_capacity(n);
    for _ in 0..n {
        tls.push(r.read_u32()?);
    }
    let n = read_count(&mut r, 65536, "objetos de sincronização")?;
    let mut sync_objects = Vec::with_capacity(n);
    for _ in 0..n {
        sync_objects.push(SyncObject {
            handle: r.read_u32()?,
            kind: r.read_u8()?,
            count: read_i32(&mut r)?,
            manual_reset: read_bool(&mut r)?,
            max_count: read_i32(&mut r)?,
            owner: read_opt_u32(&mut r)?,
            recursion: r.read_u32()?,
            abandoned: read_bool(&mut r)?,
        });
    }
    let n = read_count(&mut r, 65536, "named sync")?;
    let mut named_sync = HashMap::with_capacity(n);
    for _ in 0..n {
        let name = read_str(&mut r)?;
        let handle = r.read_u32()?;
        named_sync.insert(name, handle);
    }
    let n = read_count(&mut r, 65536, "named objects")?;
    let mut named_objects = Vec::with_capacity(n);
    for _ in 0..n {
        named_objects.push(read_str(&mut r)?);
    }
    let n = read_count(&mut r, 65536, "critical sections")?;
    let mut critical_sections = HashMap::with_capacity(n);
    for _ in 0..n {
        let addr = r.read_u32()?;
        critical_sections.insert(
            addr,
            CsState {
                owner: read_opt_u32(&mut r)?,
                recursion: r.read_u32()?,
                spin_count: r.read_u32()?,
            },
        );
    }
    let n = read_count(&mut r, 65536, "timers")?;
    let mut timers = Vec::with_capacity(n);
    for _ in 0..n {
        let id = r.read_u32()?;
        let delay_ms = r.read_u32()?;
        let callback = r.read_u32()?;
        let user = r.read_u32()?;
        let periodic = read_bool(&mut r)?;
        let kind = match r.read_u8()? {
            0 => TimerKind::Function,
            1 => TimerKind::EventSet,
            2 => TimerKind::EventPulse,
            v => return Err(err(format!("TimerKind inválido: {v}"))),
        };
        timers.push(TimeEvent {
            id,
            delay_ms,
            callback,
            user,
            periodic,
            kind,
            next_fire: r.read_u64()?,
            created_frame: r.read_u64()?,
        });
    }
    let next_timer_id = r.read_u32()?;
    let n = read_count(&mut r, 65536, "user timers")?;
    let mut user_timers = Vec::with_capacity(n);
    for _ in 0..n {
        user_timers.push(UserTimer {
            hwnd: r.read_u32()?,
            id: r.read_u32()?,
            elapse_ms: r.read_u32()?,
            func: r.read_u32()?,
            owner_thread: r.read_u32()?,
            next_deadline_micros: r.read_u64()?,
        });
    }
    let next_user_timer_id = r.read_u32()?;
    let n = read_count(&mut r, 65536, "hwnd owners")?;
    let mut hwnd_owners = HashMap::with_capacity(n);
    for _ in 0..n {
        let hwnd = r.read_u32()?;
        let owner = r.read_u32()?;
        hwnd_owners.insert(hwnd, owner);
    }
    let s = ThreadsState {
        threads,
        cur_thread,
        thread_yield,
        sched_switches,
        next_thread_handle,
        next_tid,
        thread_stack_cursor,
        thread_teb_cursor,
        next_sync_handle,
        tls,
        sync_objects,
        named_sync,
        named_objects,
        critical_sections,
        timers,
        next_timer_id,
        user_timers,
        next_user_timer_id,
        hwnd_owners,
        unhandled_filter: r.read_u32()?,
        anti_deadlock_wakes: r.read_u64()?,
        next_sleep_alertable: read_bool(&mut r)?,
        dsound_notify_last_poll: r.read_u64()?,
        audio_frames_pushed: r.read_u64()?,
        audio_pushes: r.read_u64()?,
        hle_globals: None,
    };
    let mut s = s;
    if version >= 2 {
        let com_init = r.read_u32()?;
        let wsa_init = r.read_u32()?;
        let guid_seq = r.read_u32()?;
        let n = read_count(&mut r, 4096, "timer periods")?;
        let mut timer_periods = Vec::with_capacity(n);
        for _ in 0..n {
            timer_periods.push((r.read_u32()?, r.read_u32()?));
        }
        let n = read_count(&mut r, 65536, "wgl pixel formats")?;
        let mut wgl_pixel_formats = Vec::with_capacity(n);
        for _ in 0..n {
            wgl_pixel_formats.push((r.read_u32()?, r.read_u32()?));
        }
        s.hle_globals = Some(crate::HleGlobals {
            com_init,
            wsa_init,
            guid_seq,
            timer_periods,
            wgl_pixel_formats,
        });
    }
    r.finish("threads")?;
    Ok(s)
}

struct VfsState {
    files: emu_vfs::FileTable,
    file_mappings: HashMap<u32, u32>,
    file_views: Vec<FileView>,
    anon_mappings: HashMap<u32, Vec<u8>>,
    mapping_sizes: HashMap<u32, u64>,
    mapping_protect: HashMap<u32, u32>,
    closed_mappings: HashSet<u32>,
    closed_file_handles: HashSet<u32>,
    open_file_shares: Vec<(u32, String, u32, u32)>,
    next_mapping: u32,
    registry: HashMap<String, (u32, Vec<u8>)>,
    registry_handles: Vec<(u32, String)>,
    registry_keys: HashSet<String>,
    registry_key_case: HashMap<String, String>,
    registry_value_case: HashMap<String, String>,
    next_reg_handle: u32,
}

/// Decodifica o VFS. O `FileTable` é restaurado numa cópia da tabela
/// viva (mesma raiz/ISO) durante a decodificação — reabrir arquivo que
/// sumiu falha aqui, antes de qualquer apply.
fn decode_vfs(payload: &[u8], machine: &Machine, version: u32) -> EmuResult<VfsState> {
    let mut r = Deserializer::new(payload);
    // Payload do FileTable prefixado por tamanho (ver save).
    let files_len = r.read_u32()? as usize;
    let files_payload = r.read_bytes(files_len)?;
    let mut files = machine.files.clone_shallow();
    {
        let mut fr = Deserializer::new(&files_payload);
        files.load_snapshot(&mut fr, version)?;
        fr.finish("vfs/files")?;
    }
    let n = read_count(&mut r, 65536, "file mappings")?;
    let mut file_mappings = HashMap::with_capacity(n);
    for _ in 0..n {
        let a = r.read_u32()?;
        let b = r.read_u32()?;
        file_mappings.insert(a, b);
    }
    let n = read_count(&mut r, 65536, "file views")?;
    let mut file_views = Vec::with_capacity(n);
    for _ in 0..n {
        file_views.push(FileView {
            addr: r.read_u32()?,
            mapping: r.read_u32()?,
            file_handle: r.read_u32()?,
            offset: r.read_u64()?,
            len: r.read_u32()?,
            writable: read_bool(&mut r)?,
        });
    }
    let n = read_count(&mut r, 65536, "anon mappings")?;
    let mut anon_mappings = HashMap::with_capacity(n);
    for _ in 0..n {
        let handle = r.read_u32()?;
        let backing = read_vec(&mut r)?;
        anon_mappings.insert(handle, backing);
    }
    let n = read_count(&mut r, 65536, "mapping sizes")?;
    let mut mapping_sizes = HashMap::with_capacity(n);
    for _ in 0..n {
        let a = r.read_u32()?;
        let b = r.read_u64()?;
        mapping_sizes.insert(a, b);
    }
    let n = read_count(&mut r, 65536, "mapping protect")?;
    let mut mapping_protect = HashMap::with_capacity(n);
    for _ in 0..n {
        let a = r.read_u32()?;
        let b = r.read_u32()?;
        mapping_protect.insert(a, b);
    }
    let n = read_count(&mut r, 65536, "closed mappings")?;
    let mut closed_mappings = HashSet::with_capacity(n);
    for _ in 0..n {
        closed_mappings.insert(r.read_u32()?);
    }
    let n = read_count(&mut r, 65536, "closed file handles")?;
    let mut closed_file_handles = HashSet::with_capacity(n);
    for _ in 0..n {
        closed_file_handles.insert(r.read_u32()?);
    }
    let n = read_count(&mut r, 65536, "open file shares")?;
    let mut open_file_shares = Vec::with_capacity(n);
    for _ in 0..n {
        let handle = r.read_u32()?;
        let path = read_str(&mut r)?;
        let access = r.read_u32()?;
        let share = r.read_u32()?;
        open_file_shares.push((handle, path, access, share));
    }
    let next_mapping = r.read_u32()?;
    let n = read_count(&mut r, 65536, "registro")?;
    let mut registry = HashMap::with_capacity(n);
    for _ in 0..n {
        let key = read_str(&mut r)?;
        let ty = r.read_u32()?;
        let bytes = read_vec(&mut r)?;
        registry.insert(key, (ty, bytes));
    }
    let n = read_count(&mut r, 65536, "registry handles")?;
    let mut registry_handles = Vec::with_capacity(n);
    for _ in 0..n {
        let handle = r.read_u32()?;
        let path = read_str(&mut r)?;
        registry_handles.push((handle, path));
    }
    let n = read_count(&mut r, 65536, "registry keys")?;
    let mut registry_keys = HashSet::with_capacity(n);
    for _ in 0..n {
        registry_keys.insert(read_str(&mut r)?);
    }
    let n = read_count(&mut r, 65536, "registry key case")?;
    let mut registry_key_case = HashMap::with_capacity(n);
    for _ in 0..n {
        let k = read_str(&mut r)?;
        let v = read_str(&mut r)?;
        registry_key_case.insert(k, v);
    }
    let n = read_count(&mut r, 65536, "registry value case")?;
    let mut registry_value_case = HashMap::with_capacity(n);
    for _ in 0..n {
        let k = read_str(&mut r)?;
        let v = read_str(&mut r)?;
        registry_value_case.insert(k, v);
    }
    let next_reg_handle = r.read_u32()?;
    r.finish("vfs")?;
    Ok(VfsState {
        files,
        file_mappings,
        file_views,
        anon_mappings,
        mapping_sizes,
        mapping_protect,
        closed_mappings,
        closed_file_handles,
        open_file_shares,
        next_mapping,
        registry,
        registry_handles,
        registry_keys,
        registry_key_case,
        registry_value_case,
        next_reg_handle,
    })
}

struct D3d8State {
    next_com_id: u32,
    objects: Vec<ComObject>,
    globals: crate::d3d8::GlobalsSnapshot,
    render_target: Option<u32>,
    last_clear: Option<ClearColor>,
    present_pending: bool,
    d3d8_lockrect_buffer: u32,
    d3d8_lockrect_capacity: u32,
    d3d8_audio_buffer: u32,
    d3d8_audio_capacity: u32,
    stream_source: Option<StreamSource>,
    index_buffer: Option<IndexSource>,
    bound_textures: [Option<Address>; 8],
    blend_enable: bool,
    blend_src: Blend,
    blend_dst: Blend,
    tex_lock: Option<(Address, u32, u32, u32)>,
    current_fvf: u32,
    transform_world: [f32; 16],
    transform_view: [f32; 16],
    transform_projection: [f32; 16],
    viewport: (u32, u32, u32, u32, f32, f32),
    counters: RenderCounters,
}

fn decode_d3d8(payload: &[u8], version: u32) -> EmuResult<D3d8State> {
    let mut r = Deserializer::new(payload);
    let next_com_id = r.read_u32()?;
    let n = read_count(&mut r, 1 << 20, "objetos COM")?;
    let mut objects = Vec::with_capacity(n);
    for _ in 0..n {
        let id = r.read_u32()?;
        let kind_str = read_str(&mut r)?;
        let kind =
            try_intern(&kind_str).ok_or_else(|| err(format!("kind COM recusado: {kind_str:?}")))?;
        let this = r.read_u32()?;
        let refcount = r.read_u32()?;
        let nm = read_count(&mut r, 4096, "métodos COM")?;
        let mut methods = Vec::with_capacity(nm);
        for _ in 0..nm {
            let method = read_str(&mut r)?;
            methods.push(
                try_intern(&method)
                    .ok_or_else(|| err(format!("método COM recusado: {method:?}")))?,
            );
        }
        let nd = read_count(&mut r, 4096, "dados COM")?;
        let mut data = Vec::with_capacity(nd);
        for _ in 0..nd {
            data.push(r.read_u32()?);
        }
        // Save antigo: IDirectSoundBuffer8 tinha 26 slots (antes de
        // pushed/lock por buffer). Pad p/ o tamanho atual — sem isto
        // o Lock pós-load devolve bloco 0 (ver pad_dsbuf_slots).
        crate::d3d8::pad_dsbuf_slots(kind, &mut data);
        objects.push(ComObject {
            id,
            kind,
            this,
            refcount,
            methods,
            data,
        });
    }
    let globals = crate::d3d8::snapshot_globals_decode(&mut r, version)?;
    let render_target = read_opt_u32(&mut r)?;
    let has_clear = read_bool(&mut r)?;
    let clear = ClearColor {
        r: read_f32(&mut r)?,
        g: read_f32(&mut r)?,
        b: read_f32(&mut r)?,
        a: read_f32(&mut r)?,
    };
    let present_pending = read_bool(&mut r)?;
    let d3d8_lockrect_buffer = r.read_u32()?;
    let d3d8_lockrect_capacity = r.read_u32()?;
    let d3d8_audio_buffer = r.read_u32()?;
    let d3d8_audio_capacity = r.read_u32()?;
    let has_ss = read_bool(&mut r)?;
    let ss = StreamSource {
        vb: r.read_u32()?,
        stride: r.read_u32()?,
    };
    let has_ib = read_bool(&mut r)?;
    let ib = IndexSource {
        ib: r.read_u32()?,
        base_vertex: r.read_u32()?,
    };
    let mut bound_textures = [None; 8];
    for tex in &mut bound_textures {
        *tex = read_opt_u32(&mut r)?;
    }
    let blend_enable = read_bool(&mut r)?;
    let blend_src = blend_from(r.read_u8()?)?;
    let blend_dst = blend_from(r.read_u8()?)?;
    let has_tex_lock = read_bool(&mut r)?;
    let tex_lock = (
        r.read_u32()?,
        r.read_u32()?,
        r.read_u32()?,
        r.read_u32()?,
    );
    let current_fvf = r.read_u32()?;
    let mut transforms = [[0f32; 16]; 3];
    for m in &mut transforms {
        for v in m {
            *v = read_f32(&mut r)?;
        }
    }
    let viewport = (
        r.read_u32()?,
        r.read_u32()?,
        r.read_u32()?,
        r.read_u32()?,
        read_f32(&mut r)?,
        read_f32(&mut r)?,
    );
    let counters = read_counters(&mut r)?;
    r.finish("d3d8")?;
    Ok(D3d8State {
        next_com_id,
        objects,
        globals,
        render_target,
        last_clear: has_clear.then_some(clear),
        present_pending,
        d3d8_lockrect_buffer,
        d3d8_lockrect_capacity,
        d3d8_audio_buffer,
        d3d8_audio_capacity,
        stream_source: has_ss.then_some(ss),
        index_buffer: has_ib.then_some(ib),
        bound_textures,
        blend_enable,
        blend_src,
        blend_dst,
        tex_lock: has_tex_lock.then_some(tex_lock),
        current_fvf,
        transform_world: transforms[0],
        transform_view: transforms[1],
        transform_projection: transforms[2],
        viewport,
        counters,
    })
}

struct AudioInputState {
    mixer_payload: Vec<u8>,
    input_payload: Vec<u8>,
    mouse_prev_pos: Option<(i32, i32)>,
    mouse_last_down: Option<(u32, i32, i32)>,
}

fn decode_audio_input(payload: &[u8]) -> EmuResult<AudioInputState> {
    let mut r = Deserializer::new(payload);
    let mixer_len = r.read_u32()? as usize;
    let mixer_payload = r.read_bytes(mixer_len)?;
    let input_len = r.read_u32()? as usize;
    let input_payload = r.read_bytes(input_len)?;
    let has_prev = read_bool(&mut r)?;
    let prev = (read_i32(&mut r)?, read_i32(&mut r)?);
    let has_down = read_bool(&mut r)?;
    let down = (r.read_u32()?, read_i32(&mut r)?, read_i32(&mut r)?);
    r.finish("áudio/input")?;
    // Pré-valida mixer E input na decodificação (sem aplicar):
    // payload adulterado com CRC recalculado falha aqui. Antes o
    // input só era decodificado no apply, com o erro engolido e a
    // máquina já mutada pelos componentes anteriores.
    {
        let mut mr = Deserializer::new(&mixer_payload);
        let mut tmp = emu_audio::Mixer::new();
        tmp.load(&mut mr)?;
        mr.finish("áudio/mixer")?;
    }
    {
        let mut ir = Deserializer::new(&input_payload);
        emu_input::snapshot_validate(&mut ir)?;
        ir.finish("input")?;
    }
    Ok(AudioInputState {
        mixer_payload,
        input_payload,
        mouse_prev_pos: has_prev.then_some(prev),
        mouse_last_down: has_down.then_some(down),
    })
}
