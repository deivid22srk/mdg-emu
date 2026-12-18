//! Testes da Fase 2 do roadmap (núcleo Win32): waits múltiplos,
//! ciclo de thread, FPU por thread, CS/APC/abandoned, mensagens por
//! thread + WM_TIMER, msvcrt, arquivos/mapping, registro, SEH.

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000;
const BUF: u32 = SCRATCH + 0x1000;
const CNT_A: u32 = SCRATCH;
const CNT_B: u32 = SCRATCH + 4;

fn new_machine() -> emu_core::Machine {
    let mut m = emu_core::Machine::new().unwrap();
    for (base, size) in [(STACK, 0x3000), (SCRATCH, 0x3000)] {
        m.mem
            .map_region(
                base,
                size,
                emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
            )
            .unwrap();
    }
    m.mem
        .map_region(
            0x1000,
            0x2000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    // Main 0x1000: jmp $ ; worker A 0x1100: inc [CNT_A]; jmp A
    // worker B 0x1110: inc [CNT_B]; jmp B
    m.mem.write(0x1000, &[0xEB, 0xFE]).unwrap();
    m.mem
        .write(0x1100, &[0xFF, 0x05, 0x00, 0x00, 0x31, 0x00, 0xEB, 0xF8])
        .unwrap();
    m.mem
        .write(0x1110, &[0xFF, 0x05, 0x04, 0x00, 0x31, 0x00, 0xEB, 0xF8])
        .unwrap();
    m.start(0x1000, STACK);
    m
}

fn call(m: &mut emu_core::Machine, dll: &str, name: &str, args: &[u32]) -> u32 {
    let mut sp = STACK;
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

fn write_cstr(m: &mut emu_core::Machine, addr: u32, s: &str) {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    m.mem.write(addr, &b).unwrap();
}

fn read_cstr(m: &emu_core::Machine, addr: u32) -> String {
    let mut out = Vec::new();
    let mut a = addr;
    loop {
        let b = m.mem.read_u32(a).unwrap() as u8;
        if b == 0 {
            break;
        }
        out.push(b);
        a += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---------- ACHADO-031: WFMO / MsgWait ----------

#[test]
fn wfmo_wait_any_all_e_timeout() {
    let mut m = new_machine();
    let sem = call(&mut m, "kernel32.dll", "CreateSemaphoreA", &[0, 0, 1, 0]);
    let ev = call(&mut m, "kernel32.dll", "CreateEventA", &[0, 1, 1, 0]);
    m.mem.write_u32(BUF, sem).unwrap();
    m.mem.write_u32(BUF + 4, ev).unwrap();
    // wait-any: evento sinalizado é o índice 1.
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForMultipleObjects", &[2, BUF, 0, 0]),
        1
    );
    // wait-all com semáforo vazio: timeout e nada consumido.
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForMultipleObjects", &[2, BUF, 1, 0]),
        0x102
    );
    assert_eq!(m.sync_count(ev), Some(1));
    // Libera o semáforo: wait-all adquire os dois.
    assert_eq!(
        call(&mut m, "kernel32.dll", "ReleaseSemaphore", &[sem, 1, 0]),
        1
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForMultipleObjects", &[2, BUF, 1, 0]),
        0
    );
    assert_eq!(m.sync_count(sem), Some(0));
    // Inválidos.
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForMultipleObjects", &[0, BUF, 0, 0]),
        0xFFFF_FFFF
    );
    assert_eq!(m.last_error(), 87);
    m.mem.write_u32(BUF, 0).unwrap();
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForMultipleObjects", &[1, BUF, 0, 0]),
        0xFFFF_FFFF
    );
    assert_eq!(m.last_error(), 6);
}

#[test]
fn msgwait_mensagem_nao_consume() {
    let mut m = new_machine();
    let sem = call(&mut m, "kernel32.dll", "CreateSemaphoreA", &[0, 0, 1, 0]);
    m.mem.write_u32(BUF, sem).unwrap();
    m.post_msg(0x1234, 0x0100, 0x41, 0); // WM_KEYDOWN
    // QS_KEY=1: acorda por mensagem (índice n=1) sem consumir.
    assert_eq!(
        call(&mut m, "user32.dll", "MsgWaitForMultipleObjects", &[1, BUF, 0, 0, 1]),
        1
    );
    assert_eq!(m.msg_queue_len(), 1);
    // QS_TIMER=0x10 não casa com tecla: timeout.
    assert_eq!(
        call(&mut m, "user32.dll", "MsgWaitForMultipleObjects", &[1, BUF, 0, 0, 0x10]),
        0x102
    );
    assert_eq!(m.msg_queue_len(), 1);
}

// ---------- ACHADO-032/020: threads + FPU ----------

#[test]
fn create_thread_tid_real_suspended_e_stack() {
    let mut m = new_machine();
    let tid_out = SCRATCH + 0x200;
    let h = call(
        &mut m,
        "kernel32.dll",
        "CreateThread",
        &[0, 0x2_0000, 0x1100, 0, 0x4, tid_out], // CREATE_SUSPENDED
    );
    assert_ne!(h, 0);
    let tid = m.mem.read_u32(tid_out).unwrap();
    assert_ne!(tid, 0x1238, "TID da worker difere da principal");
    assert_eq!(m.threads[1].tid, tid);
    assert_eq!(m.mem.read_u32(m.threads[1].teb + 0x24).unwrap(), tid);
    assert_eq!(m.threads[1].stack_size, 0x2_0000);
    assert_eq!(call(&mut m, "kernel32.dll", "GetCurrentThreadId", &[]), 0x1238);
    // Suspensa: não executa.
    let _ = m.run(100_000);
    assert_eq!(m.mem.read_u32(CNT_A).unwrap(), 0);
    assert_eq!(call(&mut m, "kernel32.dll", "ResumeThread", &[h]), 1);
    let _ = m.run(200_000);
    assert!(m.mem.read_u32(CNT_A).unwrap() > 0);
}

#[test]
fn exit_thread_so_a_thread_e_exit_code() {
    let mut m = new_machine();
    // Worker: mov eax,42; ret
    m.mem.write(0x1100, &[0xB8, 42, 0, 0, 0, 0xC3]).unwrap();
    let h = m.spawn_thread(0x1100, 0);
    let out = SCRATCH + 0x200;
    assert_eq!(call(&mut m, "kernel32.dll", "GetExitCodeThread", &[h, out]), 1);
    assert_eq!(m.mem.read_u32(out).unwrap(), 259); // STILL_ACTIVE
    let _ = m.run(200_000);
    assert_eq!(m.threads[1].state, 2);
    assert_eq!(call(&mut m, "kernel32.dll", "GetExitCodeThread", &[h, out]), 1);
    assert_eq!(m.mem.read_u32(out).unwrap(), 42);
    assert_eq!(m.exit_code, None, "processo não encerrou");
}

#[test]
fn terminate_thread_e_prioridade() {
    let mut m = new_machine();
    let h = m.spawn_thread(0x1100, 0);
    assert_eq!(call(&mut m, "kernel32.dll", "SetThreadPriority", &[h, 2]), 1);
    assert_eq!(call(&mut m, "kernel32.dll", "GetThreadPriority", &[h]), 2);
    assert_eq!(m.threads[1].priority, 2);
    assert_eq!(call(&mut m, "kernel32.dll", "SetThreadPriority", &[h, 99]), 0);
    assert_eq!(call(&mut m, "kernel32.dll", "TerminateThread", &[h, 7]), 1);
    let out = SCRATCH + 0x200;
    assert_eq!(call(&mut m, "kernel32.dll", "GetExitCodeThread", &[h, out]), 1);
    assert_eq!(m.mem.read_u32(out).unwrap(), 7);
    assert_eq!(call(&mut m, "kernel32.dll", "TerminateThread", &[0x9999, 0]), 0);
}

#[test]
fn fpu_x87_por_thread() {
    let mut m = new_machine();
    // Worker A: fld1 (D9 E8); inc [CNT_A]; jmp 0x1102 (só o inc)
    m.mem
        .write(0x1100, &[0xD9, 0xE8, 0xFF, 0x05, 0x00, 0x00, 0x31, 0x00, 0xEB, 0xF8])
        .unwrap();
    let _h = m.spawn_thread(0x1100, 0);
    // Principal com top=3/control próprio antes de rodar.
    m.interp.fpu.top = 3;
    m.interp.fpu.control = 0x027F;
    let _ = m.run(300_000);
    assert!(m.mem.read_u32(CNT_A).unwrap() > 0, "worker rodou");
    // O estado salvo da worker reflete o fld1 (top decrementou de 0→7
    // ou o vivo, se ela for a corrente); o da principal, top=3.
    let worker_top = if m.threads[1].state == 0 && m.regs.eip >= 0x1100 && m.regs.eip < 0x1200 {
        m.interp.fpu.top
    } else {
        m.threads[1].fpu.top
    };
    assert_eq!(worker_top, 7, "fld1 da worker não vazou p/ principal");
    assert_eq!(m.threads[0].fpu.top, 3);
    assert_eq!(m.threads[0].fpu.control, 0x027F);
}

// ---------- ACHADO-033: CS / mutex / semáforo / pulse / APC ----------

#[test]
fn critical_section_try_enter_recursiva() {
    let mut m = new_machine();
    let cs = SCRATCH + 0x400;
    call(&mut m, "kernel32.dll", "InitializeCriticalSection", &[cs]);
    assert_eq!(call(&mut m, "kernel32.dll", "TryEnterCriticalSection", &[cs]), 1);
    // Recursiva p/ a dona.
    assert_eq!(call(&mut m, "kernel32.dll", "TryEnterCriticalSection", &[cs]), 1);
    call(&mut m, "kernel32.dll", "LeaveCriticalSection", &[cs]);
    call(&mut m, "kernel32.dll", "LeaveCriticalSection", &[cs]);
    assert_eq!(call(&mut m, "kernel32.dll", "TryEnterCriticalSection", &[cs]), 1);
    call(&mut m, "kernel32.dll", "LeaveCriticalSection", &[cs]);
    call(&mut m, "kernel32.dll", "DeleteCriticalSection", &[cs]);
}

