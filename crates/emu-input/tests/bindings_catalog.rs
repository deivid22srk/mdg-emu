//! Teste de paridade do catálogo de bindings (E-14/E-18): a tabela gerada
//! do Rust (`dik_tables.rs`) é exatamente o TSV canônico
//! `bindings-catalog.tsv` — que é o MESMO arquivo que o teste Kotlin
//! (`BindingCatalogParityTest`) verifica. Divergência em qualquer lado
//! quebra este teste.
//!
//! Ambos os arquivos são gerados por `scripts/gen_binding_catalog.py`
//! a partir de `bindings-catalog.json` (fonte única). Sem dependências
//! novas: o TSV é parseado à mão (flat, gerado pelo script).

use emu_input::DIK_TABLE as dik_table;

/// Linha do TSV → (dik, vk, scan, ext, label) ou None para mouse/pad.
fn parse_key(line: &str) -> Option<(u8, u32, u8, bool, String)> {
    let f: Vec<&str> = line.split('\t').collect();
    if f.first() != Some(&"key") {
        return None;
    }
    Some((
        f[1].parse().ok()?,
        f[2].parse().ok()?,
        f[3].parse().ok()?,
        f[4] == "1",
        f.get(5)?.trim_end().to_string(),
    ))
}

#[test]
fn tabela_rust_e_igual_ao_tsv_canonico() {
    let tsv = include_str!("../bindings-catalog.tsv");
    let keys: Vec<_> = tsv.lines().filter_map(parse_key).collect();
    assert!(keys.len() >= 94, "E-14: >=94 teclas do Winlator, tsv={}", keys.len());
    assert_eq!(keys.len(), dik_table.len(), "paridade Rust↔tsv: contagens divergem");
    let mut last_dik = 0u8;
    for (i, k) in keys.iter().enumerate() {
        let (tdik, tvk, tscan, text, tlabel) = k;
        let (dik, vk, scan, ext, label) = dik_table[i];
        assert_eq!(
            (*tdik, *tvk, *tscan, *text),
            (dik, vk as u32, scan, ext),
            "paridade divergiu na linha {i} ({tlabel})"
        );
        assert_eq!(tlabel.as_str(), String::from_utf8_lossy(label), "rótulo divergiu na linha {i}");
        assert!(vk != 0, "VK zerado: {i}");
        assert!(scan != 0, "scancode zerado: {i}");
        assert!(dik > last_dik, "tabela não está ordenada por DIK: {i}");
        last_dik = dik;
    }
    // Completeness do E-14: toda tecla tem DIK+VK+scancode (asserções de
    // vk/scan != 0 acima cobrem TODAS as 108).
}

#[test]
fn tsv_tem_mouse_e_gamepad_no_minimo_da_regua() {
    let tsv = include_str!("../bindings-catalog.tsv");
    let mouse = tsv.lines().filter(|l| l.starts_with("mouse\t")).count();
    let pad = tsv.lines().filter(|l| l.starts_with("pad\t")).count();
    assert!(mouse >= 9, "E-15: >=9 bindings de mouse (Winlator), tsv={mouse}");
    assert!(pad >= 17, "E-16: botões de gamepad, tsv={pad}");
    // E-16 completo: o Rust aceita IDs de botão até 32 (BUTTON_COUNT) —
    // coberto por joy_button_map_has_32_slots_and_new_controls.
}
