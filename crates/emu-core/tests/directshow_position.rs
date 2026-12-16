//! Teste de integração: `IMediaPosition` (DirectShow) guarda e devolve o
//! estado (duração/posição/stop/preroll/rate) e responde a
//! `QueryInterface` a partir do FilterGraph — a última interface que
//! faltava para completar 10/10 no mapa de progresso.

use emu_api::hle::HleContext;
use emu_api::memory::GuestMemory;

const SCRATCH: u32 = 0x1000_0000;
const OUT_ADDR: u32 = SCRATCH + 0x100; // ponteiro/struct de saída
const GUID_ADDR: u32 = SCRATCH + 0x200; // GUID de 16 bytes p/ QueryInterface

fn setup() -> emu_core::Machine {
    let mut m = emu_core::Machine::new().unwrap();
    m.mem
        .map_region(
            SCRATCH,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m
}

fn read_f64(m: &emu_core::Machine, addr: u32) -> f64 {
    let lo = m.mem.read_u32(addr).unwrap() as u64;
    let hi = m.mem.read_u32(addr + 4).unwrap() as u64;
    f64::from_bits(lo | (hi << 32))
}

fn read_u32(m: &emu_core::Machine, addr: u32) -> u32 {
    m.mem.read_u32(addr).unwrap()
}

/// Argumentos para um método que recebe um REFTIME (double) por valor:
/// o double ocupa 2 dwords (low, high) na pilha.
fn double_args(v: f64) -> [u32; 8] {
    let bits = v.to_bits();
    [bits as u32, (bits >> 32) as u32, 0, 0, 0, 0, 0, 0]
}

fn pos_call(m: &mut emu_core::Machine, this: u32, index: usize, args: [u32; 8]) -> (u32, u32) {
    emu_core::directshow::dispatch(m, "IMediaPosition", index, this, &args).unwrap()
}

/// Cria um FilterGraph e pede `IMediaPosition` via QueryInterface.
fn create_media_position(m: &mut emu_core::Machine) -> u32 {
    let graph = m
        .create_com_object(
            "IGraphBuilder",
            emu_core::directshow::IGRAPHBUILDER,
            vec![0; 4],
        )
        .unwrap();
    m.memory_write_buf(GUID_ADDR, &emu_core::directshow::IID_IMEDIAPOSITION)
        .unwrap();
    m.memory_write_u32(OUT_ADDR, 0).unwrap();
    let (ret, _) = emu_core::directshow::dispatch(
        m,
        "IGraphBuilder",
        0,
        graph,
        &[GUID_ADDR, OUT_ADDR, 0, 0, 0, 0, 0, 0],
    )
    .unwrap();
    assert_eq!(ret, 0, "QueryInterface(IMediaPosition) deve retornar S_OK");
    let pos = read_u32(m, OUT_ADDR);
    assert_ne!(pos, 0, "QueryInterface deve devolver um objeto");
    pos
}

#[test]
fn media_position_defaults_e_round_trip() {
    let mut m = setup();
    let pos = create_media_position(&mut m);
    // Defaults: duração 0, posição 0, rate 1.0, CanSeek OATRUE (-1).
    let (ret, _) = pos_call(&mut m, pos, 7, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_f64(&m, OUT_ADDR), 0.0);
    let (ret, _) = pos_call(&mut m, pos, 9, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_f64(&m, OUT_ADDR), 0.0);
    let (ret, _) = pos_call(&mut m, pos, 15, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_f64(&m, OUT_ADDR), 1.0);
    let (ret, _) = pos_call(&mut m, pos, 16, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 0xFFFF_FFFF); // OATRUE
    let (ret, _) = pos_call(&mut m, pos, 17, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_u32(&m, OUT_ADDR), 0xFFFF_FFFF); // OATRUE
                                                     // put/get_CurrentPosition(5.0) — o double ocupa 2 dwords (nargs=2).
    let (ret, nargs) = pos_call(&mut m, pos, 8, double_args(5.0));
    assert_eq!(ret, 0);
    assert_eq!(nargs, 2, "put_CurrentPosition limpa 2 dwords (double)");
    let (ret, _) = pos_call(&mut m, pos, 9, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_f64(&m, OUT_ADDR), 5.0);
    // put/get_StopTime(120.5).
    let (ret, nargs) = pos_call(&mut m, pos, 10, double_args(120.5));
    assert_eq!(ret, 0);
    assert_eq!(nargs, 2);
    let (ret, _) = pos_call(&mut m, pos, 11, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_f64(&m, OUT_ADDR), 120.5);
    // put/get_PrerollTime(0.5).
    let (ret, _) = pos_call(&mut m, pos, 12, double_args(0.5));
    assert_eq!(ret, 0);
    let (ret, _) = pos_call(&mut m, pos, 13, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_f64(&m, OUT_ADDR), 0.5);
    // put/get_Rate(2.0).
    let (ret, nargs) = pos_call(&mut m, pos, 14, double_args(2.0));
    assert_eq!(ret, 0);
    assert_eq!(nargs, 2);
    let (ret, _) = pos_call(&mut m, pos, 15, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_f64(&m, OUT_ADDR), 2.0);
    // A duração não muda com os setters de posição.
    let (ret, _) = pos_call(&mut m, pos, 7, [OUT_ADDR, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ret, 0);
    assert_eq!(read_f64(&m, OUT_ADDR), 0.0);
}

#[test]
fn media_position_method_nargs() {
    // A contagem de argumentos limpa a pilha (stdcall): um número errado
    // desloca o `ret` do chamador. Os puts de double limpam 2 dwords.
    use emu_core::directshow::method_nargs;
    assert_eq!(method_nargs("IMediaPosition", 7), 1);
    assert_eq!(method_nargs("IMediaPosition", 8), 2);
    assert_eq!(method_nargs("IMediaPosition", 9), 1);
    assert_eq!(method_nargs("IMediaPosition", 10), 2);
    assert_eq!(method_nargs("IMediaPosition", 11), 1);
    assert_eq!(method_nargs("IMediaPosition", 12), 2);
    assert_eq!(method_nargs("IMediaPosition", 13), 1);
    assert_eq!(method_nargs("IMediaPosition", 14), 2);
    assert_eq!(method_nargs("IMediaPosition", 15), 1);
    assert_eq!(method_nargs("IMediaPosition", 16), 1);
    assert_eq!(method_nargs("IMediaPosition", 17), 1);
}
