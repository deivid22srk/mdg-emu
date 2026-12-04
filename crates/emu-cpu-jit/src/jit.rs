//! Execução de blocos JIT: aloca memória executável, escreve o código e chama.
//!
//! Só funciona no host **aarch64** (é o JIT x86→AArch64). Em outras
//! arquiteturas, o `Jit` é um stub que sempre faz *bailout* (o interpretador
//! assume), o que mantém o crate compilável em qualquer máquina.

use emu_api::cpu::Registers;

use crate::block::translate;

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
    /// Tamanho em bytes.
    len: usize,
    /// Quantos bytes x86 o bloco cobre.
    x86_len: u32,
    /// `eip` x86 onde o bloco começa (chave do cache).
    eip: u32,
    /// Hash dos bytes x86 do bloco (para detectar automodificação).
    _hash: u64,
    /// Cache do `sets_flags` do bloco (para a conversão de flags no host).
    sets_flags: bool,
}

/// Hash FNV-1a dos bytes x86 de um bloco.
fn hash_bytes(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &x in b {
        h ^= x as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// Cache de blocos + execução.
pub struct Jit {
    blocks: Vec<Compiled>,
    /// Cache direto `eip -> índice em `blocks`` (tabela de tamanho fixo,
    /// indexada por um hash do `eip`). Evita o custo de um `HashMap`.
    table: Vec<u32>,
    enabled: bool,
}

/// Tamanho da tabela de cache direto (potência de 2).
const CACHE_SLOTS: usize = 16384;
/// Valor sentinela "vazio" na tabela.
const CACHE_EMPTY: u32 = u32::MAX;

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

    /// Limpa o cache (invalidação: memória executável foi modificada).
    pub fn invalidate(&mut self) {
        for v in self.table.iter_mut() {
            *v = CACHE_EMPTY;
        }
        #[cfg(target_arch = "aarch64")]
        for b in self.blocks.drain(..) {
            // SAFETY: cada bloco foi alocado por nós com este tamanho.
            unsafe {
                libc::munmap(b.ptr as *mut libc::c_void, b.len);
            }
        }
        #[cfg(not(target_arch = "aarch64"))]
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
    ) -> Result<bool, JitError> {
        if !self.enabled {
            return Ok(false);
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
                let ptr = c.ptr;
                let x86_len = c.x86_len;
                let sets_flags = c.sets_flags;
                return unsafe {
                    self.run_block(ptr, x86_len, sets_flags, regs, mem_base, covered)
                };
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
        let hash = hash_bytes(&bytes[..blk.x86_len as usize]);
        let idx = self.compile(&blk.code, regs.eip, blk.x86_len, hash, blk.sets_flags)?;
        self.table[s] = idx as u32;
        let (ptr, x86_len, sets_flags) = {
            let c = &self.blocks[idx];
            (c.ptr, c.x86_len, c.sets_flags)
        };
        unsafe { self.run_block(ptr, x86_len, sets_flags, regs, mem_base, covered) }
    }

    /// Executa um bloco já compilado e sincroniza os registradores.
    #[cfg(target_arch = "aarch64")]
    #[allow(clippy::too_many_arguments)]
    unsafe fn run_block(
        &mut self,
        ptr: *mut u8,
        x86_len: u32,
        sets_flags: bool,
        regs: &mut Registers,
        mem_base: *mut u8,
        covered: &mut u32,
    ) -> Result<bool, JitError> {
        let mut regarray = regs_to_array(regs);
        // `X1` = base da memória do guest; `X2` = ponteiro para o `fs_base`
        // (endereço da base de memória + `fs_base` do guest).
        let fs_ptr = unsafe { mem_base.add(regs.fs_base as usize) };
        // SAFETY: `ptr` é código AArch64 válido já compilado; os ponteiros
        // apontam para memória viva do processo.
        let f: unsafe extern "C" fn(*mut u32, *mut u8, *mut u8) =
            unsafe { std::mem::transmute(ptr) };
        unsafe {
            f(regarray.as_mut_ptr(), mem_base, fs_ptr);
        }
        array_to_regs(&regarray, regs);
        // Converte as flags ARM (NZCV) para o formato x86 (EFLAGS).
        if sets_flags {
            regs.eflags = flags_to_x86(&regarray, regs.eflags);
        }
        *covered = x86_len;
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
    ) -> Result<bool, JitError> {
        Ok(false)
    }

    #[cfg(target_arch = "aarch64")]
    fn compile(
        &mut self,
        code: &[u32],
        eip: u32,
        x86_len: u32,
        hash: u64,
        sets_flags: bool,
    ) -> Result<usize, JitError> {
        let bytes = code.len() * 4;
        // SAFETY: mmap anônimo RWX para hospedar o código gerado.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                bytes,
                libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(JitError::Alloc);
        }
        let dst = ptr as *mut u32;
        for (i, w) in code.iter().enumerate() {
            // SAFETY: dentro do mmap de `bytes`.
            unsafe { std::ptr::write_unaligned(dst.add(i), *w) };
        }
        // No ARM o kernel invalida o cache de instruções ao conceder PROT_EXEC
        // (via mprotect), mas isso **não é confiável** em todos os kernels/
        // aparelhos. Flushamos I/D explicitamente para evitar SIGILL/SIGBUS
        // intermitentes ao executar o bloco gerado.
        // SAFETY: `ptr..ptr+bytes` é a região que acabamos de escrever.
        let rc = unsafe { libc::mprotect(ptr, bytes, libc::PROT_READ | libc::PROT_EXEC) };
        if rc != 0 {
            // SAFETY: desfaz o mmap em caso de falha.
            unsafe {
                libc::munmap(ptr, bytes);
            }
            return Err(JitError::Alloc);
        }
        // SAFETY: a faixa é nossa e está mapeada.
        unsafe { flush_icache(ptr as *mut u8, bytes) };
        if std::env::var("JIT_DEBUG").is_ok() {
            eprintln!(
                "[jit] code at {ptr:p} len={bytes} words={:08x?}",
                &code[..code.len().min(6)]
            );
        }
        self.blocks.push(Compiled {
            ptr: ptr as *mut u8,
            len: bytes,
            x86_len,
            eip,
            _hash: hash,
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
    use emu_cpu::flags::{set_add_sub_flags, set_logic_flags};
    let mut f = old_flags;
    let kind = a[10];
    let aa = a[11];
    let bb = a[12];
    let r = a[15];
    match kind {
        1 => {
            set_add_sub_flags(&mut f, aa, bb, r, 4, false);
        }
        2 => {
            set_add_sub_flags(&mut f, aa, bb, r, 4, true);
        }
        3 => {
            set_logic_flags(&mut f, r, 4);
        }
        4 | 5 => {
            // inc/dec preservam CF.
            let cf = f & EFlags::CF.bits();
            set_add_sub_flags(&mut f, aa, bb, r, 4, kind == 5);
            f = (f & !EFlags::CF.bits()) | cf;
        }
        _ => {}
    }
    f
}
