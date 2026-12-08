//! Execução de blocos JIT: aloca memória executável, escreve o código e chama.
//!
//! Só funciona no host **aarch64** (é o JIT x86→AArch64). Em outras
//! arquiteturas, o `Jit` é um stub que sempre faz *bailout* (o interpretador
//! assume), o que mantém o crate compilável em qualquer máquina.

use emu_api::cpu::Registers;

use crate::block::translate;
use crate::block::{
    KIND_ADD, KIND_DEC, KIND_IMUL, KIND_INC, KIND_LOGIC, KIND_SHIFT_SAR, KIND_SHIFT_SHL,
    KIND_SHIFT_SHR, KIND_SUB,
};

/// Erro do JIT.
#[derive(Debug)]
pub enum JitError {
    /// O bloco não pôde ser traduzido.
    Unsupported,
    /// Falha ao alocar memória executável.
    Alloc,
}

/// Um bloco traduzido residente em memória executável.
struct Compiled {
    /// Endereço do código.
    ptr: *mut u8,
    /// Quantas instruções x86 o bloco cobre (contabilidade do orçamento).
    insn_count: u32,
    /// Quantos bytes x86 o bloco cobre (estatística).
    #[allow(dead_code)]
    x86_len: u32,
    /// Escreve memória? (blocos assim são pulados na verificação diferencial).
    writes_mem: bool,
    /// Toca memória (lê ou escreve)? (pulado na verificação diferencial).
    touches_mem: bool,
    /// `eip` x86 onde o bloco começa (chave do cache).
    eip: u32,
    /// Época de escrita da página do código na compilação (auto-patch).
    page_epoch: u32,
    /// Cache do `sets_flags` do bloco (para a conversão de flags no host).
    sets_flags: bool,
}

/// Cache de blocos + execução.
pub struct Jit {
    blocks: Vec<Compiled>,
    /// Cache direto `eip -> índice em `blocks`` (tabela de tamanho fixo,
    /// indexada por um hash do `eip`). Evita o custo de um `HashMap`.
    table: Vec<u32>,
    /// Chunks de memória executável: `(base, tamanho)`.
    ///
    /// O código gerado é alocado num *bump allocator* sobre chunks grandes
    /// (1 MiB). Antes cada bloco fazia seu próprio `mmap` de 4 KiB — com ~1,6
    /// instrução por bloco isso virava **gigabytes** de RSS e derrubava o
    /// processo/SO. Agora os blocos compartilham poucos chunks.
    #[cfg(target_arch = "aarch64")]
    chunks: Vec<(*mut u8, usize)>,
    /// Offset livre dentro do chunk atual.
    #[cfg(target_arch = "aarch64")]
    chunk_used: usize,
    enabled: bool,
}

/// Tamanho de cada chunk de código (1 MiB: cabe ~65 mil blocos pequenos).
#[cfg(target_arch = "aarch64")]
const CHUNK_SIZE: usize = 1 << 20;
/// Alinhamento de cada bloco dentro do chunk.
#[cfg(target_arch = "aarch64")]
const BLOCK_ALIGN: usize = 16;
/// Teto de blocos vivos antes de limpar o cache.
///
/// Com ~2 instruções por bloco, o jogo gera milhões de blocos; sem teto o RSS
/// cresceria sem parar. Ao atingir o teto, o cache é invalidado (os chunks são
/// liberados e os blocos recompilados sob demanda) — mantém a memória limitada
/// com custo só de recompilação.
const MAX_BLOCKS: usize = 400_000;

/// Tamanho da tabela de cache direto (potência de 2).
const CACHE_SLOTS: usize = 16384;
/// Valor sentinela "vazio" na tabela.
const CACHE_EMPTY: u32 = u32::MAX;

