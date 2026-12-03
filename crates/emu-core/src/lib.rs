//! `emu-core` — estado central (`Machine`) e integração.
//!
//! O `Machine` é o único dono do estado do jogo: memória do guest, registradores,
//! tabelas de handles do HLE e o registro de funções HLE. Sem `Rc<RefCell<..>>`.
//!
//! ## Como o HLE funciona aqui
//!
//! 1. Ao carregar um PE, cada import de DLL do sistema tem a entrada da IAT
//!    reescrita para um **thunk** (endereço em `THUNK_BASE`).
//! 2. O loop de execução, antes de decodificar, checa se `eip` é um thunk.
//!    Se for, lê os argumentos da pilha, chama o handler e devolve o controle
//!    para o endereço de retorno (convenção `stdcall`).

#![deny(unsafe_op_in_unsafe_fn)]

use emu_api::cpu::{CpuBackend, Registers, StepResult};
use emu_api::hle::{CallingConvention, HandleTag, HleContext, HleRegistry};
use emu_api::memory::GuestMemory;
use emu_api::{Address, EmuError, EmuResult};
use emu_cpu::Interpreter;
use emu_mem::GuestArena;
use emu_vfs::FileTable;

pub mod thunks;

pub use thunks::{ThunkTable, THUNK_BASE};

/// Estado completo do emulador para uma execução.
pub struct Machine {
    pub mem: GuestArena,
    pub regs: Registers,
    pub hle: HleRegistry,
    pub thunks: ThunkTable,
    pub interp: Interpreter,
    /// Saída de stdout capturada (diagnóstico).
    pub stdout: Vec<u8>,
    /// Código de saída, se o guest pediu.
    pub exit_code: Option<u32>,
    /// Base do módulo principal.
    pub main_base: Address,
    /// Se `true`, ecoa o stdout no terminal.
    pub echo_stdout: bool,
    /// Base do TEB (apontada pelo FS).
    pub teb_base: Address,
    /// Tabela de handles do guest.
    pub handles: Vec<(u32, HandleTag)>,
    /// Próximo handle livre.
    next_handle: u32,
    /// Último erro do guest.
    pub last_error: u32,
    /// Imprime cada instrução executada (diagnóstico).
    pub trace: bool,
    /// Contador de instruções (para limitar o trace).
    pub trace_count: u64,
    /// Heap do guest (bump).
    pub heap_cursor: Address,
    /// Fim do heap.
    pub heap_limit: Address,
    /// Valores TLS alocados.
    pub tls: Vec<u32>,
    /// Relógio virtual em microssegundos.
    pub clock_micros: u64,
    /// Caminho do módulo principal.
    pub module_path: String,
    /// Módulos carregados dinamicamente (handle → nome).
    pub loaded_libs: std::collections::HashMap<u32, String>,
    /// EIP da última instrução que falhou (diagnóstico).
    pub fault_eip: u32,
    /// Endereço monitorado (watchpoint): imprime `eip` quando muda.
    pub watch_addr: Option<u32>,
    /// Ponteiro para a linha de comando em memória do guest.
    pub cmd_line_ptr: u32,
    /// HWND da janela principal (0 = ainda não criada).
    pub main_hwnd: Address,
    /// Largura x altura da tela virtual.
    pub display: (u32, u32),
    /// Tabela de arquivos (VFS).
    pub files: FileTable,
    /// Registro virtual: `caminho\valor -> (tipo, bytes)`.
    pub registry: std::collections::HashMap<String, (u32, Vec<u8>)>,
    /// Handles de chave abertos: `(handle, caminho)`.
    pub registry_handles: Vec<(u32, String)>,
    /// Próximo handle de registro.
    next_reg_handle: u32,
    /// Tamanho de cada alocação do guest (`endereço -> tamanho`).
    pub alloc_sizes: std::collections::HashMap<u32, u32>,
}

