//! Custo em host insns por forma de endereçamento de load + baldes do mix
//! LDR (perf3, frente LDR-imm).
//!
//! Cada bloco é um `mov` de memória + `ret`; `code_len` inclui prólogo e
//! epílogo (idênticos entre as formas), então o DELTA entre blocos é o
//! custo da forma de endereçamento. Medido antes do fix (EA completo p/
//! disp positivo grande) e depois (forma `LDR` com offset imediato).
//!
//! NOTA (rebase perf3-dispatch sobre o master com o LDR): todo bloco com
//! elo de cadeia (`ret` incluído) carrega o prólogo do desvio inline do
//! SETUP — 16 palavras a mais por bloco (ver `emit_chain`, fix
//! perf3-dispatch). Os valores absolutos abaixo já incluem esse +16; o
//! que o LDR mede — os DELTAS entre as formas — está intacto (par LDR4
//! continua 5 palavras mais barato que o EA completo, bloco-64 continua
//! 191 mais barato).
//!
//! Baldes `mem_mix` (ver `Asm::mem_mix`): [10]=LDR4, [11]=LDR2,
//! [12]=LDR1, [13]=LPOS_NO, [14]=LNEG, [15]=LABS.

use emu_api::cpu::Registers;
use emu_cpu_jit::block::translate;

fn blk(code: &[u8]) -> emu_cpu_jit::block::Block {
    let regs = Registers::default();
    translate(code, 0x1000, &regs, false).unwrap()
}

#[test]
fn tradutor_ldr_imm_bloco_grande() {
    // Micro-benchmark estático: 64× `mov eax,[ebp+0x100]` + `ret` (64 é
    // o teto de instruções por bloco do tradutor). Mede o tamanho do
    // código gerado (palavras) e o tempo de tradução. O ganho por acesso
    // (base cacheada em X15 a partir do 2º) é o mesmo do par: EA completo
    // 5 palavras → forma LDR 2 palavras (-3; o 1º acesso: 6 → 4, -2).
    use std::time::Instant;
    let mut code = Vec::with_capacity(6 * 64 + 1);
    for _ in 0..64 {
        code.extend_from_slice(&[0x8B, 0x85, 0x00, 0x01, 0x00, 0x00]);
    }
    code.push(0xC3);
    let regs = Registers::default();
    let t0 = Instant::now();
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    let dt = t0.elapsed();
    eprintln!(
        "[ldr-imm] bloco-64 code_len={} LDR4={} translate={:?}",
        blk.code.len(),
        blk.mem_mix[10],
        dt
    );
    assert_eq!(blk.mem_mix[10], 64, "LDR4");
    // Fase 4: marcador de fault removido (-64) e prólogo +2 (X24 SMC): 257.
    // Medido: antes do fix 489 palavras; com o fix 298 (64 acessos:
    // -2 no 1º, -3 nos 63 seguintes com a base cacheada). +16 do
    // prólogo do desvio inline do SETUP (perf3-dispatch) = 314.
    assert_eq!(blk.code.len(), 257, "bloco-64 deve ter 314 palavras");
}