/// Contexto de retorno usado pelo handler de SIGSEGV: `jmp_save` grava aqui e
/// o handler faz `jmp_back` para cá. Só é válido durante `try_run`.
/// 512 bytes: folga para o `jmp_buf` do bionic (o da glibc tem 192).
#[cfg(target_arch = "aarch64")]
static mut JMP_BUF: [u8; 512] = [0; 512];
/// Profundidade de execução JIT (o handler só age se > 0).
#[cfg(target_arch = "aarch64")]
static mut JIT_ACTIVE: u32 = 0;

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    // A glibc não exporta o símbolo `sigsetjmp`: no <setjmp.h> ele é uma
    // macro para `__sigsetjmp`, que é o símbolo real em libc.so.6. Sem o
    // link_name o link falha em AArch64 (só aparece lá, porque este bloco
    // é cfg(aarch64) — em x86_64 nem é compilado).
    // No Android este caminho NÃO é usado (ver `jmp_save`/`jmp_back`): o
    // bionic não exporta `__sigsetjmp` e a .so nem carrega no celular
    // (dlopen: cannot locate symbol "__sigsetjmp").
    #[cfg(not(target_os = "android"))]
    #[link_name = "__sigsetjmp"]
    fn sigsetjmp(env: *mut libc::c_void, savemask: libc::c_int) -> libc::c_int;
    #[cfg(not(target_os = "android"))]
    fn siglongjmp(env: *mut libc::c_void, val: libc::c_int) -> !;
    // Android: o bionic exporta `setjmp`/`longjmp` (símbolos simples), mas
    // não `__sigsetjmp` — ver `jmp_save`. (O crate `libc` não expõe
    // `setjmp`/`longjmp`, por isso são declarados aqui.)
    #[cfg(target_os = "android")]
    fn setjmp(env: *mut libc::c_void) -> libc::c_int;
    #[cfg(target_os = "android")]
    fn longjmp(env: *mut libc::c_void, val: libc::c_int) -> !;
}

/// Salva o contexto de retorno do handler de SIGSEGV (`sigsetjmp(jb, 0)`).
/// No Android usa o `setjmp` puro: o bionic não exporta `__sigsetjmp`, e
/// savemask=0 é exatamente a semântica do `setjmp` (não salva a máscara de
/// sinais). O buffer é zerado, então `siglongjmp` também nunca restauraria
/// máscara — `setjmp`/`longjmp` são semanticamente idênticos aqui.
#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn jmp_save(jb: *mut libc::c_void) -> libc::c_int {
    #[cfg(target_os = "android")]
    unsafe {
        setjmp(jb)
    }
    #[cfg(not(target_os = "android"))]
    unsafe {
        sigsetjmp(jb, 0)
    }
}

/// Retorna ao contexto salvo por `jmp_save` (`siglongjmp(jb, val)`; no
/// Android, `longjmp` — ver `jmp_save`).
#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn jmp_back(jb: *mut libc::c_void, val: libc::c_int) -> ! {
    #[cfg(target_os = "android")]
    unsafe {
        longjmp(jb, val)
    }
    #[cfg(not(target_os = "android"))]
    unsafe {
        siglongjmp(jb, val)
    }
}

/// Handler de SIGSEGV/SIGBUS durante a execução JIT.
#[cfg(target_arch = "aarch64")]
extern "C" fn jit_sigsegv(_sig: libc::c_int, _info: *mut libc::siginfo_t, _ctx: *mut libc::c_void) {
    // SAFETY: `JMP_BUF`/`JIT_ACTIVE` são estáticos do processo; a leitura é
    // atômica o suficiente para um sinal síncrono na mesma thread.
    unsafe {
        if JIT_ACTIVE > 0 {
            JIT_ACTIVE = 0;
            jmp_back(std::ptr::addr_of_mut!(JMP_BUF) as *mut libc::c_void, 1);
        }
    }
    // Fault fora do JIT: restaura o comportamento padrão (aborta).
    unsafe {
        libc::signal(libc::SIGSEGV, libc::SIG_DFL);
        libc::signal(libc::SIGBUS, libc::SIG_DFL);
    }
}

impl Default for Jit {
    fn default() -> Self {
        Self::new()
    }
}

/// Índice na tabela de cache para um `eip`.
fn slot(eip: u32) -> usize {
    // Mistura o `eip` para espalhar melhor (endereços alinhados).
    ((eip >> 1) ^ (eip >> 13)) as usize & (CACHE_SLOTS - 1)
}

