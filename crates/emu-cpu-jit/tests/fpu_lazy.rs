//! Teste de reprodução do lazy FPU sync (perf4-lazyfpu).
//!
//! O sync da FPU na entrada (`fpu_to_array` em todo despacho com FPU) é
//! 81% desperdiçado no Antz 500M e 99,7% no Batman 500M: a cadeia quase
//! nunca toca x87. O fix move o sync para o prólogo do bloco x87 (só
//! quando a cadeia realmente entra num bloco x87), guardado pelo flag
//! `W_FPU_SYNCED` (slot 103).
//!
//! O que cada teste prova:
//! - `sem_x87_nenhum_sync` (REPRODUÇÃO — FALHA sem o fix, PASSA com
//!   ele): despachos de um loop sem x87 nenhum NÃO podem sincronizar a
//!   FPU (`fpu_sync_calls` fica 0) e o estado da FPU sai intacto.
//! - `x87_na_entrada_sincroniza_e_devolve_exato`: bloco de entrada com
//!   x87 sincroniza 1× por despacho e devolve o estado guest exato
//!   (comparado com o interpretador, passo a passo).
//! - `x87_no_meio_da_cadeia_via_elo_remendado`: a cadeia entra no bloco
//!   x87 pelo elo remendado (sem passar pelo resolvedor) e o sync
//!   acontece no prólogo do alvo; o acumulado é idêntico ao do
//!   interpretador e os contadores batem (`fpusync` = despachos,
//!   `fpuentry` = 0, `fpuchain` = despachos).
//! - `emms_sincroniza_antes_de_esvaziar`: o `emms` escreve slots da FPU
//!   (e o fim do despacho os devolve), então o bloco `emms` precisa do
//!   sync mesmo sem nenhuma instrução x87 "de verdade" — o prólogo é
//!   emitido para ele e o `top` não é corrompido por lixo do despacho
//!   anterior (o quadro de pilha é reutilizado).

use emu_api::cpu::{CpuBackend, Registers, StepResult};
use emu_api::memory::GuestMemory;

const CODE: u32 = 0x1000;
const DATA: u32 = 0x1800;

fn put_f64(data: &mut [u8], off: usize, v: f64) {
    data[off..off + 8].copy_from_slice(&v.to_le_bytes());
}

fn get_f64(data: &[u8], off: usize) -> f64 {
    f64::from_le_bytes(data[off..off + 8].try_into().unwrap())
}

fn jit_available() -> bool {
    std::env::var("MDG_JIT_EXEC").as_deref() == Ok("1") && emu_cpu_jit::jit::probe_exec_support()
}

/// Arena com `code` em `code_addr` e `data_init` em DATA.
fn setup_arena_at(code_addr: u32, code: &[u8], data_init: &[u8]) -> emu_mem::GuestArena {
    use emu_api::memory::perms;
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(CODE, 0x2000, perms::READ | perms::WRITE | perms::EXEC)
        .unwrap();
    arena.write(code_addr, code).unwrap();
    arena.write(DATA, data_init).unwrap();
    arena
}

fn setup_arena(code: &[u8], data_init: &[u8]) -> emu_mem::GuestArena {
    setup_arena_at(CODE, code, data_init)
}

/// Um despacho (`try_run_fpu`) a partir de `regs.eip`. Devolve
/// (executou, covered, bailout).
#[allow(unused_unsafe)] // `try_run_fpu` é `unsafe` só no aarch64
fn dispatch(
    jit: &mut emu_cpu_jit::Jit,
    regs: &mut Registers,
    arena: &emu_mem::GuestArena,
    fpu: &mut emu_cpu::x87::Fpu,
) -> (bool, u32, bool) {
    let mut buf = [0u8; 64];
    let _ = arena.read(regs.eip, &mut buf);
    let mut covered = 0u32;
    let mut bo = false;
    let base = arena.base() as *mut u8;
    // SAFETY: base é a memória do guest; JIT habilitado.
    let ran = unsafe { jit.try_run_fpu(regs, base, &buf, &mut covered, &mut bo, 0, fpu) }.unwrap();
    (ran, covered, bo)
}

fn new_jit() -> emu_cpu_jit::Jit {
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    jit
}

fn base_regs() -> Registers {
    Registers {
        esp: 0x2000,
        eip: CODE,
        ..Registers::default()
    }
}

