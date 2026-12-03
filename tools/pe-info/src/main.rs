//! `pe-info` — radiografia de PEs (marco M2).
//!
//! Uso:
//!   pe-info ARQUIVO...            relatório legível por arquivo
//!   pe-info --imports ARQUIVO     só a lista de imports
//!   pe-info --json ARQUIVO        resumo em JSON simples

use emu_pe::parse::{parse, ImportRef};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("uso: pe-info [--imports|--json] ARQUIVO...");
        std::process::exit(2);
    }
    let mut mode = "full";
    let mut files = Vec::new();
    for a in &args {
        match a.as_str() {
            "--imports" => mode = "imports",
            "--json" => mode = "json",
            _ => files.push(a.clone()),
        }
    }
    let mut fail = false;
    for f in &files {
        if !report(f, mode) {
            fail = true;
        }
    }
    if fail {
        std::process::exit(1);
    }
}

fn report(path: &str, mode: &str) -> bool {
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{path}: não consegui ler: {e}");
            return false;
        }
    };
    let pe = match parse(&data) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{path}: {e}");
            return false;
        }
    };
    match mode {
        "imports" => {
            for dll in &pe.imports {
                for f in &dll.functions {
                    let name = match f {
                        ImportRef::Name(n) => n.clone(),
                        ImportRef::Ordinal(o) => format!("ord#{o}"),
                    };
                    println!("{}!{}", dll.dll, name);
                }
            }
        }
        "json" => {
            println!("{{");
            println!("  \"path\": {:?},", path);
            println!("  \"machine\": \"{:#06x}\",", pe.machine);
            println!("  \"image_base\": \"{:#010x}\",", pe.image_base);
            println!("  \"entry_point\": \"{:#010x}\",", pe.entry_point);
            println!("  \"size_of_image\": {},", pe.size_of_image);
            println!("  \"has_tls\": {},", pe.has_tls);
            println!("  \"has_relocations\": {},", pe.has_relocations);
            println!("  \"sections\": [");
            for (i, s) in pe.sections.iter().enumerate() {
                let comma = if i + 1 == pe.sections.len() { "" } else { "," };
                println!(
                    "    {{\"name\": {:?}, \"va\": \"{:#x}\", \"vsize\": {}, \"raw\": {}}}{}",
                    s.name, s.virtual_address, s.virtual_size, s.raw_size, comma
                );
            }
            println!("  ],");
            println!("  \"imports\": [");
            for (i, dll) in pe.imports.iter().enumerate() {
                let comma = if i + 1 == pe.imports.len() { "" } else { "," };
                println!(
                    "    {{\"dll\": {:?}, \"count\": {}}}{}",
                    dll.dll,
                    dll.functions.len(),
                    comma
                );
            }
            println!("  ],");
            println!("  \"exports\": {}", pe.exports.len());
            println!("}}");
        }
        _ => {
            println!("== {path} ==");
            println!(
                "  formato PE32  machine={:#06x}  image_base={:#010x}  entry={:#010x}",
                pe.machine, pe.image_base, pe.entry_point
            );
            println!(
                "  size_of_image={}  TLS={}  relocs={} ({} bytes)",
                pe.size_of_image, pe.has_tls, pe.has_relocations, pe.relocation_size
            );
            println!("  seções:");
            for s in &pe.sections {
                println!(
                    "    {:<8} VA={:#010x} vsize={:<8} raw={:<8} {}",
                    s.name,
                    s.virtual_address,
                    s.virtual_size,
                    s.raw_size,
                    flags(s)
                );
            }
            println!("  imports ({} DLLs):", pe.imports.len());
            for dll in &pe.imports {
                println!("    {:<18} {}", dll.dll, dll.functions.len());
            }
            if !pe.exports.is_empty() {
                println!("  exports: {}", pe.exports.len());
            }
        }
    }
    true
}

fn flags(s: &emu_pe::Section) -> String {
    let mut v = String::new();
    if s.is_readable() {
        v.push('R');
    }
    if s.is_writable() {
        v.push('W');
    }
    if s.is_executable() {
        v.push('X');
    }
    v
}