/// `true` se este dispositivo/host permite executar memória gerada.
///
/// Muitos aparelhos Android bloqueiam JIT de apps (SELinux/execmem): mapear a
/// memória funciona, mas executá-la dispara SIGSEGV/SIGBUS/SIGILL. Em vez de
/// arriscar o processo, fazemos a sondagem num **processo filho** (`fork`): o
/// filho tenta executar um bloco mínimo; se ele morrer por sinal, o pai
/// detecta no `waitpid` e conclui que o JIT não é suportado.
#[cfg(target_arch = "aarch64")]
pub fn probe_exec_support() -> bool {
    // No Android o `fork` pode falhar por restrições do aparelho; nesse caso
    // arriscamos a sondagem no próprio processo (o handler de SIGSEGV do JIT já
    // devolve ao interpretador, então um fault aqui não derruba o app).
    // SAFETY: fork/waitpid/_exit são seguros aqui; o filho só faz mmap+call.
    unsafe {
        let pid = libc::fork();
        if pid == 0 {
            // Processo filho: tenta executar; _exit evita atexit/flush.
            let ok = child_probe();
            libc::_exit(if ok { 0 } else { 1 });
        } else if pid > 0 {
            let mut status: libc::c_int = 0;
            libc::waitpid(pid, &mut status, 0);
            let exited = libc::WIFEXITED(status);
            let code = libc::WEXITSTATUS(status);
            exited && code == 0
        } else {
            // `fork` falhou (comum em apps Android restritos): não arriscamos
            // executar memória não mapeada no processo principal. O JIT fica
            // desligado e o interpretador assume (a UI mostra o fallback).
            false
        }
    }
}

/// Executa um bloco mínimo num processo separado. Devolve `true` se rodou.
#[cfg(target_arch = "aarch64")]
fn child_probe() -> bool {
    // SAFETY: mmap/mprotect/munmap do próprio processo filho.
    unsafe {
        let mem = libc::mmap(
            std::ptr::null_mut(),
            4096,
            libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        );
        if mem == libc::MAP_FAILED {
            return false;
        }
        let w = mem as *mut u32;
        std::ptr::write_unaligned(w, 0xD2800020); // mov x0, #1
        std::ptr::write_unaligned(w.add(1), 0xD65F03C0); // ret (X30)
                                                         // No arm64 o `mprotect` **não** invalida o cache de instruções de forma
                                                         // confiável; sem o flush I/D a execução é não-determinística
                                                         // (SIGILL/SIGBUS intermitentes). Flushamos a faixa antes de chamar.
        flush_icache(mem as *mut u8, 4096);
        let f: unsafe extern "C" fn() -> u64 = std::mem::transmute(mem);
        let r = f();
        libc::munmap(mem, 4096);
        r == 1
    }
}

/// Flush de coerência I/D da faixa `[p, p+len)` (`dc cvau` + `dsb ish` +
/// `ic ivau` + `dsb ish` + `isb`). Sem ele, código recém-escrito pode ser
/// buscado de um cache desatualizado — o que produz falhas intermitentes.
///
/// # Safety
/// `p` deve apontar para uma faixa mapeada com pelo menos `len` bytes que o
/// chamador possui.
#[cfg(target_arch = "aarch64")]
pub unsafe fn flush_icache(p: *mut u8, len: usize) {
    let start = p as usize & !63;
    let end = (p as usize + len + 63) & !63;
    // SAFETY: `dc cvau`/`ic ivau`/`dsb`/`isb` não acessam memória do host; o
    // chamador garante que a faixa é válida.
    unsafe {
        let mut a = start;
        while a < end {
            core::arch::asm!("dc cvau, {x}", x = in(reg) a, options(nostack, preserves_flags));
            a += 64;
        }
        core::arch::asm!("dsb ish", options(nostack, preserves_flags));
        let mut a = start;
        while a < end {
            core::arch::asm!("ic ivau, {x}", x = in(reg) a, options(nostack, preserves_flags));
            a += 64;
        }
        core::arch::asm!("dsb ish", options(nostack, preserves_flags));
        core::arch::asm!("isb", options(nostack, preserves_flags));
    }
}