/// Roda o interpretador por `n` passos a partir de `regs`/`fpu` e devolve
/// (regs, fpu) finais. `code_addr` é o endereço onde `code` foi colocado.
fn run_interp(
    code_addr: u32,
    code: &[u8],
    data_init: &[u8],
    n: usize,
    regs: Registers,
    fpu: emu_cpu::x87::Fpu,
) -> (Registers, emu_cpu::x87::Fpu) {
    let mut arena = setup_arena_at(code_addr, code, data_init);
    let mut regs = regs;
    let mut interp = emu_cpu::Interpreter::new();
    interp.fpu = fpu;
    for _ in 0..n {
        match interp.step(&mut regs, &mut arena).unwrap() {
            StepResult::Continue => {}
            _ => break,
        }
    }
    (regs, interp.fpu)
}

/// Compara o estado observável da FPU: valores lógicos, tags, top,
/// control e status.
fn assert_fpu_eq(got: &emu_cpu::x87::Fpu, want: &emu_cpu::x87::Fpu, ctx: &str) {
    for i in 0..8u8 {
        assert_eq!(got.st(i), want.st(i), "{ctx}: st({i}) divergiu");
        assert_eq!(
            got.is_empty(i),
            want.is_empty(i),
            "{ctx}: tag de st({i}) divergiu"
        );
    }
    assert_eq!(got.top, want.top, "{ctx}: top divergiu");
    assert_eq!(got.control, want.control, "{ctx}: control divergiu");
    assert_eq!(got.status, want.status, "{ctx}: status divergiu");
}

#[test]
fn sem_x87_nenhum_sync() {
    if !jit_available() {
        return;
    }
    // A @0x1000: mov eax,1 ; jmp 0x100a
    // B @0x100a: mov eax,2 ; jmp 0x1000
    let code: [u8; 20] = [
        0xB8, 0x01, 0x00, 0x00, 0x00, 0xE9, 0x00, 0x00, 0x00, 0x00, 0xB8, 0x02, 0x00, 0x00, 0x00,
        0xE9, 0xEC, 0xFF, 0xFF, 0xFF,
    ];
    let arena = setup_arena(&code, &[]);
    let mut jit = new_jit();
    let mut regs = base_regs();
    // Estado distintivo: se o sync (ou o write-back) rodasse à toa, ou o
    // estado fosse corrompido, isto muda.
    let mut fpu = emu_cpu::x87::Fpu::new();
    fpu.push(2.5);
    fpu.push(1.5);
    fpu.control = 0x027F;
    fpu.status = 0x1234;
    let want = fpu.clone();
    let mut resolves = Vec::new();
    for _ in 0..5 {
        let (ran, covered, bo) = dispatch(&mut jit, &mut regs, &arena, &mut fpu);
        assert!(ran, "JIT recusou o bloco em {:#x}", regs.eip);
        assert!(!bo, "bailout inesperado");
        assert!(covered > 0, "cadeia vazia");
        resolves.push(jit.resolve_stats().0);
    }
    // A cadeia de fato rodou e os elos remendaram (mesmos números do
    // chain_patch.rs para este loop).
    assert_eq!(resolves[0], 1, "aquecimento: esperava 1 resolve");
    assert_eq!(resolves[1], 3, "aquecimento: esperava 3 resolves");
    assert_eq!(
        resolves[4], resolves[1],
        "resolvedor chamado de novo — a cadeia não está remendada"
    );
    // O ponto do teste: 5 despachos sem x87 nenhum e NENHUM sync.
    let (syncs, entry, chain, _) = jit.fpu_sync_stats();
    assert_eq!(
        syncs, 0,
        "sync de FPU em despacho sem x87: {syncs} (base: 5)"
    );
    assert_eq!(entry, 0, "fpuentry devia ser 0");
    assert_eq!(chain, 0, "fpuchain devia ser 0");
    // E a FPU sai bit-idêntica (nenhum write-back à toa).
    assert_fpu_eq(&fpu, &want, "sem_x87");
}

