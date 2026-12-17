//! ACHADO-041: PE malformado não pode panicar o loader — todo campo
//! do cabeçalho é dado não confiável (ISO/exe corrompido é caminho
//! normal do usuário) e deve virar erro tipado ou tabela vazia.
//!
//! Monta um PE32 mínimo válido em memória e muta um campo por caso,
//! mais um fuzz leve determinístico (mutações aleatórias de bytes +
//! parse/map) que não pode panicar em nenhuma iteração.

use emu_pe::{parse, PeLoader};

fn put_u16(d: &mut [u8], o: usize, v: u16) {
    d[o..o + 2].copy_from_slice(&v.to_le_bytes());
}
fn put_u32(d: &mut [u8], o: usize, v: u32) {
    d[o..o + 4].copy_from_slice(&v.to_le_bytes());
}

/// PE32 mínimo: 1 seção (.text RVA 0x1000, raw 0x200), import de
/// TEST.dll!Func, image_base 0x400000, size_of_image 0x2000.
fn pe_minimo() -> Vec<u8> {
    let mut d = vec![0u8; 0x400];
    d[0..2].copy_from_slice(b"MZ");
    put_u32(&mut d, 0x3c, 0x80); // e_lfanew
    d[0x80..0x84].copy_from_slice(b"PE\0\0");
    let coff = 0x84;
    put_u16(&mut d, coff, 0x14c); // machine i386
    put_u16(&mut d, coff + 2, 1); // num_sections
    put_u16(&mut d, coff + 16, 224); // size_of_optional
    let opt = coff + 20;
    put_u16(&mut d, opt, 0x10b); // PE32
    put_u32(&mut d, opt + 16, 0x1000); // entry_point
    put_u32(&mut d, opt + 28, 0x40_0000); // image_base
    put_u32(&mut d, opt + 56, 0x2000); // size_of_image
    put_u32(&mut d, opt + 60, 0x200); // size_of_headers
    put_u32(&mut d, opt + 92, 16); // num_rva
                                   // Diretório de imports (1): RVA 0x1000.
    put_u32(&mut d, opt + 96 + 8, 0x1000);
    put_u32(&mut d, opt + 96 + 12, 40);
    // Seção .text.
    let sec = opt + 224;
    d[sec..sec + 5].copy_from_slice(b".text");
    put_u32(&mut d, sec + 8, 0x100); // virtual_size
    put_u32(&mut d, sec + 12, 0x1000); // virtual_address
    put_u32(&mut d, sec + 16, 0x200); // raw_size
    put_u32(&mut d, sec + 20, 0x200); // raw_offset
    put_u32(&mut d, sec + 36, 0x6000_0000); // READ|EXEC
                                            // Descritor de import em raw 0x200 (RVA 0x1000).
    put_u32(&mut d, 0x200, 0x1028); // original_first_thunk
    put_u32(&mut d, 0x200 + 12, 0x1040); // name RVA
    put_u32(&mut d, 0x200 + 16, 0x1030); // first_thunk
                                         // Thunk (RVA 0x1028): hint/name RVA 0x1050, terminador 0.
    put_u32(&mut d, 0x228, 0x1050);
    d[0x240..0x240 + 9].copy_from_slice(b"TEST.dll\0");
    // hint (2 bytes) + nome em RVA 0x1050.
    d[0x252..0x252 + 5].copy_from_slice(b"Func\0");
    d
}

#[test]
fn pe_minimo_valido_parseia_e_mapeia() {
    let d = pe_minimo();
    let pe = parse(&d).expect("PE mínimo deve parsear");
    assert_eq!(pe.imports.len(), 1);
    assert_eq!(pe.imports[0].dll, "TEST.dll");
    let img = PeLoader::new()
        .map(&pe, pe.image_base)
        .expect("PE mínimo deve mapear");
    assert_eq!(img.data.len(), 0x2000);
}

#[test]
fn e_lfanew_gigante_e_erro_nao_panic() {
    let mut d = pe_minimo();
    put_u32(&mut d, 0x3c, 0xFFFF_FFFF);
    assert!(parse(&d).is_err());
}