impl Machine {
    /// Cria uma máquina com memória reservada e HLE mínimo registrado.
    pub fn new() -> EmuResult<Self> {
        Ok(Self {
            mem: GuestArena::reserve()?,
            regs: Registers::default(),
            hle: {
                let mut r = HleRegistry::new();
                r.add_module(emu_win32_core::module());
                r.add_module(emu_win32_core::advapi_module());
                r.add_module(emu_win32_ui::module());
                r.add_module(emu_win32_ui::gdi_module());
                r
            },
            thunks: ThunkTable::new(),
            interp: Interpreter::new(),
            stdout: Vec::new(),
            exit_code: None,
            main_base: 0,
            echo_stdout: true,
            teb_base: 0x7FFD_0000,
            handles: vec![
                (0xF000_0010, HandleTag::StdIn),
                (0xF000_0011, HandleTag::StdOut),
                (0xF000_0012, HandleTag::StdErr),
            ],
            next_handle: 0x100,
            last_error: 0,
            trace: false,
            trace_count: 0,
            heap_cursor: 0x2000_0000,
            heap_limit: 0x4000_0000,
            tls: Vec::new(),
            clock_micros: 0,
            module_path: "C:\\game\\game.exe".to_string(),
            loaded_libs: std::collections::HashMap::new(),
            fault_eip: 0,
            watch_addr: None,
            cmd_line_ptr: 0,
            main_hwnd: 0,
            display: (1024, 768),
            files: FileTable::new(),
            registry: std::collections::HashMap::new(),
            registry_handles: Vec::new(),
            next_reg_handle: 0x8000_0001,
            alloc_sizes: std::collections::HashMap::new(),
        })
    }

    /// Carrega um PE no guest, resolve imports e prepara a pilha.
    pub fn load_pe(&mut self, bytes: &[u8]) -> EmuResult<emu_pe::LoadedImage> {
        let pe = emu_pe::parse(bytes).map_err(|e| EmuError::Pe(e.to_string()))?;
        let loader = emu_pe::PeLoader::new();
        let base = if self.mem.is_mapped(pe.image_base, pe.size_of_image as usize) {
            loader.fallback_base
        } else {
            pe.image_base
        };
        let img = loader.map(&pe, base)?;

        // Mapeia tudo como leitura/escrita primeiro (para copiar e corrigir a
        // IAT), e aplica as permissões finais no fim.
        let total = pe.size_of_image as usize;
        self.mem.map_region(
            base,
            total,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )?;
        let copy_len = img.data.len().min(total);
        self.mem.write(base, &img.data[..copy_len])?;

        self.main_base = base;
        self.patch_imports(&pe, base)?;

        // Agora aplica as permissões reais por seção (exec/leitura).
        for (rva, size, perm) in &img.sections {
            let addr = base.wrapping_add(*rva);
            if *size > 0 {
                self.mem.map_region(addr, *size as usize, *perm)?;
            }
        }

        Ok(emu_pe::LoadedImage {
            base,
            entry_point: img.entry_point,
            size_of_image: pe.size_of_image,
            original_base: pe.image_base,
        })
    }

    /// Reescreve a IAT: imports de sistema → thunks HLE.
    fn patch_imports(&mut self, pe: &emu_pe::PeFile, base: Address) -> EmuResult<()> {
        let e_lfanew = self.mem.read_u32(base + 0x3c)? as usize;
        let _ = e_lfanew;
        // Percorre os descritores de importação no arquivo (offsets do arquivo).
        let imp_rva = read_u32(&pe.bytes, optional_dir(pe)? + 8)?;
        if imp_rva == 0 {
            return Ok(());
        }
        let mut off =
            pe.rva_to_offset(imp_rva)
                .ok_or_else(|| EmuError::Pe("import dir inválido".into()))? as usize;
        loop {
            let oft = read_u32(&pe.bytes, off)?;
            let ft = read_u32(&pe.bytes, off + 16)?;
            let name_rva = read_u32(&pe.bytes, off + 12)?;
            if oft == 0 && ft == 0 && name_rva == 0 {
                break;
            }
            off += 20;
            let name_off = pe
                .rva_to_offset(name_rva)
                .ok_or_else(|| EmuError::Pe("nome de DLL inválido".into()))?
                as usize;
            let dll = read_cstr(&pe.bytes, name_off);
            let thunk_rva = if oft != 0 { oft } else { ft };
            let mut t =
                pe.rva_to_offset(thunk_rva)
                    .ok_or_else(|| EmuError::Pe("thunk inválido".into()))? as usize;
            // A IAT real (para escrita) é `ft`.
            let mut iat_rva = ft;
            loop {
                let val = read_u32(&pe.bytes, t)?;
                if val == 0 {
                    break;
                }
                let func = if val & 0x8000_0000 != 0 {
                    format!("ord#{}", val & 0xFFFF)
                } else {
                    let no = pe
                        .rva_to_offset(val)
                        .ok_or_else(|| EmuError::Pe("nome de import inválido".into()))?
                        as usize;
                    read_cstr(&pe.bytes, no + 2)
                };
                if self.thunks.lookup_by_name(&dll, &func).is_none() {
                    self.thunks.register(&dll, &func);
                }
                let thunk_addr = self.thunks.register(&dll, &func);
                let iat_addr = base.wrapping_add(iat_rva);
                self.mem.write_u32(iat_addr, thunk_addr)?;
                t += 4;
                iat_rva += 4;
            }
        }
        Ok(())
    }

