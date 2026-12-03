//! Testes de integração do `Machine`: monta um pequeno programa x86 à mão na
//! memória do guest e verifica o resultado. Não depende de PE.

use emu_api::cpu::{CpuBackend, Registers, StepResult};
use emu_api::memory::GuestMemory;

fn write_code(m: &mut emu_core::Machine, base: u32, code: &[u8]) {
    m.mem
        .map_region(
            base,
            0x1000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    m.mem.write(base, code).unwrap();
}

#[test]
fn soma_e_sai() {
    let mut m = emu_core::Machine::new().unwrap();
    // mov eax, 40 ; add eax, 2 ; push eax ; call exit  => mas sem exit real.
    // Usamos um endereço de retorno sentinela e HLT.
    //   mov eax, 40   -> b8 28 00 00 00
    //   add eax, 2    -> 83 c0 02
    //   hlt           -> f4
    let code = [0xB8, 0x28, 0x00, 0x00, 0x00, 0x83, 0xC0, 0x02, 0xF4];
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, 0x0030_0800);

    let res = m.run(1000).unwrap();
    assert_eq!(res, StepResult::Exit(0));
    assert_eq!(m.regs.eax, 42);
}

#[test]
fn call_hle_write_file() {
    let mut m = emu_core::Machine::new().unwrap();
    // Programa: WriteFile(stdout=0xF0000011, msg, 5, &written) e ret.
    //   push 0           68 00 00 00 00      (lpOverlapped)
    //   push 0x00400000  68 00 00 40 00      (lpNumberOfBytesWritten)
    //   push 5           6a 05               (nBytes=5)
    //   push 0x00400010  68 10 00 40 00      (buf)
    //   push 0xF0000011  68 11 00 00 F0      -- 0xF0000011 como imem precisa b8+push
    //   call thunk? Não: chamamos GetStdHandle via thunk é complexo aqui.
    // Simplificamos: chamamos o handler direto com a pilha preparada.
    let code = [0x90u8]; // nop
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x3000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.mem.write(0x0030_1000, b"hello").unwrap();
    m.mem.write(0x0030_2000, &0u32.to_le_bytes()).unwrap();
    m.start(0x1000, 0x0030_0000);

    // Monta a pilha como o guest faria para WriteFile(h,buf,n,&w,ov).
    // Layout final esperado (stdcall): [ret][h][buf][n][&w][ov]
    let mut sp = 0x0030_0000u32;
    // Empilha os argumentos de trás para frente.
    for v in [0u32, 0x0030_2000, 5, 0x0030_1000, 0xF000_0011] {
        sp -= 4;
        m.mem.write_u32(sp, v).unwrap();
    }
    // Endereço de retorno por último (fica no topo, menor endereço).
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;

    // Chama o handler HLE diretamente.
    let f = m.hle.resolve("kernel32.dll", "WriteFile").unwrap().handler;
    let ret = f(&mut m).unwrap();
    assert_eq!(ret, 1);
    assert_eq!(&m.stdout, b"hello");

    let _ = m.interp.name();
    let mut r = Registers::default();
    let _ = m.interp.step(&mut r, &mut m.mem);
}
