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
}

/// Cache de blocos + execução.
#[derive(Default)]
pub struct Jit {
    blocks: Vec<Compiled>,
    enabled: bool,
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
        std::ptr::write_unaligned(w.add(1), 0xD65F0000); // ret
        let f: unsafe extern "C" fn() -> u64 = std::mem::transmute(mem);
        let r = f();
        libc::munmap(mem, 4096);
        r == 1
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
        // Recompila sempre por simplicidade nesta fase (cache de hash virá
        // depois); o importante é o teste diferencial.
        let blk = match translate(bytes, regs.eip, regs) {
            Ok(b) => b,
            Err(_) => return Ok(false),
        };
        if blk.code.is_empty() {
            return Ok(false);
        }
        let compiled = self.compile(&blk.code, regs.eip, blk.x86_len)?;
        // Monta o array de registradores que o código gerado lê/escreve.
        let mut regarray = regs_to_array(regs);
        // SAFETY: `compiled.ptr` aponta para código AArch64 válido; `X0` leva o
        // ponteiro do array; `X9` a base da memória do guest.
        // A função `run_block` está abaixo.
        let f: unsafe extern "C" fn(*mut u32, *mut u8) =
            unsafe { std::mem::transmute(compiled.ptr) };
        if std::env::var("JIT_DEBUG").is_ok() {
            eprintln!("[jit] calling {f:p}");
        }
        unsafe {
            f(regarray.as_mut_ptr(), mem_base);
        }
        if std::env::var("JIT_DEBUG").is_ok() {
            eprintln!("[jit] returned; eax={} eip={:#x}", regarray[0], regarray[8]);
        }
        array_to_regs(&regarray, regs);
        *covered = compiled.x86_len;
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
    fn compile(&mut self, code: &[u32], _eip: u32, x86_len: u32) -> Result<&Compiled, JitError> {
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
        // (via mprotect), o que é seguro no Android em EL0 — diferente das
        // instruções `dc cvau`/`ic ivau`, que exigem UCI e podem trapar.
        // SAFETY: `ptr..ptr+bytes` é a região que acabamos de escrever.
        let rc = unsafe { libc::mprotect(ptr, bytes, libc::PROT_READ | libc::PROT_EXEC) };
        if rc != 0 {
            // SAFETY: desfaz o mmap em caso de falha.
            unsafe {
                libc::munmap(ptr, bytes);
            }
            return Err(JitError::Alloc);
        }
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
        });
        Ok(self.blocks.last().unwrap())
    }
}

impl Drop for Jit {
    fn drop(&mut self) {
        self.invalidate();
    }
}

/// Converte os registradores x86 no array que o código gerado espera.
fn regs_to_array(regs: &Registers) -> [u32; 10] {
    [
        regs.eax,
        regs.ecx,
        regs.edx,
        regs.ebx,
        regs.esp,
        regs.ebp,
        regs.esi,
        regs.edi,
        regs.eip,
        regs.eflags,
    ]
}

/// Devolve o array para os registradores x86.
fn array_to_regs(a: &[u32; 10], regs: &mut Registers) {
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