#[test]
fn size_of_headers_maior_que_o_arquivo_e_erro_no_map() {
    let mut d = pe_minimo();
    let opt = 0x84 + 20;
    put_u32(&mut d, opt + 60, 0x10_0000); // > arquivo (0x400)
    let pe = parse(&d).expect("parse não valida headers contra o arquivo");
    assert!(PeLoader::new().map(&pe, pe.image_base).is_err());
}

#[test]
fn size_of_image_gigante_e_erro_nao_oom() {
    let mut d = pe_minimo();
    let opt = 0x84 + 20;
    put_u32(&mut d, opt + 56, 0xFFFF_F000);
    let pe = parse(&d).expect("parse ok");
    assert!(PeLoader::new().map(&pe, pe.image_base).is_err());
}

#[test]
fn import_name_rva_fora_do_arquivo_nao_panica() {
    let mut d = pe_minimo();
    // name RVA fora de qualquer seção e além dos headers.
    put_u32(&mut d, 0x200 + 12, 0x7FFF_0000);
    let pe = parse(&d).expect("parse ok, imports vazios");
    assert!(pe.imports.is_empty());
}

#[test]
fn raw_offset_mentiroso_nao_panica() {
    let mut d = pe_minimo();
    let sec = 0x84 + 20 + 224;
    put_u32(&mut d, sec + 20, 0xFFFF_F000); // raw_offset além do EOF
    let pe = parse(&d).expect("parse ok");
    // rva_to_offset valida o EOF: imports não resolvem, sem panic.
    assert!(pe.imports.is_empty());
    assert!(pe.rva_to_offset(0x1000).is_none());
    let _ = PeLoader::new().map(&pe, pe.image_base);
}

#[test]
fn export_num_names_gigante_nao_panica_nem_aloca() {
    let mut d = pe_minimo();
    let opt = 0x84 + 20;
    // Diretório de exports (0) em RVA 0x1100 (raw 0x300).
    put_u32(&mut d, opt + 96, 0x1100);
    put_u32(&mut d, 0x300 + 24, 0xFFFF_FFFF); // num_names
    put_u32(&mut d, 0x300 + 28, 0x1050); // funcs RVA
    put_u32(&mut d, 0x300 + 32, 0x1050); // names RVA
    put_u32(&mut d, 0x300 + 36, 0x1050); // ords RVA
    let pe = parse(&d).expect("parse ok, exports vazios");
    assert!(pe.exports.is_empty());
}

#[test]
fn nome_sem_nul_ate_o_eof_nao_panica() {
    let mut d = pe_minimo();
    // Nome da DLL no último byte do arquivo, sem terminador.
    put_u32(&mut d, 0x200 + 12, 0x11FF); // raw 0x3FF
    d[0x3FF] = b'X';
    let pe = parse(&d).expect("parse ok");
    assert!(pe.imports.is_empty());
}

/// Fuzz leve determinístico: muta bytes do PE mínimo e exige que
/// parse+map nunca paniquem (erro tipado é sempre aceitável).
#[test]
fn fuzz_leve_parse_e_map_sem_panic() {
    let base = pe_minimo();
    // LCG simples (determinístico, sem dependência de rand).
    let mut state: u64 = 0x1234_5678_9abc_def0;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as u32
    };
    for iter in 0..3000 {
        let mut d = base.clone();
        let flips = 1 + next() % 8;
        for _ in 0..flips {
            let pos = (next() as usize) % d.len();
            d[pos] = next() as u8;
        }
        // Metade das iterações mapeia em base diferente (relocações).
        let load_base = if iter % 2 == 0 {
            0x40_0000
        } else {
            0x1000_0000
        };
        let r = std::panic::catch_unwind(|| {
            if let Ok(pe) = parse(&d) {
                let _ = PeLoader::new().map(&pe, load_base);
            }
        });
        assert!(r.is_ok(), "panic na iteração {iter} do fuzz de PE");
    }
}