    /// Prepara a pilha e posiciona `eip` no ponto de entrada.
    pub fn start(&mut self, entry: Address, stack_top: Address) {
        self.regs = Registers::default();
        self.regs.esp = stack_top;
        self.regs.ebp = stack_top;
        self.regs.eip = entry;
        self.regs.cs = 0x1B;
        self.regs.fs = 0x3B;
        // TEB mínimo: o CRT do MSVC lê a cadeia SEH em fs:[0] já no `_start`.
        self.mem
            .map_region(
                self.teb_base,
                0x2000,
                emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
            )
            .ok();
        self.regs.fs_base = self.teb_base;
        let _ = self.mem.write_u32(self.teb_base, 0xFFFF_FFFF);
        let _ = self.mem.write_u32(self.teb_base + 0x04, stack_top);
        let _ = self
            .mem
            .write_u32(self.teb_base + 0x08, stack_top.wrapping_sub(0x1000));
        let _ = self.mem.write_u32(self.teb_base + 0x18, self.teb_base);
        // Endereço de retorno sentinela: se o guest der `ret` no topo, encerra.
        self.mem
            .map_region(
                stack_top - 0x10000,
                0x10000,
                emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
            )
            .ok();
        let _ = self.mem.write_u32(stack_top, 0);
        // Linha de comando real em memória do guest.
        let cmd = format!("\"{}\"", self.module_path);
        let bytes = cmd.as_bytes();
        let cmd_addr = self.heap_cursor;
        let page_start = cmd_addr & !0xFFF;
        let page_end = (cmd_addr + bytes.len() as u32 + 1 + 0xFFF) & !0xFFF;
        let _ = self.mem.map_region(
            page_start,
            (page_end - page_start) as usize,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        );
        let _ = self.mem.write(cmd_addr, bytes);
        let _ = self.mem.write(cmd_addr + bytes.len() as u32, &[0]);
        self.heap_cursor = page_end;
        self.cmd_line_ptr = cmd_addr;
    }

