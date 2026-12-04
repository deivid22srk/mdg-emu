//! Testes de baixo nível do emissor AArch64 e do tradutor de blocos.

use emu_api::cpu::Registers;

#[test]
fn emissor_mov_imm_w() {
    use emu_cpu_jit::aarch64::Asm;
    let mut a = Asm::new();
    a.mov_imm_w(0, 0x1234_5678);
    // MOVZ W0, #0x5678 ; MOVK W0, #0x1234, LSL #16
    assert_eq!(a.code.len(), 2);
    assert_eq!(a.code[0], 0x5280_0000 | (0x5678 << 5));
    assert_eq!(a.code[1], 0x7280_0000 | (1 << 21) | (0x1234 << 5));
}

#[test]
fn tradutor_gera_eip_final() {
    use emu_cpu_jit::block::translate;
    // mov eax, 5 ; add eax, 3  -> cobre 8 bytes
    let code = [0xB8u8, 0x05, 0x00, 0x00, 0x00, 0x83, 0xC0, 0x03];
    let regs = Registers::default();
    let blk = translate(&code, 0x1000, &regs).unwrap();
    assert_eq!(blk.x86_len, 8);
    // Termina com MOVZ/MOVK (eip=0x1008) + STR + RET.
    assert!(blk.code.len() >= 3);
    assert_eq!(*blk.code.last().unwrap(), 0xD65F_03C0); // ret (X30)
}