#[test]
fn mutex_dono_release_e_abandonado() {
    let mut m = new_machine();
    // bInitialOwner=1: principal é dona; wait recursivo ok.
    let h = call(&mut m, "kernel32.dll", "CreateMutexA", &[0, 1, 0]);
    assert_eq!(call(&mut m, "kernel32.dll", "WaitForSingleObject", &[h, 0]), 0);
    assert_eq!(call(&mut m, "kernel32.dll", "ReleaseMutex", &[h]), 1);
    assert_eq!(call(&mut m, "kernel32.dll", "ReleaseMutex", &[h]), 1);
    // Sem posse: ReleaseMutex falha com ERROR_NOT_OWNER.
    assert_eq!(call(&mut m, "kernel32.dll", "ReleaseMutex", &[h]), 0);
    assert_eq!(m.last_error(), 288);
    // Dono morre segurando: próximo wait = WAIT_ABANDONED (0x80).
    let w = m.spawn_thread(0x1100, 0);
    // Simula posse da worker via aquisição em nome dela: usa o core.
    // (A worker não chama HLE sozinha neste teste; força owner=tid dela
    // adquirindo pela principal e transferindo não é exposto — então
    // termina a principal? Não: usa TerminateThread na dona real.)
    assert_eq!(call(&mut m, "kernel32.dll", "WaitForSingleObject", &[h, 0]), 0);
    // Principal dona; encerra a worker (não-dona) não abandona.
    assert_eq!(call(&mut m, "kernel32.dll", "TerminateThread", &[w, 0]), 1);
    assert_eq!(call(&mut m, "kernel32.dll", "ReleaseMutex", &[h]), 1);
}

#[test]
fn mutex_abandonado_quando_dono_termina() {
    let mut m = new_machine();
    let h = call(&mut m, "kernel32.dll", "CreateMutexA", &[0, 0, 0]);
    // Worker adquire via código guest? Em vez disso: cria mutex com
    // dono inicial a partir de uma worker usando spawn + handler não
    // é possível; usa a API do core com cur_thread forçado não exposto.
    // Caminho real: worker chama WaitForSingleObject pelo thunk.
    let thunk = m.thunks.register("kernel32.dll", "WaitForSingleObject");
    // Worker 0x1100: push 0; push h; call thunk; inc [CNT_A]; jmp $
    let mut code = vec![0x6A, 0x00, 0x68];
    code.extend_from_slice(&h.to_le_bytes());
    code.push(0xE8);
    let rel = thunk.wrapping_sub(0x1100 + 12);
    code.extend_from_slice(&rel.to_le_bytes());
    code.extend_from_slice(&[0xFF, 0x05, 0x00, 0x00, 0x31, 0x00, 0xEB, 0xFE]);
    m.mem.write(0x1100, &code).unwrap();
    let w = m.spawn_thread(0x1100, 0);
    let _ = m.run(200_000);
    assert_eq!(m.mem.read_u32(CNT_A).unwrap(), 1, "worker adquiriu o mutex state={} eip={:#x} worker_eip={:#x} count={:?}", m.threads[1].state, m.regs.eip, m.threads[1].regs.eip, m.sync_count(h));
    assert_eq!(call(&mut m, "kernel32.dll", "TerminateThread", &[w, 0]), 1);
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForSingleObject", &[h, 0]),
        0x80,
        "WAIT_ABANDONED"
    );
    // Após adquirir o abandonado, a principal é dona normal.
    assert_eq!(call(&mut m, "kernel32.dll", "ReleaseMutex", &[h]), 1);
    assert_eq!(call(&mut m, "kernel32.dll", "WaitForSingleObject", &[h, 0]), 0);
}

#[test]
fn semaforo_teto_e_pulse_event() {
    let mut m = new_machine();
    let sem = call(&mut m, "kernel32.dll", "CreateSemaphoreA", &[0, 2, 2, 0]);
    let prev = SCRATCH + 0x200;
    m.mem.write_u32(prev, 0xAAAA).unwrap();
    // Já no teto: release falha, previous intocado.
    assert_eq!(call(&mut m, "kernel32.dll", "ReleaseSemaphore", &[sem, 1, prev]), 0);
    assert_eq!(m.mem.read_u32(prev).unwrap(), 0xAAAA);
    assert_eq!(m.sync_count(sem), Some(2));
    // PulseEvent: sem waiter, evento volta a não-sinalizado.
    let ev = call(&mut m, "kernel32.dll", "CreateEventA", &[0, 0, 0, 0]);
    assert_eq!(call(&mut m, "kernel32.dll", "PulseEvent", &[ev]), 1);
    assert_eq!(call(&mut m, "kernel32.dll", "WaitForSingleObject", &[ev, 0]), 0x102);
}

#[test]
fn apc_entregue_no_sleepex_alertavel() {
    let mut m = new_machine();
    // Rotina APC em 0x1200: inc [CNT_A]; ret 4 (stdcall 1 arg)
    m.mem
        .write(0x1200, &[0xFF, 0x05, 0x00, 0x00, 0x31, 0x00, 0xC2, 0x04, 0x00])
        .unwrap();
    assert_eq!(
        call(&mut m, "kernel32.dll", "QueueUserAPC", &[0x1200, 0xFFFF_FFFE, 0]),
        1
    );
    assert_eq!(m.mem.read_u32(CNT_A).unwrap(), 0, "APC não roda na hora");
    // SleepEx não-alertável não entrega.
    assert_eq!(call(&mut m, "kernel32.dll", "SleepEx", &[0, 0]), 258);
    assert_eq!(m.mem.read_u32(CNT_A).unwrap(), 0);
    // Alertável entrega e devolve WAIT_IO_COMPLETION.
    assert_eq!(call(&mut m, "kernel32.dll", "SleepEx", &[0, 1]), 0xC0);
    assert_eq!(m.mem.read_u32(CNT_A).unwrap(), 1);
}

#[test]
fn anti_deadlock_wait_failed() {
    let mut m = new_machine();
    let sem = call(&mut m, "kernel32.dll", "CreateSemaphoreA", &[0, 0, 1, 0]);
    // Wait infinito insatisfazível (thread única): preset WAIT_FAILED
    // e o escalonador acorda com WAIT_FAILED, nunca WAIT_OBJECT_0.
    let r = call(&mut m, "kernel32.dll", "WaitForSingleObject", &[sem, 0xFFFF_FFFF]);
    assert_eq!(r, 0xFFFF_FFFF);
    let _ = m.run(50_000);
    assert_eq!(m.regs.eax, 0xFFFF_FFFF);
    assert!(m.anti_deadlock_wakes >= 1);
}

// ---------- ACHADO-034: mensagens / timer ----------

#[test]
fn peek_get_com_filtros() {
    let mut m = new_machine();
    m.post_msg(0x1111, 0x000F, 0, 0); // WM_PAINT
    m.post_msg(0x1111, 0x0113, 9, 0); // WM_TIMER id=9
    // Filtro só WM_TIMER: pula o PAINT sem removê-lo.
    assert_eq!(
        call(&mut m, "user32.dll", "PeekMessageA", &[BUF, 0, 0x0113, 0x0113, 1]),
        1
    );
    assert_eq!(m.mem.read_u32(BUF + 4).unwrap(), 0x0113);
    assert_eq!(m.msg_queue_len(), 1);
    assert_eq!(call(&mut m, "user32.dll", "GetMessageA", &[BUF, 0, 0, 0]), 1);
    assert_eq!(m.mem.read_u32(BUF + 4).unwrap(), 0x000F);
}

#[test]
fn getmessage_bloqueia_e_acorda_com_post() {
    let mut m = new_machine();
    let _w = m.spawn_thread(0x1100, 0); // outra thread viva
    assert_eq!(call(&mut m, "user32.dll", "GetMessageA", &[BUF, 0, 0, 0]), 1);
    assert_eq!(m.threads[0].state, 1, "principal bloqueada no GetMessage");
    m.post_msg(0x2222, 0x0100, 0x41, 0);
    assert_eq!(m.threads[0].state, 0);
    assert_eq!(m.mem.read_u32(BUF + 4).unwrap(), 0x0100);
    assert_eq!(m.mem.read_u32(BUF + 8).unwrap(), 0x41);
    assert_eq!(m.threads[0].regs.eax, 1);
}

#[test]
fn set_timer_wm_timer_coalesced_e_kill() {
    let mut m = new_machine();
    assert_eq!(call(&mut m, "user32.dll", "SetTimer", &[0x3333, 5, 1, 0]), 5);
    let _ = m.run(200_000);
    let timers = m
        .msg_queue
        .iter()
        .filter(|&&(_, msg, wp, _)| msg == 0x0113 && wp == 5)
        .count();
    assert_eq!(timers, 1, "WM_TIMER coalesced (no máx. 1 pendente)");
    assert_eq!(call(&mut m, "user32.dll", "KillTimer", &[0x3333, 5]), 1);
    assert_eq!(call(&mut m, "user32.dll", "KillTimer", &[0x3333, 5]), 0);
}

// ---------- ACHADO-038: msvcrt ----------

