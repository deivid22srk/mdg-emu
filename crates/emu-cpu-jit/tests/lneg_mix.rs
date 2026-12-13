//! Baldes estáticos do diagnóstico LNEG/LPOS_NO (perf4).
//!
//! Cada bloco é um `mov` de memória + `ret`; `code_len` inclui prólogo e
//! epílogo (idênticos entre as formas). O diagnóstico só CONTA (nenhum
//! código é emitido a mais sem `EMU_MEMCNT`): o `code_len` do LNEG tem
//! de ficar igual ao da base (70 — ver `ldr_imm.rs`).
//!
//! Baldes `mem_mix` (ver `Asm::mem_mix`): [28]=LNEG_FOLD,
//! [29]=LNEG_FAR, [30]=LPOS_FOLD, [31]=LPOS_FAR, [32]=SLNEG_FOLD,
//! [33]=SLNEG_FAR, [34]=SLPOS_FOLD, [35]=SLPOS_FAR,
//! [36]=ZX_LNEG_FOLD, [37]=ZX_LNEG_FAR, [38]=ZX_LPOS_FOLD,
//! [39]=ZX_LPOS_FAR. `FOLD` = disp em [-0xFFFFFF, -257] (negativo) ou
//! (255, 0xFFFFFF] (positivo); `FAR` = além de ±0xFFFFFF. P/ loads, o
//! `LPOS` exclui a forma `LDR` (já rápida); p/ stores e movzx/movsx não
//! há forma `LDR`, então todo disp > 255 conta.

use emu_api::cpu::Registers;
use emu_cpu_jit::block::translate;

fn blk(code: &[u8]) -> emu_cpu_jit::block::Block {
    let regs = Registers::default();
    translate(code, 0x1000, &regs, false).unwrap()
}

/// Os 12 baldes novos têm de ser 0 neste bloco.
fn assert_no_lneg_buckets(b: &emu_cpu_jit::block::Block) {
    for i in 28..=39 {
        assert_eq!(b.mem_mix[i], 0, "balde {i} deve ser 0");
    }
}

#[test]
fn tradutor_lneg_mix_loads() {
    // LNEG FOLD: mov eax,[ebp-0x101]; ret (disp -257).
    let lneg = blk(&[0x8B, 0x85, 0xFF, 0xFE, 0xFF, 0xFF, 0xC3]);
    eprintln!("[lneg-mix] LNEG code_len={}", lneg.code.len());
    assert_eq!(lneg.mem_mix[14], 1, "LNEG");
    assert_eq!(lneg.mem_mix[28], 1, "LNEG_FOLD");
    assert_eq!(lneg.code.len(), 70, "diag não muda o codegen");

    // LNEG FOLD no limite: mov eax,[ebp-0xFFFFFF]; ret.
    let edge = blk(&[0x8B, 0x85, 0x01, 0x00, 0x00, 0xFF, 0xC3]);
    assert_eq!(edge.mem_mix[28], 1, "LNEG_FOLD no limite -0xFFFFFF");

    // LNEG FAR: mov eax,[ebp-0x1000001]; ret (disp -0x1000001).
    let far = blk(&[0x8B, 0x85, 0xFF, 0xFF, 0xFF, 0xFE, 0xC3]);
    assert_eq!(far.mem_mix[14], 1, "LNEG (far também é LNEG)");
    assert_eq!(far.mem_mix[29], 1, "LNEG_FAR");
    assert_eq!(far.mem_mix[28], 0, "nada de FOLD no far");

    // LPOS FOLD desalinhado: mov eax,[ebp+0x101]; ret.
    let unal = blk(&[0x8B, 0x85, 0x01, 0x01, 0x00, 0x00, 0xC3]);
    assert_eq!(unal.mem_mix[13], 1, "LPOS_NO");
    assert_eq!(unal.mem_mix[30], 1, "LPOS_FOLD");

    // LPOS FOLD acima do LDR: mov eax,[ebp+0x4000]; ret.
    let over = blk(&[0x8B, 0x85, 0x00, 0x40, 0x00, 0x00, 0xC3]);
    assert_eq!(over.mem_mix[30], 1, "LPOS_FOLD");

    // LPOS FOLD no limite: mov eax,[ebp+0xFFFFFF]; ret.
    let edgep = blk(&[0x8B, 0x85, 0xFF, 0xFF, 0xFF, 0x00, 0xC3]);
    assert_eq!(edgep.mem_mix[30], 1, "LPOS_FOLD no limite 0xFFFFFF");

    // LPOS FAR: mov eax,[ebp+0x1000000]; ret.
    let farp = blk(&[0x8B, 0x85, 0x00, 0x00, 0x00, 0x01, 0xC3]);
    assert_eq!(farp.mem_mix[13], 1, "LPOS_NO (far também é LPOS_NO)");
    assert_eq!(farp.mem_mix[31], 1, "LPOS_FAR");
    assert_eq!(farp.mem_mix[30], 0, "nada de FOLD no far");

    // Controle LDR: mov eax,[ebp+0x100]; ret — forma rápida, fora do fold.
    let ldr = blk(&[0x8B, 0x85, 0x00, 0x01, 0x00, 0x00, 0xC3]);
    assert_eq!(ldr.mem_mix[10], 1, "LDR4");
    assert_no_lneg_buckets(&ldr);

    // Controle LDUR: mov eax,[ebp-0x100]; ret.
    let ldur = blk(&[0x8B, 0x85, 0x00, 0xFF, 0xFF, 0xFF, 0xC3]);
    assert_eq!(ldur.mem_mix[0], 1, "L4ok");
    assert_no_lneg_buckets(&ldur);

    // Controle absoluto: mov eax,[0x12345678]; ret (sem base).
    let labs = blk(&[0x8B, 0x05, 0x78, 0x56, 0x34, 0x12, 0xC3]);
    assert_eq!(labs.mem_mix[15], 1, "LABS");
    assert_no_lneg_buckets(&labs);

    // Controle índice: mov eax,[ebp+eax*4+0x100]; ret.
    let lidx = blk(&[0x8B, 0x84, 0x85, 0x00, 0x01, 0x00, 0x00, 0xC3]);
    assert_eq!(lidx.mem_mix[8], 1, "Lidx");
    assert_no_lneg_buckets(&lidx);
}