    /// Executa até o guest encerrar ou estourar o orçamento de instruções.
    pub fn run(&mut self, budget: u64) -> EmuResult<StepResult> {
        let mut executed = 0u64;
        while executed < budget {
            if let Some(code) = self.exit_code {
                return Ok(StepResult::Exit(code));
            }
            // Intercepta thunk?
            if let Some((dll, func)) = self.thunks.lookup(self.regs.eip) {
                if self.trace {
                    eprintln!("    -> HLE {dll}!{func} (esp={:#010x})", self.regs.esp);
                }
                self.call_hle(&dll, &func)?;
                executed += 1;
                continue;
            }
            if self.trace {
                let mut b = [0u8; 15];
                let _ = self.mem.read(self.regs.eip, &mut b);
                eprintln!(
                    "#{:<6} eip={:#010x} bytes={:02x?} eax={:#010x} ecx={:#010x} ebp={:#010x} esp={:#010x}",
                    self.trace_count,
                    self.regs.eip,
                    &b[..8],
                    self.regs.eax,
                    self.regs.ecx,
                    self.regs.ebp,
                    self.regs.esp
                );
                self.trace_count += 1;
                if self.trace_count > 5000000 {
                    return Err(EmuError::Internal("trace limit atingido".into()));
                }
            }
            let watch_before = self.watch_addr.and_then(|a| self.mem.read_u32(a).ok());
            match self.interp.step(&mut self.regs, &mut self.mem) {
                Ok(StepResult::Continue) => {
                    if let (Some(a), Some(before)) = (self.watch_addr, watch_before) {
                        if let Ok(after) = self.mem.read_u32(a) {
                            if after != before {
                                eprintln!(
                                    "WATCH {a:#010x}: {before:#010x} -> {after:#010x} (eip={:#010x})",
                                    self.regs.eip
                                );
                            }
                        }
                    }
                    executed += 1;
                }
                Ok(StepResult::HleCall) => {
                    // `int3`/`int 0x2D`: sem convenção definida ainda.
                    return Err(EmuError::Internal(
                        "int3 encontrado sem handler (M3 não usa)".into(),
                    ));
                }
                Ok(other) => return Ok(other),
                Err(e) => {
                    self.fault_eip = self.regs.eip;
                    return Err(e);
                }
            }
        }
        Err(EmuError::Internal(
            "orçamento de instruções esgotado".into(),
        ))
    }

    /// Chama um handler HLE: lê argumentos, executa e retorna (`stdcall`).
    fn call_hle(&mut self, dll: &str, func: &str) -> EmuResult<()> {
        let (handler, convention, stack_args) = {
            let f = self
                .hle
                .resolve(dll, func)
                .ok_or_else(|| EmuError::UnimplementedImport {
                    dll: dll.to_string(),
                    function: func.to_string(),
                })?;
            (f.handler, f.convention, f.stack_args)
        };
        // O topo da pilha é o endereço de retorno.
        let ret = self.mem.read_u32(self.regs.esp)?;
        let value = handler(self)?;
        self.regs.eax = value;
        match convention {
            CallingConvention::Stdcall => {
                self.regs.esp = self.regs.esp.wrapping_add(4 + 4 * stack_args);
            }
            CallingConvention::Cdecl => {
                self.regs.esp = self.regs.esp.wrapping_add(4);
            }
            _ => {
                self.regs.esp = self.regs.esp.wrapping_add(4);
            }
        }
        self.regs.eip = ret;
        Ok(())
    }

    /// Abre (ou cria) uma chave de registro.
    pub fn registry_open_impl(&mut self, path: &str, _create: bool) -> u32 {
        // Reutiliza handle existente para o mesmo caminho.
        if let Some((h, _)) = self.registry_handles.iter().find(|(_, p)| p == path) {
            return *h;
        }
        let h = self.next_reg_handle;
        self.next_reg_handle += 4;
        self.registry_handles.push((h, path.to_string()));
        h
    }

    /// Escreve bytes no stdout de diagnóstico.
    pub fn write_stdout(&mut self, bytes: &[u8]) {
        self.stdout.extend_from_slice(bytes);
        if self.echo_stdout {
            use std::io::Write;
            let _ = std::io::stdout().write_all(bytes);
        }
    }

    /// Memória do guest (acesso direto).
    pub fn memory(&mut self) -> &mut GuestArena {
        &mut self.mem
    }
}

fn optional_dir(pe: &emu_pe::PeFile) -> EmuResult<usize> {
    let e_lfanew = read_u32(&pe.bytes, 0x3c)? as usize;
    Ok(e_lfanew + 24 + 96)
}