#[test]
fn msvcrt_memcpy_qsort_bsearch_strtol_ftol2() {
    let mut m = new_machine();
    // memcpy com sobreposição (como memmove).
    m.mem.write(BUF, b"abcdefgh").unwrap();
    assert_eq!(call(&mut m, "msvcrt.dll", "memcpy", &[BUF + 2, BUF, 6]), BUF + 2);
    let mut got = [0u8; 8];
    for i in 0..8 {
        got[i] = m.mem.read_u32(BUF + i as u32).unwrap() as u8;
    }
    assert_eq!(&got, b"ababcdef");
    assert_eq!(call(&mut m, "msvcrt.dll", "memcpy", &[BUF, BUF, 0]), BUF);

    // qsort de 100 ints decrescentes com comparador guest em 0x1200:
    // mov eax,[esp+4]; mov eax,[eax]; mov ecx,[esp+8]; sub eax,[ecx]; ret
    m.mem
        .write(
            0x1200,
            &[0x8B, 0x44, 0x24, 0x04, 0x8B, 0x00, 0x8B, 0x4C, 0x24, 0x08, 0x2B, 0x01, 0xC3],
        )
        .unwrap();
    let arr = SCRATCH + 0x800;
    for i in 0..100u32 {
        m.mem.write_u32(arr + i * 4, 100 - i).unwrap();
    }
    call(&mut m, "msvcrt.dll", "qsort", &[arr, 100, 4, 0x1200]);
    for i in 0..100u32 {
        assert_eq!(m.mem.read_u32(arr + i * 4).unwrap(), i + 1);
    }
    // bsearch acha e não acha.
    m.mem.write_u32(BUF, 42).unwrap();
    assert_eq!(
        call(&mut m, "msvcrt.dll", "bsearch", &[BUF, arr, 100, 4, 0x1200]),
        arr + 41 * 4
    );
    m.mem.write_u32(BUF, 10_000).unwrap();
    assert_eq!(
        call(&mut m, "msvcrt.dll", "bsearch", &[BUF, arr, 100, 4, 0x1200]),
        0
    );

    // strtol/strtoul com endptr e saturação.
    write_cstr(&mut m, BUF, "  -0x1Azz");
    let end = SCRATCH + 0x200;
    assert_eq!(call(&mut m, "msvcrt.dll", "strtol", &[BUF, end, 0]), (-26i32) as u32);
    assert_eq!(m.mem.read_u32(end).unwrap(), BUF + 7);
    write_cstr(&mut m, BUF, "99999999999999999999");
    assert_eq!(call(&mut m, "msvcrt.dll", "strtol", &[BUF, end, 10]), i32::MAX as u32);
    write_cstr(&mut m, BUF, "010");
    assert_eq!(call(&mut m, "msvcrt.dll", "strtoul", &[BUF, end, 0]), 8);
    write_cstr(&mut m, BUF, "xyz");
    assert_eq!(call(&mut m, "msvcrt.dll", "strtol", &[BUF, end, 10]), 0);
    assert_eq!(m.mem.read_u32(end).unwrap(), BUF);

    // _ftol2: ST(0)=3.9 → 3, desempilha.
    m.fpu_push_f64(3.9);
    assert_eq!(call(&mut m, "msvcrt.dll", "_ftol2", &[]), 3);

    // _itoa.
    assert_eq!(call(&mut m, "msvcrt.dll", "_itoa", &[(-123i32) as u32, BUF, 10]), BUF);
    assert_eq!(read_cstr(&m, BUF), "-123");
}

// ---------- ACHADO-036: arquivos / mapping ----------