#[test]
fn tradutor_lneg_mix_stores() {
    // SLNEG FOLD: mov [ebp-0x101],eax; ret.
    let sneg = blk(&[0x89, 0x85, 0xFF, 0xFE, 0xFF, 0xFF, 0xC3]);
    assert_eq!(sneg.mem_mix[5], 1, "S4no");
    assert_eq!(sneg.mem_mix[32], 1, "SLNEG_FOLD");

    // SLNEG FAR: mov [ebp-0x1000001],eax; ret.
    let sfar = blk(&[0x89, 0x85, 0xFF, 0xFF, 0xFF, 0xFE, 0xC3]);
    assert_eq!(sfar.mem_mix[33], 1, "SLNEG_FAR");
    assert_eq!(sfar.mem_mix[32], 0, "nada de FOLD no far");

    // SLPOS FOLD desalinhado: mov [ebp+0x101],eax; ret.
    let spos = blk(&[0x89, 0x85, 0x01, 0x01, 0x00, 0x00, 0xC3]);
    assert_eq!(spos.mem_mix[34], 1, "SLPOS_FOLD");

    // Store no alcance do LDR p/ loads TAMBÉM conta (stores não têm
    // forma `LDR`): mov [ebp+0x100],eax; ret.
    let sldr = blk(&[0x89, 0x85, 0x00, 0x01, 0x00, 0x00, 0xC3]);
    assert_eq!(sldr.mem_mix[34], 1, "SLPOS_FOLD (store sem forma LDR)");

    // SLPOS FAR: mov [ebp+0x1000000],eax; ret.
    let sfarp = blk(&[0x89, 0x85, 0x00, 0x00, 0x00, 0x01, 0xC3]);
    assert_eq!(sfarp.mem_mix[35], 1, "SLPOS_FAR");

    // Controle LDUR: mov [ebp-0x100],eax; ret.
    let sldur = blk(&[0x89, 0x85, 0x00, 0xFF, 0xFF, 0xFF, 0xC3]);
    assert_eq!(sldur.mem_mix[4], 1, "S4ok");
    assert_no_lneg_buckets(&sldur);
}

#[test]
fn tradutor_lneg_mix_movzx() {
    // ZX LNEG FOLD: movzx eax,byte [ebp-0x101]; ret.
    let zneg = blk(&[0x0F, 0xB6, 0x85, 0xFF, 0xFE, 0xFF, 0xFF, 0xC3]);
    assert_eq!(zneg.mem_mix[36], 1, "ZX_LNEG_FOLD");

    // ZX LPOS FOLD: movzx eax,byte [ebp+0x1000]; ret.
    let zpos = blk(&[0x0F, 0xB6, 0x85, 0x00, 0x10, 0x00, 0x00, 0xC3]);
    assert_eq!(zpos.mem_mix[38], 1, "ZX_LPOS_FOLD");

    // ZX LPOS FAR: movzx eax,byte [ebp+0x1000000]; ret.
    let zfar = blk(&[0x0F, 0xB6, 0x85, 0x00, 0x00, 0x00, 0x01, 0xC3]);
    assert_eq!(zfar.mem_mix[39], 1, "ZX_LPOS_FAR");

    // ZX LNEG FAR: movzx eax,byte [ebp-0x1000001]; ret.
    let znfar = blk(&[0x0F, 0xB6, 0x85, 0xFF, 0xFF, 0xFF, 0xFE, 0xC3]);
    assert_eq!(znfar.mem_mix[37], 1, "ZX_LNEG_FAR");

    // movsx também conta: movsx eax,byte [ebp-0x101]; ret.
    let sx = blk(&[0x0F, 0xBE, 0x85, 0xFF, 0xFE, 0xFF, 0xFF, 0xC3]);
    assert_eq!(sx.mem_mix[36], 1, "ZX_LNEG_FOLD (movsx)");

    // Controle LDUR: movzx eax,byte [ebp-0x10]; ret.
    let zldur = blk(&[0x0F, 0xB6, 0x85, 0xF0, 0xFF, 0xFF, 0xFF, 0xC3]);
    assert_no_lneg_buckets(&zldur);
}