/// Stub: outras arquiteturas não têm JIT AArch64.
#[cfg(not(target_arch = "aarch64"))]
pub fn probe_exec_support() -> bool {
    false
}

impl Jit {
    /// Cria o JIT desabilitado (ligado com [`Jit::enable`]).
    pub fn new() -> Self {
        Self {
            blocks: Vec::new(),
            table: vec![CACHE_EMPTY; CACHE_SLOTS],
            #[cfg(target_arch = "aarch64")]
            chunks: Vec::new(),
            #[cfg(target_arch = "aarch64")]
            chunk_used: CHUNK_SIZE,
            enabled: false,
        }
    }

    /// Liga/desliga o JIT em tempo de execução.
    ///
    /// Ao ligar, antes disso faz uma **sondagem**: se o dispositivo não permitir
    /// executar memória gerada (JIT bloqueado por SELinux/execmem), o JIT fica
    /// desligado e o interpretador assume — sem travar o processo.
    pub fn enable(&mut self, on: bool) {
        self.enabled = on && probe_exec_support();
    }

    /// Força o estado do JIT sem sondar (testes/diagnóstico).
    pub fn set_enabled_raw(&mut self, on: bool) {
        self.enabled = on;
    }

    /// Se o JIT está ativo.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Número de blocos compilados (estatística).
    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    /// Número de chunks de código (estatística; deve ficar pequeno).
    #[cfg(target_arch = "aarch64")]
    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }

    /// Stub em outras arquiteturas: sem chunks de código, mas o método precisa
    /// existir para o teste de alocação compilar em x86_64 (ele só executa
    /// sob `MDG_JIT_EXEC=1` num host aarch64).
    #[cfg(not(target_arch = "aarch64"))]
    pub fn chunk_count(&self) -> usize {
        0
    }

    /// Média de instruções x86 por bloco (eficiência da tradução).
    pub fn average_insn_per_block(&self) -> f64 {
        if self.blocks.is_empty() {
            return 0.0;
        }
        let total: u64 = self.blocks.iter().map(|b| b.insn_count as u64).sum();
        total as f64 / self.blocks.len() as f64
    }

    /// O bloco que começa em `eip` (se já compilado) escreve memória?
    ///
    /// Usado pelo verificador diferencial: blocos que escrevem não podem ser
    /// comparados reexecutando o interpretador sobre a memória já alterada.
    pub fn entry_touches_mem(&self, eip: u32) -> bool {
        let s = slot(eip);
        let cached = self.table[s];
        if cached == CACHE_EMPTY {
            return false;
        }
        let c = &self.blocks[cached as usize];
        c.eip == eip && c.touches_mem
    }

    /// O bloco que começa em `eip` (se já compilado) escreve memória?
    pub fn entry_writes_mem(&self, eip: u32) -> bool {
        let s = slot(eip);
        let cached = self.table[s];
        if cached == CACHE_EMPTY {
            return false;
        }
        let c = &self.blocks[cached as usize];
        c.eip == eip && c.writes_mem
    }

    /// O bloco em `eip` já está compilado e válido para esta `page_epoch`?
    ///
    /// Permite que o chamador **pule a cópia de 64 bytes** de código x86 no
    /// caminho quente: se já está em cache, os bytes não são usados.
    pub fn is_cached(&self, eip: u32, page_epoch: u32) -> bool {
        let s = slot(eip);
        let cached = self.table[s];
        if cached == CACHE_EMPTY {
            return false;
        }
        let c = &self.blocks[cached as usize];
        c.eip == eip && c.page_epoch == page_epoch
    }

    /// Limpa o cache (invalidação: memória executável foi modificada).
    pub fn invalidate(&mut self) {
        for v in self.table.iter_mut() {
            *v = CACHE_EMPTY;
        }
        #[cfg(target_arch = "aarch64")]
        {
            for (base, len) in self.chunks.drain(..) {
                // SAFETY: cada chunk foi mapeado por nós com este tamanho.
                unsafe {
                    libc::munmap(base as *mut libc::c_void, len);
                }
            }
            self.chunk_used = CHUNK_SIZE;
        }
        self.blocks.clear();
    }

    /// Tenta executar o bloco em `eip`. Devolve `true` se executou (e o número
    /// de bytes x86 cobertos em `covered`).
    /// # Safety
    /// `mem_base` deve ser a base da memória do guest e o JIT precisa ter sido
    /// habilitado com sucesso (`probe_exec_support`).
    #[cfg(target_arch = "aarch64")]
    pub unsafe fn try_run(
        &mut self,
        regs: &mut Registers,
        mem_base: *mut u8,
        bytes: &[u8],
        covered: &mut u32,
        bailout: &mut bool,
        page_epoch: u32,
    ) -> Result<bool, JitError> {
        *bailout = false;
        if !self.enabled {
            return Ok(false);
        }
        // Teto de memória: ao atingir `MAX_BLOCKS`, limpa o cache (libera os
        // chunks e recompila sob demanda). Chamado entre blocos, antes de
        // executar, então nenhum ponteiro de código está em uso.
        if self.blocks.len() >= MAX_BLOCKS {
            self.invalidate();
        }
        // Acerto no cache: mesmo `eip` → executa sem re-traduzir.
        //
        // Não revalidamos os bytes a cada execução (o custo dominaria o ganho).
        // Automodificação de `.text` é rara e o `Jit::invalidate` cobre o caso
        // controlado; o verificador diferencial (EMU_JIT_VERIFY) pega qualquer
        // divergência.
        let s = slot(regs.eip);
        let cached = self.table[s];
        if cached != CACHE_EMPTY {
            let c = &self.blocks[cached as usize];
            if c.eip == regs.eip {
                // Revalida por *época de escrita da página*: o jogo instala
                // rotinas que **se autopatcham** em tempo de execução. Sem esta
                // checagem o cache executaria código velho (fault em 0x5614e4).
                // O contador é barato (uma leitura por acerto de cache) e só
                // invalida quando a página realmente recebeu escrita.
                if c.page_epoch == page_epoch {
                    let ptr = c.ptr;
                    let insn_count = c.insn_count;
                    let sets_flags = c.sets_flags;
                    let writes_mem = c.writes_mem;
                    let touches_mem = c.touches_mem;
                    return unsafe {
                        self.run_block(
                            ptr,
                            insn_count,
                            sets_flags,
                            writes_mem,
                            touches_mem,
                            regs,
                            mem_base,
                            covered,
                            bailout,
                        )
                    };
                }
                // Código mudou: descarta a entrada do cache e traduz de novo.
                self.table[s] = CACHE_EMPTY;
            }
        }
        // Erro na tradução → interpretador.
        let blk = match translate(bytes, regs.eip, regs) {
            Ok(b) => b,
            Err(_) => return Ok(false),
        };
        if blk.code.is_empty() {
            return Ok(false);
        }
        let idx = self.compile(
            &blk.code,
            regs.eip,
            blk.insn_count,
            blk.x86_len,
            blk.writes_mem,
            blk.touches_mem,
            page_epoch,
            blk.sets_flags,
        )?;
        self.table[s] = idx as u32;
        let (ptr, insn_count, sets_flags, writes_mem, touches_mem) = {
            let c = &self.blocks[idx];
            (
                c.ptr,
                c.insn_count,
                c.sets_flags,
                c.writes_mem,
                c.touches_mem,
            )
        };
        unsafe {
            self.run_block(
                ptr,
                insn_count,
                sets_flags,
                writes_mem,
                touches_mem,
                regs,
                mem_base,
                covered,
                bailout,
            )
        }
    }

    /// Executa um bloco já compilado e sincroniza os registradores.
    #[cfg(target_arch = "aarch64")]
    #[allow(clippy::too_many_arguments)]
    unsafe fn run_block(
        &mut self,
        ptr: *mut u8,
        insn_count: u32,
        sets_flags: bool,
        writes_mem: bool,
        touches_mem: bool,
        regs: &mut Registers,
        mem_base: *mut u8,
        covered: &mut u32,
        bailout: &mut bool,
    ) -> Result<bool, JitError> {
        let mut regarray = regs_to_array(regs);
        // `X1` = base da memória do guest; `X2` = ponteiro para o `fs_base`
        // (endereço da base de memória + `fs_base` do guest).
        let fs_ptr = unsafe { mem_base.add(regs.fs_base as usize) };
        // SAFETY: `ptr` é código AArch64 válido já compilado; os ponteiros
        // apontam para memória viva do processo.
        let f: unsafe extern "C" fn(*mut u32, *mut u8, *mut u8) =
            unsafe { std::mem::transmute(ptr) };
        let jb = std::ptr::addr_of_mut!(JMP_BUF) as *mut libc::c_void;
        // Só precisa do `setjmp` (e do contador global) se o bloco acessa
        // memória do guest; blocos puramente de registrador/imediato não podem
        // gerar SIGSEGV. Isso evita o custo do `sigsetjmp` no caminho quente.
        let faulted = if touches_mem {
            // SAFETY: o buffer é estático e só usado nesta thread; o handler faz
            // `jmp_back` para cá se o código gerado tocar memória inválida.
            unsafe {
                JIT_ACTIVE = 1;
                if jmp_save(jb) != 0 {
                    JIT_ACTIVE = 0;
                    true
                } else {
                    f(regarray.as_mut_ptr(), mem_base, fs_ptr);
                    JIT_ACTIVE = 0;
                    false
                }
            }
        } else {
            unsafe { f(regarray.as_mut_ptr(), mem_base, fs_ptr) };
            false
        };
        if faulted {
            // Precise resume (§2 do design em
            // `out/validate-render/jit-speed-findings.md`): o código gerado
            // já gravou no array o estado parcial — os registradores das
            // instruções anteriores ao acesso que faltou e o slot 13
            // (`W_FAULT_INFO`) com `(delta << 6) | count`: `delta` = offset
            // em bytes da instrução que faltou a partir do início do bloco,
            // `count` = instruções já completadas antes dela. Sincroniza
            // tudo e devolve `bailout`; o chamador conta o prefixo e o
            // interpretador retoma na instrução exata (levantando o
            // `MemoryFault` se ela mesma for inválida). As flags vêm dos
            // metadados do array (nunca do `NZCV`, perdido no `longjmp`); se
            // nenhum flag-setter executou ainda, o tipo é 0 e a conversão é
            // um no-op.
            // `regs.eip` após `array_to_regs` é o eip de entrada do bloco
            // (slot 8 — ver `block.rs`: o epílogo e os alvos dinâmicos só
            // escrevem o slot 8 após o acesso que poderia faltar), então o
            // eip da instrução que faltou é entrada + delta.
            array_to_regs(&regarray, regs);
            if sets_flags {
                regs.eflags = flags_to_x86(&regarray, regs.eflags);
            }
            let packed = regarray[13]; // W_FAULT_INFO
            let delta = packed >> 6;
            let count = packed & 63;
            regs.eip = regs.eip.wrapping_add(delta);
            *covered = count;
            *bailout = true;
            return Ok(false);
        }
        array_to_regs(&regarray, regs);
        // Converte as flags ARM (NZCV) para o formato x86 (EFLAGS).
        if sets_flags {
            regs.eflags = flags_to_x86(&regarray, regs.eflags);
        }
        // Instruções x86 **executadas**: o código gerado grava a contagem no
        // slot 14 (`W_COUNT` em `block.rs`) — total no epílogo, parcial num
        // stub de `jcc` tomado (o caminho reto após o salto não executou).
        // `insn_count` (total traduzido) só serve de fallback defensivo.
        let executed = regarray[14];
        *covered = if executed != 0 {
            executed
        } else {
            insn_count
        };
        // `writes_mem` é lido pelo chamador via `block_writes_mem` antes de
        // rodar; aqui só mantemos o parâmetro para simetria do cache.
        let _ = writes_mem;
        Ok(true)
    }

    /// Stub em outras arquiteturas: sempre *bailout* para o interpretador.
    #[cfg(not(target_arch = "aarch64"))]
    pub fn try_run(
        &mut self,
        _regs: &mut Registers,
        _mem_base: *mut u8,
        _bytes: &[u8],
        _covered: &mut u32,
        _bailout: &mut bool,
        _page_epoch: u32,
    ) -> Result<bool, JitError> {
        Ok(false)
    }

    /// Instala (uma vez por processo) o tratamento de SIGSEGV que recupera de
    /// acessos inválidos feitos pelo código JIT.
    ///
    /// Quando o código gerado acessa um endereço fora do espaço de 4 GB do
    /// guest, o host leva SIGSEGV. O handler `longjmp`a de volta para
    /// [`Jit::try_run`], que retorna `Ok(false)` e deixa o interpretador
    /// levantar `MemoryFault` — idêntico ao comportamento sem JIT.
    #[cfg(target_arch = "aarch64")]
    pub fn install_fault_handler() {
        use std::sync::Once;
        static ONCE: Once = Once::new();
        ONCE.call_once(|| unsafe {
            // Buffer alternativo: o handler roda sobre a pilha do sinal.
            static mut ALTSTACK: [u8; 64 * 1024] = [0; 64 * 1024];
            let mut ss: libc::stack_t = std::mem::zeroed();
            ss.ss_sp = std::ptr::addr_of_mut!(ALTSTACK) as *mut libc::c_void;
            ss.ss_size = 64 * 1024;
            ss.ss_flags = 0;
            libc::sigaltstack(&ss, std::ptr::null_mut());

            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = jit_sigsegv as *const () as usize;
            sa.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK | libc::SA_NODEFER;
            libc::sigemptyset(&mut sa.sa_mask);
            libc::sigaction(libc::SIGSEGV, &sa, std::ptr::null_mut());
            libc::sigaction(libc::SIGBUS, &sa, std::ptr::null_mut());
        });
    }

    /// Stub: outras arquiteturas não instalam handler (não há acesso direto).
    #[cfg(not(target_arch = "aarch64"))]
    pub fn install_fault_handler() {}

    /// Aloca `bytes` de código executável dentro de um chunk RWX.
    ///
    /// Os chunks são mapeados RWX e permanecem vivos até o `Jit` cair (ou
    /// `invalidate`). O `flush_icache` é feito pelo chamador, por bloco.
    #[cfg(target_arch = "aarch64")]
    fn alloc_code(&mut self, bytes: usize) -> Result<*mut u8, JitError> {
        let need = (bytes + BLOCK_ALIGN - 1) & !(BLOCK_ALIGN - 1);
        if self.chunk_used + need > CHUNK_SIZE {
            // Novo chunk.
            let ptr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    CHUNK_SIZE,
                    libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                    -1,
                    0,
                )
            };
            if ptr == libc::MAP_FAILED {
                return Err(JitError::Alloc);
            }
            self.chunks.push((ptr as *mut u8, CHUNK_SIZE));
            self.chunk_used = 0;
        }
        let (base, _) = *self.chunks.last().unwrap();
        let p = unsafe { base.add(self.chunk_used) };
        self.chunk_used += need;
        Ok(p)
    }

    #[cfg(target_arch = "aarch64")]
    #[allow(clippy::too_many_arguments)]
    fn compile(
        &mut self,
        code: &[u32],
        eip: u32,
        insn_count: u32,
        x86_len: u32,
        writes_mem: bool,
        touches_mem: bool,
        page_epoch: u32,
        sets_flags: bool,
    ) -> Result<usize, JitError> {
        let bytes = code.len() * 4;
        // Aloca o bloco num *chunk* RWX grande (bump allocator), em vez de um
        // `mmap` por bloco. Isso mantém o RSS baixo (poucos chunks) mesmo com
        // centenas de milhares de blocos.
        let ptr = self.alloc_code(bytes)?;
        let dst = ptr as *mut u32;
        for (i, w) in code.iter().enumerate() {
            // SAFETY: dentro do chunk recém-alocado.
            unsafe { std::ptr::write_unaligned(dst.add(i), *w) };
        }
        // No ARM o kernel invalida o cache de instruções ao conceder PROT_EXEC
        // (via mprotect), mas isso **não é confiável** em todos os kernels/
        // aparelhos. Flushamos I/D explicitamente para evitar SIGILL/SIGBUS
        // intermitentes ao executar o bloco gerado.
        // SAFETY: `ptr..ptr+bytes` é a região que acabamos de escrever.
        unsafe { flush_icache(ptr, bytes) };
        if std::env::var("JIT_DEBUG").is_ok() {
            eprintln!(
                "[jit] code at {ptr:p} len={bytes} words={:08x?}",
                &code[..code.len().min(6)]
            );
        }
        self.blocks.push(Compiled {
            ptr,
            insn_count,
            x86_len,
            writes_mem,
            touches_mem,
            eip,
            page_epoch,
            sets_flags,
        });
        Ok(self.blocks.len() - 1)
    }
}

