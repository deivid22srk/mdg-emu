//! Afinidade opt-in da thread do emulador — frente perf4-affinity.
//!
//! Questão: onde a thread do JIT realmente roda no Snapdragon 888+ do
//! usuário (1× Cortex-X1 + 3× A78 + 4× A55)? O EAS/schedutil pode pôr o
//! JIT no little core sem nenhum throttling — é o falso positivo clássico
//! de "é térmica" (hipótese B do relatório de hardware, perf3). Este
//! módulo dá o meio de testar a hipótese: fixar a thread do emulador num
//! conjunto de núcleos e provar com `sched_getcpu` onde ela ficou.
//!
//! Como usar (opt-in, nunca default):
//!
//! - `EMU_AFFINITY=prime` — o núcleo de maior `cpuinfo_max_freq` (o X1,
//!   cpu7 no 888+; identificado por frequência, não por número fixo).
//! - `EMU_AFFINITY=big` — núcleos com `cpuinfo_max_freq` ≥ 2,0 GHz
//!   (A78 + X1 no 888+).
//! - `EMU_AFFINITY=little` — núcleos com frequência máxima conhecida
//!   abaixo de 2,0 GHz (A55 no 888+). Serve para o teste reverso.
//! - `EMU_AFFINITY=7` / `4-7` / `4,5,6,7` — lista explícita de núcleos.
//! - Ausente, vazio ou `off` — nada acontece (custo zero, comportamento
//!   idêntico). É o default: afinidade dura tira flexibilidade do
//!   scheduler e pode piorar termicamente (prender tudo no X1 aquece o
//!   X1); só vira default com prova medida no celular.
//!
//! No Android a afinidade faz-se com `sched_setaffinity(tid, …)` — NÃO
//! `pthread_setaffinity_np`, que no Android tem semântica diferente
//! (a libuv trata Android explicitamente com
//! `sched_setaffinity(pthread_gettid_np(…))`).
//!
//! Segurança: qualquer falha (núcleo inexistente, sysfs sem cpufreq,
//! `sched_setaffinity` recusado) devolve um relatório de falha e o jogo
//! segue SEM afinidade — nunca aborta, nunca trava. A pinagem é
//! verificada (`sched_getaffinity` + `sched_getcpu`) e o relatório diz
//! onde a thread ficou de fato, não onde foi pedida.
//!
//! O módulo é Unix-only; fora do Unix `apply_from_env`/`apply_spec`
//! devolvem `None` (sem afinidade, sem erro).

use std::collections::BTreeMap;

/// Núcleos online e a frequência máxima conhecida de cada um (kHz, de
/// `cpuinfo_max_freq`; 0 = desconhecida / sem cpufreq).
#[derive(Debug, Default, Clone)]
pub struct Topology {
    /// Núcleos online, em ordem crescente.
    pub online: Vec<u32>,
    /// Frequência máxima por núcleo (só os que têm cpufreq).
    pub max_freq_khz: BTreeMap<u32, u64>,
}

impl Topology {
    /// Frequência máxima conhecida de um núcleo (0 = desconhecida).
    pub fn freq_of(&self, cpu: u32) -> u64 {
        self.max_freq_khz.get(&cpu).copied().unwrap_or(0)
    }
}

/// Resultado de uma tentativa de afinidade (pedido ou não).
#[derive(Debug, Clone)]
pub struct AffinityReport {
    /// O que foi pedido (`"prime"`, `"7"`, …).
    pub spec: String,
    /// Núcleos resolvidos (vazio se não resolveu).
    pub cpus: Vec<u32>,
    /// `true` se a pinagem foi aplicada e verificada.
    pub applied: bool,
    /// Uma linha legível: o que foi feito e onde a thread ficou.
    pub detail: String,
}

impl std::fmt::Display for AffinityReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

/// Limiar big/little em kHz: A55 = 1,8 GHz, A78 = 2,42 GHz, X1 = 2,995 GHz
/// no 888+. 2,0 GHz separa os dois grupos com folga nos dois lados.
pub const BIG_MIN_KHZ: u64 = 2_000_000;