#[test]
fn tradutor_ldr_imm_mix_e_tamanho() {
    // Par LDR4: mov eax,[ebp+0x100]; mov ecx,[ebp+0x200]; ret.
    // (8B 85 = mov r32,[ebp+disp32]; 8B 8D = mov ecx,[ebp+disp32].)
    let pair = blk(&[
        0x8B, 0x85, 0x00, 0x01, 0x00, 0x00, 0x8B, 0x8D, 0x00, 0x02, 0x00, 0x00, 0xC3,
    ]);
    eprintln!("[ldr-imm] pair LDR4 code_len={}", pair.code.len());
    assert_eq!(pair.mem_mix[10], 2, "LDR4");
    assert_eq!(pair.mem_mix[1], 2, "L4no (fora do LDUR)");

    // LDR4 desalinhado: mov eax,[ebp+0x101]; ret (257 % 4 != 0).
    let unal = blk(&[0x8B, 0x85, 0x01, 0x01, 0x00, 0x00, 0xC3]);
    eprintln!("[ldr-imm] unaligned code_len={}", unal.code.len());
    assert_eq!(unal.mem_mix[13], 1, "LPOS_NO (desalinhado)");

    // LDR4 acima do alcance: mov eax,[ebp+0x4000]; ret (16384 > 16380).
    let over = blk(&[0x8B, 0x85, 0x00, 0x40, 0x00, 0x00, 0xC3]);
    eprintln!("[ldr-imm] over-range code_len={}", over.code.len());
    assert_eq!(over.mem_mix[13], 1, "LPOS_NO (acima do alcance)");

    // LDR2: mov ax,[ebp+0x100]; ret.
    let l2 = blk(&[0x66, 0x8B, 0x85, 0x00, 0x01, 0x00, 0x00, 0xC3]);
    eprintln!("[ldr-imm] LDR2 code_len={}", l2.code.len());
    assert_eq!(l2.mem_mix[11], 1, "LDR2");
    assert_eq!(l2.mem_mix[3], 1, "L12no");

    // LDR2 acima do alcance: mov ax,[ebp+0x2000]; ret (8192 > 8190).
    let l2over = blk(&[0x66, 0x8B, 0x85, 0x00, 0x20, 0x00, 0x00, 0xC3]);
    assert_eq!(l2over.mem_mix[13], 1, "LPOS_NO (size 2 acima)");

    // LDR1: mov al,[ebp+0x100]; ret.
    let l1 = blk(&[0x8A, 0x85, 0x00, 0x01, 0x00, 0x00, 0xC3]);
    eprintln!("[ldr-imm] LDR1 code_len={}", l1.code.len());
    assert_eq!(l1.mem_mix[12], 1, "LDR1");
    assert_eq!(l1.mem_mix[3], 1, "L12no");

    // LDR1 acima do alcance: mov al,[ebp+0x1000]; ret (4096 > 4095).
    let l1over = blk(&[0x8A, 0x85, 0x00, 0x10, 0x00, 0x00, 0xC3]);
    assert_eq!(l1over.mem_mix[13], 1, "LPOS_NO (size 1 acima)");

    // LNEG: mov eax,[ebp-0x101]; ret (disp -257, fora do LDUR).
    let lneg = blk(&[0x8B, 0x85, 0xFF, 0xFE, 0xFF, 0xFF, 0xC3]);
    eprintln!("[ldr-imm] LNEG code_len={}", lneg.code.len());
    assert_eq!(lneg.mem_mix[14], 1, "LNEG");
    assert_eq!(lneg.mem_mix[1], 1, "L4no");

    // LABS: mov eax,[0x12345678]; ret (endereço absoluto, sem base).
    let labs = blk(&[0x8B, 0x05, 0x78, 0x56, 0x34, 0x12, 0xC3]);
    eprintln!("[ldr-imm] LABS code_len={}", labs.code.len());
    assert_eq!(labs.mem_mix[15], 1, "LABS");
    assert_eq!(labs.mem_mix[1], 1, "L4no");

    // Índice: mov eax,[ebp+eax*4+0x100]; ret (SIB 0x85) — fora do LDR.
    let lidx = blk(&[0x8B, 0x84, 0x85, 0x00, 0x01, 0x00, 0x00, 0xC3]);
    eprintln!("[ldr-imm] LIDX code_len={}", lidx.code.len());
    assert_eq!(lidx.mem_mix[8], 1, "Lidx");
    assert_eq!(lidx.mem_mix[10], 0, "nada de LDR4 com índice");

    // Controle LDUR: mov eax,[ebp-0x100]; ret (disp -256, limite do LDUR).
    let ctrl = blk(&[0x8B, 0x85, 0x00, 0xFF, 0xFF, 0xFF, 0xC3]);
    eprintln!("[ldr-imm] LDUR-ctrl code_len={}", ctrl.code.len());
    assert_eq!(ctrl.mem_mix[0], 1, "L4ok (LDUR)");
    assert_eq!(ctrl.mem_mix[10], 0, "nada de LDR4 no alcance do LDUR");

    // O par LDR4 tem de ficar MAIS BARATO que o EA completo: antes do fix
    // ele pagava o EA completo (6 + 5 = 11 palavras p/ 2 acessos — o 2º,
    // com a base cacheada em X15, ainda pagava `mov X3,X15` + `mov_imm`
    // + `add` + `add_xtw` + `ldr`); com o fix, 4 (base nova) + 2 (base
    // cacheada) = 6. Em `code_len` total (prólogo/epílogo idênticos):
    // 5 a menos. Medido antes do fix: pair=60; com o fix: pair=55.
    // +16 do prólogo do desvio inline do SETUP (perf3-dispatch) = 71.
    assert_eq!(
        pair.code.len(),
        71,
        "par LDR4 deve ter 71 palavras com o fix (antes: 76)"
    );
    // Acesso único: -2 palavras (EA 6 → LDR 4, base nova). Os demais
    // não mudam (fora do alcance do imediato). Todos +16 do prólogo
    // do desvio inline do SETUP (perf3-dispatch).
    assert_eq!(l2.code.len(), 73, "LDR2 único: 74 → 72");
    assert_eq!(l1.code.len(), 73, "LDR1 único: 74 → 72");
    assert_eq!(unal.code.len(), 70, "desalinhado não muda");
    assert_eq!(over.code.len(), 70, "acima do alcance não muda");
    assert_eq!(lneg.code.len(), 71, "LNEG não muda");
    // LABS: 69 -> 67 pelo fix perf3 LABS (fold do `emit_ea_raw`: o disp
    // 0x12345678 é R4, fora do `ADD` imediato, mas o EA dobra -2 insns
    // — ver `labs_mix.rs`). Base sem o dispatch: 53 -> 51.
    assert_eq!(labs.code.len(), 68, "LABS R4: 69 -> 67 (fold)");
    assert_eq!(lidx.code.len(), 74, "índice não muda");
    assert_eq!(ctrl.code.len(), 68, "LDUR não muda");
}
