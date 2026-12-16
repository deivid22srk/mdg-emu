//! Testes diferenciais SSE: JIT vs interpretador (xmm/mm/mxcsr/memória/flags).
//!
//! A tradução é sempre validada (mesmo no host x86_64): cada programa de
//! teste tem 1 instrução e o `translate` deve cobri-la inteira. A
//! **execução** do código nativo só roda com `MDG_JIT_EXEC=1`
//! (aarch64/QEMU), como nos demais testes diferenciais — e aí o JIT é
//! obrigado a executar o bloco (`try_run` deve retornar `true`; recusar
//! não é passar).

use emu_api::cpu::{CpuBackend, Registers, StepResult};
use emu_api::memory::GuestMemory;
use emu_cpu::decode::{decode, Insn};
use emu_cpu::sse::Sse;

const CODE_AT: u32 = 0x1000;
const DATA_AT: u32 = 0x1100;

/// Arena com o código em `0x1000` e os dados em `0x1100..`.
fn mk_arena(code: &[u8], data: &[(u32, &[u8])]) -> emu_mem::GuestArena {
    let mut a = emu_mem::GuestArena::reserve().unwrap();
    a.map_region(0x1000, 0x2000, 7).unwrap();
    a.write(CODE_AT, code).unwrap();
    for &(addr, bytes) in data {
        a.write(addr, bytes).unwrap();
    }
    a
}

/// Roda `n` passos no interpretador; devolve os registradores e um
/// snapshot da região de dados (`0x1100..0x1200`).
fn run_interp(
    code: &[u8],
    data: &[(u32, &[u8])],
    n: usize,
    regs: Registers,
) -> (Registers, Vec<u8>) {
    let mut arena = mk_arena(code, data);
    let mut r = regs;
    r.eip = CODE_AT;
    let mut interp = emu_cpu::Interpreter::new();
    for _ in 0..n {
        if !matches!(
            interp.step(&mut r, &mut arena).unwrap(),
            StepResult::Continue
        ) {
            break;
        }
    }
    let mut mem = vec![0u8; 0x100];
    arena.read(DATA_AT, &mut mem).unwrap();
    (r, mem)
}

/// Roda o JIT até o `eip` alcançar o do interpretador. Falha se o JIT
/// recusar algum bloco (a variante tem que compilar).
#[allow(unused_unsafe)] // `try_run` é `unsafe` só no aarch64 (stub seguro)
fn run_jit(
    code: &[u8],
    data: &[(u32, &[u8])],
    target_eip: u32,
    regs: Registers,
) -> (Registers, Vec<u8>) {
    // O handler de fault é obrigatório p/ executar código gerado: um
    // acesso do guest fora do espaço mapeado vira SIGSEGV no host e o
    // handler volta p/ o `try_run` (sem ele, o processo morre — era o
    // que derrubava estes testes sob QEMU; `differential.rs` já o
    // instala nos seus helpers).
    emu_cpu_jit::Jit::install_fault_handler();
    let arena = mk_arena(code, data);
    let mut r = regs;
    r.eip = CODE_AT;
    let mut jit = emu_cpu_jit::Jit::new();
    jit.set_enabled_raw(true);
    let mut steps = 0;
    while r.eip != target_eip && steps < 100 {
        let mut buf = [0u8; 64];
        let _ = arena.read(r.eip, &mut buf);
        let mut covered = 0u32;
        let base = arena.base() as *mut u8;
        let mut bo = false;
        // Só os bytes até o alvo (como o `compare` de
        // `differential.rs`): passar o buffer cheio faria o tradutor
        // cobrir os zeros depois do programa (`add [eax],al`) e o
        // bloco falharia no acesso ao endereço 0.
        let remaining = (target_eip.wrapping_sub(r.eip)).min(64) as usize;
        let bytes = &buf[..remaining];
        let ran = jit
            .try_run(&mut r, base, bytes, &mut covered, &mut bo, 0)
            .unwrap();
        assert!(ran, "JIT recusou o bloco em {:#x}", r.eip);
        assert!(covered > 0, "JIT cobriu 0 instruções em {:#x}", r.eip);
        steps += 1;
    }
    assert_eq!(r.eip, target_eip, "JIT parou no eip errado");
    let mut mem = vec![0u8; 0x100];
    arena.read(DATA_AT, &mut mem).unwrap();
    (r, mem)
}

fn exec_enabled() -> bool {
    std::env::var("MDG_JIT_EXEC").as_deref() == Ok("1") && emu_cpu_jit::jit::probe_exec_support()
}

/// Compara JIT vs interpretador para um programa de 1 instrução.
/// `data`: escritas iniciais na memória (endereço, bytes).
fn compare_sse(code: &[u8], regs: Registers, data: &[(u32, &[u8])]) {
    // Tradução (sempre validada): o bloco cobre a instrução inteira.
    let blk = emu_cpu_jit::block::translate(code, CODE_AT, &regs, false).unwrap();
    assert_eq!(
        blk.x86_len as usize,
        code.len(),
        "bloco não cobriu a instrução {:02X?} (cobriu {})",
        code,
        blk.x86_len
    );
    let (ir, imem) = run_interp(code, data, 1, regs);
    if !exec_enabled() {
        return;
    }
    let (jr, jmem) = run_jit(code, data, ir.eip, regs);
    assert_eq!(jr.eax, ir.eax, "eax divergiu ({:02X?})", code);
    assert_eq!(jr.ecx, ir.ecx, "ecx divergiu ({:02X?})", code);
    assert_eq!(jr.edx, ir.edx, "edx divergiu ({:02X?})", code);
    assert_eq!(jr.ebx, ir.ebx, "ebx divergiu ({:02X?})", code);
    assert_eq!(jr.esi, ir.esi, "esi divergiu ({:02X?})", code);
    assert_eq!(jr.edi, ir.edi, "edi divergiu ({:02X?})", code);
    assert_eq!(
        jr.eflags & 0x8D5,
        ir.eflags & 0x8D5,
        "flags divergiram ({:02X?} jit={:#x} interp={:#x})",
        code,
        jr.eflags,
        ir.eflags
    );
    assert_eq!(jr.xmm, ir.xmm, "xmm divergiu ({:02X?})", code);
    assert_eq!(jr.mm, ir.mm, "mm divergiu ({:02X?})", code);
    assert_eq!(jr.mxcsr, ir.mxcsr, "mxcsr divergiu ({:02X?})", code);
    assert_eq!(jmem, imem, "memória divergiu ({:02X?})", code);
}

/// XMM com floats 1.0/2.0/3.0/4.0 (xmm0) e 5.0/6.0/7.0/8.0 (xmm1).
fn regs_fp() -> Registers {
    let mut r = Registers::default();
    r.xmm[0] = [0x3F80_0000, 0x4000_0000, 0x4040_0000, 0x4080_0000];
    r.xmm[1] = [0x40A0_0000, 0x40C0_0000, 0x40E0_0000, 0x4100_0000];
    r
}

/// XMM com padrões de bytes (p/ testes inteiros).
fn regs_int() -> Registers {
    let mut r = Registers::default();
    r.xmm[0] = [0x0102_0304, 0x0506_0708, 0x090A_0B0C, 0x0D0E_0F10];
    r.xmm[1] = [0x1112_1314, 0x1516_1718, 0x191A_1B1C, 0x1D1E_1F20];
    r
}