/// Lê uma lista de núcleos no formato sysfs (`"0-7"`, `"0-3,5-7"`).
/// Itens inválidos são ignorados; lista vazia = `Vec` vazio.
pub fn parse_cpu_list(s: &str) -> Vec<u32> {
    let mut out = Vec::new();
    for item in s.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        if let Some((a, b)) = item.split_once('-') {
            if let (Ok(a), Ok(b)) = (a.trim().parse::<u32>(), b.trim().parse::<u32>()) {
                if a <= b {
                    for cpu in a..=b {
                        if !out.contains(&cpu) {
                            out.push(cpu);
                        }
                    }
                }
            }
        } else if let Ok(cpu) = item.parse::<u32>() {
            if !out.contains(&cpu) {
                out.push(cpu);
            }
        }
    }
    out.sort_unstable();
    out
}

/// Resolve uma especificação (`prime`/`big`/`little`/lista) contra a
/// topologia. `Err` = não dá para resolver (nada aplicado).
pub fn resolve(spec: &str, topo: &Topology) -> Result<Vec<u32>, String> {
    let spec = spec.trim().to_ascii_lowercase();
    match spec.as_str() {
        "prime" => {
            let max = topo
                .online
                .iter()
                .map(|&c| topo.freq_of(c))
                .max()
                .unwrap_or(0);
            if max == 0 {
                return Err(
                    "prime: nenhum cpuinfo_max_freq legível — não dá para identificar o \
                     núcleo prime; use lista explícita (ex.: EMU_AFFINITY=7)"
                        .to_string(),
                );
            }
            Ok(topo
                .online
                .iter()
                .copied()
                .filter(|&c| topo.freq_of(c) == max)
                .collect())
        }
        "big" => {
            let cpus: Vec<u32> = topo
                .online
                .iter()
                .copied()
                .filter(|&c| topo.freq_of(c) >= BIG_MIN_KHZ)
                .collect();
            if cpus.is_empty() {
                return Err(
                    "big: nenhum núcleo com cpuinfo_max_freq >= 2,0 GHz (sem cpufreq?)"
                        .to_string(),
                );
            }
            Ok(cpus)
        }
        "little" => {
            let cpus: Vec<u32> = topo
                .online
                .iter()
                .copied()
                .filter(|&c| {
                    let f = topo.freq_of(c);
                    f > 0 && f < BIG_MIN_KHZ
                })
                .collect();
            if cpus.is_empty() {
                return Err(
                    "little: nenhum núcleo com cpuinfo_max_freq < 2,0 GHz (sem cpufreq?)"
                        .to_string(),
                );
            }
            Ok(cpus)
        }
        _ => {
            let mut cpus = parse_cpu_list(&spec);
            if cpus.is_empty() {
                return Err(format!(
                    "valor inválido {spec:?} (use prime|big|little|N|N-M|lista, ex.: 7 ou 4-7)"
                ));
            }
            cpus.retain(|c| topo.online.contains(c));
            if cpus.is_empty() {
                return Err(format!(
                    "nenhum núcleo de {spec:?} está online (online: {:?})",
                    topo.online
                ));
            }
            Ok(cpus)
        }
    }
}

/// Bits de uma `cpu_set_t` no Linux (128 bytes = 1024 núcleos). O libc
/// não expõe `CPU_SETSIZE` para Linux — deriva do tamanho do tipo.
#[cfg(unix)]
const CPU_SET_BITS: u32 = (std::mem::size_of::<libc::cpu_set_t>() * 8) as u32;

#[cfg(unix)]
fn read_online() -> Vec<u32> {
    // `/sys/devices/system/cpu/online` ("0-7") é a fonte canônica;
    // sem ele, usa a máscara de afinidade atual do processo.
    if let Ok(s) = std::fs::read_to_string("/sys/devices/system/cpu/online") {
        let cpus = parse_cpu_list(&s);
        if !cpus.is_empty() {
            return cpus;
        }
    }
    let mut set: libc::cpu_set_t = unsafe { std::mem::zeroed() };
    unsafe { libc::CPU_ZERO(&mut set) };
    if unsafe {
        libc::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut set)
    } == 0
    {
        let mut cpus = Vec::new();
        for cpu in 0..CPU_SET_BITS {
            if unsafe { libc::CPU_ISSET(cpu as usize, &set) } {
                cpus.push(cpu);
            }
        }
        if !cpus.is_empty() {
            return cpus;
        }
    }
    vec![0]
}

#[cfg(unix)]
fn read_max_freq(cpu: u32) -> u64 {
    std::fs::read_to_string(format!(
        "/sys/devices/system/cpu/cpu{cpu}/cpufreq/cpuinfo_max_freq"
    ))
    .ok()
    .and_then(|v| v.trim().parse::<u64>().ok())
    .unwrap_or(0)
}

