//! Testes de integração: `oleaut32.dll` — `VariantChangeTypeEx`
//! lê o `vt` do 5º argumento (dest, src, lcid, wFlags, vt), não do
//! 4º (wFlags). Regressão: o handler reusava o do
//! `VariantChangeType` (vt = arg3) e convertia para o tipo errado
//! sempre que wFlags != vt.

use emu_api::memory::GuestMemory;

const STACK: u32 = 0x0030_0000;
const SCRATCH: u32 = 0x0031_0000;

// VARTYPEs usados aqui.
const VT_I4: u32 = 3;
const VT_R8: u32 = 5;
const VT_BSTR: u32 = 8;

fn new_machine() -> emu_core::Machine {
    let mut m = emu_core::Machine::new().unwrap();
    for base in [STACK, SCRATCH] {
        m.mem
            .map_region(
                base,
                0x3000,
                emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
            )
            .unwrap();
    }
    m.start(0x1000, STACK);
    m
}

/// Chama um handler HLE com os argumentos na pilha ([ret][args...]).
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

/// Escreve um VARIANT VT_I4 em `addr` (vt em +0, valor em +8).
fn write_variant_i4(m: &mut emu_core::Machine, addr: u32, v: i32) {
    m.mem.write_u32(addr, VT_I4).unwrap();
    m.mem.write_u32(addr + 8, v as u32).unwrap();
    m.mem.write_u32(addr + 12, 0).unwrap();
}

#[test]
fn variant_change_type_ex_le_vt_do_quinto_arg() {
    let mut m = new_machine();
    let src = SCRATCH;
    let dest = SCRATCH + 0x40;
    write_variant_i4(&mut m, src, 42);

    // wFlags=0, vt=VT_R8: se o vt fosse lido do arg3 (wFlags), o
    // destino viraria VT_EMPTY (0) em vez de VT_R8.
    let hr = call(
        &mut m,
        "oleaut32.dll",
        "VariantChangeTypeEx",
        &[dest, src, 0x0416, 0, VT_R8], // lcid pt-BR, ignorado
    );
    assert_eq!(hr, 0, "S_OK");
    assert_eq!(m.mem.read_u32(dest).unwrap(), VT_R8);
    let lo = m.mem.read_u32(dest + 8).unwrap() as u64;
    let hi = m.mem.read_u32(dest + 12).unwrap() as u64;
    assert_eq!(f64::from_bits((hi << 32) | lo), 42.0);

    // wFlags "envenenado" com outro VARTYPE válido (VT_BSTR): o vt
    // continua sendo o 5º arg — destino VT_I4, não BSTR.
    write_variant_i4(&mut m, src, -7);
    let hr = call(
        &mut m,
        "oleaut32.dll",
        "VariantChangeTypeEx",
        &[dest, src, 0, VT_BSTR, VT_I4],
    );
    assert_eq!(hr, 0, "S_OK");
    assert_eq!(m.mem.read_u32(dest).unwrap(), VT_I4);
    assert_eq!(m.mem.read_u32(dest + 8).unwrap() as i32, -7);

    // Conversão para BSTR pelo 5º arg: destino VT_BSTR com o texto.
    write_variant_i4(&mut m, src, 123);
    let hr = call(
        &mut m,
        "oleaut32.dll",
        "VariantChangeTypeEx",
        &[dest, src, 0, 0, VT_BSTR],
    );
    assert_eq!(hr, 0, "S_OK");
    assert_eq!(m.mem.read_u32(dest).unwrap(), VT_BSTR);
    let bstr = m.mem.read_u32(dest + 8).unwrap();
    assert_ne!(bstr, 0);
    // BSTR: comprimento em bytes em [bstr-4], UTF-16 em [bstr..].
    assert_eq!(m.mem.read_u32(bstr - 4).unwrap(), 6, "\"123\" = 3 un. UTF-16");
    let mut buf = [0u8; 6];
    m.mem.read(bstr, &mut buf).unwrap();
    assert_eq!(buf, [b'1', 0, b'2', 0, b'3', 0]);

    // NULL em dest/src -> E_POINTER.
    assert_eq!(
        call(&mut m, "oleaut32.dll", "VariantChangeTypeEx", &[0, src, 0, 0, VT_I4]),
        0x8000_4003
    );
    assert_eq!(
        call(&mut m, "oleaut32.dll", "VariantChangeTypeEx", &[dest, 0, 0, 0, VT_I4]),
        0x8000_4003
    );
}

#[test]
fn variant_change_type_continua_lendo_vt_do_quarto_arg() {
    // O irmão sem Ex não pode regredir: (dest, src, wFlags, vt).
    let mut m = new_machine();
    let src = SCRATCH;
    let dest = SCRATCH + 0x40;
    write_variant_i4(&mut m, src, 9);
    let hr = call(
        &mut m,
        "oleaut32.dll",
        "VariantChangeType",
        &[dest, src, 0, VT_R8],
    );
    assert_eq!(hr, 0, "S_OK");
    assert_eq!(m.mem.read_u32(dest).unwrap(), VT_R8);
    let lo = m.mem.read_u32(dest + 8).unwrap() as u64;
    let hi = m.mem.read_u32(dest + 12).unwrap() as u64;
    assert_eq!(f64::from_bits((hi << 32) | lo), 9.0);
}