fn read_u32(d: &[u8], o: usize) -> EmuResult<u32> {
    d.get(o..o + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or(EmuError::Pe("leitura fora dos limites".into()))
}

fn read_cstr(d: &[u8], o: usize) -> String {
    let end = d[o..].iter().take(256).position(|&b| b == 0).unwrap_or(0);
    String::from_utf8_lossy(&d[o..o + end]).into_owned()
}

impl HleContext for Machine {
    fn arg32(&self, index: u32) -> EmuResult<u32> {
        let addr = self.regs.esp.wrapping_add(4).wrapping_add(4 * index);
        self.mem.read_u32(addr)
    }

    fn regs(&self) -> &Registers {
        &self.regs
    }

    fn regs_mut(&mut self) -> &mut Registers {
        &mut self.regs
    }

    fn memory_read_u32(&mut self, addr: Address) -> EmuResult<u32> {
        self.mem.read_u32(addr)
    }

    fn memory_write_u32(&mut self, addr: Address, v: u32) -> EmuResult<()> {
        self.mem.write_u32(addr, v)
    }

    fn memory_read_buf(&mut self, addr: Address, dst: &mut [u8]) -> EmuResult<()> {
        self.mem.read(addr, dst)
    }

    fn memory_write_buf(&mut self, addr: Address, src: &[u8]) -> EmuResult<()> {
        self.mem.write(addr, src)
    }

    fn memory_read_u8(&mut self, addr: Address) -> EmuResult<u8> {
        self.mem.read_u8(addr)
    }

    fn is_mapped(&mut self, addr: Address, len: usize) -> bool {
        self.mem.is_mapped(addr, len)
    }

    fn map_region(&mut self, addr: Address, len: usize, perms: u32) -> EmuResult<()> {
        self.mem.map_region(addr, len, perms)
    }

    fn alloc_handle(&mut self, tag: HandleTag) -> u32 {
        let h = self.next_handle;
        self.next_handle += 4;
        self.handles.push((h, tag));
        h
    }

    fn handle_tag(&self, handle: u32) -> Option<HandleTag> {
        self.handles
            .iter()
            .find(|(h, _)| *h == handle)
            .map(|(_, t)| *t)
    }

    fn close_handle(&mut self, handle: u32) -> bool {
        if let Some(pos) = self.handles.iter().position(|(h, _)| *h == handle) {
            self.handles.remove(pos);
            true
        } else {
            false
        }
    }

    fn last_error(&self) -> u32 {
        self.last_error
    }

    fn set_last_error(&mut self, value: u32) {
        self.last_error = value;
    }

    fn write_stdout(&mut self, bytes: &[u8]) {
        Machine::write_stdout(self, bytes)
    }

    fn request_exit(&mut self, code: u32) {
        self.exit_code = Some(code);
    }

    fn main_module_base(&self) -> Address {
        self.main_base
    }

    fn command_line_ptr(&self) -> Address {
        self.cmd_line_ptr
    }

    fn main_hwnd(&self) -> Address {
        self.main_hwnd
    }

    fn set_main_hwnd(&mut self, hwnd: Address) {
        self.main_hwnd = hwnd;
    }

    fn display_size(&self) -> (u32, u32) {
        self.display
    }

    fn file_open(&mut self, path: &str, create: bool, truncate: bool) -> u32 {
        self.files.open(path, create, create, truncate)
    }
    fn file_read(&mut self, handle: u32, max: usize) -> Option<Vec<u8>> {
        self.files.read(handle, max)
    }
    fn file_write(&mut self, handle: u32, data: &[u8]) -> usize {
        self.files.write(handle, data).unwrap_or(0)
    }
    fn file_seek(&mut self, handle: u32, dist: i64, method: u32) -> Option<u32> {
        self.files.seek(handle, dist, method)
    }
    fn file_tell(&mut self, handle: u32) -> Option<u32> {
        self.files.tell(handle)
    }
    fn file_size(&mut self, handle: u32) -> Option<u32> {
        self.files.size(handle)
    }
    fn file_set_end(&mut self, handle: u32) -> bool {
        self.files.set_end(handle)
    }
    fn file_flush(&mut self, handle: u32) -> bool {
        self.files.flush(handle)
    }
    fn file_close(&mut self, handle: u32) -> bool {
        self.files.close(handle)
    }
    fn file_attributes(&self, path: &str) -> u32 {
        self.files.attributes(path)
    }
    fn file_metadata(&self, path: &str) -> Option<(u32, u32, u32)> {
        self.files.metadata_of(path)
    }
    fn file_create_dir(&self, path: &str) -> bool {
        self.files.create_dir(path)
    }
    fn file_remove(&self, path: &str) -> bool {
        self.files.remove(path)
    }
    fn file_find_first(&mut self, pattern: &str) -> Option<(u32, String, u32, u32)> {
        self.files
            .find_first(pattern)
            .map(|(h, e)| (h, e.name, e.attributes, e.size))
    }
    fn file_find_next(&mut self, handle: u32) -> Option<(String, u32, u32)> {
        self.files
            .find_next(handle)
            .map(|e| (e.name, e.attributes, e.size))
    }
    fn file_find_close(&mut self, handle: u32) -> bool {
        self.files.find_close(handle)
    }

    fn registry_open(&mut self, path: &str) -> u32 {
        self.registry_open_impl(path, false)
    }
    fn registry_create(&mut self, path: &str) -> u32 {
        self.registry_open_impl(path, true)
    }
    fn registry_close(&mut self, handle: u32) {
        self.registry_handles.retain(|(h, _)| *h != handle);
    }
    fn registry_get(&mut self, handle: u32, name: &str) -> Option<(u32, Vec<u8>)> {
        let path = self
            .registry_handles
            .iter()
            .find(|(h, _)| *h == handle)
            .map(|(_, p)| p.clone())?;
        let key = format!("{path}\\{}", name.to_ascii_lowercase());
        self.registry.get(&key).cloned()
    }
    fn registry_set(&mut self, handle: u32, name: &str, ty: u32, data: Vec<u8>) {
        if let Some(path) = self
            .registry_handles
            .iter()
            .find(|(h, _)| *h == handle)
            .map(|(_, p)| p.clone())
        {
            let key = format!("{path}\\{}", name.to_ascii_lowercase());
            self.registry.insert(key, (ty, data));
        }
    }

    fn load_library(&mut self, name: &str) -> u32 {
        // Handle sintético estável por nome.
        let mut h = 0x0040_0000u32;
        for b in name.bytes() {
            h = h.wrapping_mul(31).wrapping_add(b as u32) | 0x0040_0000;
        }
        self.loaded_libs.insert(h, name.to_string());
        h
    }

    fn resolve_import(&mut self, dll: &str, func: &str) -> Address {
        self.thunks.register(dll, func)
    }

    fn library_name(&self, handle: u32) -> Option<String> {
        self.loaded_libs.get(&handle).cloned()
    }

    fn guest_alloc(&mut self, size: u32, align: u32) -> Address {
        let align = align.max(1);
        let base = (self.heap_cursor + align - 1) & !(align - 1);
        let end = base.wrapping_add(size);
        if end > self.heap_limit {
            return 0;
        }
        // Garante que a região esteja mapeada e legível/gravável.
        let page_start = base & !0xFFF;
        let page_end = (end + 0xFFF) & !0xFFF;
        let _ = self.mem.map_region(
            page_start,
            (page_end - page_start) as usize,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        );
        self.heap_cursor = end;
        // Registra o tamanho exato (para `HeapSize`).
        self.alloc_sizes.insert(base, size);
        base
    }

    fn tls_alloc(&mut self) -> u32 {
        let idx = self.tls.len() as u32;
        self.tls.push(0);
        idx
    }

    fn tls_get(&self, index: u32) -> u32 {
        self.tls.get(index as usize).copied().unwrap_or(0)
    }

    fn tls_set(&mut self, index: u32, value: u32) {
        if let Some(slot) = self.tls.get_mut(index as usize) {
            *slot = value;
        }
    }

    fn tls_free(&mut self, index: u32) {
        if let Some(slot) = self.tls.get_mut(index as usize) {
            *slot = 0;
        }
    }

    fn heap_size(&self, addr: Address) -> u32 {
        self.alloc_sizes.get(&addr).copied().unwrap_or(0)
    }

    fn now_micros(&self) -> u64 {
        self.clock_micros
    }

    fn tick_count(&self) -> u32 {
        (self.clock_micros / 1000) as u32
    }

    fn module_path(&self) -> String {
        self.module_path.clone()
    }
}