/// Topologia real da máquina (sysfs + afinidade atual). Nunca falha:
/// sem sysfs, `online` vem da máscara atual e as frequências ficam 0
/// (e `prime`/`big`/`little` passam a ser "não resolvível" — só a lista
/// explícita funciona).
#[cfg(unix)]
pub fn read_topology() -> Topology {
    let online = read_online();
    let mut max_freq_khz = BTreeMap::new();
    for &cpu in &online {
        let f = read_max_freq(cpu);
        if f > 0 {
            max_freq_khz.insert(cpu, f);
        }
    }
    Topology {
        online,
        max_freq_khz,
    }
}

#[cfg(not(unix))]
pub fn read_topology() -> Topology {
    Topology::default()
}

/// Aplica a máscara à thread atual (`sched_setaffinity(0, …)`) e
/// verifica: devolve `(máscara permitida após, núcleo atual)` ou o
/// errno. A thread que chama é a que fica presa — chamar na thread do
/// emulador (CLI: a main; JNI: a thread do `nativeStart`).
#[cfg(unix)]
pub fn apply(cpus: &[u32]) -> Result<(Vec<u32>, u32), String> {
    let mut set: libc::cpu_set_t = unsafe { std::mem::zeroed() };
    unsafe { libc::CPU_ZERO(&mut set) };
    for &cpu in cpus {
        unsafe { libc::CPU_SET(cpu as usize, &mut set) };
    }
    let rc = unsafe {
        libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set)
    };
    if rc != 0 {
        return Err(format!(
            "sched_setaffinity falhou: {}",
            std::io::Error::last_os_error()
        ));
    }
    let mut cur: libc::cpu_set_t = unsafe { std::mem::zeroed() };
    unsafe { libc::CPU_ZERO(&mut cur) };
    let rc = unsafe {
        libc::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut cur)
    };
    if rc != 0 {
        return Err(format!(
            "sched_getaffinity falhou: {}",
            std::io::Error::last_os_error()
        ));
    }
    let mut allowed = Vec::new();
    for cpu in 0..CPU_SET_BITS {
        if unsafe { libc::CPU_ISSET(cpu as usize, &cur) } {
            allowed.push(cpu);
        }
    }
    Ok((allowed, unsafe { libc::sched_getcpu() } as u32))
}

#[cfg(not(unix))]
pub fn apply(_cpus: &[u32]) -> Result<(Vec<u32>, u32), String> {
    Err("afinidade não suportada nesta plataforma".to_string())
}

fn fmt_cpus(cpus: &[u32]) -> String {
    format!(
        "[{}]",
        cpus
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>()
            .join(",")
    )
}

/// Aplica uma especificação (`prime`/`big`/`little`/lista) à thread
/// atual. `None` = especificação vazia ou `off` (nada a fazer — é o
/// default). `Some(relatório)` nos demais casos, com `applied=false`
/// quando não resolveu ou não aplicou (o jogo segue sem afinidade).
pub fn apply_spec(spec: &str) -> Option<AffinityReport> {
    let spec = spec.trim().to_string();
    if spec.is_empty() || spec.eq_ignore_ascii_case("off") {
        return None;
    }
    let topo = read_topology();
    match resolve(&spec, &topo) {
        Err(e) => Some(AffinityReport {
            detail: format!("affinity {spec}: NÃO aplicada — {e}"),
            spec,
            cpus: Vec::new(),
            applied: false,
        }),
        Ok(cpus) => match apply(&cpus) {
            Err(e) => Some(AffinityReport {
                detail: format!(
                    "affinity {spec}: NÃO aplicada — {} (pedido {})",
                    e,
                    fmt_cpus(&cpus)
                ),
                spec,
                cpus,
                applied: false,
            }),
            Ok((allowed, now)) => Some(AffinityReport {
                detail: format!(
                    "affinity {spec}: cpus={} ok, allowed={}, agora cpu{now}",
                    fmt_cpus(&cpus),
                    fmt_cpus(&allowed),
                ),
                spec,
                cpus,
                applied: true,
            }),
        },
    }
}