#[test]
fn x87_na_entrada_sincroniza_e_devolve_exato() {
    if !jit_available() {
        return;
    }
    // fld qword [0x1800] ; fadd qword [0x1808] ; fstp qword [0x1810] ;
    // jmp self
    let code: [u8; 20] = [
        0xDD, 0x05, 0x00, 0x18, 0x00, 0x00, 0xDC, 0x05, 0x08, 0x18, 0x00, 0x00, 0xDD, 0x1D, 0x10,
        0x18, 0x00, 0x00, 0xEB, 0xFE,
    ];
    let mut data = [0u8; 64];
    put_f64(&mut data, 0, 1.5);
    put_f64(&mut data, 8, 2.25);
    let arena = setup_arena(&code, &data);
    let mut jit = new_jit();
    let mut regs = base_regs();
    // st(0)=9.5 distintivo: sem o sync, o `fld` leria o slot obsoleto e
    // o `top`/st(0) final divergiriam (o `fstp` é idempotente em memória).
    let mut fpu = emu_cpu::x87::Fpu::new();
    fpu.push(9.5);
    let init_regs = regs;
    let init_fpu = fpu.clone();
    let (ran, covered, bo) = dispatch(&mut jit, &mut regs, &arena, &mut fpu);
    assert!(ran, "JIT recusou o bloco de entrada x87");
    assert!(!bo, "bailout inesperado");
    assert!(covered > 0, "cadeia vazia");
    let (syncs, entry, chain, _) = jit.fpu_sync_stats();
    assert_eq!(
        syncs, 1,
        "sync devia rodar 1× no despacho (flag), obteve {syncs}"
    );
    assert_eq!(entry, 1, "fpuentry devia ser 1");
    assert_eq!(chain, 0, "fpuchain devia ser 0");
    let mut out = [0u8; 64];
    arena.read(DATA, &mut out).unwrap();
    assert_eq!(get_f64(&out, 16), 3.75, "fstp devia guardar 1.5+2.25");
    // Estado final idêntico ao do interpretador nos mesmos passos.
    let (exp_regs, exp_fpu) = run_interp(CODE, &code, &data, covered as usize, init_regs, init_fpu);
    assert_eq!(regs.eax, exp_regs.eax, "eax divergiu do interpretador");
    assert_eq!(regs.eip, exp_regs.eip, "eip divergiu do interpretador");
    assert_fpu_eq(&fpu, &exp_fpu, "x87_na_entrada");
}

#[test]
fn x87_no_meio_da_cadeia_via_elo_remendado() {
    if !jit_available() {
        return;
    }
    // A @0x1000: mov eax,1 ; jmp 0x100a
    // B @0x100a: fld qword [0x1800] ; faddp st(1),st(0) ; jmp 0x1000
    let code: [u8; 23] = [
        0xB8, 0x01, 0x00, 0x00, 0x00, 0xE9, 0x00, 0x00, 0x00, 0x00, 0xDD, 0x05, 0x00, 0x18, 0x00,
        0x00, 0xDE, 0xC1, 0xE9, 0xE9, 0xFF, 0xFF, 0xFF,
    ];
    let mut data = [0u8; 64];
    put_f64(&mut data, 0, 1.0);
    let arena = setup_arena(&code, &data);
    let mut jit = new_jit();
    let mut regs = base_regs();
    let mut fpu = emu_cpu::x87::Fpu::new();
    let init_regs = regs;
    let init_fpu = fpu.clone();
    // O despacho 0 só executa A (B ainda não compilado: o resolvedor
    // devolve nulo e a cadeia termina) — não toca x87. Os despachos 1..5
    // entram na cadeia A<->B e tocam x87 em todos.
    let mut resolves = Vec::new();
    let mut total_covered = 0u32;
    for _ in 0..6 {
        let (ran, covered, bo) = dispatch(&mut jit, &mut regs, &arena, &mut fpu);
        assert!(ran, "JIT recusou o bloco em {:#x}", regs.eip);
        assert!(!bo, "bailout inesperado");
        assert!(covered > 0, "cadeia vazia");
        total_covered += covered;
        resolves.push(jit.resolve_stats().0);
    }
    assert_eq!(resolves[0], 1, "aquecimento: esperava 1 resolve");
    assert_eq!(resolves[1], 3, "aquecimento: esperava 3 resolves");
    assert_eq!(
        resolves[5], resolves[1],
        "resolvedor chamado de novo — o elo A->B não está remendado"
    );
    // Um sync por despacho que tocou x87 (despachos 1..5); o despacho 0
    // não sincroniza. Cada um contribui exatamente 1 p/ `entry + chain`.
    let (syncs, entry, chain, _) = jit.fpu_sync_stats();
    assert_eq!(syncs, 5, "sync devia ser 1 por despacho, obteve {syncs}");
    assert_eq!(
        entry + chain,
        5,
        "todo despacho tocou x87 (entry={entry} chain={chain})"
    );
    // O acumulado em st(0) é idêntico ao do interpretador nos mesmos
    // passos (cada travessia de B soma 1.0).
    let (exp_regs, exp_fpu) = run_interp(
        CODE,
        &code,
        &data,
        total_covered as usize,
        init_regs,
        init_fpu,
    );
    assert_eq!(regs.eax, exp_regs.eax, "eax divergiu do interpretador");
    assert_eq!(regs.eip, exp_regs.eip, "eip divergiu do interpretador");
    assert_fpu_eq(&fpu, &exp_fpu, "x87_no_meio_da_cadeia");
    assert!(
        fpu.st(0) > 100.0,
        "acumulado pequeno demais: st(0)={}",
        fpu.st(0)
    );
}

