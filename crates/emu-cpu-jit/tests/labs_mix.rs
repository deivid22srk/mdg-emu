//! Baldes do mix LABS (perf3, frente LABS) + custo em host insns do
//! load absoluto antes/depois do fix (fix: `ADD` imediato p/ disp em
//! [0, 0xFFFFFF] + fold do `emit_ea_raw` p/ todo absoluto).
//!
//! NOTA (rebase sobre b9ffa85): todo bloco com elo de cadeia carrega
//! +16 palavras do prólogo do desvio inline do SETUP (perf3-dispatch).
//! Os valores absolutos abaixo já incluem esse +16; os DELTAS do fix
//! LABS estão intactos (medidos na base e6fb2d3: single R3 53 -> 50,
//! par 61 -> 55, bloco-64 552 -> 360 — ver REPORT.md).
//!
//! Cada bloco é um `mov` de memória + `ret`; `code_len` inclui prólogo e
//! epílogo (idênticos entre as formas), então o DELTA entre blocos é o
//! custo da forma de endereçamento. Encodings: `mov r32,[disp32]` =
//! `8B 05 <disp32>`; `mov r16,[disp32]` = `66 8B 05`; `mov r8,[disp32]`
//! = `8A 05`; stores `89 05` / `66 89 05`.
//!
//! Baldes `mem_mix` (ver `Asm::mem_mix`): [15]=LABS,
//! [16..20]=ABS4_NEG/R1/R2/R3/R4, [21..25]=ABS12_NEG/R1/R2/R3/R4,
//! [26]=SABS4, [27]=SABS12. Faixas: NEG disp<0; R1 0..=0xFFF;
//! R2 0x1000..=0xFFFF; R3 0x10000..=0xFFFFFF; R4 >0xFFFFFF.

use emu_api::cpu::Registers;
use emu_cpu_jit::block::translate;

fn blk(code: &[u8]) -> emu_cpu_jit::block::Block {
    let regs = Registers::default();
    translate(code, 0x1000, &regs, false).unwrap()
}

/// `mov eax,[disp32]; ret` — o load absoluto canônico (4 bytes).
fn abs4(disp: u32) -> Vec<u8> {
    let mut c = vec![0x8B, 0x05];
    c.extend_from_slice(&disp.to_le_bytes());
    c.push(0xC3);
    c
}

#[test]
fn tradutor_labs_mix_faixas() {
    // 0x62a1e4 (.data típico do jogo): R3, 4 bytes.
    let b = blk(&abs4(0x62a1e4));
    eprintln!("[labs-mix] abs4-62a1e4 code_len={}", b.code.len());
    assert_eq!(b.mem_mix[15], 1, "LABS");
    assert_eq!(b.mem_mix[19], 1, "ABS4_R3");
    assert_eq!(b.labs_addrs, vec![0x62a1e4], "labs_addrs");

    // R1 (0x100), R2 (0x1000), R4 (0x1000000), NEG (0xFFFFF000).
    assert_eq!(blk(&abs4(0x100)).mem_mix[17], 1, "ABS4_R1");
    assert_eq!(blk(&abs4(0x1000)).mem_mix[18], 1, "ABS4_R2");
    assert_eq!(blk(&abs4(0x100_0000)).mem_mix[20], 1, "ABS4_R4");
    assert_eq!(blk(&abs4(0xFFFF_F000)).mem_mix[16], 1, "ABS4_NEG");

    // Limites das faixas: 0xFFF=R1, 0xFFFF=R2, 0xFFFFFF=R3.
    assert_eq!(blk(&abs4(0xFFF)).mem_mix[17], 1, "0xFFF=R1");
    assert_eq!(blk(&abs4(0xFFFF)).mem_mix[18], 1, "0xFFFF=R2");
    assert_eq!(blk(&abs4(0xFF_FFFF)).mem_mix[19], 1, "0xFFFFFF=R3");

    // 1-2 bytes: al em 0x62a1e4 -> ABS12_R3; ax em 0x800 -> ABS12_R1.
    let b1 = blk(&[0x8A, 0x05, 0xE4, 0xA1, 0x62, 0x00, 0xC3]);
    assert_eq!(b1.mem_mix[24], 1, "ABS12_R3");
    assert_eq!(b1.mem_mix[15], 1, "LABS (1 byte)");
    let b2 = blk(&[0x66, 0x8B, 0x05, 0x00, 0x08, 0x00, 0x00, 0xC3]);
    assert_eq!(b2.mem_mix[22], 1, "ABS12_R1");

    // Stores absolutos: [0x62a1e4],eax -> SABS4; [..],ax -> SABS12.
    // (Não entram em LABS nem nos baldes de faixa — só no total SABS.)
    let s4 = blk(&[0x89, 0x05, 0xE4, 0xA1, 0x62, 0x00, 0xC3]);
    assert_eq!(s4.mem_mix[26], 1, "SABS4");
    assert_eq!(s4.mem_mix[15], 0, "LABS é só loads");
    assert_eq!(s4.labs_addrs.len(), 0, "labs_addrs é só loads");
    let s12 = blk(&[0x66, 0x89, 0x05, 0xE4, 0xA1, 0x62, 0x00, 0xC3]);
    assert_eq!(s12.mem_mix[27], 1, "SABS12");
}

