//! Tamanho do código gerado p/ um bloco com acessos 1/2 bytes (medida do
//! delta do fix LDUR 1/2). Não referencia os emissores novos: roda com e
//! sem o fix, p/ comparar `code_len` antes/depois.

use emu_api::cpu::Registers;

#[test]
fn tradutor_ldur_1_2_bytes_tamanho() {
    // mov al,[ebp-4]; mov al,[ebp-8]; mov [ebp-12],al;
    // mov ax,[ebp-16]; mov [ebp-20],ax; ret.
    use emu_cpu_jit::block::translate;
    let regs = Registers::default();
    let code = [
        0x8Au8, 0x45, 0xFC, 0x8A, 0x45, 0xF8, 0x88, 0x45, 0xF4, 0x66, 0x8B, 0x45, 0xF0, 0x66, 0x89,
        0x45, 0xEC, 0xC3,
    ];
    let blk = translate(&code, 0x1000, &regs, false).unwrap();
    eprintln!("[ldur-size] code_len={}", blk.code.len());
    // Sem o fix LDUR 1/2 o mesmo bloco tem 105 palavras (EA completo p/
    // cada acesso 1/2 bytes: 19 a mais, ~3,8 por acesso); com o fix, 86.
    assert!(
        blk.code.len() < 105,
        "LDUR 1/2 regrediu: {}",
        blk.code.len()
    );
    assert_eq!(blk.mem_mix[2], 3, "L12ok");
    assert_eq!(blk.mem_mix[6], 2, "S12ok");
}