/// 16 bytes de dados em `0x1100` (floats 9.0/10.0/11.0/12.0).
fn data_fp() -> Vec<(u32, Vec<u8>)> {
    vec![(
        DATA_AT,
        vec![
            0x00, 0x00, 0x10, 0x41, // 9.0f
            0x00, 0x00, 0x20, 0x41, // 10.0f
            0x00, 0x00, 0x30, 0x41, // 11.0f
            0x00, 0x00, 0x40, 0x41, // 12.0f
        ],
    )]
}

fn data_fp_ref(data: &[(u32, Vec<u8>)]) -> Vec<(u32, &[u8])> {
    data.iter().map(|(a, b)| (*a, b.as_slice())).collect()
}

/// Garante que os bytes decodificam para a variante esperada (protege
/// contra erro de encoding no próprio teste).
fn assert_decodes_as(code: &[u8], want: &str) {
    let regs = Registers::default();
    let (insn, _n) = decode(code, &regs).unwrap();
    let got = match insn {
        Insn::Sse(s) => format!("{s:?}"),
        other => format!("{other:?}"),
    };
    assert!(
        got.starts_with(want),
        "encoding {code:?} decodificou como {got}, esperado {want}"
    );
}

#[test]
fn sse_decode_movq_f3() {
    // `F3 0F 7E` → MovqXmm (fix B1 do revisor SSE).
    assert_decodes_as(&[0xF3, 0x0F, 0x7E, 0xC1], "MovqXmm");
    assert_decodes_as(&[0x66, 0x0F, 0xD6, 0xC1], "MovqXmm");
    assert_decodes_as(&[0xF3, 0x0F, 0xD6, 0xC1], "MovQ2");
    assert_decodes_as(&[0xF2, 0x0F, 0xD6, 0xC1], "MovQ2");
    assert_decodes_as(&[0x66, 0x0F, 0x2A, 0xC1], "CvtPi2P");
    assert_decodes_as(&[0x0F, 0x2D, 0xC1], "CvtP2Pi");
    assert_decodes_as(&[0x66, 0x0F, 0x73, 0xD8, 0x04], "PshiftDQ");
    assert_decodes_as(&[0x0F, 0xAE, 0x15, 0x00, 0x11, 0x00, 0x00], "Ldmxcsr");
    assert_decodes_as(&[0x0F, 0xAE, 0x1D, 0x00, 0x11, 0x00, 0x00], "Stmxcsr");
}

// -- (a) moves -------------------------------------------------------

