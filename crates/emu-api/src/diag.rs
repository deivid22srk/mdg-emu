//! Diário de diagnóstico global (anel em memória, thread-safe).
//!
//! Por que global e não um campo do `VulkanGpu`: quando a thread do
//! guest trava DENTRO de uma chamada do driver (ex.:
//! `vkCreateGraphicsPipelines` no Adreno), a fatia nunca retorna e
//! nenhum status guardado "entre fatias" avança — o log do app só
//! mostrava o último status velho. Este anel é escrito ANTES da
//! chamada suspeita (`... BEGIN`) e depois (`... END result=...`),
//! e pode ser lido de outra thread (JNI `nativePresentStatus`) a
//! qualquer momento: se o BEGIN não tem END, o log sozinho diz onde
//! travou, com o nome do shader/pipeline e há quanto tempo.
//!
//! Cada linha leva timestamp relativo (ms desde o primeiro evento
//! após o clear) — no export o app acrescenta o horário de parede.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

const MAX_LINES: usize = 600;

struct Diag {
    start: Instant,
    lines: VecDeque<String>,
    dropped: u64,
    counts: HashMap<&'static str, u64>,
    /// Eventos que o teto de `diag_log_limited` suprimiu, por chave.
    /// Sem isto o teto censurava em silêncio: no log do Antz no
    /// celular os marcos HLE paravam no #120 e nada dizia quantos
    /// Sleep/CoCreateInstance vieram depois (2026-12-18).
    suppressed: HashMap<&'static str, u64>,
}

fn diag() -> &'static Mutex<Diag> {
    static DIAG: OnceLock<Mutex<Diag>> = OnceLock::new();
    DIAG.get_or_init(|| {
        Mutex::new(Diag {
            start: Instant::now(),
            lines: VecDeque::new(),
            dropped: 0,
            counts: HashMap::new(),
            suppressed: HashMap::new(),
        })
    })
}

/// Registra um evento de diagnóstico (barato: só lock + push; os
/// chamadores limitam a frequência — primeiros N, erros e BEGIN/END
/// de criação de pipeline/shader, nunca por draw/frame em regime).
pub fn diag_log(msg: String) {
    if let Ok(mut d) = diag().lock() {
        let ms = d.start.elapsed().as_millis();
        if d.lines.len() >= MAX_LINES {
            d.lines.pop_front();
            d.dropped += 1;
        }
        d.lines.push_back(format!("[+{ms}ms] {msg}"));
    }
}

/// Como `diag_log`, mas só as primeiras `limit` ocorrências da
/// chave (e depois 1 a cada 1000): instrumentação de caminho quente
/// (upload/present/fence) sem inundar o anel nem evictar os eventos
/// iniciais, que são os que importam num travamento no 1º frame.
pub fn diag_log_limited(key: &'static str, limit: u64, msg: String) {
    if let Ok(mut d) = diag().lock() {
        let n = d.counts.entry(key).or_insert(0);
        *n += 1;
        let n = *n;
        if n > limit && n % 1000 != 0 {
            *d.suppressed.entry(key).or_insert(0) += 1;
            return;
        }
        let ms = d.start.elapsed().as_millis();
        if d.lines.len() >= MAX_LINES {
            d.lines.pop_front();
            d.dropped += 1;
        }
        d.lines.push_back(format!("[+{ms}ms] {msg} (#{n})"));
    }
}

/// Limpa o anel e zera o relógio (início de sessão).
pub fn diag_clear() {
    if let Ok(mut d) = diag().lock() {
        d.start = Instant::now();
        d.lines.clear();
        d.dropped = 0;
        d.counts.clear();
        d.suppressed.clear();
    }
}

/// Snapshot completo (export). Vazio se nada foi registrado.
pub fn diag_snapshot() -> String {
    match diag().lock() {
        Ok(d) => {
            let mut out = String::new();
            if d.dropped > 0 {
                out.push_str(&format!("(… {} eventos antigos descartados)\n", d.dropped));
            }
            for line in &d.lines {
                out.push_str(line);
                out.push('\n');
            }
            if !d.suppressed.is_empty() {
                let mut parts: Vec<String> = d
                    .suppressed
                    .iter()
                    .map(|(k, n)| format!("{k}={n}"))
                    .collect();
                parts.sort();
                out.push_str(&format!(
                    "(… eventos suprimidos pelo teto de diagnóstico: {})\n",
                    parts.join(", ")
                ));
            }
            out
        }
        Err(_) => String::new(),
    }
}

/// Últimas `n` linhas (resumo na tela Sobre / status periódico).
pub fn diag_tail(n: usize) -> String {
    match diag().lock() {
        Ok(d) => d
            .lines
            .iter()
            .skip(d.lines.len().saturating_sub(n))
            .cloned()
            .collect::<Vec<_>>()
            .join("\n"),
        Err(_) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anel_registra_e_limpa() {
        diag_clear();
        diag_log("pipeline_create BEGIN fs=chain".into());
        diag_log("pipeline_create END result=Ok ms=3".into());
        let snap = diag_snapshot();
        assert!(snap.contains("BEGIN fs=chain"), "{snap}");
        assert!(snap.contains("END result=Ok"), "{snap}");
        assert!(diag_tail(1).contains("END"));
        diag_clear();
        assert!(diag_snapshot().is_empty());
    }

    #[test]
    fn teto_conta_suprimidos_no_snapshot() {
        diag_clear();
        for i in 0..10 {
            diag_log_limited("hle_milestone", 3, format!("Sleep #{i}"));
        }
        let snap = diag_snapshot();
        // As 3 primeiras entram; as 7 seguintes são contadas, não
        // censuradas em silêncio.
        assert!(snap.contains("Sleep #2"), "{snap}");
        assert!(!snap.contains("Sleep #9"), "{snap}");
        assert!(
            snap.contains("suprimidos pelo teto") && snap.contains("hle_milestone=7"),
            "{snap}"
        );
        diag_clear();
        assert!(!diag_snapshot().contains("suprimidos"));
    }
}