impl Drop for Jit {
    fn drop(&mut self) {
        self.invalidate();
    }
}

/// Converte os registradores x86 no array que o código gerado espera.
///
/// Slots 0..=9 são os registradores x86; 10..=15 são área de trabalho usada pelo
/// bloco para devolver, ao host, o que precisa para calcular as flags.
fn regs_to_array(regs: &Registers) -> [u32; 16] {
    let mut a = [0u32; 16];
    a[0] = regs.eax;
    a[1] = regs.ecx;
    a[2] = regs.edx;
    a[3] = regs.ebx;
    a[4] = regs.esp;
    a[5] = regs.ebp;
    a[6] = regs.esi;
    a[7] = regs.edi;
    a[8] = regs.eip;
    a[9] = regs.eflags;
    a
}

/// Devolve o array para os registradores x86.
fn array_to_regs(a: &[u32; 16], regs: &mut Registers) {
    regs.eax = a[0];
    regs.ecx = a[1];
    regs.edx = a[2];
    regs.ebx = a[3];
    regs.esp = a[4];
    regs.ebp = a[5];
    regs.esi = a[6];
    regs.edi = a[7];
    regs.eip = a[8];
    regs.eflags = a[9];
}

/// Calcula as flags x86 a partir do que o bloco devolveu, usando **as mesmas
/// funções do interpretador** (garante igualdade exata).
///
/// * `a[10]` = tipo: 1 add, 2 sub (inclui `cmp`), 3 lógica (inclui `test`),
///   4 inc, 5 dec.
/// * `a[11]` = operando `a`; `a[12]` = operando `b`; `a[15]` = resultado cru.
#[cfg(target_arch = "aarch64")]
fn flags_to_x86(a: &[u32; 16], old_flags: u32) -> u32 {
    use emu_api::cpu::EFlags;
    use emu_cpu::flags::{set_add_sub_flags, set_imul_flags, set_logic_flags, set_shift_flags};
    let mut f = old_flags;
    let kind = a[10];
    let aa = a[11];
    let bb = a[12];
    let r = a[15];
    match kind {
        KIND_ADD => {
            set_add_sub_flags(&mut f, aa, bb, r, 4, false);
        }
        KIND_SUB => {
            set_add_sub_flags(&mut f, aa, bb, r, 4, true);
        }
        KIND_LOGIC => {
            set_logic_flags(&mut f, r, 4);
        }
        KIND_INC | KIND_DEC => {
            // inc/dec preservam CF.
            let cf = f & EFlags::CF.bits();
            set_add_sub_flags(&mut f, aa, bb, r, 4, kind == KIND_DEC);
            f = (f & !EFlags::CF.bits()) | cf;
        }
        KIND_SHIFT_SHL | KIND_SHIFT_SHR | KIND_SHIFT_SAR => {
            // shift: `aa` = valor original, `bb` = contagem, `r` = resultado.
            let dir = (kind - KIND_SHIFT_SHL) as u8; // 0=shl, 1=shr, 2=sar
            set_shift_flags(&mut f, aa, bb, r, 4, dir);
        }
        KIND_IMUL => {
            // imul: `aa`/`bb` = operandos; só CF/OF mudam.
            set_imul_flags(&mut f, aa, bb);
        }
        _ => {}
    }
    f
}
