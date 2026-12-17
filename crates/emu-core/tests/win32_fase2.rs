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