#[test]
fn emms_sincroniza_antes_de_esvaziar() {
    if !jit_available() {
        return;
    }
    let mut jit = new_jit();
    // Aquecimento: deixa o slot do `top` do array com 7 (lixo do despacho
    // anterior — o quadro de pilha é reutilizado). Bloco 1: fld (top
    // 0->7) e salto p/ o bloco 2; bloco 2: jmp self (não toca na FPU).
    let warm_code: [u8; 13] = [
        0xDD, 0x05, 0x00, 0x18, 0x00, 0x00, 0xE9, 0x00, 0x00, 0x00, 0x00, 0xEB, 0xFE,
    ];
    let mut data = [0u8; 64];
    put_f64(&mut data, 0, 1.5);
    let arena = setup_arena(&warm_code, &data);
    let mut regs = base_regs();
    let mut warm_fpu = emu_cpu::x87::Fpu::new();
    let (ran, covered, bo) = dispatch(&mut jit, &mut regs, &arena, &mut warm_fpu);
    assert!(ran, "JIT recusou o bloco de aquecimento");
    assert!(!bo, "bailout inesperado");
    assert!(covered > 0, "cadeia vazia");
    assert_eq!(warm_fpu.top, 7, "aquecimento: top devia ser 7 após 1 push");
    let (syncs_warm, _, _, _) = jit.fpu_sync_stats();
    assert_eq!(syncs_warm, 1, "aquecimento: 1 sync esperado");
    // Bloco EMMS em outro endereço (CODE2): o mesmo `Jit` já tem o bloco
    // de aquecimento em cache em CODE — reusar o eip executaria o código
    // velho (a época da página é 0 nos testes, então o cache não
    // invalida). CODE2 evita a colisão sem tocar no `Jit`.
    const CODE2: u32 = 0x1400;
    let code: [u8; 10] = [0x0F, 0x77, 0xDD, 0x15, 0x10, 0x18, 0x00, 0x00, 0xEB, 0xFE];
    let arena = setup_arena_at(CODE2, &code, &data);
    let mut regs = base_regs();
    regs.eip = CODE2;
    let mut fpu = emu_cpu::x87::Fpu::new();
    fpu.push(3.25);
    fpu.push(1.5);
    assert_eq!(fpu.top, 6, "setup: top devia ser 6 após 2 pushes");
    let init_regs = regs;
    let init_fpu = fpu.clone();
    let (ran, covered, bo) = dispatch(&mut jit, &mut regs, &arena, &mut fpu);
    assert!(ran, "JIT recusou o bloco EMMS");
    assert!(!bo, "bailout inesperado");
    assert!(covered > 0, "cadeia vazia");
    let (syncs, _, _, _) = jit.fpu_sync_stats();
    assert_eq!(
        syncs,
        syncs_warm + 1,
        "o bloco EMMS precisa do sync no prólogo (syncs={syncs})"
    );
    let mut out = [0u8; 64];
    arena.read(DATA, &mut out).unwrap();
    assert_eq!(get_f64(&out, 16), 0.0, "fst após emms devia guardar 0.0");
    // Estado final idêntico ao do interpretador (tudo vazio, top=6).
    let (exp_regs, exp_fpu) =
        run_interp(CODE2, &code, &data, covered as usize, init_regs, init_fpu);
    assert_eq!(regs.eip, exp_regs.eip, "eip divergiu do interpretador");
    assert_fpu_eq(&fpu, &exp_fpu, "emms");
    assert_eq!(fpu.top, 6, "top corrompido pelo lixo do despacho anterior");
    for i in 0..8u8 {
        assert!(fpu.is_empty(i), "st({i}) devia estar vazio após emms");
    }
}
