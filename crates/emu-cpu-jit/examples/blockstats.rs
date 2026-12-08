//! Mede o tamanho médio dos blocos JIT sobre o .text real do jogo.
//!
//! Uso:
//!   cargo run --release -p emu-cpu-jit --example blockstats -- \
//!       /tmp/game_text.bin 0x401000 [step]
//!
//! Varre pontos de entrada (a cada `step` bytes) e traduz um bloco em cada
//! um, reportando a média de instruções por bloco e o que limitou cada bloco
//! (a primeira instrução NÃO incluída). É a medição antes/depois do
//! "precise resume" (ver `out/validate-render/jit-speed-findings.md`).

use emu_api::cpu::Registers;
use emu_cpu::decode::{decode, Insn, Operand};

fn is_mem(op: &Operand) -> bool {
    matches!(op, Operand::Mem(_))
}

/// Classifica a instrução que limitou o bloco (primeira não incluída).
fn limiter_class(insn: &Insn) -> &'static str {
    match insn {
        Insn::Push(_) | Insn::Pop(_) | Insn::Leave => "stack (push/pop/leave)",
        Insn::Mov { dst, .. }
        | Insn::Add { dst, .. }
        | Insn::Sub { dst, .. }
        | Insn::And { dst, .. }
        | Insn::Or { dst, .. }
        | Insn::Xor { dst, .. }
        | Insn::Inc(dst)
        | Insn::Dec(dst)
            if is_mem(dst) =>
        {
            "mem-write"
        }
        Insn::Jcc { .. } => "jcc (sem flags vivas)",
        Insn::JmpRel(_) | Insn::JmpRm(_) => "jmp",
        Insn::CallRel(_) | Insn::CallRm(_) => "call",
        Insn::Ret | Insn::RetImm(_) => "ret",
        _ => "unsupported/other",
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).map(|s| s.as_str()).unwrap_or("/tmp/game_text.bin");
    let base: u32 = args
        .get(2)
        .map(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).unwrap())
        .unwrap_or(0x401000);
    let step: usize = args.get(3).map(|s| s.parse().unwrap()).unwrap_or(16);
    let bytes = std::fs::read(path).unwrap();
    let regs = Registers::default();
    let mut counts: Vec<u32> = Vec::new();
    let mut limiters: std::collections::BTreeMap<&'static str, u64> = Default::default();
    let mut n_blocks = 0u64;
    let mut n_empty = 0u64;
    let mut offset = 0usize;
    while offset < bytes.len() {
        let eip = base.wrapping_add(offset as u32);
        match emu_cpu_jit::block::translate(&bytes[offset..], eip, &regs, true) {
            Ok(blk) => {
                n_blocks += 1;
                counts.push(blk.insn_count);
                // Última instrução incluída (para detectar fim por desvio).
                let mut pos = 0usize;
                let mut last: Option<Insn> = None;
                while pos < blk.x86_len as usize {
                    match decode(&bytes[offset + pos..], &regs) {
                        Ok((ins, n)) => {
                            last = Some(ins);
                            pos += n as usize;
                        }
                        Err(_) => break,
                    }
                }
                let ctrl_end = matches!(
                    last,
                    Some(Insn::JmpRel(_))
                        | Some(Insn::JmpRm(_))
                        | Some(Insn::CallRel(_))
                        | Some(Insn::CallRm(_))
                        | Some(Insn::Ret)
                        | Some(Insn::RetImm(_))
                );
                if blk.insn_count >= 64 {
                    *limiters.entry("cap-64").or_default() += 1;
                } else if ctrl_end {
                    *limiters
                        .entry("control-transfer (incluido)")
                        .or_default() += 1;
                } else if (blk.x86_len as usize) >= bytes.len() - offset {
                    *limiters.entry("fim-do-input").or_default() += 1;
                } else {
                    match decode(&bytes[offset + blk.x86_len as usize..], &regs) {
                        Ok((ins, _)) => {
                            *limiters.entry(limiter_class(&ins)).or_default() += 1
                        }
                        Err(_) => *limiters.entry("decode-error").or_default() += 1,
                    }
                }
            }
            Err(_) => {
                n_empty += 1;
            }
        }
        offset += step;
    }
    counts.sort_unstable();
    let total: u64 = counts.iter().map(|&c| c as u64).sum();
    let mean = total as f64 / counts.len() as f64;
    let median = counts[counts.len() / 2];
    let p90 = counts[(counts.len() as f64 * 0.9) as usize];
    let ones = counts.iter().filter(|&&c| c == 1).count();
    println!(
        "entries={} blocks={} empty={}",
        bytes.len() / step,
        n_blocks,
        n_empty
    );
    println!(
        "mean={:.2} median={} p90={} insn==1: {:.1}%",
        mean,
        median,
        p90,
        100.0 * ones as f64 / counts.len() as f64
    );
    println!("limiters (o que encerrou o bloco):");
    for (k, v) in &limiters {
        println!(
            "  {:28} {:>6} ({:.1}%)",
            k,
            v,
            100.0 * *v as f64 / n_blocks as f64
        );
    }
}
