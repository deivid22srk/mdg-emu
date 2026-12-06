//! `xlat` (`D7`): `AL = [DS:(E)BX + AL]`.
//!
//! O Madagascar usa `xlat` em tabelas de conversão (ex.: `0x55e2ad`, na
//! fase de texturas). Sem ele o emulador parava com "instrução não
//! implementada" ao chegar a `0x55e2ad` depois que o `fucompp` foi
//! corrigido (o `eip=0x0` da mensagem era o `fault_eip` obsoleto, não o
//! endereço real da falha).

use emu_api::cpu::{CpuBackend, Registers};
use emu_api::memory::GuestMemory;

#[test]
fn d7_xlat_carrega_byte_da_tabela() {
    let bytes = [0xD7u8]; // xlat
    let mut arena = emu_mem::GuestArena::reserve().unwrap();
    arena
        .map_region(
            0x1000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    arena.write(0x1000, &bytes).unwrap();
    // Tabela em 0x2000: índice 3 -> 0xAB.
    arena.write(0x2003, &[0xAB]).unwrap();

    let mut it = emu_cpu::Interpreter::new();
    let mut regs = Registers {
        eip: 0x1000,
        ebx: 0x2000,
        eax: 0x1234_0003, // AL = 3, resto de EAX preservado
        ..Registers::default()
    };
    it.step(&mut regs, &mut arena).unwrap();
    assert_eq!(regs.eax, 0x1234_00AB, "AL deve vir da tabela [EBX+AL]");
    assert_eq!(regs.eip, 0x1001, "xlat tem 1 byte");
    assert_eq!(regs.ebx, 0x2000, "xlat não mexe em EBX");
}