#[test]
fn sse_moves_load_store() {
    let data = data_fp();
    let dref = data_fp_ref(&data);
    // movups xmm0, [0x1100]
    compare_sse(
        &[0x0F, 0x10, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_fp(),
        &dref,
    );
    // movups [0x1100], xmm0
    compare_sse(
        &[0x0F, 0x11, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_fp(),
        &dref,
    );
    // movaps xmm0, xmm1
    compare_sse(&[0x0F, 0x28, 0xC1], regs_fp(), &[]);
    // movd xmm0, [0x1100]
    compare_sse(
        &[0x66, 0x0F, 0x6E, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_fp(),
        &dref,
    );
    // movd xmm0, xmm1
    compare_sse(&[0x66, 0x0F, 0x6E, 0xC1], regs_fp(), &[]);
    // movss xmm0, [0x1100]
    compare_sse(
        &[0xF3, 0x0F, 0x10, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_fp(),
        &dref,
    );
    // movss xmm0, xmm1 (preserva lanes 1..3)
    compare_sse(&[0xF3, 0x0F, 0x10, 0xC1], regs_fp(), &[]);
    // movss [0x1100], xmm0
    compare_sse(
        &[0xF3, 0x0F, 0x11, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_fp(),
        &dref,
    );
    // movsd xmm0, [0x1100]
    compare_sse(
        &[0xF2, 0x0F, 0x10, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_fp(),
        &dref,
    );
    // movsd xmm0, xmm1 (preserva o double alto)
    compare_sse(&[0xF2, 0x0F, 0x10, 0xC1], regs_fp(), &[]);
    // movsd [0x1100], xmm0
    compare_sse(
        &[0xF2, 0x0F, 0x11, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_fp(),
        &dref,
    );
}

#[test]
fn sse_moves_lps_hlps_dq() {
    let data = data_fp();
    let dref = data_fp_ref(&data);
    // movlps xmm0, [0x1100] (metade baixa; alta preservada)
    compare_sse(
        &[0x0F, 0x12, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_fp(),
        &dref,
    );
    // movhps xmm0, [0x1100] (metade alta; baixa preservada)
    compare_sse(
        &[0x0F, 0x16, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_fp(),
        &dref,
    );
    // movlps [0x1100], xmm0
    compare_sse(
        &[0x0F, 0x13, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_fp(),
        &dref,
    );
    // movhps [0x1100], xmm0
    compare_sse(
        &[0x0F, 0x17, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_fp(),
        &dref,
    );
    // movlhps xmm0, xmm1
    compare_sse(&[0x0F, 0x16, 0xC1], regs_fp(), &[]);
    // movhlps xmm0, xmm1
    compare_sse(&[0x0F, 0x12, 0xC1], regs_fp(), &[]);
    // movq xmm0, [0x1100] (66) e movq xmm0, xmm1 (F3)
    compare_sse(
        &[0x66, 0x0F, 0xD6, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_fp(),
        &dref,
    );
    compare_sse(&[0xF3, 0x0F, 0x7E, 0xC1], regs_fp(), &[]);
    // movq2dq xmm0, mm1 / movdq2q mm0, xmm1
    let mut r = regs_fp();
    r.mm[1] = 0x0807_0605_0403_0201;
    compare_sse(&[0xF3, 0x0F, 0xD6, 0xC1], r, &[]);
    let mut r = regs_fp();
    r.mm[0] = 0xDEAD_BEEF_CAFE_BABE;
    compare_sse(&[0xF2, 0x0F, 0xD6, 0xC1], r, &[]);
}

#[test]
fn sse_moves_gpr_mxcsr_fence() {
    // movd xmm0, eax
    let mut r = regs_fp();
    r.eax = 0x1234_5678;
    compare_sse(&[0x66, 0x0F, 0x6E, 0xC0], r, &[]);
    // movd eax, xmm0
    compare_sse(&[0x66, 0x0F, 0x7E, 0xC0], regs_fp(), &[]);
    // movd [0x1100], xmm0
    let data = data_fp();
    let dref = data_fp_ref(&data);
    compare_sse(
        &[0x66, 0x0F, 0x7E, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_fp(),
        &dref,
    );
    // ldmxcsr [0x1100] / stmxcsr [0x1100]
    let data = vec![(DATA_AT, vec![0x80, 0x1F, 0x00, 0x00])];
    let dref = data_fp_ref(&data);
    let mut r = regs_fp();
    r.mxcsr = 0x1F80;
    compare_sse(&[0x0F, 0xAE, 0x15, 0x00, 0x11, 0x00, 0x00], r, &dref);
    compare_sse(&[0x0F, 0xAE, 0x1D, 0x00, 0x11, 0x00, 0x00], r, &dref);
    // sfence (no-op)
    compare_sse(&[0x0F, 0xAE, 0xF8], regs_fp(), &[]);
}

// -- (b) aritmética FP, lógicas, shuffles -----------------------------

#[test]
fn sse_fp_arith_packed() {
    // addps/subps/mulps/divps xmm0, xmm1
    compare_sse(&[0x0F, 0x58, 0xC1], regs_fp(), &[]);
    compare_sse(&[0x0F, 0x5C, 0xC1], regs_fp(), &[]);
    compare_sse(&[0x0F, 0x59, 0xC1], regs_fp(), &[]);
    compare_sse(&[0x0F, 0x5E, 0xC1], regs_fp(), &[]);
    // addpd/mulpd (66)
    compare_sse(&[0x66, 0x0F, 0x58, 0xC1], regs_fp(), &[]);
    compare_sse(&[0x66, 0x0F, 0x59, 0xC1], regs_fp(), &[]);
    // addss/subss/mulss/divss (F3, escalar: lanes 1..3 preservadas)
    compare_sse(&[0xF3, 0x0F, 0x58, 0xC1], regs_fp(), &[]);
    compare_sse(&[0xF3, 0x0F, 0x5C, 0xC1], regs_fp(), &[]);
    compare_sse(&[0xF3, 0x0F, 0x59, 0xC1], regs_fp(), &[]);
    compare_sse(&[0xF3, 0x0F, 0x5E, 0xC1], regs_fp(), &[]);
    // addsd (F2, escalar double)
    compare_sse(&[0xF2, 0x0F, 0x58, 0xC1], regs_fp(), &[]);
    // div por zero / 0/0 (inf/NaN) — o diferencial aqui é bit a bit
    let mut r = regs_fp();
    r.xmm[1] = [0x0000_0000, 0x8000_0000, 0x7F80_0000, 0x0000_0000];
    compare_sse(&[0x0F, 0x5E, 0xC1], r, &[]);
    // fonte da memória
    let data = data_fp();
    let dref = data_fp_ref(&data);
    compare_sse(
        &[0x0F, 0x58, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_fp(),
        &dref,
    );
    // addss com fonte da memória (load escalar de 32 bits)
    compare_sse(
        &[0xF3, 0x0F, 0x58, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_fp(),
        &dref,
    );
}

#[test]
fn sse_fp_logic_shuffle() {
    // xorps/andps/orps/andnps (0F 57/54/55/56)
    compare_sse(&[0x0F, 0x57, 0xC1], regs_int(), &[]);
    compare_sse(&[0x0F, 0x54, 0xC1], regs_int(), &[]);
    compare_sse(&[0x0F, 0x55, 0xC1], regs_int(), &[]);
    compare_sse(&[0x0F, 0x56, 0xC1], regs_int(), &[]);
    // pxor/pand/por/pandn (66)
    compare_sse(&[0x66, 0x0F, 0xEF, 0xC1], regs_int(), &[]);
    compare_sse(&[0x66, 0x0F, 0xDB, 0xC1], regs_int(), &[]);
    compare_sse(&[0x66, 0x0F, 0xEB, 0xC1], regs_int(), &[]);
    compare_sse(&[0x66, 0x0F, 0xDF, 0xC1], regs_int(), &[]);
    // shufps xmm0, xmm1, 0xE4 (a0,b1,a2,b3) e 0x1B
    compare_sse(&[0x0F, 0xC6, 0xC1, 0xE4], regs_fp(), &[]);
    compare_sse(&[0x0F, 0xC6, 0xC1, 0x1B], regs_fp(), &[]);
    // shufpd xmm0, xmm1, 0x02
    compare_sse(&[0x66, 0x0F, 0xC6, 0xC1, 0x02], regs_fp(), &[]);
    // shufpd xmm0, xmm1, 0x01 / 0x03 (SDM: lo = double ALTO da fonte
    // quando imm&1; bug M2 da revisão: o interpretador usava o double
    // baixo). xmm0=[1,2,3,4], xmm1=[5,6,7,8] → imm 1: [7,8,3,4],
    // imm 3: [7,8,7,8].
    compare_sse(&[0x66, 0x0F, 0xC6, 0xC1, 0x01], regs_fp(), &[]);
    compare_sse(&[0x66, 0x0F, 0xC6, 0xC1, 0x03], regs_fp(), &[]);
    // Pinça o bug no host também (sem QEMU o compare_sse só roda o
    // interpretador): o valor esperado é o do SDM, não o do bug.
    let (ir, _) = run_interp(&[0x66, 0x0F, 0xC6, 0xC1, 0x01], &[], 1, regs_fp());
    assert_eq!(
        ir.xmm[0],
        [0x40E0_0000, 0x4100_0000, 0x4040_0000, 0x4080_0000],
        "shufpd imm 1: lo deve ser o double alto da fonte"
    );
    let (ir, _) = run_interp(&[0x66, 0x0F, 0xC6, 0xC1, 0x03], &[], 1, regs_fp());
    assert_eq!(
        ir.xmm[0],
        [0x40E0_0000, 0x4100_0000, 0x40E0_0000, 0x4100_0000],
        "shufpd imm 3: lo e hi devem ser o double alto da fonte"
    );
    // pshufd xmm0, xmm1, 0x1B / pshuflw / pshufhw
    compare_sse(&[0x66, 0x0F, 0x70, 0xC1, 0x1B], regs_int(), &[]);
    compare_sse(&[0xF2, 0x0F, 0x70, 0xC1, 0xB1], regs_int(), &[]);
    compare_sse(&[0xF3, 0x0F, 0x70, 0xC1, 0x1B], regs_int(), &[]);
}

// -- (c) vetores inteiros --------------------------------------------

#[test]
fn sse_int_add_sub_cmp() {
    // paddb/paddw/paddd/paddq + psubb/psubw/psubd/psubq
    for op in [0xFCu8, 0xFD, 0xFE, 0xD4, 0xF8, 0xF9, 0xFA, 0xD5] {
        compare_sse(&[0x66, 0x0F, op, 0xC1], regs_int(), &[]);
    }
    // pcmpeqb/pcmpeqw/pcmpeqd + pcmpgtb/pcmpgtw/pcmpgtd (com iguais)
    let mut r = regs_int();
    r.xmm[1] = r.xmm[0];
    for op in [0x74u8, 0x75, 0x76, 0x64, 0x65, 0x66] {
        compare_sse(&[0x66, 0x0F, op, 0xC1], r, &[]);
    }
    for op in [0x74u8, 0x75, 0x76, 0x64, 0x65, 0x66] {
        compare_sse(&[0x66, 0x0F, op, 0xC1], regs_int(), &[]);
    }
}

#[test]
fn sse_int_unpck_pack_sat() {
    for op in [0x60u8, 0x61, 0x62, 0x68, 0x69, 0x6A] {
        compare_sse(&[0x66, 0x0F, op, 0xC1], regs_int(), &[]);
    }
    // packsswb/packssdw/packuswb (com valores que saturam)
    let mut r = regs_int();
    r.xmm[0] = [0x00FF_FF80, 0x7FFF_8000, 0x0001_FFFF, 0x8000_7FFF];
    r.xmm[1] = [0x0080_007F, 0xFFFF_0000, 0x1234_5678, 0x9ABC_DEF0];
    for op in [0x63u8, 0x6B, 0x67] {
        compare_sse(&[0x66, 0x0F, op, 0xC1], r, &[]);
    }
    // paddsb/paddsw/paddusb/paddusw/psubsb/psubsw/psubusb/psubusw
    for op in [0xECu8, 0xED, 0xDC, 0xDD, 0xE8, 0xE9, 0xD8, 0xD9] {
        compare_sse(&[0x66, 0x0F, op, 0xC1], r, &[]);
    }
}

#[test]
fn sse_int_mul_minmax_avg_sad() {
    // pmullw/pmulhw/pmulhuw/pmaddwd/pmuludq
    for op in [0xD5u8, 0xE5, 0xE4, 0xF5, 0xF4] {
        compare_sse(&[0x66, 0x0F, op, 0xC1], regs_int(), &[]);
    }
    // pminub/pmaxub/pminsw/pmaxsw
    for op in [0xDAu8, 0xDE, 0xEA, 0xEE] {
        compare_sse(&[0x66, 0x0F, op, 0xC1], regs_int(), &[]);
    }
    // pavgb/pavgw
    compare_sse(&[0x66, 0x0F, 0xE0, 0xC1], regs_int(), &[]);
    compare_sse(&[0x66, 0x0F, 0xE3, 0xC1], regs_int(), &[]);
    // psadbw
    compare_sse(&[0x66, 0x0F, 0xF6, 0xC1], regs_int(), &[]);
}

#[test]
fn sse_int_shift() {
    // psrlw/psraw/psllw imm 4 e 20 (≥16 → zero / sign fill)
    for (modrm, imm) in [
        (0xD0u8, 4u8),
        (0xE0, 4),
        (0xF0, 4),
        (0xD0, 20),
        (0xE0, 20),
        (0xF0, 0),
    ] {
        compare_sse(&[0x66, 0x0F, 0x71, modrm, imm], regs_int(), &[]);
    }
    // psrld/psrad/pslld imm 4 e 40
    for (modrm, imm) in [(0xD0u8, 4u8), (0xE0, 4), (0xF0, 4), (0xD0, 40), (0xE0, 40)] {
        compare_sse(&[0x66, 0x0F, 0x72, modrm, imm], regs_int(), &[]);
    }
    // psrlq/psllq imm 8 e 70
    for (modrm, imm) in [(0xD0u8, 8u8), (0xF0, 8), (0xD0, 70), (0xF0, 70)] {
        compare_sse(&[0x66, 0x0F, 0x73, modrm, imm], regs_int(), &[]);
    }
    // psrldq/pslldq imm 4 e 20 (≥16 → zero)
    compare_sse(&[0x66, 0x0F, 0x73, 0xD8, 0x04], regs_int(), &[]);
    compare_sse(&[0x66, 0x0F, 0x73, 0xF8, 0x04], regs_int(), &[]);
    compare_sse(&[0x66, 0x0F, 0x73, 0xD8, 0x14], regs_int(), &[]);
    compare_sse(&[0x66, 0x0F, 0x73, 0xF8, 0x14], regs_int(), &[]);
    // pshift por registrador: contagem em xmm1 (low64)
    let mut r = regs_int();
    r.xmm[1] = [4, 0, 0, 0];
    for op in [0xD1u8, 0xE1, 0xF1, 0xD2, 0xE2, 0xF2, 0xD3, 0xF3] {
        compare_sse(&[0x66, 0x0F, op, 0xC1], r, &[]);
    }
    // contagem grande (200 e 0xFFFF_FFFF_FFFF_FFFF) — o JIT fixa em 127
    let mut r = regs_int();
    r.xmm[1] = [200, 0, 0, 0];
    compare_sse(&[0x66, 0x0F, 0xF1, 0xC1], r, &[]);
    let mut r = regs_int();
    r.xmm[1] = [0xFFFF_FFFF, 0xFFFF_FFFF, 0, 0];
    compare_sse(&[0x66, 0x0F, 0xF1, 0xC1], r, &[]);
}

// -- (d) MinMax/Sqrt/RsqrtRcp/CmpFp/Comis ----------------------------

#[test]
fn sse_minmax_edge() {
    // NaN → 2º operando; ±0 → 2º operando; -0 vs +0
    let mut r = regs_fp();
    r.xmm[0] = [0x7FC0_0000, 0x8000_0000, 0x0000_0000, 0x3F80_0000];
    r.xmm[1] = [0x4000_0000, 0x3F80_0000, 0x8000_0000, 0x7FC0_0000];
    compare_sse(&[0x0F, 0x5D, 0xC1], r, &[]); // minps
    compare_sse(&[0x0F, 0x5F, 0xC1], r, &[]); // maxps
    compare_sse(&[0x66, 0x0F, 0x5D, 0xC1], r, &[]); // minpd
    compare_sse(&[0x66, 0x0F, 0x5F, 0xC1], r, &[]); // maxpd
    compare_sse(&[0xF3, 0x0F, 0x5D, 0xC1], r, &[]); // minss (escalar)
    compare_sse(&[0xF3, 0x0F, 0x5F, 0xC1], r, &[]); // maxss
    compare_sse(&[0xF2, 0x0F, 0x5D, 0xC1], r, &[]); // minsd
    compare_sse(&[0xF2, 0x0F, 0x5F, 0xC1], r, &[]); // maxsd
                                                    // valores normais
    compare_sse(&[0x0F, 0x5D, 0xC1], regs_fp(), &[]);
    compare_sse(&[0x0F, 0x5F, 0xC1], regs_fp(), &[]);
}

#[test]
fn sse_sqrt_rsqrt_rcp_edge() {
    let mut r = regs_fp();
    r.xmm[0] = [0xC000_0000, 0x0000_0000, 0x7F80_0000, 0x7FC0_0000]; // -2, +0, +inf, NaN
    r.xmm[1] = [0x4000_0000, 0x8000_0000, 0x7F80_0000, 0x7FC0_0000];
    compare_sse(&[0x0F, 0x51, 0xC1], r, &[]); // sqrtps
    compare_sse(&[0x66, 0x0F, 0x51, 0xC1], r, &[]); // sqrtpd
    compare_sse(&[0xF3, 0x0F, 0x51, 0xC1], r, &[]); // sqrtss
    compare_sse(&[0xF2, 0x0F, 0x51, 0xC1], r, &[]); // sqrtsd
    compare_sse(&[0x0F, 0x52, 0xC1], r, &[]); // rsqrtps
    compare_sse(&[0xF3, 0x0F, 0x52, 0xC1], r, &[]); // rsqrtss
    compare_sse(&[0x0F, 0x53, 0xC1], r, &[]); // rcpps
    compare_sse(&[0xF3, 0x0F, 0x53, 0xC1], r, &[]); // rcpss
                                                    // valores normais
    compare_sse(&[0x0F, 0x51, 0xC1], regs_fp(), &[]);
    compare_sse(&[0x0F, 0x52, 0xC1], regs_fp(), &[]);
    compare_sse(&[0x0F, 0x53, 0xC1], regs_fp(), &[]);
}

#[test]
fn sse_cmpfp_all_predicates() {
    // EQ/LT/LE/UNORD/NEQ/NLT/NLE/ORD sobre valores com NaN
    let mut r = regs_fp();
    r.xmm[0] = [0x3F80_0000, 0x4000_0000, 0x7FC0_0000, 0x8000_0000];
    r.xmm[1] = [0x3F80_0000, 0x3F80_0000, 0x3F80_0000, 0x0000_0000];
    for imm in 0..8u8 {
        compare_sse(&[0x0F, 0xC2, 0xC1, imm], r, &[]); // cmpps
        compare_sse(&[0x66, 0x0F, 0xC2, 0xC1, imm], r, &[]); // cmppd
        compare_sse(&[0xF3, 0x0F, 0xC2, 0xC1, imm], r, &[]); // cmpss
        compare_sse(&[0xF2, 0x0F, 0xC2, 0xC1, imm], r, &[]); // cmpsd
    }
}

#[test]
fn sse_comis_flags() {
    // maior/menor/igual/não-ordenado — as flags são o resultado
    let cases: [([u32; 4], [u32; 4]); 4] = [
        ([0x4000_0000, 0, 0, 0], [0x3F80_0000, 0, 0, 0]), // 2.0 > 1.0
        ([0x3F80_0000, 0, 0, 0], [0x4000_0000, 0, 0, 0]), // 1.0 < 2.0
        ([0x3F80_0000, 0, 0, 0], [0x3F80_0000, 0, 0, 0]), // igual
        ([0x7FC0_0000, 0, 0, 0], [0x3F80_0000, 0, 0, 0]), // NaN
    ];
    for (a, b) in cases {
        for op in [0x2Eu8, 0x2F] {
            let mut r = regs_fp();
            r.xmm[0] = a;
            r.xmm[1] = b;
            compare_sse(&[0x0F, op, 0xC1], r, &[]); // comiss/ucomiss
            compare_sse(&[0x66, 0x0F, op, 0xC1], r, &[]); // comisd/ucomisd
        }
    }
    // -0.0 vs +0.0 → igual
    let mut r = regs_fp();
    r.xmm[0] = [0x8000_0000, 0, 0, 0];
    r.xmm[1] = [0x0000_0000, 0, 0, 0];
    compare_sse(&[0x0F, 0x2E, 0xC1], r, &[]);
}

// -- (e) conversões, Movmsk/Pextrw/Pinsrw ----------------------------

#[test]
fn sse_cvtsi2s_cvt2si() {
    // cvtsi2ss xmm0, eax / cvtsi2sd xmm0, eax
    let mut r = regs_fp();
    r.eax = 0xFFFF_FFFF; // -1
    compare_sse(&[0xF3, 0x0F, 0x2A, 0xC0], r, &[]);
    compare_sse(&[0xF2, 0x0F, 0x2A, 0xC0], r, &[]);
    // cvtsi2ss xmm0, [0x1100] (m32 = -5)
    let data = vec![(DATA_AT, vec![0xFB, 0xFF, 0xFF, 0xFF])];
    let dref = data_fp_ref(&data);
    compare_sse(
        &[0xF3, 0x0F, 0x2A, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_fp(),
        &dref,
    );
    // cvttss2si/cvtss2si/cvttsd2si/cvtsd2si com 1.5f, NaN, 2^31, -2^31
    let mut r = regs_fp();
    r.xmm[0] = [0x3FC0_0000, 0x7FC0_0000, 0x4F00_0000, 0xCF00_0000];
    for op in [0x2Cu8, 0x2D] {
        compare_sse(&[0xF3, 0x0F, op, 0xC0], r, &[]); // ss
        compare_sse(&[0xF2, 0x0F, op, 0xC0], r, &[]); // sd
    }
    // ±2^31 ESCALAR (só a lane 0 é convertida — os valores acima estavam
    // nas lanes 1..3 e nunca eram exercitados): +2^31 é inválido
    // (0x80000000); -2^31 é representável (0x80000000 também, mas válido).
    for (lane0, op) in [
        ([0x4F00_0000u32, 0, 0, 0], 0x2Cu8), // cvttss2si +2^31
        ([0x4F00_0000u32, 0, 0, 0], 0x2D),   // cvtss2si +2^31
        ([0xCF00_0000u32, 0, 0, 0], 0x2C),   // cvttss2si -2^31
        ([0xCF00_0000u32, 0, 0, 0], 0x2D),   // cvtss2si -2^31
    ] {
        let mut r = regs_fp();
        r.xmm[0] = lane0;
        compare_sse(&[0xF3, 0x0F, op, 0xC0], r, &[]);
    }
    // ±2^31 em double (D0 = ±2^31: f64 0x41E0000000000000 / 0xC1E0000000000000)
    for (d0, op) in [
        ([0u32, 0x41E0_0000, 0, 0], 0x2Cu8), // cvttsd2si +2^31
        ([0u32, 0x41E0_0000, 0, 0], 0x2D),   // cvtsd2si +2^31
        ([0u32, 0xC1E0_0000, 0, 0], 0x2C),   // cvttsd2si -2^31
        ([0u32, 0xC1E0_0000, 0, 0], 0x2D),   // cvtsd2si -2^31
    ] {
        let mut r = regs_fp();
        r.xmm[0] = d0;
        compare_sse(&[0xF2, 0x0F, op, 0xC0], r, &[]);
    }
    // arredondamento MXCSR: 2.5f com modo ties-even (0x1F80) e trunc (0x5F80)
    let mut r = regs_fp();
    r.xmm[0] = [0x4020_0000, 0, 0, 0]; // 2.5f
    r.mxcsr = 0x1F80;
    compare_sse(&[0xF3, 0x0F, 0x2D, 0xC0], r, &[]); // cvtss2si → 2
    let mut r = regs_fp();
    r.xmm[0] = [0x4020_0000, 0, 0, 0];
    r.mxcsr = 0x5F80; // bits 13-14 = 11 (trunc)
    compare_sse(&[0xF3, 0x0F, 0x2D, 0xC0], r, &[]); // cvtss2si → 2
    let mut r = regs_fp();
    r.xmm[0] = [0x4020_0000, 0, 0, 0];
    r.mxcsr = 0x3F80; // bits 13-14 = 01 (floor)
    compare_sse(&[0xF3, 0x0F, 0x2D, 0xC0], r, &[]); // cvtss2si → 2
    let mut r = regs_fp();
    r.xmm[0] = [0xC020_0000, 0, 0, 0]; // -2.5f
    r.mxcsr = 0x3F80; // floor → -3
    compare_sse(&[0xF3, 0x0F, 0x2D, 0xC0], r, &[]); // cvtss2si
}

#[test]
fn sse_cvtfp() {
    // cvtps2pd / cvtpd2ps / cvtss2sd / cvtsd2ss
    compare_sse(&[0x0F, 0x5A, 0xC1], regs_fp(), &[]);
    compare_sse(&[0x66, 0x0F, 0x5A, 0xC1], regs_fp(), &[]);
    compare_sse(&[0xF3, 0x0F, 0x5A, 0xC1], regs_fp(), &[]);
    compare_sse(&[0xF2, 0x0F, 0x5A, 0xC1], regs_fp(), &[]);
    // cvtdq2ps / cvtps2dq / cvttps2dq com overflow e NaN
    // (ModRM C1: fonte = xmm1 — os valores de borda vão em xmm[1].)
    let mut r = regs_int();
    r.xmm[1] = [0x7FFF_FFFF, 0x8000_0000, 0x0000_0005, 0xFFFF_FFFF];
    compare_sse(&[0x0F, 0x5B, 0xC1], r, &[]);
    let mut r = regs_fp();
    r.xmm[1] = [0x4F00_0000, 0x7FC0_0000, 0x3FC0_0000, 0xCF00_0000];
    compare_sse(&[0x66, 0x0F, 0x5B, 0xC1], r, &[]); // cvtps2dq
    compare_sse(&[0xF3, 0x0F, 0x5B, 0xC1], r, &[]); // cvttps2dq
                                                    // cvtpd2dq (F2, rounding MXCSR) / cvttpd2dq (66, trunca) / cvtdq2pd (F3)
    compare_sse(&[0xF2, 0x0F, 0xE6, 0xC1], r, &[]); // cvtpd2dq
    compare_sse(&[0x66, 0x0F, 0xE6, 0xC1], r, &[]); // cvttpd2dq
    compare_sse(&[0xF3, 0x0F, 0xE6, 0xC1], regs_int(), &[]); // cvtdq2pd
                                                             // Janela (-2^63, -2^31) do bug 4 da máscara CVT: D0 = -2^40 (f64
                                                             // 0xC270000000000000) deve dar 0x80000000 (inválido) nos dois;
                                                             // D1 = 1.0 é o controle normal. (ModRM C1: fonte = xmm1.)
    let mut r = regs_fp();
    r.xmm[1] = [0x0000_0000, 0xC270_0000, 0x0000_0000, 0x3FF0_0000];
    compare_sse(&[0xF2, 0x0F, 0xE6, 0xC1], r, &[]); // cvtpd2dq
    compare_sse(&[0x66, 0x0F, 0xE6, 0xC1], r, &[]); // cvttpd2dq
}

#[test]
fn sse_cvt_pi_p() {
    // cvtpi2ps xmm0, mm1 / cvtpi2pd xmm0, mm1
    let mut r = regs_fp();
    r.mm[1] = 0xFFFF_FFFF_0000_0005;
    compare_sse(&[0x0F, 0x2A, 0xC1], r, &[]);
    compare_sse(&[0x66, 0x0F, 0x2A, 0xC1], r, &[]);
    // cvtps2pi mm0, xmm1 / cvttps2pi mm0, xmm1
    let mut r = regs_fp();
    r.xmm[1] = [0x4F00_0000, 0x7FC0_0000, 0x3FC0_0000, 0xCF00_0000];
    compare_sse(&[0x0F, 0x2D, 0xC1], r, &[]); // cvtps2pi
    compare_sse(&[0x0F, 0x2C, 0xC1], r, &[]); // cvttps2pi
                                              // cvtpd2pi mm0, xmm1 / cvttpd2pi mm0, xmm1
    compare_sse(&[0x66, 0x0F, 0x2D, 0xC1], r, &[]); // cvtpd2pi
    compare_sse(&[0x66, 0x0F, 0x2C, 0xC1], r, &[]); // cvttpd2pi
}

#[test]
fn sse_movmsk_pextrw_pinsrw() {
    // movmskps/movmskpd/pmovmskb
    let mut r = regs_fp();
    r.xmm[0] = [0x8000_0000, 0x0000_0000, 0x8000_0000, 0x8000_0000];
    compare_sse(&[0x0F, 0x50, 0xC0], r, &[]); // movmskps eax, xmm0 → 0b1101
    compare_sse(&[0x66, 0x0F, 0x50, 0xC0], r, &[]); // movmskpd → bit1 de w1, w3
    let mut r = regs_int();
    r.xmm[0] = [0x8080_8080, 0x0101_0101, 0xFF00_FF00, 0x0000_0000];
    compare_sse(&[0x66, 0x0F, 0xD7, 0xC0], r, &[]); // pmovmskb
                                                    // pextrw eax, xmm0, 3
    compare_sse(&[0x66, 0x0F, 0xC5, 0xC0, 0x03], regs_int(), &[]);
    compare_sse(&[0x66, 0x0F, 0xC5, 0xC0, 0x00], regs_int(), &[]);
    // pinsrw xmm0, eax, 2 / pinsrw xmm0, [0x1100], 5
    let mut r = regs_int();
    r.eax = 0x0000_ABCD;
    compare_sse(&[0x66, 0x0F, 0xC4, 0xC0, 0x02], r, &[]);
    let data = vec![(DATA_AT, vec![0x34, 0x12, 0, 0, 0, 0, 0, 0])];
    let dref = data_fp_ref(&data);
    compare_sse(
        &[0x66, 0x0F, 0xC4, 0x05, 0x00, 0x11, 0x00, 0x00, 0x05],
        regs_int(),
        &dref,
    );
}

#[test]
fn sse_pinsrw_mmx_agora_traduzido() {
    // `pinsrw mm0, eax, 2` (0F C4 sem 66): forma MMX — antes da frente
    // `Mmx` o JIT recusava (o gate não testava `mmx` e o `emit_sse`
    // escreveria no xmm0 sem tocar o mm0 — bug M1 da revisão). Agora
    // traduz: escreve a word no mm0, xmm intacto.
    let code = [0x0F, 0xC4, 0xC0, 0x02];
    let (insn, n) = decode(&code, &Registers::default()).unwrap();
    assert_eq!(n, 4, "pinsrw MMX não decodificou em 4 bytes");
    assert!(
        matches!(insn, Insn::Sse(Sse::Pinsrw { mmx: true, .. })),
        "pinsrw sem 66 decodificou como {insn:?}, esperado Pinsrw mmx=true"
    );
    // Semântica correta (interpretador): escreve a word no mm0, xmm intacto.
    // mm0 = 0x1111222233334444, imm 2 → word 2 (bits 32..48, 0x2222) = 0xABCD.
    let mut r = regs_int();
    r.eax = 0x0000_ABCD;
    r.mm[0] = 0x1111_2222_3333_4444;
    let xmm0 = r.xmm[0];
    let (ir, _) = run_interp(&code, &[], 1, r);
    assert_eq!(
        ir.mm[0], 0x1111_ABCD_3333_4444,
        "pinsrw MMX não escreveu a word 2 do mm0"
    );
    assert_eq!(ir.xmm[0], xmm0, "pinsrw MMX tocou o xmm0");
    // JIT traduz e (com MDG_JIT_EXEC=1) executa igual.
    compare_sse(&code, r, &[]);
}

/// Regressão (Antz 0x4c20cb): o pré-scan parava no primeiro terminador
/// — inclusive num `jcc` — então um bloco `jcc; SSE...` era traduzido
/// com `has_sse=false` e SEM o prólogo de sync-in lazy de XMM/MM: os
/// slots XMM começavam zerados e o sync-out apagava os regs XMM vivos
/// na entrada (aqui xmm1/xmm5 lidos por `movaps` e xmm7 intocado). O
/// tradutor continua após o `jcc` pelo caminho reto, então o pré-scan
/// também deve continuar.
#[test]
fn prescan_atravessa_jcc_e_sincroniza_xmm_vivo() {
    // 0x1000 cmp eax, 0x1100 ; eax=0x2000 -> jle não tomado
    // 0x1005 jle +11
    // 0x1007 movaps xmm0, xmm1
    // 0x100A movaps xmm4, xmm5
    // 0x100D jmp +0            -> 0x1012
    let code: &[u8] = &[
        0x3D, 0x00, 0x11, 0x00, 0x00, 0x7E, 0x0B, 0x0F, 0x28, 0xC1, 0x0F, 0x28, 0xE5, 0xE9, 0x00,
        0x00, 0x00, 0x00,
    ];
    let r = Registers {
        eax: 0x2000,
        xmm: [
            [0; 4],
            [0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444],
            [0; 4],
            [0; 4],
            [0; 4],
            [0x5555_5555, 0x6666_6666, 0x7777_7777, 0x8888_8888],
            [0; 4],
            [0x7777_0007, 0x7777_1007, 0x7777_2007, 0x7777_3007],
        ],
        ..Registers::default()
    };
    // Tradução: o bloco cobre tudo e sabe que tem SSE (sem exec também
    // vale — é o que liga o prólogo de sync-in).
    let blk = emu_cpu_jit::block::translate(code, CODE_AT, &r, false).unwrap();
    assert!(blk.has_sse, "bloco com SSE apos jcc nao marcado has_sse");
    assert_eq!(blk.x86_len as usize, code.len());
    let (ir, _) = run_interp(code, &[], 5, r);
    assert_eq!(ir.eip, 0x1012);
    assert_eq!(ir.xmm[0], r.xmm[1], "interp: movaps xmm0,xmm1");
    assert_eq!(ir.xmm[4], r.xmm[5], "interp: movaps xmm4,xmm5");
    if !exec_enabled() {
        return;
    }
    let (jr, _) = run_jit(code, &[], 0x1012, r);
    assert_eq!(
        jr.xmm, ir.xmm,
        "JIT zerou XMM vivo na entrada (prescan/jcc)"
    );
    assert_eq!(jr.eax, ir.eax);
}

// -- MMX (frente Mmx: blitter do Bink do Bob Esponja) -----------------
//
// O loop do blitter (`binkw32.dll`, 0x100f3d31–0x100f3e0e) roda ~60
// instruções MMX por iteração, 60.000 iterações por frame (1,92 MB) —
// antes desta frente, cada uma terminava o bloco JIT e caía no
// interpretador. Cada teste abaixo é 1 instrução (`compare_sse`): a
// tradução é validada sempre; a execução, só com `MDG_JIT_EXEC=1`.

/// MM com padrões adversos: bytes 0x00/0x01/0x7F/0x80/0xFF, words no
/// limite de saturação (0x7FFF/0x8000), dwords com sinal.
fn regs_mm() -> Registers {
    let mut r = Registers::default();
    r.mm[0] = 0x7FFF_8000_0001_FFFF;
    r.mm[1] = 0x0001_7FFF_FFFF_8000;
    r.mm[2] = 0xFF00_8001_7F00_00FF;
    r.mm[3] = 0x0102_0304_0506_0708;
    r.mm[4] = 0x8000_8000_8000_8000;
    r.mm[5] = 0x7FFF_7FFF_7FFF_7FFF;
    r.mm[6] = 0x0000_0000_0000_0000;
    r.mm[7] = 0xFFFF_FFFF_FFFF_FFFF;
    r
}

/// 8 bytes de dados em `0x1100` (qword p/ operandos-memória MMX).
fn data_mm() -> Vec<(u32, Vec<u8>)> {
    vec![(
        DATA_AT,
        vec![0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88],
    )]
}

fn data_mm_ref(data: &[(u32, Vec<u8>)]) -> Vec<(u32, &[u8])> {
    data.iter().map(|(a, b)| (*a, b.as_slice())).collect()
}

#[test]
fn mmx_decode_loop_ops() {
    // As 8 ops do loop do blitter decodificam p/ as variantes MMX.
    assert_decodes_as(&[0x0F, 0x6E, 0x22], "MmxMovd");
    assert_decodes_as(&[0x0F, 0xEF, 0xC0], "Pxor");
    assert_decodes_as(&[0x0F, 0x60, 0xE0], "Punpck");
    assert_decodes_as(&[0x0F, 0xD9, 0x25, 0x48, 0xE0, 0x04, 0x30], "Psat");
    assert_decodes_as(&[0x0F, 0x71, 0xF4, 0x02], "Pshift");
    assert_decodes_as(&[0x0F, 0xE5, 0x25, 0x50, 0xE0, 0x04, 0x30], "Pmul");
    assert_decodes_as(&[0x0F, 0xFD, 0xD5], "Padd");
    assert_decodes_as(&[0x0F, 0xED, 0xCF], "Psat");
    assert_decodes_as(&[0x0F, 0x72, 0xF2, 0x08], "Pshift");
    assert_decodes_as(&[0x0F, 0xEB, 0xCA], "Por");
    assert_decodes_as(&[0x0F, 0x6F, 0x05, 0x00, 0x11, 0x00, 0x00], "Movq");
    assert_decodes_as(&[0x0F, 0x7F, 0x0F], "MovqStore");
}

#[test]
fn mmx_movd() {
    let data = data_mm();
    let dref = data_mm_ref(&data);
    // movd mm0, [0x1100] (low = 0x44332211, altos zerados)
    compare_sse(
        &[0x0F, 0x6E, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_mm(),
        &dref,
    );
    // movd mm1, eax
    let mut r = regs_mm();
    r.eax = 0x1234_5678;
    compare_sse(&[0x0F, 0x6E, 0xC8], r, &[]);
    // movd [0x1108], mm0 (só os 32 bits baixos)
    compare_sse(
        &[0x0F, 0x7E, 0x05, 0x08, 0x11, 0x00, 0x00],
        regs_mm(),
        &dref,
    );
    // movd ecx, mm1
    compare_sse(&[0x0F, 0x7E, 0xCB], regs_mm(), &[]);
}

#[test]
fn mmx_logicas() {
    let data = data_mm();
    let dref = data_mm_ref(&data);
    // pxor mm0, mm1
    compare_sse(&[0x0F, 0xEF, 0xC1], regs_mm(), &[]);
    // pand mm2, mm3
    compare_sse(&[0x0F, 0xDB, 0xD3], regs_mm(), &[]);
    // por mm4, mm5
    compare_sse(&[0x0F, 0xEB, 0xE5], regs_mm(), &[]);
    // pandn mm6, mm7
    compare_sse(&[0x0F, 0xDF, 0xF7], regs_mm(), &[]);
    // pxor mm0, [0x1100]
    compare_sse(
        &[0x0F, 0xEF, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_mm(),
        &dref,
    );
    // pand mm2, [0x1100]
    compare_sse(
        &[0x0F, 0xDB, 0x15, 0x00, 0x11, 0x00, 0x00],
        regs_mm(),
        &dref,
    );
}

#[test]
fn mmx_padd_psub() {
    let data = data_mm();
    let dref = data_mm_ref(&data);
    // paddb/paddw/paddd/paddq mm0, mm1 (wrap)
    compare_sse(&[0x0F, 0xFC, 0xC1], regs_mm(), &[]);
    compare_sse(&[0x0F, 0xFD, 0xC1], regs_mm(), &[]);
    compare_sse(&[0x0F, 0xFE, 0xC1], regs_mm(), &[]);
    compare_sse(&[0x0F, 0xD4, 0xC1], regs_mm(), &[]);
    // psubb/psubw/psubd mm2, mm3 (wrap)
    compare_sse(&[0x0F, 0xF8, 0xD3], regs_mm(), &[]);
    compare_sse(&[0x0F, 0xF9, 0xD3], regs_mm(), &[]);
    compare_sse(&[0x0F, 0xFA, 0xD3], regs_mm(), &[]);
    // paddw mm0, [0x1100]
    compare_sse(
        &[0x0F, 0xFD, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_mm(),
        &dref,
    );
}

#[test]
fn mmx_psat() {
    let data = data_mm();
    let dref = data_mm_ref(&data);
    // paddsw mm0, mm1 (0x7FFF satura; 0x8000+0x8000 = 0x8000)
    compare_sse(&[0x0F, 0xED, 0xC1], regs_mm(), &[]);
    // psubusw mm2, mm3 (0 - 1 = 0)
    compare_sse(&[0x0F, 0xD9, 0xD3], regs_mm(), &[]);
    // paddsb mm4, mm5
    compare_sse(&[0x0F, 0xEC, 0xE5], regs_mm(), &[]);
    // psubusb mm6, mm7
    compare_sse(&[0x0F, 0xD8, 0xF7], regs_mm(), &[]);
    // paddusw mm0, [0x1100]
    compare_sse(
        &[0x0F, 0xDD, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_mm(),
        &dref,
    );
}

#[test]
fn mmx_punpck() {
    let data = data_mm();
    let dref = data_mm_ref(&data);
    // punpcklbw/lwd/ldq
    compare_sse(&[0x0F, 0x60, 0xC1], regs_mm(), &[]);
    compare_sse(&[0x0F, 0x61, 0xD3], regs_mm(), &[]);
    compare_sse(&[0x0F, 0x62, 0xE5], regs_mm(), &[]);
    // punpckhbw/hwd/hdq (metades altas — o caso que o ZIP2 erra)
    compare_sse(&[0x0F, 0x68, 0xC1], regs_mm(), &[]);
    compare_sse(&[0x0F, 0x69, 0xD3], regs_mm(), &[]);
    compare_sse(&[0x0F, 0x6A, 0xE5], regs_mm(), &[]);
    // punpcklbw mm0, [0x1100]
    compare_sse(
        &[0x0F, 0x60, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_mm(),
        &dref,
    );
    // punpckhwd mm2, [0x1100]
    compare_sse(
        &[0x0F, 0x69, 0x15, 0x00, 0x11, 0x00, 0x00],
        regs_mm(),
        &dref,
    );
}

#[test]
fn mmx_pmul() {
    let data = data_mm();
    let dref = data_mm_ref(&data);
    // pmullw mm0, mm1
    compare_sse(&[0x0F, 0xD5, 0xC1], regs_mm(), &[]);
    // pmulhw mm2, mm3 (com sinal; -32768 * -32768 = 0x4000)
    compare_sse(&[0x0F, 0xE5, 0xD3], regs_mm(), &[]);
    // pmulhuw mm4, mm5 (sem sinal)
    compare_sse(&[0x0F, 0xE4, 0xE5], regs_mm(), &[]);
    // pmaddwd mm6, mm7
    compare_sse(&[0x0F, 0xF5, 0xF7], regs_mm(), &[]);
    // pmuludq mm0, mm1
    compare_sse(&[0x0F, 0xF4, 0xC1], regs_mm(), &[]);
    // pmulhw mm2, [0x1100]
    compare_sse(
        &[0x0F, 0xE5, 0x15, 0x00, 0x11, 0x00, 0x00],
        regs_mm(),
        &dref,
    );
}

#[test]
fn mmx_pshift() {
    // psllw mm0, 2
    compare_sse(&[0x0F, 0x71, 0xF0, 0x02], regs_mm(), &[]);
    // pslld mm1, 8
    compare_sse(&[0x0F, 0x72, 0xF1, 0x08], regs_mm(), &[]);
    // pslld mm2, 16
    compare_sse(&[0x0F, 0x72, 0xF2, 0x10], regs_mm(), &[]);
    // psrlw mm3, 4
    compare_sse(&[0x0F, 0x71, 0xD3, 0x04], regs_mm(), &[]);
    // psraw mm4, 7 (aritmético — preenche com o sinal)
    compare_sse(&[0x0F, 0x71, 0xE4, 0x07], regs_mm(), &[]);
    // psrlq mm5, 20
    compare_sse(&[0x0F, 0x73, 0xD5, 0x14], regs_mm(), &[]);
    // psllq mm6, 0 (no-op)
    compare_sse(&[0x0F, 0x73, 0xF6, 0x00], regs_mm(), &[]);
    // psllw mm7, 16 (count >= bits -> 0)
    compare_sse(&[0x0F, 0x71, 0xF7, 0x10], regs_mm(), &[]);
    // psraw mm4, 16 (count >= bits -> tudo 0 ou tudo 1)
    compare_sse(&[0x0F, 0x71, 0xE4, 0x10], regs_mm(), &[]);
}

#[test]
fn mmx_pshiftreg_pavg() {
    let data = data_mm();
    let dref = data_mm_ref(&data);
    // psllw mm0, mm1 (count = low64 de mm1)
    compare_sse(&[0x0F, 0xF1, 0xC1], regs_mm(), &[]);
    // psrlw mm2, mm3
    compare_sse(&[0x0F, 0xD1, 0xD3], regs_mm(), &[]);
    // pslld mm4, mm5
    compare_sse(&[0x0F, 0xF2, 0xE5], regs_mm(), &[]);
    // psraw mm6, mm7
    compare_sse(&[0x0F, 0xE1, 0xF7], regs_mm(), &[]);
    // psllw mm0, [0x1100] (count da memória)
    compare_sse(
        &[0x0F, 0xF1, 0x05, 0x00, 0x11, 0x00, 0x00],
        regs_mm(),
        &dref,
    );
    // pavgb mm0, mm1
    compare_sse(&[0x0F, 0xE0, 0xC1], regs_mm(), &[]);
    // pavgw mm2, mm3
    compare_sse(&[0x0F, 0xE3, 0xD3], regs_mm(), &[]);
}

#[test]
fn mmx_pack_pminmax_psadbw() {
    // packsswb mm0, mm1
    compare_sse(&[0x0F, 0x63, 0xC1], regs_mm(), &[]);
    // packssdw mm2, mm3
    compare_sse(&[0x0F, 0x6B, 0xD3], regs_mm(), &[]);
    // packuswb mm4, mm5
    compare_sse(&[0x0F, 0x67, 0xE5], regs_mm(), &[]);
    // pminub/pmaxub mm0/mm2, mm1/mm3
    compare_sse(&[0x0F, 0xDA, 0xC1], regs_mm(), &[]);
    compare_sse(&[0x0F, 0xDE, 0xD3], regs_mm(), &[]);
    // pminsw/pmaxsw mm4/mm6, mm5/mm7
    compare_sse(&[0x0F, 0xEA, 0xE5], regs_mm(), &[]);
    compare_sse(&[0x0F, 0xEE, 0xF7], regs_mm(), &[]);
    // psadbw mm0, mm1
    compare_sse(&[0x0F, 0xF6, 0xC1], regs_mm(), &[]);
}

#[test]
fn mmx_pcmpeq_pcmpgt() {
    // pcmpeqb/w/d
    compare_sse(&[0x0F, 0x74, 0xC1], regs_mm(), &[]);
    compare_sse(&[0x0F, 0x75, 0xD3], regs_mm(), &[]);
    compare_sse(&[0x0F, 0x76, 0xE5], regs_mm(), &[]);
    // pcmpgtb/w/d
    compare_sse(&[0x0F, 0x64, 0xF7], regs_mm(), &[]);
    compare_sse(&[0x0F, 0x65, 0xC1], regs_mm(), &[]);
    compare_sse(&[0x0F, 0x66, 0xD3], regs_mm(), &[]);
}

#[test]
fn mmx_movmsk_pextrw_pinsrw_pshufw() {
    let data = data_mm();
    let dref = data_mm_ref(&data);
    // pmovmskb eax, mm1
    compare_sse(&[0x0F, 0xD7, 0xC1], regs_mm(), &[]);
    // pextrw ecx, mm2, 3
    compare_sse(&[0x0F, 0xC5, 0xCA, 0x03], regs_mm(), &[]);
    // pinsrw mm3, eax, 2
    let mut r = regs_mm();
    r.eax = 0x0000_ABCD;
    compare_sse(&[0x0F, 0xC4, 0xD8, 0x02], r, &[]);
    // pinsrw mm4, [0x1100], 1
    compare_sse(
        &[0x0F, 0xC4, 0x25, 0x00, 0x11, 0x00, 0x00, 0x01],
        regs_mm(),
        &dref,
    );
    // pshufw mm5, mm6, 0x1B
    compare_sse(&[0x0F, 0x70, 0xEE, 0x1B], regs_mm(), &[]);
    // pshufw mm7, [0x1100], 0x39
    compare_sse(
        &[0x0F, 0x70, 0x3D, 0x00, 0x11, 0x00, 0x00, 0x39],
        regs_mm(),
        &dref,
    );
}