fn temp_root(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("mdg-fase2-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn createfile_disposicoes_e_share() {
    let mut m = new_machine();
    m.files.set_root(temp_root("files"));
    write_cstr(&mut m, BUF, "C:\\save.dat");
    // OPEN_EXISTING + GENERIC_WRITE em arquivo ausente: falha (2).
    let h = call(
        &mut m,
        "kernel32.dll",
        "CreateFileA",
        &[BUF, 0x4000_0000, 0, 0, 3, 0, 0],
    );
    assert_eq!(h, 0xFFFF_FFFF);
    assert_eq!(m.last_error(), 2);
    // CREATE_ALWAYS cria; segunda abertura de escrita sem share: 32.
    let h1 = call(
        &mut m,
        "kernel32.dll",
        "CreateFileA",
        &[BUF, 0xC000_0000, 0, 0, 2, 0, 0],
    );
    assert_ne!(h1, 0xFFFF_FFFF);
    let h2 = call(
        &mut m,
        "kernel32.dll",
        "CreateFileA",
        &[BUF, 0x8000_0000, 0, 0, 3, 0, 0],
    );
    assert_eq!(h2, 0xFFFF_FFFF);
    assert_eq!(m.last_error(), 32);
    // CREATE_NEW em existente: 80.
    call(&mut m, "kernel32.dll", "CloseHandle", &[h1]);
    let h3 = call(
        &mut m,
        "kernel32.dll",
        "CreateFileA",
        &[BUF, 0xC000_0000, 0, 0, 1, 0, 0],
    );
    assert_eq!(h3, 0xFFFF_FFFF);
    assert_eq!(m.last_error(), 80);
}

#[test]
fn mapping_vivo_e_anonimo() {
    let mut m = new_machine();
    let root = temp_root("map");
    std::fs::write(root.join("data.bin"), b"0123456789ABCDEF").unwrap();
    m.files.set_root(root);
    write_cstr(&mut m, BUF, "C:\\data.bin");
    let f = call(
        &mut m,
        "kernel32.dll",
        "CreateFileA",
        &[BUF, 0xC000_0000, 3, 0, 3, 0, 0],
    );
    assert_ne!(f, 0xFFFF_FFFF);
    let map = call(
        &mut m,
        "kernel32.dll",
        "CreateFileMappingA",
        &[f, 0, 4, 0, 0, 0],
    );
    assert_ne!(map, 0);
    let view = call(&mut m, "kernel32.dll", "MapViewOfFile", &[map, 2, 0, 0, 0]);
    assert_ne!(view, 0);
    assert_eq!(m.mem.read_u32(view).unwrap(), u32::from_le_bytes(*b"0123"));
    // Escrita na view → ReadFile vê (após FlushViewOfFile).
    m.mem.write(view, b"XYZW").unwrap();
    assert_eq!(call(&mut m, "kernel32.dll", "FlushViewOfFile", &[view, 0]), 1);
    let out = SCRATCH + 0x600;
    let n_out = SCRATCH + 0x200;
    assert_eq!(
        call(&mut m, "kernel32.dll", "SetFilePointer", &[f, 0, 0, 0]),
        0
    );
    assert_eq!(
        call(&mut m, "kernel32.dll", "ReadFile", &[f, out, 4, n_out, 0]),
        1
    );
    assert_eq!(m.mem.read_u32(out).unwrap(), u32::from_le_bytes(*b"XYZW"));
    // WriteFile → view vê.
    m.mem.write(BUF, b"QQQQ").unwrap();
    call(&mut m, "kernel32.dll", "SetFilePointer", &[f, 4, 0, 0]);
    assert_eq!(
        call(&mut m, "kernel32.dll", "WriteFile", &[f, BUF, 4, n_out, 0]),
        1
    );
    assert_eq!(m.mem.read_u32(view + 4).unwrap(), u32::from_le_bytes(*b"QQQQ"));
    assert_eq!(call(&mut m, "kernel32.dll", "UnmapViewOfFile", &[view]), 1);
    assert_eq!(call(&mut m, "kernel32.dll", "UnmapViewOfFile", &[view]), 0);

    // Mapping anônimo (INVALID_HANDLE_VALUE + tamanho).
    let amap = call(
        &mut m,
        "kernel32.dll",
        "CreateFileMappingA",
        &[0xFFFF_FFFF, 0, 4, 0, 0x1000, 0],
    );
    assert_ne!(amap, 0);
    let aview = call(&mut m, "kernel32.dll", "MapViewOfFile", &[amap, 2, 0, 0, 0x1000]);
    assert_ne!(aview, 0);
    m.mem.write_u32(aview, 0xDEAD_BEEF).unwrap();
    assert_eq!(call(&mut m, "kernel32.dll", "UnmapViewOfFile", &[aview]), 1);
}

#[test]
fn setfilepointer_e_getfilesize_64() {
    let mut m = new_machine();
    let root = temp_root("seek64");
    std::fs::write(root.join("s.bin"), vec![7u8; 100]).unwrap();
    m.files.set_root(root);
    write_cstr(&mut m, BUF, "C:\\s.bin");
    let f = call(
        &mut m,
        "kernel32.dll",
        "CreateFileA",
        &[BUF, 0xC000_0000, 3, 0, 3, 0, 0],
    );
    let hi = SCRATCH + 0x200;
    m.mem.write_u32(hi, 0xAAAA).unwrap();
    assert_eq!(call(&mut m, "kernel32.dll", "GetFileSize", &[f, hi]), 100);
    assert_eq!(m.mem.read_u32(hi).unwrap(), 0);
    // Seek além de 4 GiB via high dword e volta.
    m.mem.write_u32(hi, 1).unwrap();
    assert_eq!(call(&mut m, "kernel32.dll", "SetFilePointer", &[f, 16, hi, 0]), 16);
    assert_eq!(m.mem.read_u32(hi).unwrap(), 1);
    m.mem.write_u32(hi, 0).unwrap();
    assert_eq!(call(&mut m, "kernel32.dll", "SetFilePointer", &[f, 0, hi, 0]), 0);
}

// ---------- ACHADO-037: registro ----------

#[test]
fn registro_open_aninhado_enum_delete() {
    let mut m = new_machine();
    // Open ausente: erro 2, phkResult intocado.
    write_cstr(&mut m, BUF, "Software\\NaoExiste\\Nada");
    let out = SCRATCH + 0x200;
    m.mem.write_u32(out, 0xAAAA).unwrap();
    assert_eq!(
        call(&mut m, "advapi32.dll", "RegOpenKeyExA", &[0x8000_0002, BUF, 0, 0, out]),
        2
    );
    assert_eq!(m.mem.read_u32(out).unwrap(), 0xAAAA);
    // Aninhado: HKLM\SOFTWARE\Empire Interactive → antz extreme racing.
    write_cstr(&mut m, BUF, "SOFTWARE\\Empire Interactive");
    assert_eq!(
        call(&mut m, "advapi32.dll", "RegOpenKeyExA", &[0x8000_0002, BUF, 0, 0, out]),
        0
    );
    let parent = m.mem.read_u32(out).unwrap();
    write_cstr(&mut m, BUF, "antz extreme racing");
    assert_eq!(
        call(&mut m, "advapi32.dll", "RegOpenKeyExA", &[parent, BUF, 0, 0, out]),
        0
    );
    let key = m.mem.read_u32(out).unwrap();
    write_cstr(&mut m, BUF, "CDroot");
    let cb = SCRATCH + 0x210;
    m.mem.write_u32(cb, 260).unwrap();
    let data = SCRATCH + 0x600;
    assert_eq!(
        call(
            &mut m,
            "advapi32.dll",
            "RegQueryValueExA",
            &[key, BUF, 0, 0, data, cb]
        ),
        0
    );
    assert_eq!(read_cstr(&m, data), "C:\\");
    // Enum de valores até 259.
    let name_out = SCRATCH + 0x700;
    let name_len = SCRATCH + 0x220;
    m.mem.write_u32(name_len, 260).unwrap();
    m.mem.write_u32(cb, 260).unwrap();
    assert_eq!(
        call(
            &mut m,
            "advapi32.dll",
            "RegEnumValueA",
            &[key, 0, name_out, name_len, 0, 0, data, cb]
        ),
        0
    );
    assert_eq!(read_cstr(&m, name_out).to_ascii_lowercase(), "cdroot");
    m.mem.write_u32(name_len, 260).unwrap();
    assert_eq!(
        call(
            &mut m,
            "advapi32.dll",
            "RegEnumValueA",
            &[key, 1, name_out, name_len, 0, 0, data, cb]
        ),
        259
    );
    // QueryInfo + delete value/key.
    let nsub = SCRATCH + 0x230;
    let nval = SCRATCH + 0x234;
    assert_eq!(
        call(
            &mut m,
            "advapi32.dll",
            "RegQueryInfoKeyA",
            &[key, 0, 0, 0, nsub, 0, 0, nval, 0, 0, 0, 0]
        ),
        0
    );
    assert_eq!(m.mem.read_u32(nval).unwrap(), 1);
    write_cstr(&mut m, BUF, "CDroot");
    assert_eq!(call(&mut m, "advapi32.dll", "RegDeleteValueA", &[key, BUF]), 0);
    assert_eq!(call(&mut m, "advapi32.dll", "RegDeleteValueA", &[key, BUF]), 2);
}

#[test]
fn registro_persiste_entre_machines() {
    let dir = temp_root("reg");
    let path = dir.join("registry.dat");
    {
        let mut m = new_machine();
        m.set_registry_path(path.clone());
        write_cstr(&mut m, BUF, "Software\\Teste\\Jogo");
        let out = SCRATCH + 0x200;
        assert_eq!(
            call(&mut m, "advapi32.dll", "RegCreateKeyExA", &[0x8000_0001, BUF, 0, 0, 0, 0, 0, out, 0]),
            0
        );
        let key = m.mem.read_u32(out).unwrap();
        write_cstr(&mut m, BUF, "Volume");
        m.mem.write_u32(SCRATCH + 0x600, 77).unwrap();
        assert_eq!(
            call(
                &mut m,
                "advapi32.dll",
                "RegSetValueExA",
                &[key, BUF, 0, 4, SCRATCH + 0x600, 4]
            ),
            0
        );
    }
    {
        let mut m = new_machine();
        m.set_registry_path(path.clone());
        write_cstr(&mut m, BUF, "Software\\Teste\\Jogo");
        let out = SCRATCH + 0x200;
        assert_eq!(
            call(&mut m, "advapi32.dll", "RegOpenKeyExA", &[0x8000_0001, BUF, 0, 0, out]),
            0
        );
        let key = m.mem.read_u32(out).unwrap();
        write_cstr(&mut m, BUF, "Volume");
        let cb = SCRATCH + 0x210;
        m.mem.write_u32(cb, 4).unwrap();
        assert_eq!(
            call(
                &mut m,
                "advapi32.dll",
                "RegQueryValueExA",
                &[key, BUF, 0, 0, SCRATCH + 0x600, cb]
            ),
            0
        );
        assert_eq!(m.mem.read_u32(SCRATCH + 0x600).unwrap(), 77);
        // Delete persiste também.
        assert_eq!(call(&mut m, "advapi32.dll", "RegDeleteValueA", &[key, BUF]), 0);
    }
    {
        let mut m = new_machine();
        m.set_registry_path(path);
        write_cstr(&mut m, BUF, "Software\\Teste\\Jogo");
        let out = SCRATCH + 0x200;
        assert_eq!(
            call(&mut m, "advapi32.dll", "RegOpenKeyExA", &[0x8000_0001, BUF, 0, 0, out]),
            0
        );
        let key = m.mem.read_u32(out).unwrap();
        write_cstr(&mut m, BUF, "Volume");
        let cb = SCRATCH + 0x210;
        m.mem.write_u32(cb, 4).unwrap();
        assert_eq!(
            call(
                &mut m,
                "advapi32.dll",
                "RegQueryValueExA",
                &[key, BUF, 0, 0, SCRATCH + 0x600, cb]
            ),
            2
        );
    }
}

// ---------- ACHADO-007: SEH ----------

/// Instala frame SEH com _except_handler3, scope {filter=1 → handler}.
fn install_seh(m: &mut emu_core::Machine, handler: u32) {
    let scope = SCRATCH + 0x800;
    let frame = SCRATCH + 0x900;
    m.mem.write_u32(scope, 0xFFFF_FFFF).unwrap(); // enclosing -1
    m.mem.write_u32(scope + 4, 1).unwrap(); // filter EXECUTE_HANDLER
    m.mem.write_u32(scope + 8, handler).unwrap();
    m.mem.write_u32(frame, 0xFFFF_FFFF).unwrap();
    let thunk = m.thunks.register("msvcrt.dll", "_except_handler3");
    m.mem.write_u32(frame + 4, thunk).unwrap();
    m.mem.write_u32(frame + 8, scope).unwrap();
    m.mem.write_u32(frame + 12, 0).unwrap(); // trylevel
    m.mem.write_u32(frame + 16, STACK).unwrap(); // _ebp
    m.mem.write_u32(m.teb_base, frame).unwrap();
}

#[test]
fn seh_div_zero_int3_e_av() {
    // Handler em 0x1200: inc [CNT_A]; jmp $ (fica lá; run por budget)
    for (code_at_1000, nome) in [
        (vec![0xB8, 10, 0, 0, 0, 0x31, 0xD2, 0xB9, 0, 0, 0, 0, 0xF7, 0xF1], "div0"),
        (vec![0xCC], "int3"),
        // mov eax,[0x40000000] — AV de leitura
        (vec![0xA1, 0x00, 0x00, 0x00, 0x40], "av"),
    ] {
        let mut m = new_machine();
        m.mem
            .write(0x1200, &[0xFF, 0x05, 0x00, 0x00, 0x31, 0x00, 0xEB, 0xFE])
            .unwrap();
        install_seh(&mut m, 0x1200);
        m.mem.write(0x1000, &code_at_1000).unwrap();
        m.regs.eip = 0x1000;
        let _ = m.run(100_000);
        assert_eq!(
            m.mem.read_u32(CNT_A).unwrap(),
            1,
            "{nome}: handler SEH devia ter rodado"
        );
        assert_eq!(m.exit_code, None, "{nome}: processo não devia encerrar");
    }
}

#[test]
fn raise_exception_sem_handler_encerra() {
    let mut m = new_machine();
    assert_eq!(
        call(&mut m, "kernel32.dll", "RaiseException", &[0xE000_0001, 0, 0, 0]),
        0
    );
    assert_eq!(m.exit_code, Some(0xE000_0001));
}

/// Antz Picnic Panic (celular 2026-12-18, repro QEMU/JIT; log do
/// reteste com raise_flt_sem_handler ~1190× code=0xc000008f): o
/// _fpieee_flt do CRT re-levanta EXCEPTION_FLT_INEXACT_RESULT e
/// espera RETORNAR (restaura máscaras, sqrt devolve o resultado).
/// Sem handler SEH, SÓ o inexact continuável não encerra o processo.
#[test]
fn raise_exception_inexact_continuavel_sem_handler_nao_encerra() {
    let mut m = new_machine();
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "RaiseException",
            &[0xC000_008F, 0, 0, 0]
        ),
        0
    );
    assert_eq!(m.exit_code, None, "inexact continuável não devia encerrar");
}

/// Estreitamento do crítico: os outros códigos float (overflow
/// 0x91, underflow 0x93, denormal, div-zero, inválida, stack-check)
/// sem handler encerram como no Windows — não são engolidos.
#[test]
fn raise_exception_outros_float_sem_handler_encerram() {
    for code in [
        0xC000_008Du32,
        0xC000_008E,
        0xC000_0090,
        0xC000_0091,
        0xC000_0092,
        0xC000_0093,
    ] {
        let mut m = new_machine();
        assert_eq!(
            call(&mut m, "kernel32.dll", "RaiseException", &[code, 0, 0, 0]),
            0
        );
        assert_eq!(
            m.exit_code,
            Some(code),
            "code={code:#010x} devia encerrar (não engolido)"
        );
    }
}

/// Inexact NONCONTINUABLE (flags & 1) encerra: quem levanta assim
/// declarou que continuar não é opção.
#[test]
fn raise_exception_inexact_noncontinuable_encerra() {
    let mut m = new_machine();
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "RaiseException",
            &[0xC000_008F, 1, 0, 0]
        ),
        0
    );
    assert_eq!(m.exit_code, Some(0xC000_008F));
}

/// Handler SEH instalado recebe o inexact PRIMEIRO (o engolimento é
/// só sem-handler): o handler roda e o processo não encerra.
#[test]
fn raise_exception_inexact_com_handler_vai_ao_handler() {
    let mut m = new_machine();
    // Handler em 0x1200: inc [CNT_A]; jmp $
    m.mem
        .write(0x1200, &[0xFF, 0x05, 0x00, 0x00, 0x31, 0x00, 0xEB, 0xFE])
        .unwrap();
    install_seh(&mut m, 0x1200);
    // Código guest: RaiseException(0xC000008F, 0, 0, 0) via thunk,
    // depois jmp $ — o dispatch transfere p/ o handler (Context.Eip).
    let thunk = m.thunks.register("kernel32.dll", "RaiseException");
    let mut code = Vec::new();
    for v in [0u32, 0, 0, 0xC000_008F] {
        code.push(0x68);
        code.extend_from_slice(&v.to_le_bytes());
    }
    code.push(0xE8);
    let call_at = 0x1000 + code.len() as u32;
    code.extend_from_slice(&thunk.wrapping_sub(call_at + 5).to_le_bytes());
    code.extend_from_slice(&[0xEB, 0xFE]);
    m.mem.write(0x1000, &code).unwrap();
    m.regs.eip = 0x1000;
    m.regs.esp = STACK;
    let _ = m.run(100_000);
    assert_eq!(
        m.mem.read_u32(CNT_A).unwrap(),
        1,
        "handler SEH devia ter recebido o inexact"
    );
    assert_eq!(m.exit_code, None);
}