/// Lê `EMU_AFFINITY` e aplica à thread atual. `None` = variável ausente,
/// vazia ou `off` (default: sem afinidade). Unix-only; fora do Unix
/// devolve `None` sempre.
pub fn apply_from_env() -> Option<AffinityReport> {
    #[cfg(unix)]
    {
        match std::env::var("EMU_AFFINITY") {
            Ok(spec) => apply_spec(&spec),
            Err(_) => None,
        }
    }
    #[cfg(not(unix))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topo_888() -> Topology {
        // Snapdragon 888+: 0-3 A55 1,8 GHz, 4-6 A78 2,42 GHz, 7 X1 2,995 GHz.
        let mut t = Topology {
            online: (0..8).collect(),
            max_freq_khz: BTreeMap::new(),
        };
        for c in 0..4 {
            t.max_freq_khz.insert(c, 1_800_000);
        }
        for c in 4..7 {
            t.max_freq_khz.insert(c, 2_420_000);
        }
        t.max_freq_khz.insert(7, 2_995_000);
        t
    }

    #[test]
    fn parse_lista_sysfs() {
        assert_eq!(parse_cpu_list("0-7"), vec![0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(parse_cpu_list("0-3,5-7"), vec![0, 1, 2, 3, 5, 6, 7]);
        assert_eq!(parse_cpu_list("7"), vec![7]);
        assert_eq!(parse_cpu_list("4,5,6,7"), vec![4, 5, 6, 7]);
        assert_eq!(parse_cpu_list(" 4 - 7 "), vec![4, 5, 6, 7]);
        assert_eq!(parse_cpu_list(""), Vec::<u32>::new());
        assert_eq!(parse_cpu_list("abc"), Vec::<u32>::new());
        assert_eq!(parse_cpu_list("7-4"), Vec::<u32>::new());
    }

    #[test]
    fn resolve_prime_e_o_de_maior_freq() {
        assert_eq!(resolve("prime", &topo_888()), Ok(vec![7]));
        assert_eq!(resolve("PRIME", &topo_888()), Ok(vec![7]));
    }

    #[test]
    fn resolve_big_e_little_pelo_limiar() {
        assert_eq!(resolve("big", &topo_888()), Ok(vec![4, 5, 6, 7]));
        assert_eq!(resolve("little", &topo_888()), Ok(vec![0, 1, 2, 3]));
    }

    #[test]
    fn resolve_lista_explicita_respeita_online() {
        assert_eq!(resolve("7", &topo_888()), Ok(vec![7]));
        assert_eq!(resolve("4-7", &topo_888()), Ok(vec![4, 5, 6, 7]));
        assert_eq!(resolve("4,5,6,7", &topo_888()), Ok(vec![4, 5, 6, 7]));
        assert!(resolve("9", &topo_888()).is_err());
        assert!(resolve("banana", &topo_888()).is_err());
    }

    #[test]
    fn resolve_prime_sem_cpufreq_e_erro() {
        let t = Topology {
            online: (0..8).collect(),
            max_freq_khz: BTreeMap::new(),
        };
        assert!(resolve("prime", &t).is_err());
        assert!(resolve("big", &t).is_err());
        // Lista explícita funciona sem cpufreq.
        assert_eq!(resolve("3", &t), Ok(vec![3]));
    }

    #[test]
    fn apply_spec_vazio_e_off_nao_fazem_nada() {
        assert!(apply_spec("").is_none());
        assert!(apply_spec("   ").is_none());
        assert!(apply_spec("off").is_none());
        assert!(apply_spec("OFF").is_none());
    }

    #[test]
    fn apply_spec_invalido_devolve_relatorio_sem_aplicar() {
        let rep = apply_spec("banana").expect("relatório");
        assert!(!rep.applied);
        assert!(rep.detail.contains("NÃO aplicada"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn pinar_no_cpu0_prende_a_thread() {
        // Prova do mecanismo: após `apply(&[0])`, `sched_getcpu` só
        // devolve 0. Restaura a máscara original no fim (o teste roda
        // numa thread do runner; a pinagem é por thread, não por processo).
        let mut orig: libc::cpu_set_t = unsafe { std::mem::zeroed() };
        unsafe { libc::CPU_ZERO(&mut orig) };
        assert_eq!(
            unsafe {
                libc::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut orig)
            },
            0
        );
        let (allowed, now) = apply(&[0]).expect("apply cpu0");
        assert_eq!(allowed, vec![0]);
        assert_eq!(now, 0);
        for _ in 0..500 {
            assert_eq!(unsafe { libc::sched_getcpu() }, 0);
        }
        // Restaura (mesmo que uma asserção acima falhe, o runner morre
        // com a thread — a máscara é por thread e não vaza).
        assert_eq!(
            unsafe {
                libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &orig)
            },
            0
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn topologia_real_tem_pelo_menos_um_nucleo() {
        let t = read_topology();
        assert!(!t.online.is_empty());
    }
}