#[test]
fn tradutor_labs_custo_depois() {
    // Fase 4: marcador de fault removido (-1/acesso), prólogo +2
    // (save/load X24 do SMC), store absoluto +16 (bump de época).
    // Custo estático do load absoluto DEPOIS do fix (antes: pair=61,
    // single=53, small=52 — ver REPORT.md). Par: dois loads absolutos
    // R3 seguidos; único: um load R3; R1: um load de disp pequeno.
    // O delta par−único isola o custo marginal por acesso (-3/accesso:
    // EA+load 6 -> 3 no R3, 5 -> 2 no R1).
    let pair = blk(&{
        let mut c = abs4(0x62a1e4);
        c.pop(); // tira o ret
        c.extend_from_slice(&[0x8B, 0x0D, 0xE4, 0xA1, 0x62, 0x00, 0xC3]);
        c
    });
    let single = blk(&abs4(0x62a1e4));
    let small = blk(&abs4(0x100));
    eprintln!(
        "[labs-mix] custo-depois pair={} single={} small={} (code_len)",
        pair.code.len(),
        single.code.len(),
        small.code.len()
    );
    assert_eq!(pair.code.len(), 71, "pair R3 depois do fix (+16 dispatch)");
    assert_eq!(single.code.len(), 67, "single R3 depois do fix (+16 dispatch)");
    assert_eq!(small.code.len(), 66, "single R1 depois do fix (+16 dispatch)");
    assert_eq!(pair.mem_mix[19], 2, "ABS4_R3 x2");
    assert_eq!(single.mem_mix[19], 1, "ABS4_R3 x1");
    assert_eq!(small.mem_mix[17], 1, "ABS4_R1 x1");
}

#[test]
fn tradutor_labs_custo_depois_resto() {
    // Custos DEPOIS do fix (antes: store=55, movzx=53, lea=50, r4=53,
    // neg=53, bloco64=552 — ver REPORT.md): store R3, movzx R3, lea R3
    // e bloco-64. Store/movzx ganham -3 (forma `ADD`); lea/R4/NEG
    // ganham -2 (só o fold do `emit_ea_raw`); bloco-64 ganha -3 x 64.
    let st = blk(&[0x89, 0x05, 0xE4, 0xA1, 0x62, 0x00, 0xC3]);
    let zx = blk(&[0x0F, 0xB6, 0x05, 0xE4, 0xA1, 0x62, 0x00, 0xC3]);
    let lea = blk(&[0x8D, 0x05, 0xE4, 0xA1, 0x62, 0x00, 0xC3]);
    let r4 = blk(&abs4(0x101e_f6b4));
    let neg = blk(&abs4(0xFFFF_F000));
    let mut code64 = Vec::with_capacity(6 * 64 + 1);
    for _ in 0..64 {
        code64.extend_from_slice(&[0x8B, 0x05, 0xE4, 0xA1, 0x62, 0x00]);
    }
    code64.push(0xC3);
    let b64 = blk(&code64);
    eprintln!(
        "[labs-mix] custo-depois-resto store={} movzx={} lea={} r4={} neg={} bloco64={}",
        st.code.len(),
        zx.code.len(),
        lea.code.len(),
        r4.code.len(),
        neg.code.len(),
        b64.code.len()
    );
    assert_eq!(st.code.len(), 84, "store R3 depois do fix (+16 dispatch)");
    assert_eq!(zx.code.len(), 67, "movzx R3 depois do fix (+16 dispatch)");
    assert_eq!(lea.code.len(), 66, "lea R3 depois do fix (+16 dispatch)");
    assert_eq!(r4.code.len(), 68, "R4 depois do fix (+16 dispatch)");
    assert_eq!(neg.code.len(), 68, "NEG depois do fix (+16 dispatch)");
    assert_eq!(b64.code.len(), 319, "bloco-64 depois do fix (+16 dispatch)");
    assert_eq!(st.mem_mix[26], 1, "SABS4");
    assert_eq!(b64.mem_mix[19], 64, "ABS4_R3 x64");
}