// ---------- Rodada 2: bloqueadores do crítico ----------

/// Empilha `push imm32` no código guest em construção.
fn push_imm(code: &mut Vec<u8>, v: u32) {
    code.push(0x68);
    code.extend_from_slice(&v.to_le_bytes());
}

/// Emite `call thunk` (rel32) na posição atual do código em `at`.
fn emit_call(code: &mut Vec<u8>, at: u32, thunk: u32) {
    let pos = at + code.len() as u32;
    code.push(0xE8);
    code.extend_from_slice(&thunk.wrapping_sub(pos + 5).to_le_bytes());
}

#[test]
fn get_overlapped_result_bwait_evento_sinalizado_depois() {
    // Bloqueador 1: o wake gravava WAIT_OBJECT_0 (0) por cima do
    // TRUE do handler. Main espera (bWait=TRUE) um OVERLAPPED
    // pendente; a worker sinaliza o evento depois.
    let mut m = new_machine();
    let ev = call(&mut m, "kernel32.dll", "CreateEventA", &[0, 0, 0, 0]);
    let ov = SCRATCH + 0x400;
    m.mem.write_u32(ov, 0x103).unwrap(); // STATUS_PENDING
    m.mem.write_u32(ov + 4, 123).unwrap(); // InternalHigh = bytes
    m.mem.write_u32(ov + 0x10, ev).unwrap(); // hEvent
    let bytes_out = SCRATCH + 0x200;
    m.mem.write_u32(bytes_out, 0xAAAA).unwrap();
    // Main 0x1000: GetOverlappedResult(0, ov, &bytes, TRUE);
    // mov [CNT_A], eax; jmp $
    let thunk = m.thunks.register("kernel32.dll", "GetOverlappedResult");
    let mut code = Vec::new();
    push_imm(&mut code, 1);
    push_imm(&mut code, bytes_out);
    push_imm(&mut code, ov);
    push_imm(&mut code, 0);
    emit_call(&mut code, 0x1000, thunk);
    code.push(0xA3); // mov [CNT_A], eax
    code.extend_from_slice(&CNT_A.to_le_bytes());
    code.extend_from_slice(&[0xEB, 0xFE]);
    m.mem.write(0x1000, &code).unwrap();
    // Worker 0x1100: SetEvent(ev); inc [CNT_B]; jmp $
    let thunk = m.thunks.register("kernel32.dll", "SetEvent");
    let mut code = Vec::new();
    push_imm(&mut code, ev);
    emit_call(&mut code, 0x1100, thunk);
    code.extend_from_slice(&[0xFF, 0x05]);
    code.extend_from_slice(&CNT_B.to_le_bytes());
    code.extend_from_slice(&[0xEB, 0xFE]);
    m.mem.write(0x1100, &code).unwrap();
    m.spawn_thread(0x1100, 0);
    let _ = m.run(300_000);
    assert_eq!(m.mem.read_u32(CNT_B).unwrap(), 1, "worker sinalizou");
    assert_eq!(
        m.mem.read_u32(CNT_A).unwrap(),
        1,
        "GetOverlappedResult devolve TRUE, não WAIT_OBJECT_0"
    );
    assert_eq!(m.mem.read_u32(bytes_out).unwrap(), 123);
    assert_eq!(m.exit_code, None);
}

#[test]
fn msgwait_wait_all_exige_objetos_e_input() {
    // Bloqueador 2a: fWaitAll=TRUE exige todos os objetos E input.
    let mut m = new_machine();
    let ev1 = call(&mut m, "kernel32.dll", "CreateEventA", &[0, 1, 1, 0]);
    let ev2 = call(&mut m, "kernel32.dll", "CreateEventA", &[0, 1, 1, 0]);
    let sem = call(&mut m, "kernel32.dll", "CreateSemaphoreA", &[0, 0, 1, 0]);
    m.mem.write_u32(BUF, ev1).unwrap();
    m.mem.write_u32(BUF + 4, ev2).unwrap();
    // Objetos prontos, sem input: timeout e nada consumido.
    assert_eq!(
        call(&mut m, "user32.dll", "MsgWaitForMultipleObjects", &[2, BUF, 1, 0, 1]),
        0x102
    );
    assert_eq!(m.sync_count(ev1), Some(1));
    // Com input: WAIT_OBJECT_0+n.
    m.post_msg(0x1234, 0x0100, 0x41, 0); // WM_KEYDOWN (QS_KEY=1)
    assert_eq!(
        call(&mut m, "user32.dll", "MsgWaitForMultipleObjects", &[2, BUF, 1, 0, 1]),
        2
    );
    // Input presente mas objeto não sinalizado: timeout.
    m.mem.write_u32(BUF, sem).unwrap();
    m.mem.write_u32(BUF + 4, ev1).unwrap();
    assert_eq!(
        call(&mut m, "user32.dll", "MsgWaitForMultipleObjects", &[2, BUF, 1, 0, 1]),
        0x102
    );
    assert_eq!(m.msg_queue_len(), 1, "mensagem não consumida");
}

#[test]
fn msgwait_ex_inputavailable_e_input_novo() {
    // Bloqueador 2b: sem MWMO_INPUTAVAILABLE, input já enfileirado
    // não acorda o MsgWaitEx; com a flag, acorda. Assinatura real
    // do Ex: (n, handles, timeout, mask, flags) — 5 args.
    let mut m = new_machine();
    let sem = call(&mut m, "kernel32.dll", "CreateSemaphoreA", &[0, 0, 1, 0]);
    m.mem.write_u32(BUF, sem).unwrap();
    m.post_msg(0x1234, 0x0100, 0x41, 0); // input velho na fila
    assert_eq!(
        call(&mut m, "user32.dll", "MsgWaitForMultipleObjectsEx", &[1, BUF, 0, 1, 0]),
        0x102,
        "sem MWMO_INPUTAVAILABLE o input velho não acorda"
    );
    assert_eq!(
        call(&mut m, "user32.dll", "MsgWaitForMultipleObjectsEx", &[1, BUF, 0, 1, 4]),
        1,
        "com MWMO_INPUTAVAILABLE acorda"
    );
    // Bloqueado sem a flag: input NOVO (mesma tupla) acorda.
    let _w = m.spawn_thread(0x1100, 0);
    let r = call(
        &mut m,
        "user32.dll",
        "MsgWaitForMultipleObjectsEx",
        &[1, BUF, 0xFFFF_FFFF, 1, 0],
    );
    assert_eq!(r, 0xFFFF_FFFF, "preset enquanto bloqueado");
    assert_eq!(m.threads[0].state, 1);
    m.post_msg(0x1234, 0x0100, 0x41, 0); // input novo
    assert_eq!(m.threads[0].state, 0, "input novo acordou");
    assert_eq!(m.threads[0].regs.eax, 1, "WAIT_OBJECT_0+n");
}

#[test]
fn mapping_close_file_readonly_e_bounds() {
    // Bloqueador 3: arquivo vivo após CloseHandle(file); view
    // só-leitura não propaga; offset+len além do mapping falha.
    let mut m = new_machine();
    let root = temp_root("map2");
    std::fs::write(root.join("data.bin"), b"0123456789ABCDEF").unwrap();
    m.files.set_root(root.clone());
    write_cstr(&mut m, BUF, "C:\\data.bin");
    let f = call(&mut m, "kernel32.dll", "CreateFileA", &[BUF, 0xC000_0000, 3, 0, 3, 0, 0]);
    let map = call(&mut m, "kernel32.dll", "CreateFileMappingA", &[f, 0, 4, 0, 0, 0]);
    assert_ne!(map, 0);
    // Fecha o arquivo ANTES de mapear: a view ainda nasce e lê.
    assert_eq!(call(&mut m, "kernel32.dll", "CloseHandle", &[f]), 1);
    let n_out = SCRATCH + 0x200;
    assert_eq!(
        call(&mut m, "kernel32.dll", "ReadFile", &[f, SCRATCH + 0x600, 4, n_out, 0]),
        0,
        "handle fechado não lê mais"
    );
    let view = call(&mut m, "kernel32.dll", "MapViewOfFile", &[map, 2, 0, 0, 0]);
    assert_ne!(view, 0, "MapView após CloseHandle(file) funciona");
    assert_eq!(m.mem.read_u32(view).unwrap(), u32::from_le_bytes(*b"0123"));
    m.mem.write(view, b"XYZW").unwrap();
    assert_eq!(call(&mut m, "kernel32.dll", "UnmapViewOfFile", &[view]), 1);
    assert_eq!(
        std::fs::read(root.join("data.bin")).unwrap(),
        b"XYZW456789ABCDEF",
        "escrita da view propagou mesmo com o arquivo fechado"
    );
    // Bounds: offset+len além do mapping (16 bytes) falha.
    assert_eq!(call(&mut m, "kernel32.dll", "MapViewOfFile", &[map, 2, 0, 8, 16]), 0);
    assert_eq!(call(&mut m, "kernel32.dll", "MapViewOfFile", &[map, 2, 0, 16, 1]), 0);
    let ok_view = call(&mut m, "kernel32.dll", "MapViewOfFile", &[map, 2, 0, 8, 8]);
    assert_ne!(ok_view, 0);
    // View viva sobrevive ao CloseHandle do mapping; MapView novo falha.
    assert_eq!(call(&mut m, "kernel32.dll", "CloseHandle", &[map]), 1);
    assert_eq!(call(&mut m, "kernel32.dll", "MapViewOfFile", &[map, 2, 0, 0, 0]), 0);
    m.mem.write(ok_view, b"QQQQ").unwrap();
    assert_eq!(call(&mut m, "kernel32.dll", "UnmapViewOfFile", &[ok_view]), 1);
    assert_eq!(&std::fs::read(root.join("data.bin")).unwrap()[8..12], b"QQQQ");

    // PAGE_READONLY: view FILE_MAP_READ não propaga; FILE_MAP_WRITE falha.
    write_cstr(&mut m, BUF, "C:\\data.bin");
    let f2 = call(&mut m, "kernel32.dll", "CreateFileA", &[BUF, 0xC000_0000, 3, 0, 3, 0, 0]);
    let rmap = call(&mut m, "kernel32.dll", "CreateFileMappingA", &[f2, 0, 2, 0, 0, 0]);
    assert_ne!(rmap, 0);
    assert_eq!(
        call(&mut m, "kernel32.dll", "MapViewOfFile", &[rmap, 2, 0, 0, 0]),
        0,
        "FILE_MAP_WRITE em PAGE_READONLY falha"
    );
    let rview = call(&mut m, "kernel32.dll", "MapViewOfFile", &[rmap, 4, 0, 0, 0]);
    assert_ne!(rview, 0);
    m.mem.write(rview, b"ZZZZ").unwrap();
    assert_eq!(call(&mut m, "kernel32.dll", "FlushViewOfFile", &[rview, 0]), 1);
    assert_eq!(call(&mut m, "kernel32.dll", "UnmapViewOfFile", &[rview]), 1);
    assert_eq!(
        &std::fs::read(root.join("data.bin")).unwrap()[..4],
        b"XYZW",
        "view só-leitura não propagou"
    );
    // FILE_MAP_READ em mapping gravável também não propaga.
    let wmap = call(&mut m, "kernel32.dll", "CreateFileMappingA", &[f2, 0, 4, 0, 0, 0]);
    let rview2 = call(&mut m, "kernel32.dll", "MapViewOfFile", &[wmap, 4, 0, 0, 0]);
    assert_ne!(rview2, 0);
    m.mem.write(rview2, b"ZZZZ").unwrap();
    assert_eq!(call(&mut m, "kernel32.dll", "UnmapViewOfFile", &[rview2]), 1);
    assert_eq!(&std::fs::read(root.join("data.bin")).unwrap()[..4], b"XYZW");
}

#[test]
fn terminate_thread_em_si_mesma_thread_unica() {
    // Bloqueador 4: TerminateThread(-2) sendo a única thread
    // encerra o processo; o código depois da chamada não roda.
    let mut m = new_machine();
    let thunk = m.thunks.register("kernel32.dll", "TerminateThread");
    let mut code = Vec::new();
    push_imm(&mut code, 9);
    push_imm(&mut code, 0xFFFF_FFFE);
    emit_call(&mut code, 0x1000, thunk);
    code.extend_from_slice(&[0xFF, 0x05]); // inc [CNT_A] (não pode rodar)
    code.extend_from_slice(&CNT_A.to_le_bytes());
    code.extend_from_slice(&[0xEB, 0xFE]);
    m.mem.write(0x1000, &code).unwrap();
    let r = m.run(100_000);
    assert!(
        matches!(r, Ok(emu_api::cpu::StepResult::Exit(9))),
        "processo encerra com o código do TerminateThread: {r:?}"
    );
    assert_eq!(m.mem.read_u32(CNT_A).unwrap(), 0);
    assert_eq!(m.threads[0].exit_code, Some(9));
}

#[test]
fn exit_thread_de_verdade_worker_e_principal() {
    // Worker: ExitThread(33) não retorna; processo segue vivo.
    let mut m = new_machine();
    let thunk = m.thunks.register("kernel32.dll", "ExitThread");
    let mut code = Vec::new();
    push_imm(&mut code, 33);
    emit_call(&mut code, 0x1100, thunk);
    code.extend_from_slice(&[0xFF, 0x05]); // inc [CNT_A] (não pode rodar)
    code.extend_from_slice(&CNT_A.to_le_bytes());
    code.extend_from_slice(&[0xEB, 0xFE]);
    m.mem.write(0x1100, &code).unwrap();
    m.spawn_thread(0x1100, 0);
    let _ = m.run(200_000);
    assert_eq!(m.mem.read_u32(CNT_A).unwrap(), 0, "ExitThread não retorna");
    assert_eq!(m.threads[1].state, 2);
    assert_eq!(m.threads[1].exit_code, Some(33));
    assert_eq!(m.exit_code, None, "processo vivo com a principal");
    // Principal única: ExitThread(5) encerra o processo.
    let mut m = new_machine();
    let thunk = m.thunks.register("kernel32.dll", "ExitThread");
    let mut code = Vec::new();
    push_imm(&mut code, 5);
    emit_call(&mut code, 0x1000, thunk);
    code.extend_from_slice(&[0xFF, 0x05]);
    code.extend_from_slice(&CNT_A.to_le_bytes());
    code.extend_from_slice(&[0xEB, 0xFE]);
    m.mem.write(0x1000, &code).unwrap();
    let r = m.run(100_000);
    assert!(matches!(r, Ok(emu_api::cpu::StepResult::Exit(5))), "{r:?}");
    assert_eq!(m.mem.read_u32(CNT_A).unwrap(), 0);
}

#[test]
fn critical_section_contencao_e_campos_guest() {
    let mut m = new_machine();
    let cs = SCRATCH + 0x400;
    call(&mut m, "kernel32.dll", "InitializeCriticalSectionAndSpinCount", &[cs, 4000]);
    // Campos guest: LockCount=-1, Recursion=0, Owner=0, Spin=4000.
    assert_eq!(m.mem.read_u32(cs + 4).unwrap(), 0xFFFF_FFFF);
    assert_eq!(m.mem.read_u32(cs + 8).unwrap(), 0);
    assert_eq!(m.mem.read_u32(cs + 12).unwrap(), 0);
    assert_eq!(m.mem.read_u32(cs + 20).unwrap(), 4000);
    call(&mut m, "kernel32.dll", "EnterCriticalSection", &[cs]);
    assert_eq!(m.mem.read_u32(cs + 4).unwrap(), 0, "LockCount possuída");
    assert_eq!(m.mem.read_u32(cs + 8).unwrap(), 1, "RecursionCount");
    assert_eq!(m.mem.read_u32(cs + 12).unwrap(), 0x1238, "OwningThread");
    // Worker: TryEnter (falha, guarda em CNT_B), Enter (bloqueia),
    // inc CNT_A, Leave, jmp $.
    let try_thunk = m.thunks.register("kernel32.dll", "TryEnterCriticalSection");
    let enter_thunk = m.thunks.register("kernel32.dll", "EnterCriticalSection");
    let leave_thunk = m.thunks.register("kernel32.dll", "LeaveCriticalSection");
    let mut code = Vec::new();
    push_imm(&mut code, cs);
    emit_call(&mut code, 0x1100, try_thunk);
    code.push(0xA3); // mov [CNT_B], eax
    code.extend_from_slice(&CNT_B.to_le_bytes());
    push_imm(&mut code, cs);
    emit_call(&mut code, 0x1100, enter_thunk);
    code.extend_from_slice(&[0xFF, 0x05]); // inc [CNT_A]
    code.extend_from_slice(&CNT_A.to_le_bytes());
    push_imm(&mut code, cs);
    emit_call(&mut code, 0x1100, leave_thunk);
    code.extend_from_slice(&[0xEB, 0xFE]);
    m.mem.write(0x1100, &code).unwrap();
    m.spawn_thread(0x1100, 0);
    let worker_tid = m.threads[1].tid;
    let _ = m.run(300_000);
    assert_eq!(m.mem.read_u32(CNT_B).unwrap(), 0, "TryEnter com contenção falha");
    assert_eq!(m.mem.read_u32(CNT_A).unwrap(), 0, "worker bloqueada na CS");
    assert_eq!(m.threads[1].state, 1);
    assert_eq!(m.mem.read_u32(cs + 4).unwrap(), 1, "LockCount com waiter");
    // Leave da principal transfere a posse à worker.
    call(&mut m, "kernel32.dll", "LeaveCriticalSection", &[cs]);
    assert_eq!(m.threads[1].state, 0, "waiter acordada com a posse");
    assert_eq!(m.mem.read_u32(cs + 12).unwrap(), worker_tid);
    assert_eq!(m.mem.read_u32(cs + 8).unwrap(), 1);
    let _ = m.run(300_000);
    assert_eq!(m.mem.read_u32(CNT_A).unwrap(), 1, "worker entrou após o Leave");
    assert_eq!(m.mem.read_u32(cs + 4).unwrap(), 0xFFFF_FFFF, "livre no fim");
    assert_eq!(m.mem.read_u32(cs + 12).unwrap(), 0);
}

#[test]
fn pulse_event_com_waiters() {
    // Manual-reset: PulseEvent acorda todos os waiters e reseta.
    let mut m = new_machine();
    let ev = call(&mut m, "kernel32.dll", "CreateEventA", &[0, 1, 0, 0]);
    let wait_thunk = m.thunks.register("kernel32.dll", "WaitForSingleObject");
    for (at, counter) in [(0x1100u32, CNT_A), (0x1200u32, CNT_B)] {
        let mut code = Vec::new();
        push_imm(&mut code, 0xFFFF_FFFF);
        push_imm(&mut code, ev);
        emit_call(&mut code, at, wait_thunk);
        code.extend_from_slice(&[0xFF, 0x05]);
        code.extend_from_slice(&counter.to_le_bytes());
        code.extend_from_slice(&[0xEB, 0xFE]);
        m.mem.write(at, &code).unwrap();
        m.spawn_thread(at, 0);
    }
    let _ = m.run(300_000);
    assert_eq!(m.mem.read_u32(CNT_A).unwrap(), 0);
    assert_eq!(m.mem.read_u32(CNT_B).unwrap(), 0);
    assert_eq!(call(&mut m, "kernel32.dll", "PulseEvent", &[ev]), 1);
    assert_eq!(m.sync_count(ev), Some(0), "pulso reseta o evento");
    let _ = m.run(300_000);
    assert_eq!(m.mem.read_u32(CNT_A).unwrap(), 1, "waiter 1 acordou");
    assert_eq!(m.mem.read_u32(CNT_B).unwrap(), 1, "waiter 2 acordou");
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForSingleObject", &[ev, 0]),
        0x102,
        "sem sinal residual depois do pulso"
    );
    // Auto-reset: o pulso acorda um só.
    let mut m = new_machine();
    let ev = call(&mut m, "kernel32.dll", "CreateEventA", &[0, 0, 0, 0]);
    let wait_thunk = m.thunks.register("kernel32.dll", "WaitForSingleObject");
    for (at, counter) in [(0x1100u32, CNT_A), (0x1200u32, CNT_B)] {
        let mut code = Vec::new();
        push_imm(&mut code, 0xFFFF_FFFF);
        push_imm(&mut code, ev);
        emit_call(&mut code, at, wait_thunk);
        code.extend_from_slice(&[0xFF, 0x05]);
        code.extend_from_slice(&counter.to_le_bytes());
        code.extend_from_slice(&[0xEB, 0xFE]);
        m.mem.write(at, &code).unwrap();
        m.spawn_thread(at, 0);
    }
    let _ = m.run(300_000);
    assert_eq!(call(&mut m, "kernel32.dll", "PulseEvent", &[ev]), 1);
    let _ = m.run(300_000);
    let total = m.mem.read_u32(CNT_A).unwrap() + m.mem.read_u32(CNT_B).unwrap();
    assert_eq!(total, 1, "auto-reset acorda exatamente um waiter");
}

#[test]
fn fila_por_thread_post_null_quit_e_thread_message() {
    // PostThreadMessage vai à fila do TID; TID inválido falha.
    let mut m = new_machine();
    m.spawn_thread(0x1100, 0);
    let tid = m.threads[1].tid;
    assert_eq!(
        call(&mut m, "user32.dll", "PostThreadMessageA", &[tid, 0x0401, 7, 8]),
        1
    );
    assert_eq!(m.threads[1].msg_queue.front().copied(), Some((0, 0x0401, 7, 8)));
    assert_eq!(m.msg_queue_len(), 0, "nada na fila da principal");
    assert_eq!(
        call(&mut m, "user32.dll", "PostThreadMessageA", &[0x9999, 0x0401, 0, 0]),
        0
    );
    assert_eq!(m.last_error(), 1444);
    // PostMessage(NULL) da worker cai na fila DELA.
    let mut m = new_machine();
    let thunk = m.thunks.register("user32.dll", "PostMessageA");
    let mut code = Vec::new();
    push_imm(&mut code, 8);
    push_imm(&mut code, 7);
    push_imm(&mut code, 0x0402);
    push_imm(&mut code, 0); // hwnd NULL
    emit_call(&mut code, 0x1100, thunk);
    code.extend_from_slice(&[0xEB, 0xFE]);
    m.mem.write(0x1100, &code).unwrap();
    m.spawn_thread(0x1100, 0);
    let _ = m.run(200_000);
    assert_eq!(m.threads[1].msg_queue.front().copied(), Some((0, 0x0402, 7, 8)));
    assert_eq!(m.msg_queue.len(), 0, "nada na fila da principal");
    // PostQuitMessage da worker: WM_QUIT na fila dela, não na principal.
    let mut m = new_machine();
    let thunk = m.thunks.register("user32.dll", "PostQuitMessage");
    let mut code = Vec::new();
    push_imm(&mut code, 3);
    emit_call(&mut code, 0x1100, thunk);
    code.extend_from_slice(&[0xEB, 0xFE]);
    m.mem.write(0x1100, &code).unwrap();
    m.spawn_thread(0x1100, 0);
    let _ = m.run(200_000);
    assert_eq!(m.threads[1].msg_queue.front().copied(), Some((0, 0x0012, 3, 0)));
    assert_eq!(m.msg_queue.len(), 0, "nada na fila da principal");
    // PostQuitMessage da principal: GetMessage devolve 0 com o código.
    let mut m = new_machine();
    call(&mut m, "user32.dll", "PostQuitMessage", &[4]);
    assert_eq!(call(&mut m, "user32.dll", "GetMessageA", &[BUF, 0, 0, 0]), 0);
    assert_eq!(m.mem.read_u32(BUF).unwrap(), 0, "WM_QUIT tem hwnd NULL");
    assert_eq!(m.mem.read_u32(BUF + 4).unwrap(), 0x0012);
    assert_eq!(m.mem.read_u32(BUF + 8).unwrap(), 4);
}

/// Handler SEH cru em 0x1200: copia code/nparams/info[0]/info[1]
/// do EXCEPTION_RECORD p/ SCRATCH+0x500.. e devolve 0 (continuar).
fn install_raw_seh(m: &mut emu_core::Machine, advance_eip: Option<u32>) {
    let out = SCRATCH + 0x500;
    let mut code = vec![0x8B, 0x44, 0x24, 0x04]; // mov eax,[esp+4] (record)
    for (off, dst) in [(0u8, out), (16, out + 4), (20, out + 8), (24, out + 12)] {
        code.extend_from_slice(&[0x8B, 0x48, off]); // mov ecx,[eax+off]
        code.push(0x89);
        code.push(0x0D); // mov [dst],ecx
        code.extend_from_slice(&dst.to_le_bytes());
    }
    if let Some(eip) = advance_eip {
        code.extend_from_slice(&[0x8B, 0x44, 0x24, 0x0C]); // mov eax,[esp+12] (context)
        code.extend_from_slice(&[0xC7, 0x80, 0xB8, 0, 0, 0]); // mov [eax+0xB8],eip
        code.extend_from_slice(&eip.to_le_bytes());
    }
    code.extend_from_slice(&[0x31, 0xC0, 0xC2, 0x10, 0x00]); // xor eax,eax; ret 16
    m.mem.write(0x1200, &code).unwrap();
    let frame = SCRATCH + 0x900;
    m.mem.write_u32(frame, 0xFFFF_FFFF).unwrap();
    m.mem.write_u32(frame + 4, 0x1200).unwrap();
    m.mem.write_u32(m.teb_base, frame).unwrap();
}

#[test]
fn exception_information_raise_e_av() {
    // RaiseException com argumentos: ExceptionInformation completo.
    let mut m = new_machine();
    install_raw_seh(&mut m, None);
    m.mem.write_u32(BUF, 0x1111).unwrap();
    m.mem.write_u32(BUF + 4, 0x2222).unwrap();
    call(&mut m, "kernel32.dll", "RaiseException", &[0xE000_0002, 0, 2, BUF]);
    assert_eq!(m.exit_code, None, "handler capturou");
    assert_eq!(m.mem.read_u32(SCRATCH + 0x500).unwrap(), 0xE000_0002);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x504).unwrap(), 2, "NumberParameters");
    assert_eq!(m.mem.read_u32(SCRATCH + 0x508).unwrap(), 0x1111);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x50C).unwrap(), 0x2222);
    // AV de escrita: info = [1 (write), endereço].
    let mut m = new_machine();
    install_raw_seh(&mut m, Some(0x1300));
    m.mem.write(0x1000, &[0xA3, 0x00, 0x00, 0x00, 0x40]).unwrap(); // mov [0x40000000],eax
    m.mem.write(0x1300, &[0xEB, 0xFE]).unwrap();
    m.regs.eip = 0x1000;
    let _ = m.run(100_000);
    assert_eq!(m.exit_code, None);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x500).unwrap(), 0xC000_0005);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x504).unwrap(), 2);
    assert_eq!(m.mem.read_u32(SCRATCH + 0x508).unwrap(), 1, "write AV");
    assert_eq!(m.mem.read_u32(SCRATCH + 0x50C).unwrap(), 0x4000_0000);
}

#[test]
fn timerproc_via_fila_da_dona_e_deadline_no_msgwait() {
    // TIMERPROC não roda direto: posta WM_TIMER (lParam=proc) na
    // fila da dona; DispatchMessage chama o proc.
    let mut m = new_machine();
    // Proc em 0x1200: inc [CNT_A]; ret 16
    let mut proc_code = vec![0xFF, 0x05];
    proc_code.extend_from_slice(&CNT_A.to_le_bytes());
    proc_code.extend_from_slice(&[0xC2, 0x10, 0x00]);
    m.mem.write(0x1200, &proc_code).unwrap();
    assert_eq!(call(&mut m, "user32.dll", "SetTimer", &[0x3333, 5, 1, 0x1200]), 5);
    let _ = m.run(200_000);
    assert_eq!(m.mem.read_u32(CNT_A).unwrap(), 0, "proc não roda sem dispatch");
    assert_eq!(
        call(&mut m, "user32.dll", "PeekMessageA", &[BUF, 0, 0x0113, 0x0113, 1]),
        1
    );
    assert_eq!(m.mem.read_u32(BUF + 8).unwrap(), 5, "wParam = id");
    assert_eq!(m.mem.read_u32(BUF + 12).unwrap(), 0x1200, "lParam = TIMERPROC");
    call(&mut m, "user32.dll", "DispatchMessageA", &[BUF]);
    assert_eq!(m.mem.read_u32(CNT_A).unwrap(), 1, "dispatch chamou o proc");
    // MsgWait infinito + SetTimer: o deadline do timer acorda.
    let mut m = new_machine();
    let sem = call(&mut m, "kernel32.dll", "CreateSemaphoreA", &[0, 0, 1, 0]);
    m.mem.write_u32(BUF, sem).unwrap();
    assert_eq!(call(&mut m, "user32.dll", "SetTimer", &[0x3333, 5, 50, 0]), 5);
    let r = call(
        &mut m,
        "user32.dll",
        "MsgWaitForMultipleObjects",
        &[1, BUF, 0, 0xFFFF_FFFF, 0x10], // QS_TIMER
    );
    assert_eq!(r, 0xFFFF_FFFF, "preset enquanto bloqueado");
    assert_eq!(m.threads[0].state, 1);
    let _ = m.run(100_000);
    assert_eq!(m.threads[0].state, 0, "WM_TIMER acordou o MsgWait");
    assert_eq!(m.regs.eax, 1, "WAIT_OBJECT_0+n (mensagem)");
    assert_eq!(m.anti_deadlock_wakes, 0, "sem anti-deadlock");
}

#[test]
fn wait_all_handle_duplicado_semaforo() {
    let mut m = new_machine();
    let sem = call(&mut m, "kernel32.dll", "CreateSemaphoreA", &[0, 1, 2, 0]);
    m.mem.write_u32(BUF, sem).unwrap();
    m.mem.write_u32(BUF + 4, sem).unwrap();
    // Duas esperas no mesmo semáforo consomem 2: count=1 não basta.
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForMultipleObjects", &[2, BUF, 1, 0]),
        0x102
    );
    assert_eq!(m.sync_count(sem), Some(1), "nada consumido no timeout");
    assert_eq!(call(&mut m, "kernel32.dll", "ReleaseSemaphore", &[sem, 1, 0]), 1);
    assert_eq!(
        call(&mut m, "kernel32.dll", "WaitForMultipleObjects", &[2, BUF, 1, 0]),
        0
    );
    assert_eq!(m.sync_count(sem), Some(0), "consumiu as duas");
}

#[test]
fn registro_caixa_refcount_e_subkey_null() {
    let dir = temp_root("reg2");
    let path = dir.join("registry.dat");
    let out = SCRATCH + 0x200;
    {
        let mut m = new_machine();
        m.set_registry_path(path.clone());
        write_cstr(&mut m, BUF, "Software\\MiXeD\\KeY");
        assert_eq!(
            call(&mut m, "advapi32.dll", "RegCreateKeyExA", &[0x8000_0001, BUF, 0, 0, 0, 0, 0, out, 0]),
            0
        );
        let key1 = m.mem.read_u32(out).unwrap();
        write_cstr(&mut m, BUF, "VoLuMe");
        m.mem.write_u32(SCRATCH + 0x600, 77).unwrap();
        assert_eq!(
            call(&mut m, "advapi32.dll", "RegSetValueExA", &[key1, BUF, 0, 4, SCRATCH + 0x600, 4]),
            0
        );
        // Abrir em outra caixa: handle NOVO (refcount), mesma chave.
        write_cstr(&mut m, BUF, "software\\mixed\\key");
        assert_eq!(
            call(&mut m, "advapi32.dll", "RegOpenKeyExA", &[0x8000_0001, BUF, 0, 0, out]),
            0
        );
        let key2 = m.mem.read_u32(out).unwrap();
        assert_ne!(key1, key2, "cada abertura tem handle próprio");
        // Fechar um não invalida o outro.
        assert_eq!(call(&mut m, "advapi32.dll", "RegCloseKey", &[key1]), 0);
        write_cstr(&mut m, BUF, "volume");
        let cb = SCRATCH + 0x210;
        m.mem.write_u32(cb, 4).unwrap();
        assert_eq!(
            call(&mut m, "advapi32.dll", "RegQueryValueExA", &[key2, BUF, 0, 0, SCRATCH + 0x600, cb]),
            0
        );
        assert_eq!(m.mem.read_u32(SCRATCH + 0x600).unwrap(), 77);
        // Enum devolve a caixa de criação do valor.
        let name_out = SCRATCH + 0x700;
        let name_len = SCRATCH + 0x220;
        m.mem.write_u32(name_len, 260).unwrap();
        m.mem.write_u32(cb, 260).unwrap();
        assert_eq!(
            call(&mut m, "advapi32.dll", "RegEnumValueA", &[key2, 0, name_out, name_len, 0, 0, SCRATCH + 0x600, cb]),
            0
        );
        assert_eq!(read_cstr(&m, name_out), "VoLuMe");
        // Subkey NULL abre o próprio pai.
        assert_eq!(
            call(&mut m, "advapi32.dll", "RegOpenKeyExA", &[key2, 0, 0, 0, out]),
            0,
            "RegOpen subkey NULL abre o pai"
        );
        let key3 = m.mem.read_u32(out).unwrap();
        write_cstr(&mut m, BUF, "VOLUME");
        m.mem.write_u32(cb, 4).unwrap();
        assert_eq!(
            call(&mut m, "advapi32.dll", "RegQueryValueExA", &[key3, BUF, 0, 0, SCRATCH + 0x600, cb]),
            0
        );
        // Enum de subchaves devolve a caixa criada (MiXeD sob Software).
        write_cstr(&mut m, BUF, "Software");
        assert_eq!(
            call(&mut m, "advapi32.dll", "RegOpenKeyExA", &[0x8000_0001, BUF, 0, 0, out]),
            0
        );
        let soft = m.mem.read_u32(out).unwrap();
        let mut names = Vec::new();
        for i in 0..16 {
            m.mem.write_u32(name_len, 260).unwrap();
            let r = call(
                &mut m,
                "advapi32.dll",
                "RegEnumKeyExA",
                &[soft, i, name_out, name_len, 0, 0, 0, 0],
            );
            if r != 0 {
                break;
            }
            names.push(read_cstr(&m, name_out));
        }
        assert!(names.iter().any(|n| n == "MiXeD"), "caixa da subchave: {names:?}");
    }
    {
        // Caixa persiste entre machines (arquivo de registro).
        let mut m = new_machine();
        m.set_registry_path(path);
        write_cstr(&mut m, BUF, "SOFTWARE\\MIXED\\KEY");
        assert_eq!(
            call(&mut m, "advapi32.dll", "RegOpenKeyExA", &[0x8000_0001, BUF, 0, 0, out]),
            0
        );
        let key = m.mem.read_u32(out).unwrap();
        let name_out = SCRATCH + 0x700;
        let name_len = SCRATCH + 0x220;
        let cb = SCRATCH + 0x210;
        m.mem.write_u32(name_len, 260).unwrap();
        m.mem.write_u32(cb, 260).unwrap();
        assert_eq!(
            call(&mut m, "advapi32.dll", "RegEnumValueA", &[key, 0, name_out, name_len, 0, 0, SCRATCH + 0x600, cb]),
            0
        );
        assert_eq!(read_cstr(&m, name_out), "VoLuMe", "caixa persistiu");
    }
}

#[test]
fn named_sync_por_machine_e_tipo() {
    let mut m1 = new_machine();
    write_cstr(&mut m1, BUF, "NomeTeste");
    let h1 = call(&mut m1, "kernel32.dll", "CreateMutexA", &[0, 0, BUF]);
    assert_ne!(h1, 0);
    // Mesmo nome/tipo: mesmo handle + ALREADY_EXISTS.
    assert_eq!(call(&mut m1, "kernel32.dll", "CreateMutexA", &[0, 0, BUF]), h1);
    assert_eq!(m1.last_error(), 183);
    // Mesmo nome, outro tipo: ERROR_INVALID_HANDLE.
    assert_eq!(call(&mut m1, "kernel32.dll", "CreateEventA", &[0, 0, 0, BUF]), 0);
    assert_eq!(m1.last_error(), 6);
    assert_eq!(call(&mut m1, "kernel32.dll", "OpenEventA", &[0x1F0003, 0, BUF]), 0);
    assert_eq!(m1.last_error(), 6);
    // Outra Machine não vê o nome (antes o mapa era global).
    let mut m2 = new_machine();
    write_cstr(&mut m2, BUF, "NomeTeste");
    assert_eq!(call(&mut m2, "kernel32.dll", "OpenEventA", &[0x1F0003, 0, BUF]), 0);
    assert_eq!(m2.last_error(), 2, "nome não vaza entre machines");
    let ev = call(&mut m2, "kernel32.dll", "CreateEventA", &[0, 0, 0, BUF]);
    assert_ne!(ev, 0);
    assert_eq!(call(&mut m2, "kernel32.dll", "OpenEventA", &[0x1F0003, 0, BUF]), ev);
}

#[test]
fn msvcrt_tetos_itoa_unsigned_e_strtol_0x() {
    let mut m = new_machine();
    // _itoa radix != 10 é unsigned.
    assert_eq!(call(&mut m, "msvcrt.dll", "_itoa", &[0xFFFF_FFFF, BUF, 16]), BUF);
    assert_eq!(read_cstr(&m, BUF), "ffffffff");
    assert_eq!(call(&mut m, "msvcrt.dll", "_itoa", &[(-5i32) as u32, BUF, 10]), BUF);
    assert_eq!(read_cstr(&m, BUF), "-5");
    // strtol "0x" sem dígitos: converte o "0", endptr no 'x'.
    let end = SCRATCH + 0x200;
    write_cstr(&mut m, BUF, "0x");
    assert_eq!(call(&mut m, "msvcrt.dll", "strtol", &[BUF, end, 0]), 0);
    assert_eq!(m.mem.read_u32(end).unwrap(), BUF + 1);
    write_cstr(&mut m, BUF, "-0xg");
    assert_eq!(call(&mut m, "msvcrt.dll", "strtol", &[BUF, end, 16]), 0);
    assert_eq!(m.mem.read_u32(end).unwrap(), BUF + 2);
    write_cstr(&mut m, BUF, "0x1g");
    assert_eq!(call(&mut m, "msvcrt.dll", "strtol", &[BUF, end, 0]), 1);
    assert_eq!(m.mem.read_u32(end).unwrap(), BUF + 3);
    // qsort com num absurdo não aloca gigante nem crasha o host.
    m.mem.write(0x1200, &[0x31, 0xC0, 0xC3]).unwrap(); // xor eax,eax; ret
    m.mem.write_u32(BUF, 42).unwrap();
    call(&mut m, "msvcrt.dll", "qsort", &[BUF, 0x4000_0000, 4, 0x1200]);
    assert_eq!(m.mem.read_u32(BUF).unwrap(), 42, "qsort absurdo não ordena");
    // memcpy overlap para frente e para trás (sem buffer gigante).
    m.mem.write(BUF, b"abcdefgh").unwrap();
    assert_eq!(call(&mut m, "msvcrt.dll", "memcpy", &[BUF, BUF + 2, 6]), BUF);
    let mut got = [0u8; 8];
    for i in 0..8 {
        got[i] = m.mem.read_u32(BUF + i as u32).unwrap() as u8;
    }
    assert_eq!(&got, b"cdefghgh");
}
