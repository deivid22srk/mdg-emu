//! `emu-win32-core` — HLE de kernel32 (M3: conjunto mínimo).
//!
//! Threads/heap/tempo/SEH completos vêm no M4. Cada handler recebe o
//! [`HleContext`] e o estado da CPU, e devolve o valor de retorno em `eax`.

#![deny(unsafe_op_in_unsafe_fn)]

use emu_api::diag::diag_log;
use emu_api::hle::{CallingConvention, HleContext, HleFunction, HleHandler, HleModule};
use emu_api::EmuResult;

/// Contadores de `HeapAlloc`/`HeapFree` (diagnóstico de fuga de memória —
/// lidos pelo `print_status` de emu-core; processo-inteiro, sem lock).
/// `HEAP_ALLOC_BYTES`/`HEAP_FREE_BYTES` somam os tamanhos pedidos/liberados.
pub static HEAP_ALLOC_CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static HEAP_ALLOC_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static HEAP_FREE_CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static HEAP_FREE_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn get_std_handle(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let which = ctx.arg32(0)?;
    Ok(match which as i32 {
        -10 => 0xF000_0010,
        -11 => 0xF000_0011,
        -12 => 0xF000_0012,
        _ => 0,
    })
}

fn exit_process(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let code = ctx.arg32(0)?;
    if std::env::var("EMU_TRACE").is_ok() {
        // Despeja a pilha do guest para achar a cadeia de chamadas.
        eprintln!("[ExitProcess] code={code} — pilha do guest:");
        let mut esp = ctx.regs().esp;
        for i in 0..24 {
            let a = esp.wrapping_add(4 + i * 4);
            if let Ok(v) = ctx.memory_read_u32(a) {
                eprintln!("   [{a:#010x}] = {v:#010x}");
            }
        }
        esp = 0;
        let _ = esp;
    }
    let ret = ctx.memory_read_u32(ctx.regs().esp).unwrap_or(0);
    diag_log(format!(
        "guest_exit via=ExitProcess code={code} caller_ret={ret:#010x} eip={:#010x}",
        ctx.regs().eip
    ));
    ctx.request_exit(code);
    Ok(0)
}

fn exit_thread(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // ExitThread termina SÓ a thread corrente (ACHADO-032; antes
    // encerrava o processo inteiro).
    let code = ctx.arg32(0)?;
    ctx.exit_current_thread(code);
    Ok(0)
}

fn get_last_error(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(ctx.last_error())
}

fn set_last_error(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let e = ctx.arg32(0)?;
    ctx.set_last_error(e);
    Ok(0)
}

fn get_tick_count(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // O relógio virtual avança com as instruções (e com `Sleep`); devolver 0
    // fixo congela qualquer lógica do guest baseada em `GetTickCount`: em
    // especial, o acumulador de 1 s em `0x461ae0` nunca atinge 1000 ms e o
    // Madagascar pula todo o update de jogo, ficando só no `Present`.
    Ok(ctx.tick_count())
}

fn get_current_process_id(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x1234)
}

fn get_current_thread_id(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(ctx.current_thread_id())
}

fn get_current_thread(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `GetCurrentThread()`: pseudo-handle da thread atual (-2).
    Ok(0xFFFF_FFFE)
}

fn get_current_process(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0xFFFF_FFFF)
}

fn get_command_line_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(ctx.command_line_ptr())
}

fn get_module_handle_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let name_ptr = ctx.arg32(0)?;
    if name_ptr == 0 {
        return Ok(ctx.main_module_base());
    }
    let name = String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).to_ascii_lowercase();
    // Não estamos hospedados por .NET nem temos essas DLLs; devolver 0 faz o
    // CRT do MSVC seguir o caminho correto (senão ele chama CorExitProcess).
    if name.contains("mscoree") {
        return Ok(0);
    }
    Ok(ctx.load_library(&name))
}

fn load_library_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let name_ptr = ctx.arg32(0)?;
    let name = String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).into_owned();
    // DLL do guest? tenta carregar como PE real.
    if let Some(base) = ctx.load_guest_module(&name) {
        if std::env::var("EMU_TRACE").is_ok() {
            eprintln!("[LoadLibraryA] {name} -> guest base {base:#010x}");
        }
        return Ok(base);
    }
    if std::env::var("EMU_TRACE").is_ok() {
        eprintln!("[LoadLibraryA] {name} -> handle sintetico");
    }
    Ok(ctx.load_library(&name))
}

/// Lê um nome de caminho ANSI (`memory_read_cstr` limitado) já como
/// `String` — Atalho dos handlers `*A` novos (CopyFile/MoveFile/...).
fn read_ansi(ctx: &mut dyn HleContext, ptr: u32) -> EmuResult<String> {
    if ptr == 0 {
        return Ok(String::new());
    }
    Ok(String::from_utf8_lossy(&ctx.memory_read_cstr(ptr, 4096)?).into_owned())
}

/// Lê um nome de caminho wide (UTF-16) como `String`.
fn read_wide_path(ctx: &mut dyn HleContext, ptr: u32) -> EmuResult<String> {
    if ptr == 0 {
        return Ok(String::new());
    }
    let units = ctx.memory_read_wide(ptr, 4096)?;
    Ok(String::from_utf16_lossy(&units))
}

/// Como `read_ansi`/`read_wide_path`, mas lendo o ponteiro do argumento
/// `idx` primeiro (evita borrow duplo de `ctx` na chamada).
fn read_ansi_arg(ctx: &mut dyn HleContext, idx: u32) -> EmuResult<String> {
    let ptr = ctx.arg32(idx)?;
    read_ansi(ctx, ptr)
}

/// Versão wide de `read_ansi_arg`.
fn read_wide_arg(ctx: &mut dyn HleContext, idx: u32) -> EmuResult<String> {
    let ptr = ctx.arg32(idx)?;
    read_wide_path(ctx, ptr)
}

/// `LoadLibraryExA(lpLibFileName, hFile, dwFlags)`: como o
/// `LoadLibraryA` (as flags — `LOAD_WITH_ALTERED_SEARCH_PATH`,
/// `DONT_RESOLVE_DLL_REFERENCES` — não mudam nada para o HLE; uma DLL
/// do guest é carregada inteira de qualquer forma). Nome NULL devolve
/// a base do módulo principal. Era o primeiro import que o setup do
/// ATV Mudracer (Delphi/Inno) chamava e não existia.
fn load_library_ex_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let name_ptr = ctx.arg32(0)?;
    if name_ptr == 0 {
        return Ok(ctx.main_module_base());
    }
    let name = read_ansi(ctx, name_ptr)?;
    if let Some(base) = ctx.load_guest_module(&name) {
        if std::env::var("EMU_TRACE").is_ok() {
            eprintln!("[LoadLibraryExA] {name} -> guest base {base:#010x}");
        }
        return Ok(base);
    }
    Ok(ctx.load_library(&name))
}

/// `LoadLibraryExW`: a versão wide do acima.
fn load_library_ex_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let name_ptr = ctx.arg32(0)?;
    if name_ptr == 0 {
        return Ok(ctx.main_module_base());
    }
    let name = read_wide_path(ctx, name_ptr)?;
    if let Some(base) = ctx.load_guest_module(&name) {
        return Ok(base);
    }
    Ok(ctx.load_library(&name))
}

/// Copia um arquivo do guest usando só as primitivas do contexto
/// (abre origem/destino e despeja em blocos), para `CopyFileA/W` e
/// `MoveFileA/W`: funciona igual em raiz de host e em disco montado
/// (a origem pode vir do disco/ISO e o destino cai no workdir).
/// Devolve `false` se a origem não abre ou o destino não cria/escreve.
fn guest_copy_file(ctx: &mut dyn HleContext, src: &str, dst: &str) -> bool {
    let trace = std::env::var("EMU_FILE_TRACE").is_ok();
    let hs = ctx.file_open(src, false, false);
    if hs == 0 {
        if trace {
            eprintln!("[CopyFile] origem não abre: {src:?}");
        }
        return false;
    }
    // Cria/trunca o destino; garante a pasta pai via CreateDirectory
    // do VFS quando dá (o `open_for_write_iso`/`create_new` já cria
    // pais, mas em raiz de host o pai precisa existir).
    if let Some(i) = dst.rfind('\\') {
        let _ = ctx.file_create_dir(&dst[..i]);
    }
    let hd = ctx.file_open(dst, true, true);
    if hd == 0 {
        let _ = ctx.file_close(hs);
        return false;
    }
    let mut ok = true;
    loop {
        match ctx.file_read(hs, 64 * 1024) {
            Some(chunk) => {
                if chunk.is_empty() {
                    break;
                }
                if ctx.file_write(hd, &chunk) != chunk.len() {
                    ok = false;
                    break;
                }
            }
            None => {
                ok = false;
                break;
            }
        }
    }
    let _ = ctx.file_close(hd);
    let _ = ctx.file_close(hs);
    if trace {
        eprintln!("[CopyFile] {src:?} -> {dst:?} ok={ok}");
    }
    ok
}

/// `CopyFileA(lpExistingFileName, lpNewFileName, bFailIfExists)`.
fn copy_file_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let src = read_ansi_arg(ctx, 0)?;
    let dst = read_ansi_arg(ctx, 1)?;
    let fail_if_exists = ctx.arg32(2)? != 0;
    if src.is_empty() || dst.is_empty() {
        ctx.set_last_error(2);
        return Ok(0);
    }
    if fail_if_exists && ctx.file_attributes(&dst) != u32::MAX {
        ctx.set_last_error(80); // ERROR_FILE_EXISTS
        return Ok(0);
    }
    if guest_copy_file(ctx, &src, &dst) {
        Ok(1)
    } else {
        ctx.set_last_error(2);
        Ok(0)
    }
}

/// `CopyFileW`.
fn copy_file_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let src = read_wide_arg(ctx, 0)?;
    let dst = read_wide_arg(ctx, 1)?;
    let fail_if_exists = ctx.arg32(2)? != 0;
    if src.is_empty() || dst.is_empty() {
        ctx.set_last_error(2);
        return Ok(0);
    }
    if fail_if_exists && ctx.file_attributes(&dst) != u32::MAX {
        ctx.set_last_error(80);
        return Ok(0);
    }
    if guest_copy_file(ctx, &src, &dst) {
        Ok(1)
    } else {
        ctx.set_last_error(2);
        Ok(0)
    }
}

/// `MoveFileA(lpExistingFileName, lpNewFileName)`: copia + apaga a
/// origem (numa raiz só, é o bastante; origem no disco somente-leitura
/// fica no disco, o destino é o que importa para o instalador).
fn move_file_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let src = read_ansi_arg(ctx, 0)?;
    let dst = read_ansi_arg(ctx, 1)?;
    if src.is_empty() || dst.is_empty() || src.eq_ignore_ascii_case(&dst) {
        if !src.is_empty() && src.eq_ignore_ascii_case(&dst) {
            return Ok(1);
        }
        ctx.set_last_error(2);
        return Ok(0);
    }
    if !guest_copy_file(ctx, &src, &dst) {
        ctx.set_last_error(2);
        return Ok(0);
    }
    let _ = ctx.file_remove(&src);
    Ok(1)
}

/// `MoveFileW`.
fn move_file_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let src = read_wide_arg(ctx, 0)?;
    let dst = read_wide_arg(ctx, 1)?;
    if src.is_empty() || dst.is_empty() {
        ctx.set_last_error(2);
        return Ok(0);
    }
    if !guest_copy_file(ctx, &src, &dst) {
        ctx.set_last_error(2);
        return Ok(0);
    }
    let _ = ctx.file_remove(&src);
    Ok(1)
}

/// `RemoveDirectoryA(lpPathName)`.
fn remove_directory_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let name = read_ansi_arg(ctx, 0)?;
    if ctx.file_remove_dir(&name) {
        Ok(1)
    } else {
        ctx.set_last_error(3); // ERROR_PATH_NOT_FOUND (ou não-vazia)
        Ok(0)
    }
}

/// `RemoveDirectoryW`.
fn remove_directory_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let name = read_wide_arg(ctx, 0)?;
    if ctx.file_remove_dir(&name) {
        Ok(1)
    } else {
        ctx.set_last_error(3);
        Ok(0)
    }
}

/// `DeleteFileW`.
fn delete_file_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let name = read_wide_arg(ctx, 0)?;
    Ok(ctx.file_remove(&name) as u32)
}

/// `CreateDirectoryW`.
fn create_directory_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let name = read_wide_arg(ctx, 0)?;
    Ok(ctx.file_create_dir(&name) as u32)
}

fn open_file_legacy(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // OpenFile(lpFileName, lpReOpenBuff, fuMode) -> HFILE (-1 em erro).
    // fuMode: OF_READ=0, OF_WRITE=1, OF_READWRITE=2, OF_CREATE=0x1000.
    let name = read_ansi_arg(ctx, 0)?;
    let buff = ctx.arg32(1)?;
    let mode = ctx.arg32(2)?;
    let write = mode & 0x3 != 0;
    let create = mode & 0x1000 != 0;
    let h = ctx.file_open(&name, write || create, create);
    if h == 0 {
        ctx.set_last_error(2);
        if buff != 0 {
            let _ = ctx.memory_write_buf(buff + 2, &2u16.to_le_bytes());
        }
        return Ok(u32::MAX);
    }
    if buff != 0 {
        // OFSTRUCT (136 bytes): cBytes, fFixedDisk, nErrCode (WORD),
        // reserved1 (DWORD), szPathName[128] no offset 8. Escreve só
        // cabeçalho + caminho — zerar o struct inteiro passava do
        // buffer do guest e atropelava o frame dele (saved EBP/ret).
        let _ = ctx.memory_write_buf(buff, &[136, 1]);
        let _ = ctx.memory_write_buf(buff + 2, &0u16.to_le_bytes());
        let n = name.len().min(127);
        let _ = ctx.memory_write_buf(buff + 8, &name.as_bytes()[..n]);
        let _ = ctx.memory_write_buf(buff + 8 + n as u32, &[0]);
    }
    Ok(h)
}

fn l_open(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // _lopen(lpPathName, iReadWrite): OF_READ=0/OF_WRITE=1/OF_READWRITE=2.
    let name = read_ansi_arg(ctx, 0)?;
    let mode = ctx.arg32(1)?;
    let write = mode & 0x3 != 0;
    let h = ctx.file_open(&name, write, false);
    if h == 0 {
        ctx.set_last_error(2);
        return Ok(u32::MAX);
    }
    Ok(h)
}
fn l_close(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let h = ctx.arg32(0)?;
    Ok(if ctx.file_close(h) { 0 } else { u32::MAX })
}
fn l_read(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // _lread(hFile, lpBuffer, uBytes) -> bytes lidos ou -1 (HFILE_ERROR)
    let h = ctx.arg32(0)?;
    let buf = ctx.arg32(1)?;
    let count = ctx.arg32(2)? as usize;
    match ctx.file_read(h, count) {
        Some(data) => {
            if buf != 0 && !data.is_empty() {
                let _ = ctx.memory_write_buf(buf, &data);
            }
            Ok(data.len() as u32)
        }
        None => Ok(u32::MAX),
    }
}
fn l_write(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let h = ctx.arg32(0)?;
    let buf = ctx.arg32(1)?;
    let count = ctx.arg32(2)? as usize;
    let mut data = vec![0u8; count];
    if ctx.memory_read_buf(buf, &mut data).is_err() {
        return Ok(u32::MAX);
    }
    let n = ctx.file_write(h, &data);
    Ok(if n == 0 && count > 0 {
        u32::MAX
    } else {
        n as u32
    })
}
fn l_lseek(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // _llseek(hFile, lOffset, iOrigin) -> novo ponteiro ou -1
    let h = ctx.arg32(0)?;
    let off = ctx.arg32(1)? as i32;
    let origin = ctx.arg32(2)?;
    match ctx.file_seek(h, off as i64, origin) {
        Some(p) => Ok(p),
        None => Ok(u32::MAX),
    }
}
fn l_creat(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let name = read_ansi_arg(ctx, 0)?;
    let h = ctx.file_open(&name, true, true);
    Ok(if h == 0 { u32::MAX } else { h })
}

fn is_valid_code_page(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // IsValidCodePage(uCodePage): TRUE para as páginas conhecidas.
    let cp = ctx.arg32(0)?;
    let ok = matches!(
        cp,
        0 | 37
            | 437
            | 708
            | 720
            | 737
            | 775
            | 850
            | 852
            | 855
            | 857
            | 858
            | 860
            | 861
            | 862
            | 863
            | 864
            | 865
            | 866
            | 869
            | 870
            | 874
            | 932
            | 936
            | 949
            | 950
            | 1250
            | 1251
            | 1252
            | 1253
            | 1254
            | 1255
            | 1256
            | 1257
            | 1258
            | 20866
            | 28591
            | 28592
            | 28593
            | 28594
            | 28595
            | 28596
            | 28597
            | 28598
            | 28599
            | 28603
            | 28605
            | 50220
            | 50221
            | 50222
            | 65000
            | 65001
    );
    Ok(if ok { 1 } else { 0 })
}
fn get_system_default_lcid(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0409)
}
fn ver_language_name_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // VerLanguageNameA(wLang, szLang, cchSize): "English" (en-US).
    let out = ctx.arg32(1)?;
    let cch = ctx.arg32(2)? as usize;
    let s = "English";
    if out != 0 && cch > 0 {
        let n = s.len().min(cch - 1);
        let _ = ctx.memory_write_buf(out, &s.as_bytes()[..n]);
        let _ = ctx.memory_write_buf(out + n as u32, &[0]);
        return Ok((n + 1) as u32);
    }
    Ok((s.len() + 1) as u32)
}
fn get_short_path_name_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetShortPathNameA(lpLongPath, lpszShortPath, cchBuffer): sem
    // alias 8.3 neste VFS — devolve o próprio caminho (truncado se
    // preciso) e o comprimento necessário.
    let long_ptr = ctx.arg32(0)?;
    let short_ptr = ctx.arg32(1)?;
    let cch = ctx.arg32(2)? as usize;
    let long = read_ansi(ctx, long_ptr)?;
    let need = long.len() as u32 + 1;
    if short_ptr == 0 || cch == 0 {
        return Ok(need);
    }
    let n = long.len().min(cch - 1);
    ctx.memory_write_buf(short_ptr, &long.as_bytes()[..n])?;
    ctx.memory_write_buf(short_ptr + n as u32, &[0])?;
    Ok(long.len() as u32)
}
fn search_path_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SearchPathA(lpPath, lpFileName, lpExtension, nBufferLength,
    // lpBuffer, lpFilePart): procura lpPath (lista `;`) + diretórios
    // padrão do emulador; devolve o comprimento copiado ou 0.
    let path_ptr = ctx.arg32(0)?;
    let file_ptr = ctx.arg32(1)?;
    let buf_ptr = ctx.arg32(3)?;
    let size = ctx.arg32(4)? as usize;
    let part_ptr = ctx.arg32(5)?;
    let file = read_ansi(ctx, file_ptr)?;
    if file.is_empty() {
        return Ok(0);
    }
    let mut dirs: Vec<String> = Vec::new();
    if path_ptr != 0 {
        let p = read_ansi(ctx, path_ptr)?;
        for d in p.split(';') {
            if !d.is_empty() {
                dirs.push(d.to_string());
            }
        }
    }
    dirs.push("C:\\WINDOWS\\SYSTEM32".to_string());
    dirs.push("C:\\WINDOWS".to_string());
    dirs.push("C:\\".to_string());
    let mut found: Option<String> = None;
    if ctx.file_attributes(&file) != u32::MAX {
        found = Some(file.clone());
    } else {
        for d in &dirs {
            let cand = format!("{}\\{}", d.trim_end_matches('\\'), file);
            if ctx.file_attributes(&cand) != u32::MAX {
                found = Some(cand);
                break;
            }
        }
    }
    let Some(cand) = found else { return Ok(0) };
    let need = cand.len() as u32 + 1;
    if buf_ptr != 0 && size >= need as usize {
        ctx.memory_write_buf(buf_ptr, cand.as_bytes())?;
        ctx.memory_write_buf(buf_ptr + cand.len() as u32, &[0])?;
        if part_ptr != 0 {
            let off = cand.rfind('\\').map(|i| i + 1).unwrap_or(0) as u32;
            ctx.memory_write_u32(part_ptr, buf_ptr + off)?;
        }
        return Ok(cand.len() as u32);
    }
    Ok(need)
}

fn get_proc_address(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let module = ctx.arg32(0)?;
    let name_ptr = ctx.arg32(1)?;
    let func = if name_ptr > 0xFFFF {
        String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).into_owned()
    } else {
        format!("ord#{name_ptr}")
    };
    let dll = ctx
        .library_name(module)
        .unwrap_or_else(|| "kernel32.dll".to_string());
    let addr = ctx.resolve_import(&dll, &func);
    if std::env::var("EMU_TRACE").is_ok() {
        let ok = if addr != 0 { "ok" } else { "NULL" };
        eprintln!("[GetProcAddress] {dll}!{func} -> {ok}");
    }
    Ok(addr)
}

fn free_library(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // FreeLibrary(hModule): descarrega o módulo (remove de loaded_libs).
    // Handle desconhecido é FALSE + ERROR_INVALID_HANDLE. As funções
    // HLE continuam resolvendo por nome (thunks), então chamar uma
    // função de uma DLL descarregada ainda funciona — só o registro some.
    let h = ctx.arg32(0)?;
    if ctx.unload_library(h) {
        Ok(1)
    } else {
        ctx.set_last_error(6); // ERROR_INVALID_HANDLE
        Ok(0)
    }
}

/// `RtlUnwind(TargetFrame, TargetIp, ExceptionRecord, ReturnValue)`.
///
/// Desenrola a cadeia SEH até `TargetFrame` e transfere o controle para
/// `TargetIp` (ou para o retorno da função que chamou, se `TargetIp==0`),
/// deixando `ReturnValue` em `eax`. Usado pelo `__except` do MSVC.
fn rtl_unwind(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let target_frame = ctx.arg32(0)?;
    let target_ip = ctx.arg32(1)?;
    let ret_value = ctx.arg32(3)?;
    // Restaura `fs:[0]` para o frame alvo (fim da cadeia até ele).
    if target_frame != 0 {
        // Sobe a cadeia até o frame alvo.
        let fsb = ctx.regs().fs_base;
        let mut seh = ctx.memory_read_u32(fsb).unwrap_or(0xFFFF_FFFF);
        for _ in 0..64 {
            if seh == 0xFFFF_FFFF || seh == 0 || seh == target_frame {
                break;
            }
            let prev = ctx.memory_read_u32(seh).unwrap_or(0xFFFF_FFFF);
            if prev == 0xFFFF_FFFF {
                break;
            }
            seh = prev;
        }
        // Ajusta o `fs:[0]` ao frame alvo.
        let _ = ctx.memory_write_u32(fsb, target_frame);
    }
    if target_ip != 0 {
        ctx.regs_mut().eip = target_ip;
    }
    ctx.regs_mut().eax = ret_value;
    Ok(0)
}

fn is_bad_read_ptr(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    let len = ctx.arg32(1)?;
    Ok(!ctx.is_mapped(ptr, len as usize) as u32)
}

fn is_bad_write_ptr(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    let len = ctx.arg32(1)?;
    Ok(!ctx.is_mapped(ptr, len as usize) as u32)
}

fn is_bad_code_ptr(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    Ok(!ctx.is_mapped(ptr, 1) as u32)
}

/// Preenche um STARTUPINFO(A/W) real: cb=68, lpDesktop="WinSta0\Default",
/// dwXSize/dwYSize = display, dwFlags=STARTF_USESHOWWINDOW,
/// wShowWindow=SW_SHOWNORMAL. O resto é 0 (sem console/std handles).
fn write_startup_info(ctx: &mut dyn HleContext, ptr: u32, wide: bool) -> EmuResult<()> {
    let (w, h) = ctx.display_size();
    let desktop = if wide {
        let units: Vec<u16> = "WinSta0\\Default".encode_utf16().collect();
        let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        let addr = ctx.guest_alloc(bytes.len() as u32 + 2, 2);
        ctx.memory_write_buf(addr, &bytes)?;
        ctx.memory_write_buf(addr + bytes.len() as u32, &[0, 0])?;
        addr
    } else {
        let bytes = b"WinSta0\\Default";
        let addr = ctx.guest_alloc(bytes.len() as u32 + 1, 1);
        ctx.memory_write_buf(addr, bytes)?;
        ctx.memory_write_buf(addr + bytes.len() as u32, &[0])?;
        addr
    };
    let dwords: [u32; 17] = [
        68,      // cb
        0,       // lpReserved
        desktop, // lpDesktop
        0,       // lpTitle
        0,       // dwX
        0,       // dwY
        w,       // dwXSize
        h,       // dwYSize
        0,       // dwXCountChars
        0,       // dwYCountChars
        0,       // dwFillAttribute
        1,       // dwFlags = STARTF_USESHOWWINDOW
        1,       // wShowWindow = SW_SHOWNORMAL (+ cbReserved2 = 0)
        0,       // lpReserved2
        0,       // hStdInput
        0,       // hStdOutput
        0,       // hStdError
    ];
    for (i, v) in dwords.iter().enumerate() {
        ctx.memory_write_u32(ptr + i as u32 * 4, *v)?;
    }
    Ok(())
}

fn get_startup_info_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    write_startup_info(ctx, ptr, false)?;
    Ok(0)
}

fn debug_string_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    let s = ctx.memory_read_cstr(ptr, 1024)?;
    eprintln!("[OutputDebugString] {}", String::from_utf8_lossy(&s));
    // No celular o eprintln se perde: a string do guest (marcos de
    // init do engine) vai para o anel diagnóstico exportável.
    emu_api::diag::diag_log_limited(
        "output_debug_string",
        60,
        format!("OutputDebugString: {}", String::from_utf8_lossy(&s).trim()),
    );
    Ok(0)
}

// ---- Lote do CRT/`KERNEL32` ----

fn get_version(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `GetVersion()` NÃO recebe argumentos: devolve o DWORD da versão
    // direto em eax — byte baixo = major, byte seguinte = minor, word
    // alta = build (NT). "5.1.2600" (Windows XP SP3) = 0x0A28_0105.
    // (Antes este handler era compartilhado com `GetVersionExA` e lia
    // arg0 como ponteiro de OSVERSIONINFOA — com arg0 = 0 no caso do
    // `GetVersion` sem argumentos, a leitura em 0x00000000 abortava o run
    // na primeira chamada; foi o que travou o Antz no entry point.)
    Ok(0x0A28_0105)
}

fn get_version_ex_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `GetVersionExA(LPOSVERSIONINFOA)`: preenche a struct, devolve != 0.
    // OSVERSIONINFOA: largura=1, "5.1.2600" (Windows XP), platform 2.
    // O limiar é `sizeof(OSVERSIONINFOA)` = 148, não 276 (esse é o
    // tamanho da versão **W**/Unicode). Com 276 o handler nunca escrevia
    // nada para a struct ANSI de 148 bytes, e o teste de versão do
    // SND do Batman: Vengeance (`dwPlatformId == 0`) falhava.
    let ptr = ctx.arg32(0)?;
    let size = ctx.memory_read_u32(ptr)?;
    if size >= 148 {
        ctx.memory_write_u32(ptr + 4, 5)?; // major
        ctx.memory_write_u32(ptr + 8, 1)?; // minor
        ctx.memory_write_u32(ptr + 12, 2600)?; // build
        let platform: u32 = std::env::var("EMU_VER_PLATFORM")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(2);
        ctx.memory_write_u32(ptr + 16, platform)?; // platform = VER_PLATFORM_WIN32_NT
        ctx.memory_write_buf(ptr + 20, b"Service Pack 3\0")?;
    }
    Ok(1)
}

fn get_version_ex_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    let size = ctx.memory_read_u32(ptr)?;
    // `sizeof(OSVERSIONINFOW)` = 276 (284 é a versão EX).
    if size >= 276 {
        ctx.memory_write_u32(ptr + 4, 5)?;
        ctx.memory_write_u32(ptr + 8, 1)?;
        ctx.memory_write_u32(ptr + 12, 2600)?;
        ctx.memory_write_u32(ptr + 16, 2)?;
    }
    Ok(1)
}

fn global_memory_status(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `GlobalMemoryStatus(LPMEMORYSTATUS)`: retorno void. Preenche a
    // struct de 32 bytes com valores plausíveis de Windows XP com
    // bastante RAM — todos != 0. O Bob Esponja (sb4.exe, chamador
    // 0x42109f) faz um cheque de requisitos de memória no startup e
    // exige dwAvailPhys, dwTotalPageFile, dwAvailPageFile e
    // dwTotalVirtual != 0; sem este handler o jogo morria no primeiro
    // run ("import não implementado").
    let ptr = ctx.arg32(0)?;
    let size = ctx.memory_read_u32(ptr)?;
    if size >= 32 {
        ctx.memory_write_u32(ptr + 4, 25)?; // dwMemoryLoad (%)
        ctx.memory_write_u32(ptr + 8, 512 * 1024 * 1024)?; // dwTotalPhys
        ctx.memory_write_u32(ptr + 12, 256 * 1024 * 1024)?; // dwAvailPhys
        ctx.memory_write_u32(ptr + 16, 1024 * 1024 * 1024)?; // dwTotalPageFile
        ctx.memory_write_u32(ptr + 20, 700 * 1024 * 1024)?; // dwAvailPageFile
        ctx.memory_write_u32(ptr + 24, 2 * 1024 * 1024 * 1024)?; // dwTotalVirtual
        ctx.memory_write_u32(ptr + 28, 1_900 * 1024 * 1024)?; // dwAvailVirtual
    }
    Ok(0)
}

/// Handle do heap do processo (nunca destruível, como no Windows).
const PROCESS_HEAP: u32 = 0x00A0_0000;

/// Heaps criados por `HeapCreate` (conjunto de handles vivos). O pool de
/// memória é compartilhado (`guest_alloc`); só o handle é por heap.
static HEAP_HANDLES: std::sync::Mutex<std::collections::BTreeSet<u32>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());
static NEXT_HEAP_HANDLE: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0x00A0_0001);

fn heap_create(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // HeapCreate: devolve um handle distinto por heap (antes era o fixo
    // 0x00A0_0000, igual ao heap do processo). O pool é compartilhado.
    let h = NEXT_HEAP_HANDLE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if let Ok(mut set) = HEAP_HANDLES.lock() {
        set.insert(h);
    }
    Ok(h)
}

fn get_process_heap(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(PROCESS_HEAP)
}

fn heap_destroy(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // HeapDestroy(hHeap): o heap do processo não pode ser destruído
    // (FALSE + ERROR_INVALID_PARAMETER); um heap criado por HeapCreate é
    // removido do conjunto e devolve TRUE; handle desconhecido é FALSE +
    // ERROR_INVALID_HANDLE.
    let h = ctx.arg32(0)?;
    if h == PROCESS_HEAP {
        ctx.set_last_error(87); // ERROR_INVALID_PARAMETER
        return Ok(0);
    }
    let removed = HEAP_HANDLES
        .lock()
        .map(|mut set| set.remove(&h))
        .unwrap_or(false);
    if removed {
        Ok(1)
    } else {
        ctx.set_last_error(6); // ERROR_INVALID_HANDLE
        Ok(0)
    }
}

fn heap_alloc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // HeapAlloc(hHeap, dwFlags, dwBytes). HEAP_ZERO_MEMORY = 0x8.
    let flags = ctx.arg32(1)?;
    let size = ctx.arg32(2)?;
    HEAP_ALLOC_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    HEAP_ALLOC_BYTES.fetch_add(size as u64, std::sync::atomic::Ordering::Relaxed);
    let p = ctx.guest_alloc(size, 8);
    if flags & 0x8 != 0 && p != 0 && size > 0 {
        // `guest_alloc` devolve memória nova (mmap zerado), mas reutilizações
        // futuras podem não estar zeradas — garantimos zerando explicitamente.
        let zeros = vec![0u8; size as usize];
        let _ = ctx.memory_write_buf(p, &zeros);
    }
    Ok(p)
}

fn heap_free(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // HeapFree(hHeap, dwFlags, lpMem): devolve o bloco à free-list
    // (`guest_free`); o bloco é reutilizado pelo próximo HeapAlloc /
    // GlobalAlloc / malloc do mesmo tamanho. NULL é no-op com sucesso
    // (o Windows falha, mas o comportamento antigo era sempre sucesso e
    // nenhum jogo deve depender do erro). Ponteiro desconhecido também
    // devolve sucesso (o `guest_free` ignora) — o observável é o reuso.
    let mem = ctx.arg32(2)?;
    if mem != 0 {
        HEAP_FREE_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        HEAP_FREE_BYTES.fetch_add(
            ctx.heap_size(mem) as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
        ctx.guest_free(mem);
    }
    Ok(1)
}

fn heap_realloc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // HeapReAlloc(hHeap, flags, lpMem, dwBytes): aloca um bloco novo e **copia**
    // o conteúdo antigo (o comportamento real do Windows). Sem isso o jogo lê
    // lixo/nulos do bloco realocado. O bloco antigo é liberado (antes vazava).
    let old = ctx.arg32(2)?;
    let size = ctx.arg32(3)?;
    HEAP_ALLOC_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    HEAP_ALLOC_BYTES.fetch_add(size as u64, std::sync::atomic::Ordering::Relaxed);
    let new = ctx.guest_alloc(size, 8);
    if new != 0 && old != 0 {
        let old_size = ctx.heap_size(old);
        HEAP_FREE_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        HEAP_FREE_BYTES.fetch_add(old_size as u64, std::sync::atomic::Ordering::Relaxed);
        let copy = old_size.min(size);
        if copy > 0 {
            let mut buf = vec![0u8; copy as usize];
            ctx.memory_read_buf(old, &mut buf)?;
            ctx.memory_write_buf(new, &buf)?;
        }
        ctx.guest_free(old);
    }
    Ok(new)
}

fn heap_size(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // HeapSize(hHeap, flags, lpMem): devolve o tamanho real da alocação.
    let mem = ctx.arg32(2)?;
    Ok(ctx.heap_size(mem))
}

fn heap_validate(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // HeapValidate(hHeap, dwFlags, lpMem): lpMem==NULL valida o heap
    // inteiro (sempre válido aqui); senão o ponteiro tem que ser a base
    // de um bloco vivo (`is_live_alloc`). Bloco desconhecido ou já
    // liberado é FALSE + ERROR_INVALID_PARAMETER. (Antz chama no boot.)
    let mem = ctx.arg32(2)?;
    if mem == 0 {
        return Ok(1);
    }
    if ctx.is_live_alloc(mem) {
        Ok(1)
    } else {
        ctx.set_last_error(87); // ERROR_INVALID_PARAMETER
        Ok(0)
    }
}

fn local_alloc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // LocalAlloc(uFlags, dwBytes). LMEM_ZEROINIT = 0x40. O setup do ATV
    // (Delphi) aloca assim no init — sem ele o boot morria no 1º uso.
    let flags = ctx.arg32(0)?;
    let size = ctx.arg32(1)?;
    let p = ctx.guest_alloc(size, 8);
    if flags & 0x40 != 0 && p != 0 && size > 0 {
        let zeros = vec![0u8; size as usize];
        let _ = ctx.memory_write_buf(p, &zeros);
    }
    Ok(p)
}

fn local_free(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // LocalFree(hMem): devolve NULL em sucesso.
    let h = ctx.arg32(0)?;
    if h != 0 {
        ctx.guest_free(h);
    }
    Ok(0)
}

fn local_realloc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // LocalReAlloc(hMem, dwBytes, uFlags): novo bloco + cópia, como o
    // HeapReAlloc.
    let old = ctx.arg32(0)?;
    let size = ctx.arg32(1)?;
    let flags = ctx.arg32(2)?;
    let new = ctx.guest_alloc(size, 8);
    if new != 0 && old != 0 {
        let copy = ctx.heap_size(old).min(size);
        if copy > 0 {
            let mut buf = vec![0u8; copy as usize];
            ctx.memory_read_buf(old, &mut buf)?;
            ctx.memory_write_buf(new, &buf)?;
        }
        ctx.guest_free(old);
    }
    if flags & 0x40 != 0 && new != 0 && size > 0 {
        let zeros = vec![0u8; size as usize];
        let _ = ctx.memory_write_buf(new, &zeros);
    }
    Ok(new)
}

fn set_file_time(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetFileTime(hFile, lpCreationTime, lpLastAccessTime, lpLastWriteTime):
    // os tempos não são observados pelo guest aqui; TRUE.
    Ok(1)
}

fn get_disk_free_space_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetDiskFreeSpaceA(root, lpSectorsPerCluster, lpBytesPerSector,
    // lpNumberOfFreeClusters, lpTotalNumberOfClusters): mesmos valores
    // do host do `GetDiskFreeSpaceExA`, em clusters de 4 KiB.
    let root = ctx.arg32(0)?;
    let spc = ctx.arg32(1)?;
    let bps = ctx.arg32(2)?;
    let free_c = ctx.arg32(3)?;
    let total_c = ctx.arg32(4)?;
    let (avail, total) = disk_free_space(ctx, root).unwrap_or((0x1000_00000000, 0x2000_00000000));
    if spc != 0 {
        ctx.memory_write_u32(spc, 8)?;
    }
    if bps != 0 {
        ctx.memory_write_u32(bps, 512)?;
    }
    if free_c != 0 {
        ctx.memory_write_u32(free_c, (avail / 4096) as u32)?;
    }
    if total_c != 0 {
        ctx.memory_write_u32(total_c, (total / 4096) as u32)?;
    }
    Ok(1)
}

fn format_message_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // FormatMessageA: sem tabela de mensagens do Windows aqui; buffer
    // vazio, 0 (o chamador usa o texto alternativo dele).
    let buf = ctx.arg32(4)?;
    let size = ctx.arg32(5)?;
    if buf != 0 && size > 0 {
        ctx.memory_write_buf(buf, &[0])?;
    }
    Ok(0)
}

// ---- Recursos do PE do guest (FindResource/LoadResource/...) ----
//
// O setup do ATV (Inno/Delphi) carrega strings de RT_STRING via
// FindResource: com o stub NULL ele lançava a exceção Delphi
// 0xEEDFADE e saía sem instalar. Aqui a árvore de recursos é lida da
// memória do guest mapeada (imagem do PE carregada), então
// Load/LockResource devolvem o VA real dos dados no módulo — o guest
// lê dali como no Windows. Handles são sintéticos (mapa estático
// handle -> (VA, tamanho)).

static RESOURCE_HANDLES: std::sync::Mutex<Option<std::collections::HashMap<u32, (u32, u32)>>> =
    std::sync::Mutex::new(None);
static NEXT_RESOURCE_HANDLE: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0x5100_0000);

fn resource_store(handle: u32, va: u32, size: u32) {
    let mut map = RESOURCE_HANDLES.lock().unwrap_or_else(|e| e.into_inner());
    map.get_or_insert_with(Default::default)
        .insert(handle, (va, size));
}
fn resource_lookup(handle: u32) -> Option<(u32, u32)> {
    let map = RESOURCE_HANDLES.lock().unwrap_or_else(|e| e.into_inner());
    map.as_ref().and_then(|m| m.get(&handle).copied())
}

#[derive(Clone, Debug, PartialEq)]
enum ResWant {
    Id(u32),
    Name(String),
}

fn res_want(ctx: &mut dyn HleContext, ptr: u32) -> Option<ResWant> {
    if ptr <= 0xFFFF {
        Some(ResWant::Id(ptr))
    } else {
        let bytes = ctx.memory_read_cstr(ptr, 512).ok()?;
        Some(ResWant::Name(String::from_utf8_lossy(&bytes).into_owned()))
    }
}

fn res_entry_matches(
    ctx: &mut dyn HleContext,
    res_base: u32,
    name_field: u32,
    want: &ResWant,
) -> bool {
    if name_field & 0x8000_0000 != 0 {
        // String: u16 len + UTF-16 em res_base + (name_field & 0x7FFFFFFF).
        let ResWant::Name(w) = want else { return false };
        let sp = res_base.wrapping_add(name_field & 0x7FFF_FFFF);
        let Ok(len) = ctx.memory_read_u32(sp) else {
            return false;
        };
        let n = (len & 0xFFFF) as usize;
        let mut units = Vec::with_capacity(n);
        for i in 0..n {
            match ctx.memory_read_u32(sp + 2 + (i as u32) * 2) {
                Ok(v) => units.push((v & 0xFFFF) as u16),
                Err(_) => return false,
            }
        }
        String::from_utf16_lossy(&units).eq_ignore_ascii_case(w)
    } else {
        matches!(want, ResWant::Id(id) if (name_field & 0xFFFF) == *id)
    }
}

/// Acha, num diretório de recursos, a entrada que casa `want`;
/// devolve o OffsetToData da entrada.
fn res_find_entry(
    ctx: &mut dyn HleContext,
    res_base: u32,
    dir: u32,
    want: &ResWant,
) -> Option<u32> {
    let ru32 = |ctx: &mut dyn HleContext, a: u32| ctx.memory_read_u32(a).ok();
    let named = (ru32(ctx, dir + 12).unwrap_or(0) & 0xFFFF) as usize;
    let ids = (ru32(ctx, dir + 14).unwrap_or(0) & 0xFFFF) as usize;
    let total = named + ids;
    if total > 4096 {
        return None;
    }
    for i in 0..total {
        let entry = dir + 16 + (i as u32) * 8;
        let name_field = ru32(ctx, entry)?;
        if res_entry_matches(ctx, res_base, name_field, want) {
            return ru32(ctx, entry + 4);
        }
    }
    None
}

/// Procura `(type, name)` em qualquer linguagem no módulo `base`
/// (imagem PE mapeada na memória do guest). Devolve `(VA, tamanho)`.
fn find_resource_in(
    ctx: &mut dyn HleContext,
    base: u32,
    type_want: &ResWant,
    name_want: &ResWant,
) -> Option<(u32, u32)> {
    let ru32 = |ctx: &mut dyn HleContext, a: u32| ctx.memory_read_u32(a).ok();
    let mz = ru32(ctx, base).unwrap_or(0);
    if mz & 0xFFFF != 0x5A4D {
        return None;
    }
    let e_lfanew = ru32(ctx, base + 0x3C)?;
    if ru32(ctx, base + e_lfanew).unwrap_or(0) != 0x0000_4550 {
        return None;
    }
    let opt = base + e_lfanew + 24;
    let num_dirs = ru32(ctx, opt + 92).unwrap_or(0);
    if num_dirs < 3 {
        return None;
    }
    let res_rva = ru32(ctx, opt + 96 + 16)?;
    if res_rva == 0 {
        return None;
    }
    let res_base = base.wrapping_add(res_rva);
    let type_off = res_find_entry(ctx, res_base, res_base, type_want)?;
    if type_off & 0x8000_0000 == 0 {
        return None;
    }
    let name_off = res_find_entry(
        ctx,
        res_base,
        res_base + (type_off & 0x7FFF_FFFF),
        name_want,
    )?;
    // Idioma: a primeira entrada serve (FindResourceA não pede idioma).
    let lang_dir = if name_off & 0x8000_0000 != 0 {
        res_base + (name_off & 0x7FFF_FFFF)
    } else {
        return None;
    };
    let lang_off = ru32(ctx, lang_dir + 16 + 4)?;
    if lang_off & 0x8000_0000 != 0 {
        return None;
    }
    let data_entry = res_base + lang_off;
    let data_rva = ru32(ctx, data_entry)?;
    let size = ru32(ctx, data_entry + 4)?;
    Some((base.wrapping_add(data_rva), size))
}

fn find_resource_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // FindResourceA(hModule, lpName, lpType) -> HGLOBAL (0 se não acha)
    let hmod = ctx.arg32(0)?;
    let name_p = ctx.arg32(1)?;
    let type_p = ctx.arg32(2)?;
    let (Some(nw), Some(tw)) = (res_want(ctx, name_p), res_want(ctx, type_p)) else {
        return Ok(0);
    };
    let main = ctx.main_module_base();
    let mut found = None;
    if hmod != 0 {
        found = find_resource_in(ctx, hmod, &tw, &nw);
    }
    if found.is_none() && hmod != main {
        // hModule sintético (handle de LoadLibrary) ou 0: módulo principal.
        found = find_resource_in(ctx, main, &tw, &nw);
    }
    if std::env::var("EMU_TRACE").is_ok() {
        eprintln!("[FindResourceA] hmod={hmod:#010x} name={nw:?} type={tw:?} -> {found:?}");
    }
    match found {
        Some((va, size)) => {
            let h = NEXT_RESOURCE_HANDLE.fetch_add(16, std::sync::atomic::Ordering::Relaxed);
            resource_store(h, va, size);
            Ok(h)
        }
        None => Ok(0),
    }
}

fn load_resource(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // LoadResource(hResInfo): HGLOBAL -> ponteiro para os dados (o VA
    // real na imagem mapeada). O chamador Delphi empilha (hmod,
    // handle) — 2 args — então se o arg0 não é um handle nosso,
    // tenta o arg1.
    let h0 = ctx.arg32(0)?;
    let h = if resource_lookup(h0).is_some() {
        h0
    } else {
        ctx.arg32(1).unwrap_or(0)
    };
    Ok(resource_lookup(h).map(|(va, _)| va).unwrap_or(0))
}
fn lock_resource(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // LockResource(hResData): handle de LoadResource É o ponteiro;
    // aceita também o HGLOBAL direto (e o arg1, convenção Delphi).
    let h0 = ctx.arg32(0)?;
    if let Some((va, _)) = resource_lookup(h0) {
        return Ok(va);
    }
    let h1 = ctx.arg32(1).unwrap_or(0);
    if let Some((va, _)) = resource_lookup(h1) {
        return Ok(va);
    }
    Ok(h0)
}
fn sizeof_resource(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let h0 = ctx.arg32(0)?;
    let h = if resource_lookup(h0).is_some() {
        h0
    } else {
        ctx.arg32(1).unwrap_or(0)
    };
    Ok(resource_lookup(h).map(|(_, s)| s).unwrap_or(0))
}
fn free_resource(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Os dados vivem na imagem mapeada; nada a liberar.
    Ok(1)
}

fn dos_to_filetime(dos_date: u32, dos_time: u32) -> u64 {
    // DOS date: bits 15-9 ano-1980, 8-5 mês, 4-0 dia; time: 15-11 hora,
    // 10-5 minuto, 4-0 2*segundos. FILETIME: 100ns desde 1601-01-01.
    let year = 1980 + ((dos_date >> 9) & 0x7F) as i64;
    let month = ((dos_date >> 5) & 0xF) as i64;
    let day = (dos_date & 0x1F) as i64;
    let hour = ((dos_time >> 11) & 0x1F) as i64;
    let min = ((dos_time >> 5) & 0x3F) as i64;
    let sec = ((dos_time & 0x1F) * 2) as i64;
    // Dias desde 1601-01-01 (algoritmo civil de Hinnant, era 400 anos).
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days_since_epoch = era * 146097 + doe - 134774; // 1601..1970 = 134774
    let secs = days_since_epoch * 86400 + hour * 3600 + min * 60 + sec;
    (secs.max(0) as u64) * 10_000_000
}

fn filetime_to_dos(ft: u64) -> (u32, u32) {
    let secs_total = (ft / 10_000_000) as i64;
    let days = secs_total / 86400;
    let rem = secs_total % 86400;
    // Inverso do civil: dias desde 1601 -> data.
    let z = days + 134774;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    let dos_date = (((year - 1980).clamp(0, 127) as u32) << 9)
        | ((month.clamp(1, 12) as u32) << 5)
        | (day.clamp(1, 31) as u32);
    let dos_time = (((rem / 3600) as u32) << 11)
        | ((((rem / 60) % 60) as u32) << 5)
        | (((rem % 60) / 2) as u32);
    (dos_date, dos_time)
}

fn dos_date_time_to_file_time(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // DosDateTimeToFileTime(wDosDate, wDosTime, lpFileTime)
    let d = ctx.arg32(0)?;
    let t = ctx.arg32(1)?;
    let out = ctx.arg32(2)?;
    if out == 0 {
        ctx.set_last_error(87);
        return Ok(0);
    }
    let ft = dos_to_filetime(d & 0xFFFF, t & 0xFFFF);
    ctx.memory_write_u32(out, ft as u32)?;
    ctx.memory_write_u32(out + 4, (ft >> 32) as u32)?;
    Ok(1)
}

fn file_time_to_dos_date_time(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // FileTimeToDosDateTime(lpFileTime, lpDosDate, lpDosTime)
    let inp = ctx.arg32(0)?;
    let d_out = ctx.arg32(1)?;
    let t_out = ctx.arg32(2)?;
    if inp == 0 || d_out == 0 || t_out == 0 {
        ctx.set_last_error(87);
        return Ok(0);
    }
    let lo = ctx.memory_read_u32(inp)?;
    let hi = ctx.memory_read_u32(inp + 4)?;
    let (d, t) = filetime_to_dos(((hi as u64) << 32) | lo as u64);
    ctx.memory_write_u32(d_out, d)?;
    ctx.memory_write_u32(t_out, t)?;
    Ok(1)
}

fn local_file_time_to_file_time(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // LocalFileTimeToFileTime: hora local == UTC neste emulador
    // (GetLocalTime == GetSystemTime) — cópia de 64 bits.
    copy_filetime_arg(ctx)
}
fn file_time_to_local_file_time(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    copy_filetime_arg(ctx)
}
fn copy_filetime_arg(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let inp = ctx.arg32(0)?;
    let out = ctx.arg32(1)?;
    if inp == 0 || out == 0 {
        ctx.set_last_error(87);
        return Ok(0);
    }
    let lo = ctx.memory_read_u32(inp)?;
    let hi = ctx.memory_read_u32(inp + 4)?;
    ctx.memory_write_u32(out, lo)?;
    ctx.memory_write_u32(out + 4, hi)?;
    Ok(1)
}

static NEXT_ATOM: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0xC000);
fn global_add_atom_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GlobalAddAtomA: átomos sintéticos monotônicos a partir de 0xC000.
    Ok(NEXT_ATOM.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}
fn global_delete_atom(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}
fn global_handle(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GlobalHandle(lpMem): o handle É o ponteiro (GMEM_FIXED).
    Ok(ctx.arg32(0)?)
}

fn mul_div(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // MulDiv(nNumber1, nNumber2, nDenominator): -1 se denominador 0.
    let a = ctx.arg32(0)? as i32 as i64;
    let b = ctx.arg32(1)? as i32 as i64;
    let c = ctx.arg32(2)? as i32 as i64;
    if c == 0 {
        ctx.set_last_error(11); // ERROR_BAD_FORMAT-ish; -1 é o contrato
        return Ok(u32::MAX);
    }
    Ok(((a * b) / c) as u32)
}

fn create_process_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // CreateProcessA: o emulador roda UM PE; não há spawn de processo
    // filho. FALSE + ERROR_NOT_SUPPORTED deixa o instalador seguir o
    // caminho de erro em vez de esperar um handle que nunca viria.
    // (Se um instalador precisar do filho — ex.: rodar o setup de um
    // segundo disco — fica como gap diagnosticado.)
    if std::env::var("EMU_TRACE").is_ok() {
        let app = read_ansi_arg(ctx, 0).unwrap_or_default();
        let cmd = read_ansi_arg(ctx, 1).unwrap_or_default();
        eprintln!("[CreateProcessA] não suportado: app={app:?} cmd={cmd:?}");
    }
    ctx.set_last_error(50); // ERROR_NOT_SUPPORTED
    Ok(0)
}

// ---- GlobalAlloc family (GMEM) ----
//
// O Antz (loader de WAV 0x4bce60) aloca o WAVEFORMATEX com GlobalAlloc.
// O handle devolvido É o ponteiro (o jogo usa GMEM_FIXED); GlobalLock
// devolve o próprio handle. Sem isso o loader abortava em
// `UnimplementedImport` assim que o mmio passou a abrir os .wav.
fn global_alloc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GlobalAlloc(uFlags, dwBytes). GMEM_ZEROINIT = 0x40.
    let flags = ctx.arg32(0)?;
    let size = ctx.arg32(1)?;
    let p = ctx.guest_alloc(size, 8);
    if flags & 0x40 != 0 && p != 0 && size > 0 {
        let zeros = vec![0u8; size as usize];
        let _ = ctx.memory_write_buf(p, &zeros);
    }
    Ok(p)
}

fn global_free(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GlobalFree(hMem): devolve o bloco à free-list. NULL é no-op.
    let h = ctx.arg32(0)?;
    if h != 0 {
        ctx.guest_free(h);
    }
    Ok(0) // NULL = sucesso
}

fn global_lock(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(ctx.arg32(0)?) // o handle É o ponteiro
}

fn global_unlock(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1) // TRUE = destravado
}

fn global_size(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let mem = ctx.arg32(0)?;
    Ok(ctx.heap_size(mem))
}

fn global_realloc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GlobalReAlloc(hMem, dwBytes, uFlags): aloca novo e copia o antigo.
    // O bloco antigo é liberado (antes vazava).
    let old = ctx.arg32(0)?;
    let size = ctx.arg32(1)?;
    let flags = ctx.arg32(2)?;
    let new = ctx.guest_alloc(size, 8);
    if new != 0 && old != 0 {
        let old_size = ctx.heap_size(old);
        let copy = old_size.min(size);
        if copy > 0 {
            let mut buf = vec![0u8; copy as usize];
            ctx.memory_read_buf(old, &mut buf)?;
            ctx.memory_write_buf(new, &buf)?;
        }
        ctx.guest_free(old);
    }
    if flags & 0x40 != 0 && new != 0 && size > 0 {
        let zeros = vec![0u8; size as usize];
        let _ = ctx.memory_write_buf(new, &zeros);
    }
    Ok(new)
}

fn virtual_alloc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let addr = ctx.arg32(0)?;
    let size = ctx.arg32(1)?;
    if addr != 0 {
        // Commit de uma região já reservada.
        let _ = ctx.map_region(
            addr,
            size as usize,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        );
        return Ok(addr);
    }
    let a = ctx.guest_alloc(size.max(0x1000), 0x1000);
    Ok(a)
}

fn virtual_free(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // VirtualFree(lpAddress, dwSize, dwFreeType).
    // MEM_DECOMMIT (0x4000): descomite — as páginas ficam mapeadas aqui
    // (simplificação documentada: a memória continua acessível e o bloco
    // continua vivo; o Windows a tornaria inacessível).
    // MEM_RELEASE (0x8000): libera a região inteira (dwSize tem que ser
    // 0 e o endereço tem que ser a base de uma alocação conhecida); o
    // bloco volta à free-list e é reutilizado. Endereço desconhecido ou
    // dwSize != 0 é FALSE + ERROR_INVALID_PARAMETER. NULL é no-op.
    let addr = ctx.arg32(0)?;
    let size = ctx.arg32(1)?;
    let ftype = ctx.arg32(2)?;
    if addr == 0 {
        return Ok(1);
    }
    const MEM_DECOMMIT: u32 = 0x4000;
    const MEM_RELEASE: u32 = 0x8000;
    if ftype == MEM_DECOMMIT {
        return Ok(1);
    }
    if ftype == MEM_RELEASE {
        if size != 0 || !ctx.is_live_alloc(addr) {
            ctx.set_last_error(87); // ERROR_INVALID_PARAMETER
            return Ok(0);
        }
        ctx.guest_free(addr);
        return Ok(1);
    }
    ctx.set_last_error(87);
    Ok(0)
}

/// Proteção por página (VirtualProtect/VirtualQuery). A memória do
/// guest é sempre RW na realidade — isto é só a contabilidade observável
/// (a proteção lida de volta é a que foi pedida).
static PAGE_PROT: std::sync::Mutex<std::collections::BTreeMap<u32, u32>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

fn virtual_protect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // BOOL VirtualProtect(LPVOID lpAddress, SIZE_T dwSize, DWORD
    // flNewProtect, PDWORD lpflOldProtect).
    let addr = ctx.arg32(0)?;
    let size = ctx.arg32(1)?;
    let new_prot = ctx.arg32(2)?;
    let old_ptr = ctx.arg32(3)?;
    if !ctx.is_mapped(addr, 1) {
        ctx.set_last_error(487); // ERROR_INVALID_ADDRESS
        return Ok(0);
    }
    let page = addr & !0xFFF;
    let old = PAGE_PROT
        .lock()
        .ok()
        .and_then(|m| m.get(&page).copied())
        .unwrap_or(0x04); // PAGE_READWRITE
    if let Ok(mut m) = PAGE_PROT.lock() {
        let end = addr.wrapping_add(size.max(1));
        let mut p = page;
        while p < end {
            m.insert(p, new_prot);
            p = p.wrapping_add(0x1000);
            if p == 0 {
                break;
            }
        }
    }
    if old_ptr != 0 {
        ctx.memory_write_u32(old_ptr, old)?;
    }
    Ok(1)
}

fn virtual_query(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SIZE_T VirtualQuery(LPCVOID lpAddress, PMEMORY_BASIC_INFORMATION
    //                     lpBuffer, SIZE_T dwLength).
    let addr = ctx.arg32(0)?;
    let out = ctx.arg32(1)?;
    let len = ctx.arg32(2)?;
    if len < 28 || out == 0 || !ctx.is_mapped(addr, 1) {
        return Ok(0);
    }
    let page = addr & !0xFFF;
    let prot = PAGE_PROT
        .lock()
        .ok()
        .and_then(|m| m.get(&page).copied())
        .unwrap_or(0x04); // PAGE_READWRITE
    ctx.memory_write_u32(out, page)?; // BaseAddress
    ctx.memory_write_u32(out + 4, page)?; // AllocationBase
    ctx.memory_write_u32(out + 8, prot)?; // AllocationProtect
                                          // RegionSize: do início da página até o fim do espaço de endereços.
    ctx.memory_write_u32(out + 12, 0u32.wrapping_sub(page))?;
    ctx.memory_write_u32(out + 16, 0x1000)?; // State = MEM_COMMIT
    ctx.memory_write_u32(out + 20, prot)?; // Protect
    ctx.memory_write_u32(out + 24, 0x20000)?; // Type = MEM_PRIVATE
    Ok(28)
}

fn get_system_info(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    // SYSTEM_INFO: arch=(0=INTEL,1=MIPS,2=ALPHA,3=PPC,0xFFFF=unknown). x86 = 0.
    ctx.memory_write_u32(ptr, 0)?; // dwOemId/arch
    ctx.memory_write_u32(ptr + 4, 4096)?; // dwPageSize
    ctx.memory_write_u32(ptr + 8, 0x0001_0000)?; // lpMinimumApplicationAddress
    ctx.memory_write_u32(ptr + 12, 0x7FFF_0000)?; // lpMaximumApplicationAddress
    ctx.memory_write_u32(ptr + 16, 0x1)?; // dwActiveProcessorMask
    ctx.memory_write_u32(ptr + 20, 1)?; // dwNumberOfProcessors
    ctx.memory_write_u32(ptr + 24, 0x8664_u32 & 0xFFFF)?; // dwProcessorType (x86)
    ctx.memory_write_u32(ptr + 28, 0x10000)?; // allocation granularity
    ctx.memory_write_u32(ptr + 32, 0x1000)?;
    Ok(0)
}

/// `GetSystemMetrics` — a mesma tabela do `user32` (ver
/// `crates/emu-win32-ui/src/lib.rs`): o kernel32 o registra porque há
/// jogos que o importam de lá. `display_size()` vem do contexto.
fn get_system_metrics(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let index = ctx.arg32(0)?;
    let (w, h) = ctx.display_size();
    let v = match index {
        0 => w,    // SM_CXSCREEN
        1 => h,    // SM_CYSCREEN
        2 => 16,   // SM_CXVSCROLL
        3 => 16,   // SM_CYHSCROLL
        4 => 24,   // SM_CYCAPTION
        5 => 3,    // SM_CXBORDER
        6 => 3,    // SM_CYBORDER
        7 => 3,    // SM_CXDLGFRAME
        8 => 3,    // SM_CYDLGFRAME
        11 => 32,  // SM_CXICON
        12 => 32,  // SM_CYICON
        13 => 32,  // SM_CXCURSOR
        14 => 32,  // SM_CYCURSOR
        15 => 19,  // SM_CYMENU
        16 => 1,   // SM_MOUSEPRESENT
        23 => 0,   // SM_SWAPBUTTON
        28 => 112, // SM_CXMIN
        29 => 27,  // SM_CYMIN
        32 => 4,   // SM_CXSIZEFRAME
        33 => 4,   // SM_CYSIZEFRAME
        34 => 112, // SM_CXMINTRACK
        35 => 27,  // SM_CYMINTRACK
        36 => 4,   // SM_CXDOUBLECLK
        37 => 4,   // SM_CYDOUBLECLK
        43 => 2,   // SM_CMOUSEBUTTONS
        45 => 2,   // SM_CXEDGE
        46 => 2,   // SM_CYEDGE
        _ => 0,
    };
    Ok(v)
}

fn get_cp_info(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(1)?;
    if ptr != 0 {
        // CPINFO tem 20 bytes: UINT MaxCharSize + BYTE DefaultChar[2] +
        // BYTE LeadByte[12]. Escrever EXATAMENTE 20 bytes (não mais!).
        for i in 0..5 {
            ctx.memory_write_u32(ptr + i * 4, 0)?;
        }
        ctx.memory_write_buf(ptr, &[1, 0, 0, 0])?; // MaxCharSize = 1
    }
    Ok(1)
}

fn get_acp(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1252)
}

fn get_oemcp(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(437)
}

fn multi_byte_to_wide(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let _cp = ctx.arg32(0)?;
    let _flags = ctx.arg32(1)?;
    let src = ctx.arg32(2)?;
    let srclen = ctx.arg32(3)?;
    let dst = ctx.arg32(4)?;
    let dstlen = ctx.arg32(5)?;
    let _def = ctx.arg32(6)?;
    if srclen == 0 || src == 0 {
        return Ok(0);
    }
    let s = ctx.memory_read_cstr(src, srclen as usize)?;
    // ASCII/latin1 → UTF-16.
    let mut n = 0u32;
    for &b in &s {
        if dst != 0 && (n >= dstlen) && dstlen != 0 {
            break;
        }
        if dst != 0 {
            let w = (b as u16).to_le_bytes();
            ctx.memory_write_buf(dst + n * 2, &w)?;
        }
        n += 1;
    }
    if dst != 0 && n < dstlen {
        ctx.memory_write_buf(dst + n * 2, &[0, 0])?;
    }
    Ok(n)
}

fn wide_char_to_multi(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let _cp = ctx.arg32(0)?;
    let _flags = ctx.arg32(1)?;
    let src = ctx.arg32(2)?;
    let srclen = ctx.arg32(3)?;
    let dst = ctx.arg32(4)?;
    let dstlen = ctx.arg32(5)?;
    let _def = ctx.arg32(6)?;
    if srclen == 0 {
        return Ok(0);
    }
    let w = ctx.memory_read_wide(src, srclen as usize)?;
    let mut out = Vec::with_capacity(w.len());
    for &ch in &w {
        out.push(if ch < 0x100 { ch as u8 } else { b'?' });
    }
    let n = if dstlen == 0 {
        out.len() as u32
    } else {
        let m = out.len().min(dstlen as usize);
        ctx.memory_write_buf(dst, &out[..m])?;
        m as u32
    };
    Ok(n)
}

fn tls_alloc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(ctx.tls_alloc())
}

fn tls_get(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let idx = ctx.arg32(0)?;
    Ok(ctx.tls_get(idx))
}

fn tls_set(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let idx = ctx.arg32(0)?;
    let v = ctx.arg32(1)?;
    ctx.tls_set(idx, v);
    Ok(1)
}

fn tls_free(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let idx = ctx.arg32(0)?;
    ctx.tls_free(idx);
    Ok(1)
}

fn initialize_critical_section(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Zera os 24 bytes (CRITICAL_SECTION) e registra estado real
    // por endereço no Machine (dono/recursão/fila — ACHADO-033).
    let ptr = ctx.arg32(0)?;
    for i in 0..6 {
        ctx.memory_write_u32(ptr + i * 4, 0)?;
    }
    ctx.cs_init(ptr);
    Ok(0)
}

fn delete_critical_section(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    ctx.cs_delete(ptr);
    Ok(0)
}

fn enter_critical_section(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    ctx.cs_enter(ptr);
    Ok(0)
}

fn try_enter_critical_section(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    Ok(ctx.cs_try_enter(ptr) as u32)
}

fn leave_critical_section(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    ctx.cs_leave(ptr);
    Ok(0)
}

fn interlocked_increment(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    let v = ctx.memory_read_u32(ptr)?.wrapping_add(1);
    ctx.memory_write_u32(ptr, v)?;
    Ok(v)
}

fn interlocked_decrement(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    let v = ctx.memory_read_u32(ptr)?.wrapping_sub(1);
    ctx.memory_write_u32(ptr, v)?;
    Ok(v)
}

fn interlocked_exchange(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    let v = ctx.arg32(1)?;
    let old = ctx.memory_read_u32(ptr)?;
    ctx.memory_write_u32(ptr, v)?;
    Ok(old)
}

fn query_performance_counter(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    let micros = ctx.now_micros();
    let ticks = micros * 10; // assume 10 MHz
    ctx.memory_write_u32(ptr, ticks as u32)?;
    ctx.memory_write_u32(ptr + 4, (ticks >> 32) as u32)?;
    Ok(1)
}

fn query_performance_frequency(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    ctx.memory_write_u32(ptr, 10_000_000)?;
    ctx.memory_write_u32(ptr + 4, 0)?;
    Ok(1)
}

// ---- Relógio real (host) ----
//
// `GetSystemTime`/`GetSystemTimeAsFileTime` devolviam uma data fixa
// (2024-01-01). O relógio do host (`SystemTime::now`) é a fonte real: o
// `timeGetTime` já avança com o relógio virtual, mas a data/hora do
// calendário tem de ser a do host — jogos usam-na para timestamps e saves.

/// Segundos desde a época Unix + nanossegundos, do relógio do host.
fn host_now() -> (u64, u32) {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => (d.as_secs(), d.subsec_nanos()),
        Err(_) => (0, 0),
    }
}

/// Converte dias desde 1970-01-01 em (ano, mês, dia) — algoritmo de
/// Howard Hinnant (`civil_from_days`), válido para todo o intervalo.
fn civil_from_days(z: i64) -> (u16, u16, u16) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    (if m <= 2 { y + 1 } else { y } as u16, m as u16, d as u16)
}

/// SYSTEMTIME do instante Unix: `[ano, mês, dia-da-semana, dia, hora, min,
/// seg, ms]` (domingo = 0; 1970-01-01 foi quinta-feira).
fn unix_to_systemtime(secs: u64, nanos: u32) -> [u16; 8] {
    let days = (secs / 86_400) as i64;
    let tod = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    let dow = (days + 4).rem_euclid(7) as u16;
    [
        y,
        m,
        dow,
        d,
        (tod / 3600) as u16,
        ((tod % 3600) / 60) as u16,
        (tod % 60) as u16,
        (nanos / 1_000_000) as u16,
    ]
}

/// FILETIME: intervalos de 100 ns desde 1601-01-01.
fn unix_to_filetime(secs: u64, nanos: u32) -> u64 {
    (secs + 11_644_473_600) * 10_000_000 + (nanos / 100) as u64
}

fn write_systemtime(ctx: &mut dyn HleContext, ptr: u32, st: &[u16; 8]) -> EmuResult<()> {
    for (i, v) in st.iter().enumerate() {
        ctx.memory_write_buf(ptr + i as u32 * 2, &v.to_le_bytes())?;
    }
    Ok(())
}

fn get_system_time_as_file_time(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    let (secs, nanos) = host_now();
    let ft = unix_to_filetime(secs, nanos);
    ctx.memory_write_u32(ptr, ft as u32)?;
    ctx.memory_write_u32(ptr + 4, (ft >> 32) as u32)?;
    Ok(0)
}

fn get_time_zone_information(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // TIMEZONE_INFORMATION tem 172 bytes: o emulador trabalha em UTC (não
    // há informação de fuso do host via `std`) — Bias 0, sem horário de
    // verão, nomes vazios; todos os campos zero são exatamente isso.
    // Devolve TIME_ZONE_ID_UNKNOWN (0).
    let ptr = ctx.arg32(0)?;
    for i in 0..43 {
        ctx.memory_write_u32(ptr + i * 4, 0)?;
    }
    Ok(0)
}

fn get_startup_info_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    write_startup_info(ctx, ptr, true)?;
    Ok(0)
}

fn get_module_file_name_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let _module = ctx.arg32(0)?;
    let buf = ctx.arg32(1)?;
    let size = ctx.arg32(2)?;
    let path = ctx.module_path();
    let bytes = path.as_bytes();
    let n = bytes.len().min(size.saturating_sub(1) as usize);
    if buf != 0 {
        ctx.memory_write_buf(buf, &bytes[..n])?;
        ctx.memory_write_buf(buf + n as u32, &[0])?;
    }
    Ok(n as u32)
}

fn get_environment_strings(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Bloco wide (`NOME=VALOR\0` ... `\0`): o bloco real do store.
    let mut units: Vec<u16> = Vec::new();
    for (k, v) in crt_env_all() {
        units.extend(format!("{k}={v}").encode_utf16());
        units.push(0);
    }
    units.push(0);
    let bytes: Vec<u8> = units.iter().flat_map(|w| w.to_le_bytes()).collect();
    let addr = ctx.guest_alloc(bytes.len() as u32, 2);
    ctx.memory_write_buf(addr, &bytes)?;
    Ok(addr)
}

fn get_environment_strings_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Bloco ANSI (`NOME=VALOR\0` ... `\0`): o bloco real do store.
    let mut bytes: Vec<u8> = Vec::new();
    for (k, v) in crt_env_all() {
        bytes.extend_from_slice(format!("{k}={v}").as_bytes());
        bytes.push(0);
    }
    bytes.push(0);
    let addr = ctx.guest_alloc(bytes.len() as u32, 1);
    ctx.memory_write_buf(addr, &bytes)?;
    Ok(addr)
}

fn free_environment_strings(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // FreeEnvironmentStringsA/W(lpszEnvironmentBlock): o bloco foi
    // alocado por `guest_alloc` em GetEnvironmentStrings(A/W) — devolve
    // à free-list. NULL é no-op com sucesso.
    let p = ctx.arg32(0)?;
    if p != 0 {
        ctx.guest_free(p);
    }
    Ok(1)
}

fn is_processor_feature_present(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let f = ctx.arg32(0)?;
    // Só reportamos o que realmente emulamos. SSE/MMX/SSE2/SSE3 = indisponível
    // faz o CRT usar os caminhos x87 (que temos). FPU presente = sim.
    let present = match f {
        1 => 0,  // PF_FLOATING_POINT_EMULATED
        3 => 0,  // PF_MMX_INSTRUCTIONS_AVAILABLE
        6 => 0,  // PF_XMMI_INSTRUCTIONS_AVAILABLE (SSE)
        10 => 0, // PF_XMMI64_INSTRUCTIONS_AVAILABLE (SSE2)
        13 => 0, // PF_SSE3_INSTRUCTIONS_AVAILABLE
        _ => 1,
    };
    Ok(present)
}

fn get_drive_type(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // DRIVE_FIXED=3, DRIVE_CDROM=5. O Batman procura o CD-ROM (drive D:)
    // para validar o disco ("PLAATS DE CD VAN BATMAN: VENGEANCE."): sem um
    // drive CD-ROM visível ele fica parado na tela da Ubisoft. O VFS tira
    // o drive do caminho, então D:\... resolve para os arquivos do jogo.
    let root = ctx.arg32(0)?;
    if root != 0 {
        if let Ok(s) = ctx.memory_read_cstr(root, 8) {
            if let Some(&b) = s.first() {
                if b == b'D' || b == b'd' {
                    return Ok(5); // DRIVE_CDROM
                }
            }
        }
    }
    Ok(3) // DRIVE_FIXED
}

fn get_logical_drives(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Bit 0 = A:, ... Bit 2 = C:, Bit 3 = D: (CD-ROM, ver get_drive_type).
    Ok((1 << 2) | (1 << 3))
}

fn get_disk_free_space_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetDiskFreeSpaceExA(lpDirectoryName, lpFreeBytesAvailable,
    // lpTotalNumberOfBytes, lpTotalNumberOfFreeBytes): valores reais do
    // disco do host via `statvfs` no caminho resolvido (a raiz do drive
    // quando o caminho não resolve). Antes eram valores fixos
    // (free 0x1000_00000000, total 0x2000_00000000).
    let dir = ctx.arg32(0)?;
    let free = ctx.arg32(1)?;
    let total = ctx.arg32(2)?;
    let totalfree = ctx.arg32(3)?;
    let (avail, total_bytes) =
        disk_free_space(ctx, dir).unwrap_or((0x1000_00000000, 0x2000_00000000));
    if free != 0 {
        ctx.memory_write_u32(free, avail as u32)?;
        ctx.memory_write_u32(free + 4, (avail >> 32) as u32)?;
    }
    if total != 0 {
        ctx.memory_write_u32(total, total_bytes as u32)?;
        ctx.memory_write_u32(total + 4, (total_bytes >> 32) as u32)?;
    }
    if totalfree != 0 {
        ctx.memory_write_u32(totalfree, avail as u32)?;
        ctx.memory_write_u32(totalfree + 4, (avail >> 32) as u32)?;
    }
    Ok(1)
}

/// Espaço livre/total do disco do host para um caminho do guest, via
/// `statvfs` (`f_bavail` = livre para não-root, `f_blocks` = total,
/// ambos × `f_frsize`). `None` se o caminho não resolve ou o statvfs
/// falha — o chamador usa os valores fixos antigos.
fn disk_free_space(ctx: &mut dyn HleContext, dir: u32) -> Option<(u64, u64)> {
    let path = if dir != 0 {
        let s = ctx.memory_read_cstr(dir, 260).ok()?;
        let s = String::from_utf8_lossy(&s).into_owned();
        ctx.host_path(&s).or_else(|| ctx.host_path("C:\\"))?
    } else {
        ctx.host_path("C:\\")?
    };
    let cpath = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(cpath.as_ptr(), &mut st) };
    if rc != 0 {
        return None;
    }
    let avail = (st.f_bavail as u64).saturating_mul(st.f_frsize as u64);
    let total = (st.f_blocks as u64).saturating_mul(st.f_frsize as u64);
    Some((avail, total))
}

/// Perfil de compatibilidade por jogo (ACHADO-042, Fase 6): hacks
/// calibrados num título ficam nomeados aqui, com override por
/// ambiente, em vez de hardcodes no caminho genérico. A chave é o
/// basename do exe principal (case-insensitive).
struct CompatProfile {
    /// Rótulo do CD-ROM (drive D:) quando não há ISO montado.
    cd_volume_label: Option<&'static str>,
    /// Serial do CD-ROM idem (preserva o valor que o jogo espera).
    cd_volume_serial: Option<u32>,
}

fn compat_profile(module_path: &str) -> CompatProfile {
    let base = module_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(module_path)
        .to_ascii_lowercase();
    match base.as_str() {
        // Batman: Vengeance confere o volume do CD na tela da Ubisoft;
        // instalado em pasta (sem ISO) não há PVD de onde derivar.
        "batman.exe" => CompatProfile {
            cd_volume_label: Some("BATMAN"),
            cd_volume_serial: Some(0x424D_414E), // "BMAN"
        },
        _ => CompatProfile {
            cd_volume_label: None,
            cd_volume_serial: None,
        },
    }
}

/// Serial determinístico derivado do rótulo+fs (FNV-1a): a mesma ISO
/// devolve o mesmo serial entre runs; ISOs diferentes, seriais
/// diferentes. Não é o serial gravado no disco (ISO9660 não o tem) —
/// é a derivação estável que o ACHADO-042 pede.
fn volume_serial(label: &str, fs: &str) -> u32 {
    let mut h: u32 = 0x811C_9DC5;
    for b in label.bytes().chain(fs.bytes()) {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    if h == 0 {
        1
    } else {
        h
    }
}

/// Núcleo de `GetVolumeInformationA/W` (ACHADO-042): o rótulo do
/// drive vem, nesta ordem, de (1) override `EMU_VOLUME_LABEL_<letra>`
/// (ou `EMU_VOLUME_LABEL` para o CD), (2) meio montado de verdade
/// (PVD do ISO9660 via `HleContext::volume_label`), (3) perfil de
/// compatibilidade do jogo, (4) genérico (`GAME`). O drive D: é o
/// CD-ROM virtual (`GetDriveTypeA` = DRIVE_CDROM, fs `CDFS`); os
/// demais são fixos (`NTFS`). Raiz NULL = drive corrente (C:);
/// raiz explícita tem de ser exatamente `X:\` de um drive que
/// existe (C:/D:, os de `GetLogicalDrives`). Devolve
/// `(label, fs, serial)` ou o `GetLastError` da falha.
fn volume_info(
    ctx: &dyn HleContext,
    root: Option<&str>,
) -> Result<(String, &'static str, u32), u32> {
    // ERROR_INVALID_NAME = 123, ERROR_PATH_NOT_FOUND = 3.
    let drive = match root {
        None => b'C',
        Some(s) => {
            // Raiz de volume é exatamente "X:\\" (a barra final é
            // exigida pela API): sem ':' ("D", "D\\"), sem barra
            // ("D:") ou com subpasta ("D:\\pasta") é inválida.
            let b = s.as_bytes();
            let valid = b.len() == 3
                && b[0].is_ascii_alphabetic()
                && b[1] == b':'
                && (b[2] == b'\\' || b[2] == b'/');
            if !valid {
                return Err(123);
            }
            b[0].to_ascii_uppercase()
        }
    };
    // Só existem os drives que GetLogicalDrives anuncia: C: (fixo)
    // e D: (CD-ROM virtual). Drive inexistente falha, não inventa
    // um volume "GAME" para qualquer letra.
    if drive != b'C' && drive != b'D' {
        return Err(3);
    }
    let is_cd = drive == b'D';
    let fs = if is_cd { "CDFS" } else { "NTFS" };
    let profile = compat_profile(&ctx.module_path());
    let env_label = std::env::var(format!("EMU_VOLUME_LABEL_{}", drive as char))
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            if is_cd {
                std::env::var("EMU_VOLUME_LABEL")
                    .ok()
                    .filter(|s| !s.is_empty())
            } else {
                None
            }
        });
    let (label, serial) = if let Some(l) = env_label {
        let s = volume_serial(&l, fs);
        (l, s)
    } else if let Some(l) = ctx.volume_label(drive) {
        let s = volume_serial(&l, fs);
        (l, s)
    } else if is_cd {
        match (profile.cd_volume_label, profile.cd_volume_serial) {
            (Some(l), Some(s)) => (l.to_string(), s),
            (Some(l), None) => (l.to_string(), volume_serial(l, fs)),
            _ => ("GAME".to_string(), volume_serial("GAME", fs)),
        }
    } else {
        ("GAME".to_string(), volume_serial("GAME", fs))
    };
    Ok((label, fs, serial))
}

fn get_volume_information_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetVolumeInformationA(root, volName, volNameSize, serial, maxCompLen,
    // fsFlags, fsName, fsNameSize).
    let root = ctx.arg32(0)?;
    let vol_name = ctx.arg32(1)?;
    let vol_name_size = ctx.arg32(2)?;
    let serial = ctx.arg32(3)?;
    let max_comp = ctx.arg32(4)?;
    let fs_flags = ctx.arg32(5)?;
    let fs_name = ctx.arg32(6)?;
    let fs_name_size = ctx.arg32(7)?;
    let root_s = if root != 0 {
        Some(
            ctx.memory_read_cstr(root, 260)
                .map(|s| String::from_utf8_lossy(&s).into_owned())
                .unwrap_or_default(),
        )
    } else {
        None
    };
    let (name, fs, serial_v) = match volume_info(ctx, root_s.as_deref()) {
        Ok(v) => v,
        Err(e) => {
            ctx.set_last_error(e);
            return Ok(0);
        }
    };
    if vol_name != 0 && vol_name_size > 0 {
        let bytes = name.as_bytes();
        let n = bytes.len().min(vol_name_size.saturating_sub(1) as usize);
        ctx.memory_write_buf(vol_name, &bytes[..n])?;
        ctx.memory_write_buf(vol_name + n as u32, &[0])?;
    }
    if serial != 0 {
        ctx.memory_write_u32(serial, serial_v)?;
    }
    if max_comp != 0 {
        ctx.memory_write_u32(max_comp, 255)?;
    }
    if fs_flags != 0 {
        // NTFS: CASE_SENSITIVE_SEARCH|CASE_PRESERVED_NAMES|UNICODE_ON_DISK.
        // CDFS: FILE_READ_ONLY_VOLUME.
        ctx.memory_write_u32(fs_flags, if fs == "CDFS" { 0x0008_0000 } else { 0x7 })?;
    }
    if fs_name != 0 && fs_name_size > 0 {
        let bytes = fs.as_bytes();
        let n = bytes.len().min(fs_name_size.saturating_sub(1) as usize);
        ctx.memory_write_buf(fs_name, &bytes[..n])?;
        ctx.memory_write_buf(fs_name + n as u32, &[0])?;
    }
    Ok(1)
}

fn get_volume_information_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetVolumeInformationW: mesma semântica, strings UTF-16.
    let root = ctx.arg32(0)?;
    let vol_name = ctx.arg32(1)?;
    let vol_name_size = ctx.arg32(2)?;
    let serial = ctx.arg32(3)?;
    let max_comp = ctx.arg32(4)?;
    let fs_flags = ctx.arg32(5)?;
    let fs_name = ctx.arg32(6)?;
    let fs_name_size = ctx.arg32(7)?;
    let root_s = if root != 0 {
        Some(
            ctx.memory_read_wide(root, 260)
                .map(|u| String::from_utf16_lossy(&u))
                .unwrap_or_default(),
        )
    } else {
        None
    };
    let (name, fs, serial_v) = match volume_info(ctx, root_s.as_deref()) {
        Ok(v) => v,
        Err(e) => {
            ctx.set_last_error(e);
            return Ok(0);
        }
    };
    let write_wide = |ctx: &mut dyn HleContext, dst: u32, size: u32, s: &str| -> EmuResult<()> {
        if dst == 0 || size == 0 {
            return Ok(());
        }
        let units: Vec<u16> = s.encode_utf16().collect();
        let n = units.len().min(size.saturating_sub(1) as usize);
        let mut bytes = Vec::with_capacity((n + 1) * 2);
        for w in &units[..n] {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        bytes.extend_from_slice(&0u16.to_le_bytes());
        ctx.memory_write_buf(dst, &bytes)
    };
    write_wide(ctx, vol_name, vol_name_size, &name)?;
    if serial != 0 {
        ctx.memory_write_u32(serial, serial_v)?;
    }
    if max_comp != 0 {
        ctx.memory_write_u32(max_comp, 255)?;
    }
    if fs_flags != 0 {
        ctx.memory_write_u32(fs_flags, if fs == "CDFS" { 0x0008_0000 } else { 0x7 })?;
    }
    write_wide(ctx, fs_name, fs_name_size, fs)?;
    Ok(1)
}

/// `IsDebuggerPresent`: máquina limpa, sem depurador (ACHADO-054).
/// Retornar FALSE é a semântica correta do Win32 aqui — não é bypass
/// de proteção, é o estado real do processo guest.
fn is_debugger_present(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

/// `CheckRemoteDebuggerPresent(hProcess, pbDebuggerPresent)`: idem,
/// escreve FALSE e devolve TRUE; ponteiro NULL é
/// ERROR_INVALID_PARAMETER, como no Windows.
fn check_remote_debugger_present(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let out = ctx.arg32(1)?;
    if out == 0 {
        ctx.set_last_error(87); // ERROR_INVALID_PARAMETER
        return Ok(0);
    }
    ctx.memory_write_u32(out, 0)?;
    Ok(1)
}

fn set_unhandled_exception_filter(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // LPTOP_LEVEL_EXCEPTION_FILTER SetUnhandledExceptionFilter(filter):
    // devolve o filtro ANTERIOR. O estado vive no Machine (o despacho
    // SEH do core chama o filtro; static vazava entre Machines).
    let filter = ctx.arg32(0)?;
    Ok(ctx.set_unhandled_filter(filter))
}

fn unhandled_exception_filter(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // LONG UnhandledExceptionFilter(EXCEPTION_POINTERS*): chama o filtro
    // instalado e devolve o que ele devolver; sem filtro,
    // EXCEPTION_CONTINUE_SEARCH (1).
    let info = ctx.arg32(0)?;
    let filter = ctx.unhandled_filter();
    if filter == 0 {
        return Ok(1);
    }
    Ok(ctx.call_guest(filter, &[info])?)
}

fn set_handle_count(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetHandleCount(UINT uNumber): resto do Win16 — no Win32 não limita
    // nada; o valor devolvido é o número pedido.
    ctx.arg32(0)
}

fn get_environment_variable(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetEnvironmentVariableA(nome, out, n): nº de chars copiados (sem o NUL),
    // ou o tamanho necessário se n for pequeno demais; 0 se não existir.
    let name_ptr = ctx.arg32(0)?;
    let out = ctx.arg32(1)?;
    let n = ctx.arg32(2)? as usize;
    if name_ptr == 0 {
        return Ok(0);
    }
    let name = String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).into_owned();
    match crt_env_get(&name) {
        Some(v) => {
            if out != 0 && n > 0 {
                let m = v.len().min(n - 1);
                ctx.memory_write_buf(out, &v.as_bytes()[..m])?;
                ctx.memory_write_buf(out.wrapping_add(m as u32), &[0])?;
                if v.len() >= n {
                    return Ok(v.len() as u32 + 1);
                }
            }
            Ok(v.len() as u32)
        }
        None => Ok(0),
    }
}

fn expand_environment_strings_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // ExpandEnvironmentStringsA(lpSrc, lpDst, nSize): expande %VAR%
    // do ambiente virtual (case-insensitive); variável desconhecida
    // fica como %VAR% (comportamento do Windows). Devolve o tamanho
    // necessário incluindo o NUL se o buffer for pequeno/NULL.
    let src_ptr = ctx.arg32(0)?;
    let dst_ptr = ctx.arg32(1)?;
    let size = ctx.arg32(2)? as usize;
    let src = String::from_utf8_lossy(&ctx.memory_read_cstr(src_ptr, 4096)?).into_owned();
    let env_lookup = |name: &str| -> Option<String> {
        if let Some(v) = crt_env_get(name) {
            return Some(v);
        }
        crt_env_ensure_defaults();
        if let Ok(g) = CRT_ENV.lock() {
            if let Some(m) = g.as_ref() {
                for (k, v) in m {
                    if k.eq_ignore_ascii_case(name) {
                        return Some(v.clone());
                    }
                }
            }
        }
        None
    };
    let mut out = String::with_capacity(src.len());
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' {
            if let Some(end) = chars[i + 1..].iter().position(|&c| c == '%') {
                let name: String = chars[i + 1..i + 1 + end].iter().collect();
                if !name.is_empty() {
                    match env_lookup(&name) {
                        Some(v) => out.push_str(&v),
                        None => out.extend(&chars[i..i + 1 + end + 1]),
                    }
                    i += 1 + end + 1;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    let need = out.len() + 1;
    if dst_ptr != 0 && size >= need {
        ctx.memory_write_buf(dst_ptr, out.as_bytes())?;
        ctx.memory_write_buf(dst_ptr + out.len() as u32, &[0])?;
        return Ok(out.len() as u32);
    }
    Ok(need as u32)
}

fn set_environment_variable_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetEnvironmentVariableA(nome, valor): valor NULL apaga.
    let name_ptr = ctx.arg32(0)?;
    let val_ptr = ctx.arg32(1)?;
    if name_ptr == 0 {
        return Ok(0);
    }
    let name = String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).into_owned();
    if val_ptr == 0 {
        crt_env_set(&name, None);
    } else {
        let v = String::from_utf8_lossy(&ctx.memory_read_cstr(val_ptr, 4096)?).into_owned();
        crt_env_set(&name, Some(&v));
    }
    Ok(1)
}

/// Slots FLS (Fiber Local Storage): espaço de índices PRÓPRIO, separado do
/// TLS — `FlsAlloc` devolvia sempre 0 (falha) e Get/Set/Free usavam o TLS.
/// Até 128 índices (FLS_MAXIMUM_AVAILABLE).
static FLS_SLOTS: std::sync::Mutex<[u32; 128]> = std::sync::Mutex::new([0; 128]);
static FLS_ALLOCATED: std::sync::Mutex<[bool; 128]> = std::sync::Mutex::new([false; 128]);

fn fls_alloc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // FlsAlloc(PFLS_CALLBACK_FUNCTION lpCallback): o callback roda quando
    // a thread termina com um valor não-NULL no slot — o emulador não
    // executa callbacks de fim de thread; o ponteiro é aceito e ignorado.
    let _callback = ctx.arg32(0)?;
    let mut alloc = FLS_ALLOCATED.lock().unwrap_or_else(|e| e.into_inner());
    for (i, used) in alloc.iter_mut().enumerate() {
        if !*used {
            *used = true;
            if let Ok(mut slots) = FLS_SLOTS.lock() {
                slots[i] = 0;
            }
            return Ok(i as u32);
        }
    }
    Ok(0xFFFF_FFFF) // FLS_OUT_OF_INDEXES
}

// ---- Locale/ctype (usados pelo CRT para montar a tabela de tipos) ----

fn ctype_of(ch: u16, ansi: bool) -> u16 {
    // Bits de CT_CTYPE1.
    const C1_UPPER: u16 = 0x0001;
    const C1_LOWER: u16 = 0x0002;
    const C1_DIGIT: u16 = 0x0004;
    const C1_SPACE: u16 = 0x0008;
    const C1_PUNCT: u16 = 0x0010;
    const C1_CNTRL: u16 = 0x0020;
    const C1_BLANK: u16 = 0x0040;
    const C1_XDIGIT: u16 = 0x0080;
    const C1_ALPHA: u16 = 0x0100;
    let c = if ansi {
        (ch & 0xFF) as u8 as char
    } else {
        char::from_u32(ch as u32).unwrap_or('\u{FFFD}')
    };
    let mut t = 0u16;
    if c.is_ascii_uppercase() || (c as u32) > 127 && c.is_uppercase() {
        t |= C1_UPPER | C1_ALPHA;
    }
    if c.is_ascii_lowercase() || (c as u32) > 127 && c.is_lowercase() {
        t |= C1_LOWER | C1_ALPHA;
    }
    if c.is_ascii_digit() {
        t |= C1_DIGIT | C1_XDIGIT;
    }
    if c.is_ascii_hexdigit() {
        t |= C1_XDIGIT;
    }
    if c == ' ' || c == '\t' {
        t |= C1_SPACE | C1_BLANK;
    } else if c.is_whitespace() {
        t |= C1_SPACE;
    }
    if c.is_ascii_punctuation() {
        t |= C1_PUNCT;
    }
    if (ch as u32) < 0x20 || ch == 0x7F {
        t |= C1_CNTRL;
    }
    t
}

fn get_string_type_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // BOOL GetStringTypeW(dwInfoType, lpSrcStr, cchSrc, lpCharType)
    let src = ctx.arg32(1)?;
    let cch = ctx.arg32(2)? as i32;
    let out = ctx.arg32(3)?;
    let count = if cch == -1 {
        ctx.memory_read_wide(src, 4096)?.len() as u32 + 1
    } else {
        cch as u32
    };
    for i in 0..count {
        let ch = if cch == -1 && i + 1 == count {
            0
        } else {
            let lo = ctx.memory_read_u8(src + i * 2)? as u16;
            let hi = ctx.memory_read_u8(src + i * 2 + 1)? as u16;
            lo | (hi << 8)
        };
        let t = ctype_of(ch, false);
        ctx.memory_write_u32(out + i * 2, t as u32 & 0xFFFF)?;
    }
    Ok(1)
}

fn get_string_type_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // BOOL GetStringTypeA(Locale, dwInfoType, lpSrcStr, cchSrc, lpCharType)
    let src = ctx.arg32(2)?;
    let cch = ctx.arg32(3)? as i32;
    let out = ctx.arg32(4)?;
    let bytes = if cch < 0 {
        let mut v = ctx.memory_read_cstr(src, 4096)?;
        v.push(0);
        v
    } else {
        let mut v = vec![0u8; cch as usize];
        ctx.memory_read_buf(src, &mut v)?;
        v
    };
    for (i, b) in bytes.iter().enumerate() {
        let t = ctype_of(*b as u16, true);
        ctx.memory_write_u32(out + i as u32 * 2, t as u32 & 0xFFFF)?;
    }
    Ok(1)
}

fn lstrcat_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `LPSTR lstrcatA(LPSTR lpString1, LPCSTR lpString2)`: concatena
    // lpString2 no fim de lpString1 (in-place) e devolve lpString1. O
    // Antz usa para montar caminhos de arquivos de pista (base + nome)
    // ao carregar o .trk/.bsp.
    let dst = ctx.arg32(0)?;
    let src = ctx.arg32(1)?;
    let mut cur = ctx.memory_read_cstr(dst, 4096)?;
    cur.extend_from_slice(&ctx.memory_read_cstr(src, 4096)?);
    cur.push(0);
    ctx.memory_write_buf(dst, &cur)?;
    Ok(dst)
}

fn lstrcpy_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `LPSTR lstrcpyA(LPSTR lpString1, LPCSTR lpString2)`: copia
    // lpString2 (com o NUL) para lpString1 e devolve lpString1.
    let dst = ctx.arg32(0)?;
    let src = ctx.arg32(1)?;
    let mut v = ctx.memory_read_cstr(src, 4096)?;
    v.push(0);
    ctx.memory_write_buf(dst, &v)?;
    Ok(dst)
}

fn lstrcat_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `LPWSTR lstrcatW(LPWSTR lpString1, LPCWSTR lpString2)`: igual ao
    // `lstrcatA`, em UTF-16.
    let dst = ctx.arg32(0)?;
    let src = ctx.arg32(1)?;
    let mut cur = ctx.memory_read_wide(dst, 4096)?;
    cur.extend_from_slice(&ctx.memory_read_wide(src, 4096)?);
    cur.push(0);
    let mut bytes = Vec::with_capacity(cur.len() * 2);
    for w in cur {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    ctx.memory_write_buf(dst, &bytes)?;
    Ok(dst)
}

fn lstrcpy_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `LPWSTR lstrcpyW(LPWSTR lpString1, LPCWSTR lpString2)`: igual ao
    // `lstrcpyA`, em UTF-16.
    let dst = ctx.arg32(0)?;
    let src = ctx.arg32(1)?;
    let mut v = ctx.memory_read_wide(src, 4096)?;
    v.push(0);
    let mut bytes = Vec::with_capacity(v.len() * 2);
    for w in v {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    ctx.memory_write_buf(dst, &bytes)?;
    Ok(dst)
}

fn lstrlen_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `int lstrlenA(LPCSTR lpString)`: comprimento da string sem o NUL.
    // A cutscene do Antz usa (via o helper 0x4ac933) para converter o nome
    // do vídeo ANSI para wide antes do `IGraphBuilder::RenderFile` — sem
    // ele o `CoCreateInstance` do DirectShow nem chegava a ser usado (o
    // jogo morria com `UnimplementedImport` antes do `RenderFile`).
    let s = ctx.arg32(0)?;
    if s == 0 {
        return Ok(0);
    }
    Ok(ctx.memory_read_cstr(s, 4096)?.len() as u32)
}

fn lstrlen_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `int lstrlenW(LPCWSTR lpString)`: igual ao `lstrlenA`, em UTF-16
    // (conta unidades UTF-16, não bytes).
    let s = ctx.arg32(0)?;
    if s == 0 {
        return Ok(0);
    }
    Ok(ctx.memory_read_wide(s, 4096)?.len() as u32)
}

/// Compara duas sequências de unidades (bytes ou UTF-16) em ordem
/// lexicográfica e devolve o resultado no formato do `lstrcmp`: -1, 0
/// ou 1 (como `i32` em `u32` — o guest lê `eax` como `int`).
fn lstrcmp_ord<T: Ord>(a: &[T], b: &[T]) -> u32 {
    match a.cmp(b) {
        std::cmp::Ordering::Less => (-1i32) as u32,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

/// Dobra o case de uma unidade UTF-16 para o locale invariante:
/// ASCII A-Z vira a-z; fora do ASCII usa o lowercase Unicode simples
/// (só quando é 1 char — ex.: 'É' vira 'é'; expansões como 'İ'→'i̇'
/// mantêm a unidade original). Surrogates passam intactos.
fn fold_wide_lower(u: u16) -> u16 {
    if (b'A' as u16..=b'Z' as u16).contains(&u) {
        return u + 32;
    }
    let Some(c) = char::from_u32(u as u32) else {
        return u;
    };
    let mut it = c.to_lowercase();
    let Some(first) = it.next() else {
        return u;
    };
    if it.next().is_some() {
        return u;
    }
    u16::try_from(first as u32).unwrap_or(u)
}

fn lstrcmp_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `int lstrcmpA(LPCSTR lpString1, LPCSTR lpString2)`: comparação
    // lexicográfica case-sensitive por byte; devolve <0, 0 ou >0. NULL
    // é tratado como string vazia (defensivo — o Windows não define).
    let a = ctx.arg32(0)?;
    let b = ctx.arg32(1)?;
    let sa = if a == 0 {
        Vec::new()
    } else {
        ctx.memory_read_cstr(a, 4096)?
    };
    let sb = if b == 0 {
        Vec::new()
    } else {
        ctx.memory_read_cstr(b, 4096)?
    };
    Ok(lstrcmp_ord(&sa, &sb))
}

fn lstrcmpi_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `int lstrcmpiA(LPCSTR lpString1, LPCSTR lpString2)`: igual ao
    // `lstrcmpA`, case-insensitive (locale invariante, ASCII A-Z).
    // O MSVBVM60.DLL (runtime do VB6, usado pelo `launch.exe` do Antz)
    // importa `lstrcmpiA`/`lstrcmpA`/`lstrcmpiW` — sem eles o Antz
    // convertido para ISO não abre no celular ("import não
    // implementado: KERNEL32.dll!lstrcmpiW").
    let a = ctx.arg32(0)?;
    let b = ctx.arg32(1)?;
    let sa = if a == 0 {
        Vec::new()
    } else {
        ctx.memory_read_cstr(a, 4096)?
    };
    let sb = if b == 0 {
        Vec::new()
    } else {
        ctx.memory_read_cstr(b, 4096)?
    };
    Ok(lstrcmp_ord(
        &sa.to_ascii_lowercase(),
        &sb.to_ascii_lowercase(),
    ))
}

fn lstrcmp_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `int lstrcmpW(LPCWSTR lpString1, LPCWSTR lpString2)`: igual ao
    // `lstrcmpA`, em UTF-16 (compara unidades UTF-16, não code points).
    let a = ctx.arg32(0)?;
    let b = ctx.arg32(1)?;
    let sa = if a == 0 {
        Vec::new()
    } else {
        ctx.memory_read_wide(a, 4096)?
    };
    let sb = if b == 0 {
        Vec::new()
    } else {
        ctx.memory_read_wide(b, 4096)?
    };
    Ok(lstrcmp_ord(&sa, &sb))
}

fn lstrcmpi_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `int lstrcmpiW(LPCWSTR lpString1, LPCWSTR lpString2)`: igual ao
    // `lstrcmpW`, case-insensitive (locale invariante — ver
    // `fold_wide_lower`). É o import que faltava para o MSVBVM60.DLL
    // carregar no Antz convertido para ISO.
    let a = ctx.arg32(0)?;
    let b = ctx.arg32(1)?;
    let sa: Vec<u16> = if a == 0 {
        Vec::new()
    } else {
        ctx.memory_read_wide(a, 4096)?
            .iter()
            .map(|&u| fold_wide_lower(u))
            .collect()
    };
    let sb: Vec<u16> = if b == 0 {
        Vec::new()
    } else {
        ctx.memory_read_wide(b, 4096)?
            .iter()
            .map(|&u| fold_wide_lower(u))
            .collect()
    };
    Ok(lstrcmp_ord(&sa, &sb))
}

fn lc_map_string_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // int LCMapStringW(Locale, dwMapFlags, lpSrc, cchSrc, lpDest, cchDest)
    let flags = ctx.arg32(1)?;
    let src = ctx.arg32(2)?;
    let cch_src = ctx.arg32(3)? as i32;
    let dest = ctx.arg32(4)?;
    let cch_dest = ctx.arg32(5)? as i32;
    let mut wide = if cch_src < 0 {
        let mut v = ctx.memory_read_wide(src, 4096)?;
        v.push(0);
        v
    } else {
        let mut v = Vec::with_capacity(cch_src as usize);
        for i in 0..cch_src as u32 {
            let lo = ctx.memory_read_u8(src + i * 2)? as u16;
            let hi = ctx.memory_read_u8(src + i * 2 + 1)? as u16;
            v.push(lo | (hi << 8));
        }
        v
    };
    if flags & 0x100 != 0 {
        // LCMAP_LOWERCASE
        for c in &mut wide {
            *c = (*c as u8 as char).to_ascii_lowercase() as u16;
        }
    } else if flags & 0x200 != 0 {
        for c in &mut wide {
            *c = (*c as u8 as char).to_ascii_uppercase() as u16;
        }
    }
    let n = wide.len() as i32;
    if dest == 0 || cch_dest == 0 {
        return Ok(n as u32);
    }
    let m = n.min(cch_dest);
    for (i, w) in wide.iter().take(m as usize).enumerate() {
        ctx.memory_write_buf(dest + i as u32 * 2, &w.to_le_bytes())?;
    }
    Ok(m as u32)
}

fn lc_map_string_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let flags = ctx.arg32(1)?;
    let src = ctx.arg32(2)?;
    let cch_src = ctx.arg32(3)? as i32;
    let dest = ctx.arg32(4)?;
    let cch_dest = ctx.arg32(5)? as i32;
    let mut bytes = if cch_src < 0 {
        let mut v = ctx.memory_read_cstr(src, 4096)?;
        v.push(0);
        v
    } else {
        let mut v = vec![0u8; cch_src as usize];
        ctx.memory_read_buf(src, &mut v)?;
        v
    };
    if flags & 0x100 != 0 {
        bytes.make_ascii_lowercase();
    } else if flags & 0x200 != 0 {
        bytes.make_ascii_uppercase();
    }
    let n = bytes.len() as i32;
    if dest == 0 || cch_dest == 0 {
        return Ok(n as u32);
    }
    let m = n.min(cch_dest);
    ctx.memory_write_buf(dest, &bytes[..m as usize])?;
    Ok(m as u32)
}

/// Lê uma string wide do guest: NUL-terminada (`len < 0`) ou `len` u16s.
fn read_wide_str(ctx: &mut dyn HleContext, ptr: u32, len: i32) -> EmuResult<Vec<u16>> {
    if len < 0 {
        ctx.memory_read_wide(ptr, 4096)
    } else {
        let mut buf = vec![0u8; (len as usize).saturating_mul(2)];
        ctx.memory_read_buf(ptr, &mut buf)?;
        Ok(buf
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect())
    }
}

fn compare_string_w(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // int CompareStringW(Locale, dwCmpFlags, lpString1, cch1, lpString2, cch2)
    // — espelho wide de `compare_string_a` (comparação byte a byte; as
    // diferenças de colação de locale são casos extremos).
    let a = ctx.arg32(2)?;
    let len_a = ctx.arg32(3)? as i32;
    let b = ctx.arg32(4)?;
    let len_b = ctx.arg32(5)? as i32;
    let sa = read_wide_str(ctx, a, len_a)?;
    let sb = read_wide_str(ctx, b, len_b)?;
    // Retorno: 1 (<), 2 (=), 3 (>).
    Ok(match sa.cmp(&sb) {
        std::cmp::Ordering::Less => 1,
        std::cmp::Ordering::Equal => 2,
        std::cmp::Ordering::Greater => 3,
    })
}

fn compare_string_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // int CompareStringA(Locale, dwCmpFlags, lpString1, cch1, lpString2, cch2)
    let a = ctx.arg32(2)?;
    let len_a = ctx.arg32(3)? as i32;
    let b = ctx.arg32(4)?;
    let len_b = ctx.arg32(5)? as i32;
    let sa = if len_a < 0 {
        ctx.memory_read_cstr(a, 4096)?
    } else {
        let mut v = vec![0u8; len_a as usize];
        ctx.memory_read_buf(a, &mut v)?;
        v
    };
    let sb = if len_b < 0 {
        ctx.memory_read_cstr(b, 4096)?
    } else {
        let mut v = vec![0u8; len_b as usize];
        ctx.memory_read_buf(b, &mut v)?;
        v
    };
    // Retorno: 1 (<), 2 (=), 3 (>).
    Ok(match sa.cmp(&sb) {
        std::cmp::Ordering::Less => 1,
        std::cmp::Ordering::Equal => 2,
        std::cmp::Ordering::Greater => 3,
    })
}

fn get_locale_info_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // int GetLocaleInfoA(Locale, LCType, lpLCData, cchData)
    let lctype = ctx.arg32(1)? & 0xFFFF;
    let out = ctx.arg32(2)?;
    let cch = ctx.arg32(3)? as i32;
    // Valores en-US (winnls.h): a locale do emulador é sempre en-US.
    let val: &[u8] = match lctype {
        0x0000_0001 => b"1033\0",                    // LOCALE_ILANGUAGE
        0x0000_0002 => b"English (United States)\0", // LOCALE_SLANGUAGE
        0x0000_0003 => b"ENU\0",                     // LOCALE_SABBREVLANGNAME
        0x0000_0004 => b"English\0",                 // LOCALE_SNATIVELANGNAME
        0x0000_0005 => b"1\0",                       // LOCALE_ICOUNTRY
        0x0000_0006 => b"United States\0",           // LOCALE_SCOUNTRY
        0x0000_0007 => b"USA\0",                     // LOCALE_SABBREVCTRYNAME
        0x0000_0008 => b"United States\0",           // LOCALE_SNATIVECTRYNAME
        0x0000_0009 => b"1033\0",                    // LOCALE_IDEFAULTLANGUAGE
        0x0000_000a => b"1\0",                       // LOCALE_IDEFAULTCOUNTRY
        0x0000_000b => b"437\0",                     // LOCALE_IDEFAULTCODEPAGE
        0x0000_000c => b",\0",                       // LOCALE_SLIST
        0x0000_000d => b"1\0",                       // LOCALE_IMEASURE (1 = métrico)
        0x0000_000e => b".\0",                       // LOCALE_SDECIMAL
        0x0000_000f => b",\0",                       // LOCALE_STHOUSAND
        0x0000_0010 => b"3;0\0",                     // LOCALE_SGROUPING
        0x0000_0011 => b"2\0",                       // LOCALE_IDIGITS
        0x0000_0012 => b"1\0",                       // LOCALE_ILZERO
        0x0000_0013 => b"0123456789\0",              // LOCALE_SNATIVEDIGITS
        0x0000_0014 => b"$\0",                       // LOCALE_SCURRENCY
        0x0000_0015 => b"USD\0",                     // LOCALE_SINTLSYMBOL
        0x0000_0016 => b".\0",                       // LOCALE_SMONDECIMALSEP
        0x0000_0017 => b",\0",                       // LOCALE_SMONTHOUSANDSEP
        0x0000_0018 => b"3;0\0",                     // LOCALE_SMONGROUPING
        0x0000_0019 => b"2\0",                       // LOCALE_ICURRDIGITS
        0x0000_001a => b"2\0",                       // LOCALE_IINTLCURRDIGITS
        0x0000_001b => b"0\0",                       // LOCALE_ICURRENCY
        0x0000_001c => b"0\0",                       // LOCALE_INEGCURR
        0x0000_001d => b"/\0",                       // LOCALE_SDATE
        0x0000_001e => b":\0",                       // LOCALE_STIME
        0x0000_001f => b"M/d/yyyy\0",                // LOCALE_SSHORTDATE
        0x0000_0020 => b"dddd, MMMM dd, yyyy\0",     // LOCALE_SLONGDATE
        0x0000_0021 => b"0\0",                       // LOCALE_IDATE
        0x0000_0022 => b"0\0",                       // LOCALE_ILDATE
        0x0000_0023 => b"1\0",                       // LOCALE_ITIME
        0x0000_0025 => b"1\0",                       // LOCALE_ITLZERO
        0x0000_0026 => b"1\0",                       // LOCALE_IDAYLZERO
        0x0000_0027 => b"1\0",                       // LOCALE_IMONLZERO
        0x0000_0028 => b"AM\0",                      // LOCALE_S1159
        0x0000_0029 => b"PM\0",                      // LOCALE_S2359
        0x0000_002a => b"Sunday\0",                  // LOCALE_SDAYNAME1
        0x0000_002b => b"Monday\0",
        0x0000_002c => b"Tuesday\0",
        0x0000_002d => b"Wednesday\0",
        0x0000_002e => b"Thursday\0",
        0x0000_002f => b"Friday\0",
        0x0000_0030 => b"Saturday\0", // LOCALE_SDAYNAME7
        0x0000_0031 => b"Sun\0",      // LOCALE_SABBREVDAYNAME1
        0x0000_0032 => b"Mon\0",
        0x0000_0033 => b"Tue\0",
        0x0000_0034 => b"Wed\0",
        0x0000_0035 => b"Thu\0",
        0x0000_0036 => b"Fri\0",
        0x0000_0037 => b"Sat\0",     // LOCALE_SABBREVDAYNAME7
        0x0000_0038 => b"January\0", // LOCALE_SMONTHNAME1
        0x0000_0039 => b"February\0",
        0x0000_003a => b"March\0",
        0x0000_003b => b"April\0",
        0x0000_003c => b"May\0",
        0x0000_003d => b"June\0",
        0x0000_003e => b"July\0",
        0x0000_003f => b"August\0",
        0x0000_0040 => b"September\0",
        0x0000_0041 => b"October\0",
        0x0000_0042 => b"November\0",
        0x0000_0043 => b"December\0", // LOCALE_SMONTHNAME12
        0x0000_0044 => b"Jan\0",      // LOCALE_SABBREVMONTHNAME1
        0x0000_0045 => b"Feb\0",
        0x0000_0046 => b"Mar\0",
        0x0000_0047 => b"Apr\0",
        0x0000_0048 => b"May\0",
        0x0000_0049 => b"Jun\0",
        0x0000_004a => b"Jul\0",
        0x0000_004b => b"Aug\0",
        0x0000_004c => b"Sep\0",
        0x0000_004d => b"Oct\0",
        0x0000_004e => b"Nov\0",
        0x0000_004f => b"Dec\0",           // LOCALE_SABBREVMONTHNAME12
        0x0000_0050 => b"\0",              // LOCALE_SPOSITIVESIGN
        0x0000_0051 => b"-\0",             // LOCALE_SNEGATIVESIGN
        0x0000_1001 => b"English\0",       // LOCALE_SENGLANGUAGE
        0x0000_1002 => b"United States\0", // LOCALE_SENGCOUNTRY
        0x0000_1003 => b"h:mm:ss tt\0",    // LOCALE_STIMEFORMAT
        0x0000_1004 => b"1252\0",          // LOCALE_IDEFAULTANSICODEPAGE
        0x0000_1010 => b"1\0",             // LOCALE_INEGNUMBER
        0x0000_1011 => b"10000\0",         // LOCALE_IDEFAULTMACCODEPAGE
        _ => b"\0",
    };
    if out == 0 || cch == 0 {
        return Ok(val.len() as u32);
    }
    if (cch as usize) < val.len() {
        // Buffer curto demais: no Windows a função falha e NÃO escreve
        // nada (antes truncava silenciosamente e devolvia o nº truncado).
        ctx.set_last_error(122); // ERROR_INSUFFICIENT_BUFFER
        return Ok(0);
    }
    ctx.memory_write_buf(out, val)?;
    Ok(val.len() as u32)
}
fn fls_set_value(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let idx = ctx.arg32(0)? as usize;
    let v = ctx.arg32(1)?;
    if idx < 128 {
        let mut slots = FLS_SLOTS.lock().unwrap_or_else(|e| e.into_inner());
        slots[idx] = v;
        Ok(1)
    } else {
        Ok(0)
    }
}

fn fls_get_value(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let idx = ctx.arg32(0)? as usize;
    if idx < 128 {
        let slots = FLS_SLOTS.lock().unwrap_or_else(|e| e.into_inner());
        Ok(slots[idx])
    } else {
        Ok(0)
    }
}

fn fls_free(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let idx = ctx.arg32(0)? as usize;
    if idx < 128 {
        {
            let mut slots = FLS_SLOTS.lock().unwrap_or_else(|e| e.into_inner());
            slots[idx] = 0;
        }
        let mut alloc = FLS_ALLOCATED.lock().unwrap_or_else(|e| e.into_inner());
        alloc[idx] = false;
        Ok(1)
    } else {
        Ok(0)
    }
}

/// Cookie do processo para `EncodePointer`/`DecodePointer` (XOR). O Windows
/// gera um cookie aleatório por processo; aqui é fixo para o comportamento
/// ser determinístico entre runs (o round-trip é o que importa — e
/// `EncodePointer(NULL)` devolve o cookie, não NULL, como no Windows).
static POINTER_COOKIE: u32 = 0x5A17_C00C;

fn encode_pointer(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let p = ctx.arg32(0)?;
    Ok(p ^ POINTER_COOKIE)
}

fn decode_pointer(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let p = ctx.arg32(0)?;
    Ok(p ^ POINTER_COOKIE)
}

// ---- Registro virtual (advapi32) ----
//
// O jogo guarda opções em `HKCU\Software\...`. Mantemos um mapa simples
// `caminho\valor -> dados`. Handles de chave são sintéticos.

fn registry_dir(win_path: &str) -> String {
    // Sem lower: a caixa de exibição é preservada no Machine (a
    // busca lá é case-insensitive).
    let p = win_path.replace('/', "\\");
    p.trim_end_matches('\\').to_string()
}

/// Caminho completo de uma chave: raiz HKEY predefinida vira prefixo
/// vazio (a seed já é relativa), handle pai concatena via
/// `registry_handle_path` (ACHADO-037: antes o pai era ignorado e a
/// seed duplicava o caminho p/ compensar).
fn reg_full_path(ctx: &mut dyn HleContext, parent: u32, sub: &str) -> Option<String> {
    let sub = registry_dir(sub);
    match parent {
        // HKCR/HKCU/HKLM/HKU/HKCC/HKPD: caminho é só a subchave.
        0x8000_0000..=0x8000_0006 => Some(sub),
        _ => {
            let base = ctx.registry_handle_path(parent)?;
            Some(if sub.is_empty() {
                base
            } else if base.is_empty() {
                sub
            } else {
                format!("{base}\\{sub}")
            })
        }
    }
}

fn reg_sub_arg(ctx: &mut dyn HleContext) -> EmuResult<Option<String>> {
    let sub_ptr = ctx.arg32(1)?;
    if sub_ptr == 0 {
        return Ok(None);
    }
    Ok(Some(
        String::from_utf8_lossy(&ctx.memory_read_cstr(sub_ptr, 260)?).into_owned(),
    ))
}

fn reg_open_key_impl(ctx: &mut dyn HleContext, out_arg: u32) -> EmuResult<u32> {
    let parent = ctx.arg32(0)?;
    let out = ctx.arg32(out_arg)?;
    // lpSubKey NULL abre o próprio pai (semântica do Windows).
    let sub = reg_sub_arg(ctx)?.unwrap_or_default();
    if std::env::var("EMU_TRACE").is_ok() {
        eprintln!("[RegOpenKeyA] parent={parent:#x} {sub}");
    }
    let Some(path) = reg_full_path(ctx, parent, &sub) else {
        return Ok(6); // ERROR_INVALID_HANDLE
    };
    let handle = ctx.registry_open(&path);
    if handle == 0 {
        // Chave ausente: erro 2 sem tocar phkResult (ACHADO-037).
        return Ok(2); // ERROR_FILE_NOT_FOUND
    }
    if out != 0 {
        ctx.memory_write_u32(out, handle)?;
    }
    Ok(0)
}

fn reg_open_key_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // RegOpenKeyA(HKEY, lpSubKey, phkResult): o resultado é arg(2).
    reg_open_key_impl(ctx, 2)
}

fn reg_open_key_ex_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // RegOpenKeyExA(HKEY, lpSubKey, ulOptions, samDesired, phkResult):
    // o resultado é arg(4).
    reg_open_key_impl(ctx, 4)
}

fn reg_create_key_impl(ctx: &mut dyn HleContext, out_arg: u32) -> EmuResult<u32> {
    let parent = ctx.arg32(0)?;
    let out = ctx.arg32(out_arg)?;
    let sub = reg_sub_arg(ctx)?.unwrap_or_default();
    let Some(path) = reg_full_path(ctx, parent, &sub) else {
        return Ok(6);
    };
    let handle = ctx.registry_create(&path);
    if out != 0 {
        ctx.memory_write_u32(out, handle)?;
    }
    Ok(0)
}

fn reg_create_key_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // RegCreateKeyA(HKEY, lpSubKey, phkResult): o resultado é arg(2).
    reg_create_key_impl(ctx, 2)
}

fn reg_create_key_ex_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // RegCreateKeyExA(HKEY, lpSubKey, Reserved, lpClass, dwOptions,
    // samDesired, lpSecurityAttributes, phkResult, lpdwDisposition):
    // o resultado é arg(7).
    reg_create_key_impl(ctx, 7)
}

fn reg_close_key(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let h = ctx.arg32(0)?;
    ctx.registry_close(h);
    Ok(0)
}

fn reg_query_value_ex_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // RegQueryValueExA(HKEY, lpValueName, reserved, lpType, lpData, lpcbData)
    let h = ctx.arg32(0)?;
    let name_ptr = ctx.arg32(1)?;
    let type_ptr = ctx.arg32(3)?;
    let data = ctx.arg32(4)?;
    let cb_ptr = ctx.arg32(5)?;
    let name = if name_ptr == 0 {
        String::new()
    } else {
        String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).into_owned()
    };
    if std::env::var("EMU_TRACE").is_ok() {
        eprintln!("[RegQueryValueExA] {name}");
    }
    match ctx.registry_get(h, &name) {
        Some((ty, bytes)) => {
            if cb_ptr != 0 {
                let cb = ctx.memory_read_u32(cb_ptr)?;
                ctx.memory_write_u32(cb_ptr, bytes.len() as u32)?;
                if data == 0 || cb < bytes.len() as u32 {
                    if type_ptr != 0 {
                        ctx.memory_write_u32(type_ptr, ty)?;
                    }
                    return Ok(234); // ERROR_MORE_DATA
                }
            }
            if type_ptr != 0 {
                ctx.memory_write_u32(type_ptr, ty)?;
            }
            if data != 0 {
                ctx.memory_write_buf(data, &bytes)?;
            }
            Ok(0)
        }
        None => Ok(2), // ERROR_FILE_NOT_FOUND
    }
}

fn reg_query_value_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // RegQueryValueA(HKEY, lpValueName, lpData, lpcbData)
    let h = ctx.arg32(0)?;
    let name_ptr = ctx.arg32(1)?;
    let data = ctx.arg32(2)?;
    let cb_ptr = ctx.arg32(3)?;
    let name = if name_ptr == 0 {
        String::new()
    } else {
        String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).into_owned()
    };
    match ctx.registry_get(h, &name) {
        Some((_ty, bytes)) => {
            if cb_ptr != 0 {
                let cb = ctx.memory_read_u32(cb_ptr)?;
                ctx.memory_write_u32(cb_ptr, bytes.len() as u32)?;
                if data == 0 || cb < bytes.len() as u32 {
                    return Ok(234);
                }
            }
            if data != 0 {
                ctx.memory_write_buf(data, &bytes)?;
            }
            Ok(0)
        }
        None => Ok(2),
    }
}

fn reg_delete_value_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let h = ctx.arg32(0)?;
    let name_ptr = ctx.arg32(1)?;
    let name = if name_ptr == 0 {
        String::new()
    } else {
        String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).into_owned()
    };
    Ok(if ctx.registry_delete_value(h, &name) {
        0
    } else {
        2
    })
}

fn reg_delete_key_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let h = ctx.arg32(0)?;
    let sub_ptr = ctx.arg32(1)?;
    if sub_ptr == 0 {
        return Ok(87);
    }
    let sub = String::from_utf8_lossy(&ctx.memory_read_cstr(sub_ptr, 260)?).into_owned();
    Ok(ctx.registry_delete_key(h, &registry_dir(&sub)))
}

fn reg_enum_value_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // RegEnumValueA(hKey, dwIndex, lpValueName, lpcchValueName,
    // lpReserved, lpType, lpData, lpcbData)
    let h = ctx.arg32(0)?;
    let index = ctx.arg32(1)?;
    let name_out = ctx.arg32(2)?;
    let name_len_ptr = ctx.arg32(3)?;
    let type_ptr = ctx.arg32(5)?;
    let data = ctx.arg32(6)?;
    let cb_ptr = ctx.arg32(7)?;
    let Some((name, ty, bytes)) = ctx.registry_enum_value(h, index) else {
        return Ok(259); // ERROR_NO_MORE_ITEMS
    };
    if name_len_ptr != 0 {
        let cap = ctx.memory_read_u32(name_len_ptr)?;
        // lpcchValueName entra com o tamanho do buffer (incl. NUL) e
        // sai com o comprimento sem o NUL.
        ctx.memory_write_u32(name_len_ptr, name.len() as u32)?;
        if name_out == 0 || cap <= name.len() as u32 {
            return Ok(234); // ERROR_MORE_DATA
        }
        let mut buf = name.into_bytes();
        buf.push(0);
        ctx.memory_write_buf(name_out, &buf)?;
    }
    if type_ptr != 0 {
        ctx.memory_write_u32(type_ptr, ty)?;
    }
    if cb_ptr != 0 {
        let cap = ctx.memory_read_u32(cb_ptr)?;
        ctx.memory_write_u32(cb_ptr, bytes.len() as u32)?;
        if data != 0 {
            if cap < bytes.len() as u32 {
                return Ok(234);
            }
            ctx.memory_write_buf(data, &bytes)?;
        }
    }
    Ok(0)
}

fn reg_enum_key_ex_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // RegEnumKeyExA(hKey, dwIndex, lpName, lpcchName, lpReserved,
    // lpClass, lpcchClass, lpftLastWriteTime)
    let h = ctx.arg32(0)?;
    let index = ctx.arg32(1)?;
    let name_out = ctx.arg32(2)?;
    let name_len_ptr = ctx.arg32(3)?;
    let Some(name) = ctx.registry_enum_key(h, index) else {
        return Ok(259);
    };
    if name_len_ptr != 0 {
        let cap = ctx.memory_read_u32(name_len_ptr)?;
        ctx.memory_write_u32(name_len_ptr, name.len() as u32)?;
        if name_out == 0 || cap <= name.len() as u32 {
            return Ok(234);
        }
        let mut buf = name.into_bytes();
        buf.push(0);
        ctx.memory_write_buf(name_out, &buf)?;
    }
    Ok(0)
}

fn reg_query_info_key_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // RegQueryInfoKeyA(hKey, lpClass, lpcchClass, lpReserved,
    // lpcSubKeys, lpcbMaxSubKeyLen, lpcbMaxClassLen, lpcValues,
    // lpcbMaxValueNameLen, lpcbMaxValueLen, lpcbSecurityDescriptor,
    // lpftLastWriteTime)
    let h = ctx.arg32(0)?;
    let Some((subkeys, values)) = ctx.registry_query_info(h) else {
        return Ok(6); // ERROR_INVALID_HANDLE
    };
    for (arg, val) in [(4u32, subkeys), (7, values)] {
        let ptr = ctx.arg32(arg)?;
        if ptr != 0 {
            ctx.memory_write_u32(ptr, val)?;
        }
    }
    // Tamanhos máximos: folga generosa (nome <= 260, dado <= 4 KiB).
    for (arg, val) in [(5u32, 260u32), (6, 0), (8, 260), (9, 4096), (10, 0)] {
        let ptr = ctx.arg32(arg)?;
        if ptr != 0 {
            ctx.memory_write_u32(ptr, val)?;
        }
    }
    Ok(0)
}

fn open_process_token(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // OpenProcessToken/OpenThreadToken(h, access, *token): token fake.
    let out = ctx.arg32(2)?;
    if out != 0 {
        ctx.memory_write_u32(out, 0x7000_0001)?;
    }
    Ok(1)
}
fn get_token_information(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetTokenInformation: devolve o tamanho necessário; buffer zerado
    // quando há espaço (o chamador só precisa do tamanho/privacidade).
    let out = ctx.arg32(2)?;
    let len = ctx.arg32(3)? as usize;
    let ret = ctx.arg32(4)?;
    let need: u32 = 64;
    if ret != 0 {
        ctx.memory_write_u32(ret, need)?;
    }
    if out != 0 && len > 0 {
        let zeros = vec![0u8; len.min(need as usize)];
        let _ = ctx.memory_write_buf(out, &zeros);
        return Ok(1);
    }
    Ok(1)
}
fn lookup_privilege_value_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // LookupPrivilegeValueA(lpSystemName, lpName, lpLuid)
    let out = ctx.arg32(2)?;
    if out != 0 {
        ctx.memory_write_u32(out, 0x14)?; // SeShutdownPrivilege
        ctx.memory_write_u32(out + 4, 0)?;
    }
    Ok(1)
}
fn adjust_token_privileges(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // AdjustTokenPrivileges: aceita tudo (sem privilégios reais).
    let prev = ctx.arg32(4)?;
    if prev != 0 {
        ctx.memory_write_u32(prev, 0)?;
    }
    Ok(1)
}
fn allocate_and_initialize_sid(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // AllocateAndInitializeSid(pIdentifierAuthority, nSubAuthorityCount,
    // dwSubAuthority0..., *pSid): SID sintético zerado no heap do guest.
    let count = ctx.arg32(1)? as usize;
    let out = ctx.arg32(2 + count as u32)?;
    let size = 8 + 4 + (count as u32) * 4;
    let sid = ctx.guest_alloc(size, 8);
    if sid != 0 && out != 0 {
        let _ = ctx.memory_write_u32(out, sid);
    }
    Ok(if sid != 0 { 1 } else { 0 })
}
fn equal_sid(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let a = ctx.arg32(0)?;
    let b = ctx.arg32(1)?;
    Ok(if a == b && a != 0 { 1 } else { 0 })
}
fn free_sid(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    if ptr != 0 {
        ctx.guest_free(ptr);
    }
    Ok(0)
}

fn reg_set_value_ex_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // RegSetValueExA(HKEY, lpValueName, reserved, dwType, lpData, cbData)
    let h = ctx.arg32(0)?;
    let name_ptr = ctx.arg32(1)?;
    let ty = ctx.arg32(3)?;
    let data = ctx.arg32(4)?;
    let cb = ctx.arg32(5)?;
    let name = if name_ptr == 0 {
        String::new()
    } else {
        String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).into_owned()
    };
    let mut bytes = vec![0u8; cb as usize];
    ctx.memory_read_buf(data, &mut bytes)?;
    ctx.registry_set(h, &name, ty, bytes);
    Ok(0)
}

/// Módulo HLE de advapi32 (registro virtual).
pub fn advapi_module() -> HleModule {
    let g = |name: &'static str, args: u32, handler: emu_api::hle::HleHandler| HleFunction {
        dll: "advapi32.dll",
        name,
        convention: CallingConvention::Stdcall,
        stack_args: args,
        handler,
    };
    HleModule {
        dll: "advapi32.dll",
        functions: vec![
            g("RegOpenKeyA", 3, reg_open_key_a),
            g("RegOpenKeyExA", 5, reg_open_key_ex_a),
            g("RegCreateKeyA", 3, reg_create_key_a),
            g("RegCreateKeyExA", 9, reg_create_key_ex_a),
            g("RegCloseKey", 1, reg_close_key),
            g("RegQueryValueExA", 6, reg_query_value_ex_a),
            g("RegQueryValueA", 4, reg_query_value_a),
            g("RegDeleteValueA", 2, reg_delete_value_a),
            g("RegDeleteKeyA", 2, reg_delete_key_a),
            g("RegEnumValueA", 8, reg_enum_value_a),
            g("RegEnumKeyExA", 8, reg_enum_key_ex_a),
            g("RegQueryInfoKeyA", 12, reg_query_info_key_a),
            g("OpenProcessToken", 3, open_process_token),
            g("OpenThreadToken", 4, open_process_token),
            g("GetTokenInformation", 5, get_token_information),
            g("LookupPrivilegeValueA", 3, lookup_privilege_value_a),
            g("AdjustTokenPrivileges", 6, adjust_token_privileges),
            g("AllocateAndInitializeSid", 11, allocate_and_initialize_sid),
            g("EqualSid", 2, equal_sid),
            g("FreeSid", 1, free_sid),
            g("RegSetValueExA", 6, reg_set_value_ex_a),
        ],
    }
}

fn unimplemented_stub(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

/// `RaiseException(dwExceptionCode, dwExceptionFlags, nArgs, pArgs)`:
/// despacha ao SEH com ExceptionInformation = pArgs[0..nArgs]; sem
/// handler (e sem filtro unhandled que retome), o processo termina
/// com o código da exceção, como no Windows (ACHADO-007).
fn raise_exception(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let code = ctx.arg32(0)?;
    let flags = ctx.arg32(1)?;
    let n_args = (ctx.arg32(2)?).min(15);
    let p_args = ctx.arg32(3)?;
    let caller_ret = ctx.memory_read_u32(ctx.regs().esp).unwrap_or(0);
    let mut info = Vec::new();
    if p_args != 0 {
        for i in 0..n_args {
            info.push(ctx.memory_read_u32(p_args + i * 4).unwrap_or(0));
        }
    }
    if ctx.dispatch_exception_ex(code, &info) {
        return Ok(0);
    }
    // EXCEPTION_FLT_INEXACT_RESULT (0xC000008F) continuável sem
    // handler: NÃO encerra. Prova (Antz, Picnic Panic, celular
    // 2026-12-18 + repro QEMU/JIT headless, saída 0xC000008F a
    // ~1,8B; log do reteste 16:42 com raise_flt_sem_handler ~1190×,
    // code=0xc000008f fcw=0x173f caller_ret=0x005320b0): o único
    // call site de RaiseException do executável é o _fpieee_flt do
    // CRT MSVC (0x5320aa), chamado pelo sqrt do CRT (0x52b9f0) quando
    // a control word salva na entrada tinha PM=0 (inexact
    // desmascarado) e o resultado é inexato. Nenhum código do guest
    // desmascara exceção float (todos os fldcw preservam os bits
    // baixos; os _control87 do CRT usam constantes mascaradas
    // 0x133f/0x173f) e o emulador não entrega trap de FPU — com as
    // máscaras padrão do hardware (FCW 0x027f) esse caminho nunca
    // seria tomado. O _fpieee_flt foi desenhado para RETORNAR após
    // o RaiseException (restaura as máscaras e o sqrt devolve o
    // resultado); encerrar aqui derruba o jogo por um estado de
    // máscara que o guest não pediu. Handler SEH instalado continua
    // recebendo a exceção primeiro (dispatch acima); só o
    // sem-handler vira continuação, com diag nomeando caller/FCW.
    //
    // Estreitamento (crítico Fase 3): SÓ inexact (0x8F) e SÓ
    // continuável (flags & EXCEPTION_NONCONTINUABLE == 0). Overflow
    // (0x91), underflow (0x93), div-zero, inválida etc. sem handler
    // encerram como no Windows — engolir a faixa inteira escondia
    // erro real de qualquer caller. A origem do PM=0 segue aberta
    // (o log prova o exercício, não quem limpa o bit); o diag com
    // FCW/FSW/caller é a evidência p/ fechar isso depois.
    if code == 0xC000_008F && flags & 0x1 == 0 {
        let (fcw, fsw) = ctx.fpu_control_status();
        emu_api::diag::diag_log_limited(
            "raise_flt_sem_handler",
            40,
            format!(
                "RaiseException float sem handler engolido code={code:#010x} flags={flags:#x} caller_ret={caller_ret:#010x} eip={:#010x} fcw={fcw:#06x} fsw={fsw:#06x} info0={:#010x}",
                ctx.regs().eip,
                info.first().copied().unwrap_or(0)
            ),
        );
        return Ok(0);
    }
    diag_log(format!(
        "guest_exit via=RaiseException-sem-handler code={code:#010x} flags={flags:#x} caller_ret={caller_ret:#010x} eip={:#010x}",
        ctx.regs().eip
    ));
    ctx.request_exit(code);
    Ok(0)
}

// ---- Threads cooperativas (Fase 2: ciclo de vida real) ----

fn create_thread(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // CreateThread(attrs, stack, start, param, flags, *tid)
    let stack_size = ctx.arg32(1)?;
    let start = ctx.arg32(2)?;
    let param = ctx.arg32(3)?;
    let flags = ctx.arg32(4)?;
    let tid_ptr = ctx.arg32(5)?;
    if std::env::var("EMU_TRACE").is_ok() {
        eprintln!("[CreateThread] start={start:#010x} param={param:#010x}");
    }
    ev_trace(ctx, "CreateThread", start, param);
    // CREATE_SUSPENDED = 0x4; dwStackSize honrado; TID real.
    let (handle, tid) = ctx.spawn_thread_ex(start, param, stack_size, flags & 0x4 != 0);
    if tid_ptr != 0 {
        ctx.memory_write_u32(tid_ptr, tid)?;
    }
    Ok(handle)
}

fn terminate_thread(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // BOOL TerminateThread(HANDLE hThread, DWORD dwExitCode)
    let handle = ctx.arg32(0)?;
    let code = ctx.arg32(1)?;
    if ctx.terminate_thread(handle, code) {
        Ok(1)
    } else {
        ctx.set_last_error(6); // ERROR_INVALID_HANDLE
        Ok(0)
    }
}

fn queue_user_apc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // DWORD QueueUserAPC(PAPCFUNC, HANDLE hThread, ULONG_PTR dwData)
    let routine = ctx.arg32(0)?;
    let thread = ctx.arg32(1)?;
    let arg = ctx.arg32(2)?;
    if ctx.queue_user_apc(routine, thread, arg) {
        Ok(1)
    } else {
        ctx.set_last_error(6); // ERROR_INVALID_HANDLE
        Ok(0)
    }
}

fn ev_trace(ctx: &mut dyn HleContext, what: &str, handle: u32, extra: u32) {
    if std::env::var("EMU_EV_TRACE").is_ok() {
        let esp = ctx.regs().esp;
        let ret = ctx.memory_read_u32(esp).unwrap_or(0);
        let ret2 = ctx
            .memory_read_u32(ctx.regs().ebp.wrapping_add(4))
            .unwrap_or(0);
        eprintln!(
            "[ev] {what} h={handle:#x} extra={extra:#x} ret={ret:#x} ebpret={ret2:#x} esp={esp:#x}"
        );
    }
}

/// Núcleo comum dos waits: valida handles e delega ao motor do
/// Machine (`wait_for_objects`), que adquire/bloqueia com preset
/// WAIT_FAILED corrigido ao acordar.
fn wait_impl(
    ctx: &mut dyn HleContext,
    handles: &[u32],
    wait_all: bool,
    timeout: u32,
    alertable: bool,
    msg_mask: Option<u32>,
) -> EmuResult<u32> {
    if handles.iter().any(|&h| h == 0) {
        ctx.set_last_error(6); // ERROR_INVALID_HANDLE
        return Ok(0xFFFF_FFFF); // WAIT_FAILED
    }
    let r = ctx.wait_for_objects(handles, wait_all, timeout, alertable, msg_mask, false);
    if r == 0xFFFF_FFFF && timeout != 0xFFFF_FFFF {
        // Bloqueio com preset ou falha imediata: last_error só é
        // significativo se o wait retornar WAIT_FAILED de verdade
        // (o escalonador sobrescreve eax ao acordar satisfeito).
        ctx.set_last_error(6);
    }
    Ok(r)
}

fn wait_for_single_object(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let handle = ctx.arg32(0)?;
    let timeout = ctx.arg32(1)?;
    ev_trace(ctx, "Wait", handle, timeout);
    // Poll (timeout 0) nunca bloqueia; timeouts finitos bloqueiam com
    // deadline que só expira depois que as outras threads rodaram
    // (regra do round 5, `deadline_may_expire` no emu-core) — o motor
    // de waits preserva as duas semânticas.
    wait_impl(ctx, &[handle], false, timeout, false, None)
}

fn wait_for_single_object_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // WaitForSingleObjectEx(handle, timeout, alertable)
    let handle = ctx.arg32(0)?;
    let timeout = ctx.arg32(1)?;
    let alertable = ctx.arg32(2)? != 0;
    ev_trace(ctx, "WaitEx", handle, timeout);
    wait_impl(ctx, &[handle], false, timeout, alertable, None)
}

fn wait_for_multiple_objects(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // WaitForMultipleObjects(nCount, pHandles, bWaitAll, dwMilliseconds)
    let n = ctx.arg32(0)?;
    let ptr = ctx.arg32(1)?;
    let wait_all = ctx.arg32(2)? != 0;
    let timeout = ctx.arg32(3)?;
    if n == 0 || n > 64 || ptr == 0 {
        ctx.set_last_error(87); // ERROR_INVALID_PARAMETER
        return Ok(0xFFFF_FFFF);
    }
    let mut handles = Vec::new();
    for i in 0..n {
        handles.push(ctx.memory_read_u32(ptr + i * 4)?);
    }
    if std::env::var("EMU_TRACE").is_ok() {
        eprintln!(
            "[WaitForMultipleObjects] n={n} all={wait_all} timeout={timeout} handles={handles:x?}"
        );
    }
    wait_impl(ctx, &handles, wait_all, timeout, false, None)
}

fn wait_for_multiple_objects_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // WaitForMultipleObjectsEx(n, pHandles, bWaitAll, ms, alertable)
    let n = ctx.arg32(0)?;
    let ptr = ctx.arg32(1)?;
    let wait_all = ctx.arg32(2)? != 0;
    let timeout = ctx.arg32(3)?;
    let alertable = ctx.arg32(4)? != 0;
    if n == 0 || n > 64 || ptr == 0 {
        ctx.set_last_error(87);
        return Ok(0xFFFF_FFFF);
    }
    let mut handles = Vec::new();
    for i in 0..n {
        handles.push(ctx.memory_read_u32(ptr + i * 4)?);
    }
    wait_impl(ctx, &handles, wait_all, timeout, alertable, None)
}

fn suspend_thread(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // DWORD SuspendThread(HANDLE hThread): devolve o contador de suspensão
    // anterior, ou 0xFFFFFFFF se o handle é inválido. O pseudo-handle -2
    // (GetCurrentThread()) é a thread atual. Suspender a si mesma cede a
    // vez; o escalonador não roda a thread enquanto o contador > 0.
    let handle = ctx.arg32(0)?;
    let prev = ctx.suspend_thread(handle);
    if prev == 0xFFFF_FFFF {
        ctx.set_last_error(6); // ERROR_INVALID_HANDLE
    }
    Ok(prev)
}

fn resume_thread(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // DWORD ResumeThread(HANDLE hThread): decrementa o contador de
    // suspensão e devolve o valor anterior (0 se já era 0), ou
    // 0xFFFFFFFF se o handle é inválido.
    let handle = ctx.arg32(0)?;
    let prev = ctx.resume_thread(handle);
    if prev == 0xFFFF_FFFF {
        ctx.set_last_error(6); // ERROR_INVALID_HANDLE
    }
    Ok(prev)
}

fn set_thread_priority(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // BOOL SetThreadPriority(HANDLE hThread, int nPriority): o valor
    // vive no ThreadCtx e o escalonador pondera fatia/ordem por ele.
    let handle = ctx.arg32(0)?;
    let prio = ctx.arg32(1)? as i32;
    if !(-15..=15).contains(&prio) {
        ctx.set_last_error(87); // ERROR_INVALID_PARAMETER
        return Ok(0);
    }
    if ctx.set_thread_priority(handle, prio) {
        Ok(1)
    } else {
        ctx.set_last_error(6); // ERROR_INVALID_HANDLE
        Ok(0)
    }
}

fn get_thread_priority(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let handle = ctx.arg32(0)?;
    match ctx.get_thread_priority(handle) {
        Some(prio) => Ok(prio as u32),
        None => {
            ctx.set_last_error(6); // ERROR_INVALID_HANDLE
            Ok(0x7FFF_FFFF) // THREAD_PRIORITY_ERROR_RETURN
        }
    }
}

fn set_event(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let handle = ctx.arg32(0)?;
    ev_trace(ctx, "SetEvent", handle, 0);
    if ctx.release_sync(handle, 1) {
        Ok(1)
    } else {
        ctx.set_last_error(6); // ERROR_INVALID_HANDLE
        Ok(0)
    }
}

fn pulse_event(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let handle = ctx.arg32(0)?;
    ev_trace(ctx, "PulseEvent", handle, 0);
    if ctx.pulse_event(handle) {
        Ok(1)
    } else {
        ctx.set_last_error(6); // ERROR_INVALID_HANDLE
        Ok(0)
    }
}

fn reset_event(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let handle = ctx.arg32(0)?;
    ev_trace(ctx, "ResetEvent", handle, 0);
    if ctx.reset_sync(handle) {
        Ok(1)
    } else {
        ctx.set_last_error(6); // ERROR_INVALID_HANDLE
        Ok(0)
    }
}

fn sleep_ms(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Cede a vez e avança o relógio virtual em `ms` (para waits por timeout).
    let ms = ctx.arg32(0)?;
    ctx.advance_clock(ms as u64 * 1000);
    ctx.request_yield();
    Ok(0)
}

/// `SleepEx(ms, alertable)`: alertável entrega APCs pendentes e
/// devolve WAIT_IO_COMPLETION (0xC0); senão WAIT_TIMEOUT (258) após
/// dormir. INFINITE alertável bloqueia até chegar APC (ACHADO-033).
fn sleep_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ms = ctx.arg32(0)?;
    let alertable = ctx.arg32(1)? != 0;
    if alertable {
        return Ok(ctx.sleep_alertable(ms));
    }
    if ms != 0xFFFF_FFFF {
        ctx.advance_clock(ms as u64 * 1000);
    }
    ctx.request_yield();
    Ok(258) // WAIT_TIMEOUT
}

// ---- Arquivos (reais, via VFS) ----

const GENERIC_WRITE: u32 = 0x4000_0000;
const CREATE_ALWAYS: u32 = 2;
const CREATE_NEW: u32 = 1;
const TRUNCATE_EXISTING: u32 = 5;
const OPEN_ALWAYS: u32 = 4;
const INVALID_HANDLE_VALUE: u32 = 0xFFFF_FFFF;

fn create_file_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // CreateFileA(name, access, shareMode, attrs, disposition, flags, template)
    let name_ptr = ctx.arg32(0)?;
    let access = ctx.arg32(1)?;
    let share = ctx.arg32(2)?;
    let creation = ctx.arg32(4)?;
    let name = String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).into_owned();
    if std::env::var("EMU_TRACE").is_ok() || std::env::var("EMU_FILE_TRACE").is_ok() {
        eprintln!("[CreateFileA] {name} access={access:#x} share={share:#x} disp={creation}");
    }
    let exists = ctx.file_exists(&name);
    let want_write = access & GENERIC_WRITE != 0 || access & 0x2 != 0;
    // Disposições honestas (ACHADO-036): OPEN_EXISTING não cria mais
    // arquivo em GENERIC_WRITE; CREATE_NEW falha se já existe.
    let (create, truncate) = match creation {
        CREATE_NEW => {
            if exists {
                ctx.set_last_error(80); // ERROR_FILE_EXISTS
                return Ok(INVALID_HANDLE_VALUE);
            }
            (true, false)
        }
        CREATE_ALWAYS => (true, true),
        3 => {
            // OPEN_EXISTING
            if !exists {
                ctx.set_last_error(2); // ERROR_FILE_NOT_FOUND
                return Ok(INVALID_HANDLE_VALUE);
            }
            (false, false)
        }
        OPEN_ALWAYS => (!exists, false),
        TRUNCATE_EXISTING => {
            if !exists {
                ctx.set_last_error(2);
                return Ok(INVALID_HANDLE_VALUE);
            }
            (false, true)
        }
        _ => (want_write, false),
    };
    match ctx.file_open_ex(&name, access, share, create, truncate) {
        Ok(h) if h != 0 => {
            if creation == OPEN_ALWAYS && exists {
                ctx.set_last_error(183); // ERROR_ALREADY_EXISTS
            } else {
                ctx.set_last_error(0);
            }
            Ok(h)
        }
        Ok(_) => {
            ctx.set_last_error(2);
            Ok(INVALID_HANDLE_VALUE)
        }
        Err(code) => {
            ctx.set_last_error(code);
            Ok(INVALID_HANDLE_VALUE)
        }
    }
}

fn read_file(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let handle = ctx.arg32(0)?;
    let buf = ctx.arg32(1)?;
    let want = ctx.arg32(2)? as usize;
    let read_ptr = ctx.arg32(3)?;
    let overlapped = ctx.arg32(4)?;
    // `ReadFile` com `lpOverlapped`: a posição vem do OVERLAPPED (offset em
    // 0x10/0x14, little-endian 64-bit). O engine do RenderWare usa isso para
    // ler os `.stream`.
    if overlapped != 0 {
        if std::env::var("EMU_EV_TRACE").is_ok() {
            let f: Vec<u32> = (0..5)
                .map(|i| ctx.memory_read_u32(overlapped + i * 4).unwrap_or(0))
                .collect();
            eprintln!(
                "[ev] ReadFile-ov h={handle:#x} want={want} ov={overlapped:#x} fields={f:08x?}"
            );
        }
        let lo = ctx.memory_read_u32(overlapped + 0x8).unwrap_or(0) as u64;
        let hi = ctx.memory_read_u32(overlapped + 0xc).unwrap_or(0) as u64;
        let off = (hi << 32) | lo;
        // Semântica do Windows: com `lpOverlapped`, Offset/OffsetHigh definem
        // SEMPRE a posição da leitura — inclusive 0 (reler o início). Antes um
        // offset 0 pulava o seek e a leitura saía da posição corrente (o parse
        // do áudio do Madagascar recebia bytes errados e abortava).
        let _ = ctx.file_seek(handle, off as i64, 0);
    }
    match ctx.file_read(handle, want) {
        Some(data) => {
            if std::env::var("EMU_FILE_TRACE").is_ok() {
                eprintln!("[ReadFile] h={handle:#x} want={want} got={}", data.len());
            }
            if std::env::var("EMU_FILE_OFFSET_TRACE").is_ok() {
                let pos = ctx.file_tell(handle).unwrap_or(0);
                eprintln!(
                    "[ReadFile] h={handle:#x} off={pos} want={want} got={}",
                    data.len()
                );
            }
            if std::env::var("EMU_DUMP_READS").is_ok() && handle == 0x204c {
                use std::io::Write as _;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(
                    "/data/data/com.termux/files/home/.cache/opencode/tmp/opencode/title_reads.bin",
                ) {
                    let _ = f.write_all(&data);
                }
            }
            ctx.memory_write_buf(buf, &data)?;
            if read_ptr != 0 {
                ctx.memory_write_u32(read_ptr, data.len() as u32)?;
            }
            // Conclusão overlapped: Internal=STATUS_SUCCESS,
            // InternalHigh=bytes, sinaliza o evento (loaders assíncronos
            // do Batman esperam esse evento depois do save/loading).
            if overlapped != 0 {
                let _ = ctx.memory_write_u32(overlapped, 0);
                let _ = ctx.memory_write_u32(overlapped + 4, data.len() as u32);
                let ev = ctx.memory_read_u32(overlapped + 0x10).unwrap_or(0);
                if ev != 0 {
                    ctx.release_sync(ev, 1);
                }
                // ReadFile overlapped retorna FALSE + ERROR_IO_PENDING
                // mesmo completando na hora (o evento já está sinalizado
                // e GetOverlappedResult devolve os bytes). É o contrato
                // que o engine do Madagascar espera: ele testa 997
                // (0x3e5) e processa a conclusão fora do semáforo do
                // job; retornar TRUE faz a conclusão reentrar no
                // executor e esperar o semáforo que a própria thread
                // segura — deadlock permanente em 0x50e1d5 a ~1,6B.
                ctx.set_last_error(997); // ERROR_IO_PENDING
                return Ok(0);
            }
            Ok(1)
        }
        None => Ok(0),
    }
}

/// OVERLAPPED de escrita: posiciona no offset do struct (0x10/0x14) e
/// devolve o handle do evento (offset 0) p/ sinalizar na conclusão.
/// Espelha o ReadFile overlapped (o save do Batman espera o evento).
fn overlapped_write_begin(ctx: &mut dyn HleContext, handle: u32, ov: u32) -> u32 {
    if ov == 0 {
        return 0;
    }
    let lo = ctx.memory_read_u32(ov + 0x8).unwrap_or(0) as u64;
    let hi = ctx.memory_read_u32(ov + 0xc).unwrap_or(0) as u64;
    let _ = ctx.file_seek(handle, ((hi << 32) | lo) as i64, 0);
    ctx.memory_read_u32(ov + 0x10).unwrap_or(0)
}

fn overlapped_write_done(ctx: &mut dyn HleContext, ov: u32, ev: u32, n: u32) {
    if ov == 0 {
        return;
    }
    let _ = ctx.memory_write_u32(ov, 0); // Internal = STATUS_SUCCESS
    let _ = ctx.memory_write_u32(ov + 4, n); // InternalHigh = bytes
    if ev != 0 {
        ctx.release_sync(ev, 1);
    }
}

fn write_file_real(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let handle = ctx.arg32(0)?;
    let buf = ctx.arg32(1)?;
    let count = ctx.arg32(2)? as usize;
    let written_ptr = ctx.arg32(3)?;
    let overlapped = ctx.arg32(4)?;
    let mut data = vec![0u8; count];
    ctx.memory_read_buf(buf, &mut data)?;
    // Console (stdout/stderr) escreve no terminal; resto é arquivo real.
    let is_console = matches!(
        ctx.handle_tag(handle),
        Some(emu_api::hle::HandleTag::StdOut) | Some(emu_api::hle::HandleTag::StdErr)
    );
    let ev = if is_console {
        0
    } else {
        overlapped_write_begin(ctx, handle, overlapped)
    };
    let n = if is_console {
        ctx.write_stdout(&data);
        data.len()
    } else {
        ctx.file_write(handle, &data)
    };
    if written_ptr != 0 {
        ctx.memory_write_u32(written_ptr, n as u32)?;
    }
    overlapped_write_done(ctx, overlapped, ev, n as u32);
    Ok(1)
}

fn set_file_pointer(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetFilePointer(h, distLow, *distHigh, method): high dword
    // entra e sai pelo ponteiro (ACHADO-036).
    let handle = ctx.arg32(0)?;
    let lo = ctx.arg32(1)? as u64;
    let high_ptr = ctx.arg32(2)?;
    let method = ctx.arg32(3)?;
    let dist = if high_ptr != 0 {
        let hi = ctx.memory_read_u32(high_ptr)? as u64;
        ((hi << 32) | lo) as i64
    } else {
        lo as u32 as i32 as i64
    };
    match ctx.file_seek64(handle, dist, method) {
        Some(pos) => {
            if high_ptr != 0 {
                ctx.memory_write_u32(high_ptr, (pos >> 32) as u32)?;
            }
            if pos as u32 == 0xFFFF_FFFF {
                ctx.set_last_error(0); // posição válida, não erro
            }
            Ok(pos as u32)
        }
        None => {
            ctx.set_last_error(6); // ERROR_INVALID_HANDLE
            Ok(0xFFFF_FFFF) // INVALID_SET_FILE_POINTER
        }
    }
}

fn get_file_size(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetFileSize(h, *high)
    let handle = ctx.arg32(0)?;
    let high_ptr = ctx.arg32(1)?;
    match ctx.file_size64(handle) {
        Some(size) => {
            if high_ptr != 0 {
                ctx.memory_write_u32(high_ptr, (size >> 32) as u32)?;
            }
            if size as u32 == 0xFFFF_FFFF {
                ctx.set_last_error(0);
            }
            Ok(size as u32)
        }
        None => {
            ctx.set_last_error(6);
            Ok(0xFFFF_FFFF)
        }
    }
}

fn close_handle_real(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let handle = ctx.arg32(0)?;
    let _ = ctx.file_close(handle);
    Ok(1)
}

fn get_file_type(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // FILE_TYPE_DISK = 1, FILE_TYPE_CHAR = 2, FILE_TYPE_UNKNOWN = 0.
    let handle = ctx.arg32(0)?;
    // Std handles (GetStdHandle): console.
    if (0xF000_0010..=0xF000_0012).contains(&handle) {
        return Ok(2);
    }
    // Arquivo aberto no VFS.
    if ctx.file_tell(handle).is_some() {
        return Ok(1);
    }
    // Objeto de sincronização: tipo desconhecido.
    if ctx.sync_count(handle).is_some() {
        return Ok(0);
    }
    ctx.set_last_error(6); // ERROR_INVALID_HANDLE
    Ok(0)
}

/// `CreateFileMappingA(hFile, pAttributes, flProtect, dwMaxHigh, dwMaxLow, name)`.
///
/// O engine mapeia os `.stream` de nível em memória e lê deles; sem isso o
/// nível nunca é carregado.
fn create_file_mapping_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // CreateFileMappingA(hFile, attrs, protect, sizeHigh, sizeLow, name)
    let file = ctx.arg32(0)?;
    let protect = ctx.arg32(2)?;
    let size = ((ctx.arg32(3)? as u64) << 32) | ctx.arg32(4)? as u64;
    let h = ctx.file_mapping_create_ex(file, size, protect);
    if std::env::var("EMU_HLE_TRACE").is_ok() {
        eprintln!("[CreateFileMappingA] file={file:#x} -> mapping={h:#x}");
    }
    Ok(h) // 0 = falha
}

/// `MapViewOfFile(hMap, dwDesiredAccess, offHigh, offLow, dwBytes)`.
fn map_view_of_file(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let mapping = ctx.arg32(0)?;
    let access = ctx.arg32(1)?;
    let off = ((ctx.arg32(2)? as u64) << 32) | ctx.arg32(3)? as u64;
    let bytes = ctx.arg32(4)? as u64;
    let addr = ctx.file_mapping_view_ex(mapping, off, bytes, access);
    if addr == 0 {
        ctx.set_last_error(487); // ERROR_INVALID_ADDRESS
    }
    if std::env::var("EMU_HLE_TRACE").is_ok() {
        eprintln!("[MapViewOfFile] map={mapping:#x} off={off:#x} bytes={bytes:#x} -> {addr:#x}");
    }
    Ok(addr)
}

/// `UnmapViewOfFile(lpBaseAddress)`: propaga p/ o arquivo e libera
/// a memória guest da view (antes vazava).
fn unmap_view_of_file(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let addr = ctx.arg32(0)?;
    if ctx.file_mapping_unview(addr) {
        Ok(1)
    } else {
        ctx.set_last_error(487); // ERROR_INVALID_ADDRESS
        Ok(0)
    }
}

/// `FlushViewOfFile(lpBaseAddress, dwBytes)`.
fn flush_view_of_file(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let addr = ctx.arg32(0)?;
    if ctx.file_mapping_flush_view(addr) {
        Ok(1)
    } else {
        ctx.set_last_error(487);
        Ok(0)
    }
}

/// `ReadFileEx`: o IO completa na hora, mas a rotina de conclusão é
/// enfileirada como APC da thread corrente — só roda num wait
/// alertável (`SleepEx`/`WaitForSingleObjectEx`), como no Windows
/// (ACHADO-033).
fn read_file_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let handle = ctx.arg32(0)?;
    let buf = ctx.arg32(1)?;
    let count = ctx.arg32(2)? as usize;
    let ov = ctx.arg32(3)?;
    let routine = ctx.arg32(4)?;
    ev_trace(ctx, "ReadFileEx", handle, count as u32);
    if ov != 0 && std::env::var("EMU_EV_TRACE").is_ok() {
        let f: Vec<u32> = (0..5)
            .map(|i| ctx.memory_read_u32(ov + i * 4).unwrap_or(0))
            .collect();
        eprintln!("[ev]   ov={ov:#x} fields={f:08x?} routine={routine:#x}");
    }
    if ov != 0 {
        let lo = ctx.memory_read_u32(ov + 0x8).unwrap_or(0) as u64;
        let hi = ctx.memory_read_u32(ov + 0xc).unwrap_or(0) as u64;
        let _ = ctx.file_seek(handle, ((hi << 32) | lo) as i64, 0);
    }
    let n = match ctx.file_read(handle, count) {
        Some(data) => {
            ctx.memory_write_buf(buf, &data)?;
            let n = data.len() as u32;
            if ov != 0 {
                // OVERLAPPED: Internal (0 = STATUS_SUCCESS), InternalHigh = bytes.
                ctx.memory_write_u32(ov, 0)?;
                ctx.memory_write_u32(ov + 4, n)?;
            }
            n
        }
        None => {
            if ov != 0 {
                ctx.memory_write_u32(ov, 0xC000_0000)?; // erro genérico
                ctx.memory_write_u32(ov + 4, 0)?;
            }
            0
        }
    };
    if routine != 0 {
        let me = ctx.current_thread_handle();
        ctx.queue_user_apc_args(routine, me, &[0, n, ov]);
    }
    Ok(1)
}

/// `GetOverlappedResult(h, ov, *bytes, bWait)`: completa na hora;
/// se o OVERLAPPED ainda marca pendente (Internal=STATUS_PENDING) e
/// bWait, espera o evento do struct.
fn get_overlapped_result(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let (gh, gw) = (ctx.arg32(0)?, ctx.arg32(3)?);
    ev_trace(ctx, "GetOverlappedResult", gh, gw);
    let ov = ctx.arg32(1)?;
    let out = ctx.arg32(2)?;
    if ov == 0 {
        ctx.set_last_error(87);
        return Ok(0);
    }
    let internal = ctx.memory_read_u32(ov)?;
    if internal == 0x103 {
        // STATUS_PENDING
        if gw == 0 {
            ctx.set_last_error(996); // ERROR_IO_INCOMPLETE
            return Ok(0);
        }
        let ev = ctx.memory_read_u32(ov + 0x10).unwrap_or(0);
        if ev != 0 {
            ctx.wait_for_objects(&[ev], false, 0xFFFF_FFFF, false, None, false);
            // O retorno DESTA função (TRUE) é o valor final: o wake
            // não pode gravar WAIT_OBJECT_0 (0) por cima dele.
            ctx.wait_preserve_return();
        }
    } else if internal == 0xC000_0120 {
        // STATUS_CANCELLED
        ctx.set_last_error(995); // ERROR_OPERATION_ABORTED
        return Ok(0);
    }
    if out != 0 {
        let n = ctx.memory_read_u32(ov + 4)?;
        ctx.memory_write_u32(out, n)?;
    }
    Ok(1)
}

/// `CancelIo`: no-op (nada está realmente pendente).
fn cancel_io(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // CancelIo(HANDLE hFile): devolve TRUE porque não há I/O pendente —
    // ReadFileEx/WriteFileEx completam de forma síncrona (e preenchem o
    // OVERLAPPED na hora), logo nunca há operação overlapped a cancelar.
    Ok(1)
}

/// `WriteFileEx`: análogo ao `ReadFileEx`.
fn write_file_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let handle = ctx.arg32(0)?;
    let buf = ctx.arg32(1)?;
    let count = ctx.arg32(2)? as usize;
    let ov = ctx.arg32(3)?;
    let routine = ctx.arg32(4)?;
    let mut data = vec![0u8; count];
    ctx.memory_read_buf(buf, &mut data)?;
    let ev = overlapped_write_begin(ctx, handle, ov);
    let n = ctx.file_write(handle, &data) as u32;
    overlapped_write_done(ctx, ov, ev, n);
    if routine != 0 {
        let me = ctx.current_thread_handle();
        ctx.queue_user_apc_args(routine, me, &[0, n, ov]);
    }
    Ok(1)
}

fn flush_file_buffers(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let handle = ctx.arg32(0)?;
    Ok(ctx.file_flush(handle) as u32)
}

fn set_end_of_file(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let handle = ctx.arg32(0)?;
    Ok(ctx.file_set_end(handle) as u32)
}

fn get_file_attributes(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let name_ptr = ctx.arg32(0)?;
    let name = String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).into_owned();
    let a = ctx.file_attributes(&name);
    if std::env::var("EMU_TRACE").is_ok() {
        eprintln!("[GetFileAttributesA] {name} -> {a:#010x}");
    }
    Ok(a)
}

fn get_file_attributes_ex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let name_ptr = ctx.arg32(0)?;
    let out = ctx.arg32(2)?;
    let name = String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).into_owned();
    match ctx.file_metadata(&name) {
        Some((attrs, lo, hi)) if out != 0 => {
            ctx.memory_write_u32(out, attrs)?;
            ctx.memory_write_u32(out + 4, 0xD000_0000)?; // ftCreation
            ctx.memory_write_u32(out + 8, 0x01C0_0000)?;
            ctx.memory_write_u32(out + 12, 0xD000_0000)?; // ftLastAccess
            ctx.memory_write_u32(out + 16, 0x01C0_0000)?;
            ctx.memory_write_u32(out + 20, 0xD000_0000)?; // ftLastWrite
            ctx.memory_write_u32(out + 24, 0x01C0_0000)?;
            ctx.memory_write_u32(out + 28, hi)?; // nFileSizeHigh
            ctx.memory_write_u32(out + 32, lo)?; // nFileSizeLow
            Ok(1)
        }
        _ => Ok(0),
    }
}

fn set_file_attributes(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetFileAttributesA(lpFileName, dwFileAttributes): guarda o override
    // (lido de volta por GetFileAttributesA/GetFileAttributesExA).
    // Caminho inexistente é FALSE + ERROR_FILE_NOT_FOUND.
    let name_ptr = ctx.arg32(0)?;
    let attrs = ctx.arg32(1)?;
    let name = String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).into_owned();
    if ctx.set_file_attributes(&name, attrs) {
        Ok(1)
    } else {
        ctx.set_last_error(2); // ERROR_FILE_NOT_FOUND
        Ok(0)
    }
}

fn delete_file_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let name_ptr = ctx.arg32(0)?;
    let name = String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).into_owned();
    Ok(ctx.file_remove(&name) as u32)
}

fn create_directory_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let name_ptr = ctx.arg32(0)?;
    let name = String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).into_owned();
    Ok(ctx.file_create_dir(&name) as u32)
}

/// Diretório corrente do guest (semântica real do Windows).
///
/// O processo nasce com o CWD no diretório do executável (`module_path`
/// sem o nome do arquivo — por padrão `C:\game`), como o Windows faz ao
/// lançar um `.exe` sem `lpCurrentDirectory`. `None` = ainda não
/// inicializado (preguiçoso — precisa do `module_path` do contexto).
/// Estático por processo, como `CRT_ENV`/`TEMP_FILE_COUNTER` — os testes
/// usam `--test-threads=1` e fixam o CWD no início.
static CURRENT_DIR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Diretório do executável no mundo do guest (`module_path` sem o nome do
/// arquivo; sem barra → a raiz do drive).
fn exe_dir(ctx: &dyn HleContext) -> String {
    let p = ctx.module_path();
    match p.rfind('\\') {
        Some(i) if i > 0 => p[..i].to_string(),
        _ => "C:\\".to_string(),
    }
}

/// Devolve o CWD atual, inicializando-o com o diretório do executável na
/// primeira chamada.
fn current_dir(ctx: &mut dyn HleContext) -> String {
    let mut g = CURRENT_DIR.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        *g = Some(exe_dir(ctx));
    }
    g.clone().unwrap_or_else(|| "C:\\".to_string())
}

/// Grava o CWD (já normalizado).
fn store_current_dir(path: &str) {
    if let Ok(mut g) = CURRENT_DIR.lock() {
        *g = Some(path.to_string());
    }
}

/// Resolve `input` contra `cwd` e normaliza: `.` some, `..` volta um nível
/// (sem sair da raiz), separadores duplicados colapsam, `/` vira `\`, a
/// letra do drive fica maiúscula. Sem acesso ao VFS — pura manipulação de
/// texto.
///
/// Casos (Windows real): `C:\x` = absoluto no drive C; `C:foo` = relativo
/// ao CWD do drive C; `\foo` = absoluto na raiz do drive do CWD; `foo` =
/// relativo ao CWD. Um drive diferente do CWD resolve contra a raiz dele
/// (o emulador só acompanha um CWD).
fn normalize_guest_path(cwd: &str, input: &str) -> String {
    let input = input.replace('/', "\\");
    let bytes = input.as_bytes();
    // Letra do drive de `cwd` (o CWD sempre tem um).
    let cwd_drive = cwd.as_bytes().first().copied().unwrap_or(b'C');
    let (drive, absolute, rest): (u8, bool, &str) =
        if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
            let d = bytes[0].to_ascii_uppercase();
            let r = &input[2..];
            (d, r.starts_with('\\'), r)
        } else if input.starts_with('\\') {
            (cwd_drive.to_ascii_uppercase(), true, &input[..])
        } else {
            (cwd_drive.to_ascii_uppercase(), false, &input[..])
        };
    // Componentes de base: vazio se absoluto; o CWD se relativo (e o drive
    // for o mesmo); a raiz do drive se o drive for outro.
    let mut comps: Vec<&str> = Vec::new();
    if !absolute {
        let cwd_is_same_drive = cwd
            .as_bytes()
            .first()
            .copied()
            .unwrap_or(b'C')
            .to_ascii_uppercase()
            == drive;
        if cwd_is_same_drive {
            let after_drive = cwd.get(2..).unwrap_or("").trim_start_matches('\\');
            comps.extend(
                after_drive
                    .split('\\')
                    .filter(|s| !s.is_empty() && *s != "."),
            );
        }
    }
    for c in rest.split('\\') {
        match c {
            "" | "." => {}
            ".." => {
                comps.pop();
            }
            _ => comps.push(c),
        }
    }
    if comps.is_empty() {
        format!("{}:\\", drive as char)
    } else {
        format!("{}:\\{}", drive as char, comps.join("\\"))
    }
}

/// O diretório do executável (`C:\game` por padrão) É a raiz do VFS: o
/// `resolve()` do VFS tira o drive e trata o resto como relativo à raiz,
/// então `C:\game` resolveria para `<raiz>/game` (que não existe). Mapear
/// o prefixo do exe para a raiz antes de validar. Raízes de drive sempre
/// existem (C: = raiz do VFS, D: = CD-ROM).
fn guest_dir_exists(ctx: &mut dyn HleContext, path: &str) -> bool {
    let up = path.to_ascii_uppercase();
    if up == "C:\\" || up == "D:\\" {
        return true;
    }
    let exe = exe_dir(ctx).to_ascii_uppercase();
    let probe = if up == exe {
        "C:\\".to_string()
    } else if let Some(rest) = up.strip_prefix(&format!("{exe}\\")) {
        format!("C:\\{rest}")
    } else {
        path.to_string()
    };
    let attrs = ctx.file_attributes(&probe);
    attrs != u32::MAX && attrs & 0x10 != 0
}

fn get_current_directory_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let len = ctx.arg32(0)? as usize;
    let buf = ctx.arg32(1)?;
    let cwd = current_dir(ctx);
    let need = cwd.len() + 1; // com o NUL
                              // Buffer NULL, tamanho 0 ou pequeno demais: devolve o tamanho
                              // necessário (com o NUL), sem escrever.
    if buf == 0 || len == 0 || len < need {
        return Ok(need as u32);
    }
    ctx.memory_write_buf(buf, cwd.as_bytes())?;
    ctx.memory_write_buf(buf + cwd.len() as u32, &[0])?;
    Ok(cwd.len() as u32)
}

/// `GetTempPathA(nBufferLength, lpBuffer)`: devolve `C:\WINDOWS\TEMP\`
/// (com barra final, como o Windows). Se o buffer for pequeno demais
/// (ou NULL), devolve o tamanho necessário incluindo o NUL (17).
fn get_temp_path_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let len = ctx.arg32(0)? as usize;
    let buf = ctx.arg32(1)?;
    let path = "C:\\WINDOWS\\TEMP\\";
    let need = path.len() + 1; // + NUL
    if buf == 0 || len < need {
        return Ok(need as u32);
    }
    ctx.memory_write_buf(buf, path.as_bytes())?;
    ctx.memory_write_buf(buf + path.len() as u32, &[0])?;
    Ok(path.len() as u32)
}

/// Contador para `GetTempFileNameA` com `uUnique == 0` (nomes únicos).
static TEMP_FILE_COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x1000);

/// `GetTempFileNameA(lpPathName, lpPrefixString, uUnique, lpTempFileName)`:
/// cria um nome de arquivo temporário único (`<prefixo><XXXX>.tmp`,
/// XXXX em hexadecimal maiúsculo) e cria o arquivo vazio. Devolve o
/// número único usado (0 em caso de falha).
fn get_temp_file_name_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let path_ptr = ctx.arg32(0)?;
    let prefix_ptr = ctx.arg32(1)?;
    let unique = ctx.arg32(2)?;
    let out_ptr = ctx.arg32(3)?;
    if path_ptr == 0 || out_ptr == 0 {
        return Ok(0);
    }
    let mut path = String::from_utf8_lossy(&ctx.memory_read_cstr(path_ptr, 260)?).into_owned();
    let prefix = if prefix_ptr != 0 {
        String::from_utf8_lossy(&ctx.memory_read_cstr(prefix_ptr, 260)?).into_owned()
    } else {
        String::new()
    };
    let prefix3: String = prefix.chars().take(3).collect();
    let num = if unique != 0 {
        unique & 0xFFFF
    } else {
        TEMP_FILE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed) & 0xFFFF
    };
    if !path.ends_with('\\') && !path.ends_with('/') {
        path.push('\\');
    }
    let name = format!("{path}{prefix3}{num:04X}.tmp");
    // O API real cria o arquivo vazio; o jogo vai abri-lo para escrita.
    let h = ctx.file_open(&name, true, true);
    if h != 0 {
        let _ = ctx.file_close(h);
    }
    ctx.memory_write_buf(out_ptr, name.as_bytes())?;
    ctx.memory_write_buf(out_ptr + name.len() as u32, &[0])?;
    Ok(num)
}

/// `GetSystemDirectoryA(lpBuffer, uSize)`: devolve `C:\WINDOWS\SYSTEM32`.
///
/// O engine monta `%s\dinput8.dll` a partir daqui; devolver 0 fazia o caminho
/// virar lixo e o `LoadLibraryA` falhar.
fn get_system_directory_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    write_dir_arg0(ctx, "C:\\WINDOWS\\SYSTEM32")
}

/// `GetWindowsDirectoryA(lpBuffer, uSize)`: devolve `C:\WINDOWS`.
fn get_windows_directory_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    write_dir_arg0(ctx, "C:\\WINDOWS")
}

/// Escreve um diretório cujo **buffer é o arg0** (forma de `Get*DirectoryA`
/// que recebe o buffer primeiro) e devolve o comprimento sem o NUL.
fn write_dir_arg0(ctx: &mut dyn HleContext, dir: &str) -> EmuResult<u32> {
    let buf = ctx.arg32(0)?;
    let _size = ctx.arg32(1)?;
    ctx.memory_write_buf(buf, dir.as_bytes())?;
    ctx.memory_write_buf(buf + dir.len() as u32, &[0])?;
    Ok(dir.len() as u32)
}

fn set_current_directory_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    if ptr == 0 {
        ctx.set_last_error(3); // ERROR_PATH_NOT_FOUND
        return Ok(0);
    }
    let input = String::from_utf8_lossy(&ctx.memory_read_cstr(ptr, 260)?).into_owned();
    if input.is_empty() {
        ctx.set_last_error(3);
        return Ok(0);
    }
    let cwd = current_dir(ctx);
    let target = normalize_guest_path(&cwd, &input);
    if guest_dir_exists(ctx, &target) {
        store_current_dir(&target);
        ctx.set_last_error(0);
        Ok(1)
    } else {
        ctx.set_last_error(3);
        Ok(0)
    }
}

fn get_full_path_name_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // DWORD GetFullPathNameA(LPCSTR lpFileName, DWORD nBufferLength,
    // LPSTR lpBuffer, LPSTR *lpFilePart). Devolve o comprimento sem o NUL;
    // com buffer pequeno demais (ou NULL), devolve o tamanho necessário
    // (com o NUL), sem escrever. `*lpFilePart` aponta para o nome do
    // arquivo dentro do buffer devolvido.
    let name_ptr = ctx.arg32(0)?;
    let n = ctx.arg32(1)? as usize;
    let buf = ctx.arg32(2)?;
    let part_ptr = ctx.arg32(3)?;
    if name_ptr == 0 {
        return Ok(0);
    }
    let input = String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 1024)?).into_owned();
    if input.is_empty() {
        return Ok(0);
    }
    let cwd = current_dir(ctx);
    let full = normalize_guest_path(&cwd, &input);
    let need = full.len() + 1; // com o NUL
    if buf == 0 || n == 0 || n < need {
        return Ok(need as u32);
    }
    ctx.memory_write_buf(buf, full.as_bytes())?;
    ctx.memory_write_buf(buf + full.len() as u32, &[0])?;
    if part_ptr != 0 {
        let part_off = full.rfind('\\').map(|i| i + 1).unwrap_or(0) as u32;
        ctx.memory_write_u32(part_ptr, buf + part_off)?;
    }
    Ok(full.len() as u32)
}

fn find_first_file_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let pattern_ptr = ctx.arg32(0)?;
    let out = ctx.arg32(1)?;
    let pattern = String::from_utf8_lossy(&ctx.memory_read_cstr(pattern_ptr, 260)?).into_owned();
    match ctx.file_find_first(&pattern) {
        Some((handle, name, attrs, size)) => {
            write_find_data(ctx, out, &name, attrs, size)?;
            Ok(handle)
        }
        None => Ok(INVALID_HANDLE_VALUE),
    }
}

fn find_next_file_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let handle = ctx.arg32(0)?;
    let out = ctx.arg32(1)?;
    match ctx.file_find_next(handle) {
        Some((name, attrs, size)) => {
            write_find_data(ctx, out, &name, attrs, size)?;
            Ok(1)
        }
        None => Ok(0),
    }
}

fn find_close(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let handle = ctx.arg32(0)?;
    Ok(ctx.file_find_close(handle) as u32)
}

fn write_find_data(
    ctx: &mut dyn HleContext,
    out: u32,
    name: &str,
    attrs: u32,
    size: u32,
) -> EmuResult<()> {
    if out == 0 {
        return Ok(());
    }
    ctx.memory_write_u32(out, attrs)?;
    ctx.memory_write_u32(out + 4, 0xD000_0000)?;
    ctx.memory_write_u32(out + 8, 0x01C0_0000)?;
    ctx.memory_write_u32(out + 12, 0xD000_0000)?;
    ctx.memory_write_u32(out + 16, 0x01C0_0000)?;
    ctx.memory_write_u32(out + 20, 0xD000_0000)?;
    ctx.memory_write_u32(out + 24, 0x01C0_0000)?;
    ctx.memory_write_u32(out + 28, 0)?;
    ctx.memory_write_u32(out + 32, size)?;
    ctx.memory_write_u32(out + 36, 0)?;
    ctx.memory_write_u32(out + 40, 0)?;
    let nb = name.as_bytes();
    let n = nb.len().min(260);
    ctx.memory_write_buf(out + 44, &nb[..n])?;
    ctx.memory_write_buf(out + 44 + n as u32, &[0])?;
    // cAlternateFileName: 8.3 simplificado.
    let alt: String = name
        .chars()
        .take(12)
        .map(|c| {
            if c == '.' {
                '.'
            } else {
                c.to_ascii_uppercase()
            }
        })
        .collect();
    let ab = alt.as_bytes();
    let an = ab.len().min(13);
    ctx.memory_write_buf(out + 304, &ab[..an])?;
    ctx.memory_write_buf(out + 304 + an as u32, &[0])?;
    let _ = ensure_find_size();
    Ok(())
}

fn ensure_find_size() -> usize {
    318
}

fn init_critical_section_spin(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // InitializeCriticalSectionAndSpinCount(ptr, spin) e
    // InitializeCriticalSectionEx(ptr, spin, flags): spin é arg1.
    let ptr = ctx.arg32(0)?;
    let spin = ctx.arg32(1)?;
    for i in 0..6 {
        ctx.memory_write_u32(ptr + i * 4, 0)?;
    }
    ctx.cs_init_spin(ptr, spin);
    Ok(1)
}

fn get_system_time(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    let (secs, nanos) = host_now();
    write_systemtime(ctx, ptr, &unix_to_systemtime(secs, nanos))?;
    Ok(0)
}

fn get_local_time(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Sem fuso horário do host disponível via `std`: hora local = UTC.
    get_system_time(ctx)
}

fn get_exit_code_thread(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // BOOL GetExitCodeThread(HANDLE hThread, LPDWORD lpExitCode):
    // STILL_ACTIVE (259) enquanto viva; código real ao terminar
    // (ExitThread/TerminateThread/retorno em eax).
    let handle = ctx.arg32(0)?;
    let out = ctx.arg32(1)?;
    match ctx.thread_exit_code(handle) {
        Some(code) => {
            if out != 0 {
                ctx.memory_write_u32(out, code.unwrap_or(259))?;
            }
            Ok(1)
        }
        None => {
            ctx.set_last_error(6); // ERROR_INVALID_HANDLE
            Ok(0)
        }
    }
}

fn get_exit_code_process(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // BOOL GetExitCodeProcess(HANDLE hProcess, LPDWORD lpExitCode).
    // O processo do guest nunca termina enquanto o jogo roda: o
    // pseudo-handle do processo corrente (-1) devolve STILL_ACTIVE (259).
    // Não há CreateProcess — qualquer outro handle é inválido.
    let handle = ctx.arg32(0)?;
    let out = ctx.arg32(1)?;
    if handle == 0xFFFF_FFFF {
        if out != 0 {
            ctx.memory_write_u32(out, 259)?;
        }
        Ok(1)
    } else {
        ctx.set_last_error(6); // ERROR_INVALID_HANDLE
        Ok(0)
    }
}

/// Locale da thread corrente (en-US por padrão; `SetThreadLocale` guarda
/// o novo valor e devolve o anterior, como no Windows real).
static THREAD_LOCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x0409);

fn get_thread_locale(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(THREAD_LOCALE.load(std::sync::atomic::Ordering::Relaxed))
}

fn set_thread_locale(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let locale = ctx.arg32(0)?;
    Ok(THREAD_LOCALE.swap(locale, std::sync::atomic::Ordering::Relaxed))
}

fn get_user_default_lc(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0409)
}

fn get_user_default_ui(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0409)
}

fn get_double_click_time(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(500)
}

fn get_system_time_as_file_time_precise(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    get_system_time_as_file_time(ctx)
}

fn open_event(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // OpenEventA(dwDesiredAccess, bInheritHandle, lpName): devolve o handle
    // do evento com esse nome, ou 0 + ERROR_FILE_NOT_FOUND.
    let name_ptr = ctx.arg32(2)?;
    if name_ptr == 0 {
        ctx.set_last_error(6); // ERROR_INVALID_HANDLE
        return Ok(0);
    }
    let name = String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).into_owned();
    match named_sync_existing(ctx, &name, 1) {
        Ok(Some(h)) => Ok(h),
        Ok(None) => {
            ctx.set_last_error(2); // ERROR_FILE_NOT_FOUND
            Ok(0)
        }
        Err(()) => {
            ctx.set_last_error(6); // ERROR_INVALID_HANDLE
            Ok(0)
        }
    }
}

fn f(name: &'static str, stack_args: u32, handler: HleHandler) -> HleFunction {
    HleFunction {
        dll: "kernel32.dll",
        name,
        convention: CallingConvention::Stdcall,
        stack_args,
        handler,
    }
}

/// Registro das funções HLE de kernel32.
pub fn module() -> HleModule {
    HleModule {
        dll: "kernel32.dll",
        functions: vec![
            f("GetStdHandle", 1, get_std_handle),
            f("WriteFile", 5, write_file_real),
            f("WriteFileEx", 5, write_file_ex),
            f("ExitProcess", 1, exit_process),
            f("ExitThread", 1, exit_thread),
            f("GetLastError", 0, get_last_error),
            f("SetLastError", 1, set_last_error),
            f("GetTickCount", 0, get_tick_count),
            f("GetCurrentProcessId", 0, get_current_process_id),
            f("GetCurrentThreadId", 0, get_current_thread_id),
            f("GetCurrentThread", 0, get_current_thread),
            f("GetCurrentProcess", 0, get_current_process),
            f("GetCommandLineA", 0, get_command_line_a),
            f("GetModuleHandleA", 1, get_module_handle_a),
            f("LoadLibraryA", 1, load_library_a),
            f("LoadLibraryExA", 3, load_library_ex_a),
            f("LoadLibraryExW", 3, load_library_ex_w),
            f("CopyFileA", 3, copy_file_a),
            f("CopyFileW", 3, copy_file_w),
            f("MoveFileA", 2, move_file_a),
            f("MoveFileW", 2, move_file_w),
            f("RemoveDirectoryA", 1, remove_directory_a),
            f("RemoveDirectoryW", 1, remove_directory_w),
            f("DeleteFileW", 1, delete_file_w),
            f("CreateDirectoryW", 2, create_directory_w),
            f("OpenFile", 3, open_file_legacy),
            f("_lopen", 2, l_open),
            f("_lclose", 1, l_close),
            f("_lread", 3, l_read),
            f("_lwrite", 3, l_write),
            f("_llseek", 3, l_lseek),
            f("_lcreat", 1, l_creat),
            f("GetProcAddress", 2, get_proc_address),
            f("FreeLibrary", 1, free_library),
            f("IsBadReadPtr", 2, is_bad_read_ptr),
            f("IsBadWritePtr", 2, is_bad_write_ptr),
            f("IsBadCodePtr", 1, is_bad_code_ptr),
            f("GetStartupInfoA", 1, get_startup_info_a),
            f("GetStartupInfoW", 1, get_startup_info_w),
            f("OutputDebugStringA", 1, debug_string_a),
            f("GetVersion", 0, get_version),
            f("GetVersionExA", 1, get_version_ex_a),
            f("GetVersionExW", 1, get_version_ex_w),
            f("GlobalMemoryStatus", 1, global_memory_status),
            // heap
            f("HeapCreate", 3, heap_create),
            f("HeapDestroy", 1, heap_destroy),
            f("GetProcessHeap", 0, get_process_heap),
            f("HeapAlloc", 3, heap_alloc),
            f("HeapFree", 3, heap_free),
            f("HeapReAlloc", 4, heap_realloc),
            f("HeapSize", 3, heap_size),
            f("HeapValidate", 3, heap_validate),
            // GlobalAlloc family (GMEM)
            f("GlobalAlloc", 2, global_alloc),
            f("GlobalFree", 1, global_free),
            f("GlobalLock", 1, global_lock),
            f("GlobalUnlock", 1, global_unlock),
            f("GlobalSize", 1, global_size),
            f("GlobalReAlloc", 3, global_realloc),
            // LocalAlloc family + utilitários de instalador (ATV/Inno)
            f("LocalAlloc", 2, local_alloc),
            f("LocalFree", 1, local_free),
            f("LocalReAlloc", 3, local_realloc),
            f("SetFileTime", 4, set_file_time),
            f("GetDiskFreeSpaceA", 5, get_disk_free_space_a),
            f("FormatMessageA", 7, format_message_a),
            f("FindResourceA", 3, find_resource_a),
            f("LoadResource", 2, load_resource),
            f("LockResource", 1, lock_resource),
            f("SizeofResource", 2, sizeof_resource),
            f("FreeResource", 1, free_resource),
            f("DosDateTimeToFileTime", 3, dos_date_time_to_file_time),
            f("FileTimeToDosDateTime", 3, file_time_to_dos_date_time),
            f("LocalFileTimeToFileTime", 2, local_file_time_to_file_time),
            f("FileTimeToLocalFileTime", 2, file_time_to_local_file_time),
            f("GlobalAddAtomA", 1, global_add_atom_a),
            f("GlobalDeleteAtom", 1, global_delete_atom),
            f("GlobalHandle", 1, global_handle),
            f("MulDiv", 3, mul_div),
            f("CreateProcessA", 10, create_process_a),
            // memória virtual
            f("VirtualAlloc", 4, virtual_alloc),
            f("VirtualFree", 3, virtual_free),
            f("VirtualProtect", 4, virtual_protect),
            f("VirtualQuery", 3, virtual_query),
            f("GetSystemInfo", 1, get_system_info),
            // locale/strings
            f("GetACP", 0, get_acp),
            f("GetOEMCP", 0, get_oemcp),
            f("GetCPInfo", 2, get_cp_info),
            f("MultiByteToWideChar", 6, multi_byte_to_wide),
            f("WideCharToMultiByte", 8, wide_char_to_multi),
            f("GetStringTypeA", 5, get_string_type_a),
            f("GetStringTypeW", 4, get_string_type_w),
            f("lstrcatA", 2, lstrcat_a),
            f("lstrcpyA", 2, lstrcpy_a),
            f("lstrcatW", 2, lstrcat_w),
            f("lstrcpyW", 2, lstrcpy_w),
            f("lstrlenA", 1, lstrlen_a),
            f("lstrlenW", 1, lstrlen_w),
            f("lstrcmpA", 2, lstrcmp_a),
            f("lstrcmpiA", 2, lstrcmpi_a),
            f("lstrcmpW", 2, lstrcmp_w),
            f("lstrcmpiW", 2, lstrcmpi_w),
            f("CompareStringA", 6, compare_string_a),
            f("CompareStringW", 6, compare_string_w),
            f("GetLocaleInfoA", 4, get_locale_info_a),
            f("LCMapStringA", 6, lc_map_string_a),
            f("LCMapStringW", 6, lc_map_string_w),
            f("GetTimeZoneInformation", 1, get_time_zone_information),
            // TLS
            f("TlsAlloc", 0, tls_alloc),
            f("TlsGetValue", 1, tls_get),
            f("TlsSetValue", 2, tls_set),
            f("TlsFree", 1, tls_free),
            f("FlsAlloc", 1, fls_alloc),
            f("FlsSetValue", 2, fls_set_value),
            f("FlsGetValue", 1, fls_get_value),
            f("FlsFree", 1, fls_free),
            f("EncodePointer", 1, encode_pointer),
            f("DecodePointer", 1, decode_pointer),
            // sincronização (stubs cooperativos)
            f("InitializeCriticalSection", 1, initialize_critical_section),
            f(
                "InitializeCriticalSectionAndSpinCount",
                2,
                init_critical_section_spin,
            ),
            f("InitializeCriticalSectionEx", 3, init_critical_section_spin),
            f("DeleteCriticalSection", 1, delete_critical_section),
            f("EnterCriticalSection", 1, enter_critical_section),
            f("TryEnterCriticalSection", 1, try_enter_critical_section),
            f("LeaveCriticalSection", 1, leave_critical_section),
            f("InterlockedIncrement", 1, interlocked_increment),
            f("InterlockedDecrement", 1, interlocked_decrement),
            f("InterlockedExchange", 2, interlocked_exchange),
            // tempo
            f("QueryPerformanceCounter", 1, query_performance_counter),
            f("QueryPerformanceFrequency", 1, query_performance_frequency),
            f("GetSystemTimeAsFileTime", 1, get_system_time_as_file_time),
            f("GetSystemTime", 1, get_system_time),
            f("GetLocalTime", 1, get_local_time),
            f("GetThreadLocale", 0, get_thread_locale),
            f("SetThreadLocale", 1, set_thread_locale),
            f("GetUserDefaultLCID", 0, get_user_default_lc),
            f("GetUserDefaultUILanguage", 0, get_user_default_ui),
            f("GetDoubleClickTime", 0, get_double_click_time),
            f(
                "GetSystemTimeAsFileTimePrecise",
                1,
                get_system_time_as_file_time_precise,
            ),
            f("GetExitCodeThread", 2, get_exit_code_thread),
            f("OpenEventA", 3, open_event),
            // módulo/ambiente
            f("GetModuleFileNameA", 3, get_module_file_name_a),
            f("GetEnvironmentStringsW", 0, get_environment_strings),
            f("GetEnvironmentStrings", 0, get_environment_strings),
            f("GetEnvironmentStringsA", 0, get_environment_strings_a),
            f("FreeEnvironmentStringsW", 1, free_environment_strings),
            f("FreeEnvironmentStringsA", 1, free_environment_strings),
            f("SetEnvironmentVariableA", 2, set_environment_variable_a),
            f("GetEnvironmentVariableA", 3, get_environment_variable),
            f("ExpandEnvironmentStringsA", 3, expand_environment_strings_a),
            f("IsValidCodePage", 1, is_valid_code_page),
            f("GetSystemDefaultLCID", 0, get_system_default_lcid),
            f("GetUserDefaultLCID", 0, get_system_default_lcid),
            f("VerLanguageNameA", 3, ver_language_name_a),
            f("GetShortPathNameA", 3, get_short_path_name_a),
            f("SearchPathA", 6, search_path_a),
            f("ExpandEnvironmentStringsW", 3, expand_environment_strings_a),
            f("IsProcessorFeaturePresent", 1, is_processor_feature_present), // sistema/arquivos (stubs com valores plausíveis)
            f("GetSystemMetrics", 1, get_system_metrics),
            f("GetDriveTypeA", 1, get_drive_type),
            f("GetLogicalDrives", 0, get_logical_drives),
            f("GetDiskFreeSpaceExA", 4, get_disk_free_space_ex),
            f("GetVolumeInformationA", 8, get_volume_information_a),
            f("GetVolumeInformationW", 8, get_volume_information_w),
            f("IsDebuggerPresent", 0, is_debugger_present),
            f(
                "CheckRemoteDebuggerPresent",
                2,
                check_remote_debugger_present,
            ),
            f("SetHandleCount", 1, set_handle_count),
            f("GetSystemDirectoryA", 2, get_system_directory_a),
            f("GetWindowsDirectoryA", 2, get_windows_directory_a),
            f("GetFileAttributesA", 1, get_file_attributes),
            f("GetFileAttributesExA", 3, get_file_attributes_ex),
            f("SetFileAttributesA", 2, set_file_attributes),
            f("CreateFileA", 7, create_file_a),
            f("CreateFileW", 7, create_file_a),
            f("ReadFile", 5, read_file),
            f("ReadFileEx", 5, read_file_ex),
            f("GetOverlappedResult", 4, get_overlapped_result),
            f("CancelIo", 1, cancel_io),
            f("SetFilePointer", 4, set_file_pointer),
            f("GetFileSize", 2, get_file_size),
            f("CloseHandle", 1, close_handle_real),
            f("GetFileType", 1, get_file_type),
            f("CreateFileMappingA", 6, create_file_mapping_a),
            f("MapViewOfFile", 5, map_view_of_file),
            f("UnmapViewOfFile", 1, unmap_view_of_file),
            f("FlushViewOfFile", 2, flush_view_of_file),
            f("FlushFileBuffers", 1, flush_file_buffers),
            f("SetEndOfFile", 1, set_end_of_file),
            f("DeleteFileA", 1, delete_file_a),
            f("CreateDirectoryA", 2, create_directory_a),
            f("GetCurrentDirectoryA", 2, get_current_directory_a),
            f("SetCurrentDirectoryA", 1, set_current_directory_a),
            f("GetFullPathNameA", 4, get_full_path_name_a),
            f("FindFirstFileA", 2, find_first_file_a),
            f("FindNextFileA", 2, find_next_file_a),
            f("FindClose", 1, find_close),
            // eventos/mutex/semáforos (stubs)
            f("CreateEventA", 4, create_event_a),
            f("CreateMutexA", 3, create_mutex),
            f("CreateSemaphoreA", 4, create_semaphore),
            f("ReleaseMutex", 1, release_mutex),
            f("ReleaseSemaphore", 3, release_semaphore),
            f("WaitForSingleObject", 2, wait_for_single_object),
            f("WaitForSingleObjectEx", 3, wait_for_single_object_ex),
            f("WaitForMultipleObjects", 4, wait_for_multiple_objects),
            f("WaitForMultipleObjectsEx", 5, wait_for_multiple_objects_ex),
            f("SetEvent", 1, set_event),
            f("PulseEvent", 1, pulse_event),
            f("QueueUserAPC", 3, queue_user_apc),
            f("ResetEvent", 1, reset_event),
            f("Sleep", 1, sleep_ms),
            f("SleepEx", 2, sleep_ex),
            // threads (cooperativas/síncronas)
            f("CreateThread", 6, create_thread),
            f("TerminateThread", 2, terminate_thread),
            f("ResumeThread", 1, resume_thread),
            f("SuspendThread", 1, suspend_thread),
            f("SetThreadPriority", 2, set_thread_priority),
            f("GetThreadPriority", 1, get_thread_priority),
            f("TerminateProcess", 2, exit_process),
            f("GetExitCodeProcess", 2, get_exit_code_process),
            f(
                "SetUnhandledExceptionFilter",
                1,
                set_unhandled_exception_filter,
            ),
            f("UnhandledExceptionFilter", 1, unhandled_exception_filter),
            f("RaiseException", 4, raise_exception),
            // DebugBreak: ponto de parada do depurador. Sem depurador, no
            // Windows sem debugger o processo morre; aqui é no-op para o
            // jogo continuar (o Batman o chama após a checagem do CD).
            f("DebugBreak", 0, unimplemented_stub),
            f("RtlUnwind", 4, rtl_unwind),
        ],
    }
}

// ---- MSVCRT (CRT compartilhada do MSVC) ----
//
// O Batman: Vengeance usa `msvcrt.dll` (CRT compartilhada). O `_initterm`
// precisa chamar de volta os construtores estáticos do guest; `__getmainargs`
// devolve argc/argv; o resto são wrappers simples.

/// Tipo da aplicação CRT (0 = desconhecido, 1 = console, 2 = GUI).
static CRT_APP_TYPE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn crt_set_app_type(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // __set_app_type(int type): guarda o tipo (o CRT usa-o para decidir
    // entre console/GUI em `__getmainargs`/startup).
    let t = ctx.arg32(0)?;
    CRT_APP_TYPE.store(t, std::sync::atomic::Ordering::Relaxed);
    Ok(0)
}

fn crt_pf_mode(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // __p__fmode(): ponteiro para um int em memória do guest (FILE mode).
    let addr = ctx.guest_alloc(4, 4);
    ctx.memory_write_u32(addr, 0)?;
    Ok(addr)
}

fn crt_pf_commode(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let addr = ctx.guest_alloc(4, 4);
    ctx.memory_write_u32(addr, 0)?;
    Ok(addr)
}

fn crt_adjust_fdiv(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // _adjust_fdiv: workaround do bug FDIV do Pentium — em qualquer CPU
    // sem o bug (e no x87 emulado, que é f64) não há nada a ajustar.
    // Devolver 0 (void) é o comportamento correto.
    Ok(0)
}

/// Handler de erro matemático instalado pelo usuário (`__setusermatherr`).
static CRT_USER_MATHERR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn crt_setusermatherr(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // void (*__setusermatherr(_matherr handler))(): instala o handler e
    // devolve o ANTERIOR (0 = o handler padrão do CRT).
    let h = ctx.arg32(0)?;
    Ok(CRT_USER_MATHERR.swap(h, std::sync::atomic::Ordering::Relaxed))
}

/// Control word x87 guardada (o interpretador usa f64 — os bits de
/// precisão/arredondamento não mudam o comportamento FP, mas a palavra é
/// observável via `_controlfp(0, 0)` / `_statusfp`).
static CRT_CONTROLFP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x0008_001F);

fn crt_controlfp(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // unsigned _controlfp(unsigned new, unsigned mask): aplica os bits de
    // `mask` de `new` na control word e devolve a ANTERIOR.
    let new = ctx.arg32(0)?;
    let mask = ctx.arg32(1)?;
    let old = CRT_CONTROLFP.load(std::sync::atomic::Ordering::Relaxed);
    let updated = (old & !mask) | (new & mask);
    CRT_CONTROLFP.store(updated, std::sync::atomic::Ordering::Relaxed);
    Ok(old)
}

fn crt_acmdln(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // _acmdln: ponteiro para o endereço da linha de comando.
    let p = ctx.command_line_ptr();
    Ok(p)
}

/// Funções registradas por `__dllonexit` (destrutores de estáticos C++).
/// O emulador nunca descarrega DLLs, então a lista nunca é executada —
/// mas o registro é real (antes `func` era só devolvido).
static DLL_EXIT_FUNCS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

fn crt_dllonexit(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // __dllonexit(func, pbegin, pend): registra `func` para rodar no
    // descarregamento da DLL (destrutor de estático C++). Sem isso, os
    // construtores estáticos do enginecore falhavam (UnimplementedImport)
    // e o DllMain morria antes de resolver as funções osr*.
    let f = ctx.arg32(0)?;
    if f != 0 {
        if let Ok(mut v) = DLL_EXIT_FUNCS.lock() {
            if !v.contains(&f) {
                v.push(f);
            }
        }
    }
    Ok(f)
}

/// Lê um argumento `double` (8 bytes) da pilha do guest (cdecl): dois
/// `u32` little-endian (low em `index`, high em `index+1`).
fn crt_arg_f64(ctx: &dyn HleContext, index: u32) -> EmuResult<f64> {
    let lo = ctx.arg32(index)? as u64;
    let hi = ctx.arg32(index + 1)? as u64;
    Ok(f64::from_bits((hi << 32) | lo))
}

/// Devolve um `double` via x87 ST(0) (convenção MSVC para retorno `double`).
/// O `u32` devolvido (eax) é irrelevante para o chamador.
fn crt_ret_f64(ctx: &mut dyn HleContext, v: f64) -> EmuResult<u32> {
    ctx.fpu_push_f64(v);
    Ok(0)
}

fn crt_floor(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = crt_arg_f64(ctx, 0)?;
    crt_ret_f64(ctx, x.floor())
}

fn crt_ceil(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = crt_arg_f64(ctx, 0)?;
    crt_ret_f64(ctx, x.ceil())
}

fn crt_sqrt(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = crt_arg_f64(ctx, 0)?;
    crt_ret_f64(ctx, x.sqrt())
}

fn crt_fabs(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = crt_arg_f64(ctx, 0)?;
    crt_ret_f64(ctx, x.abs())
}

fn crt_sin(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = crt_arg_f64(ctx, 0)?;
    crt_ret_f64(ctx, x.sin())
}

fn crt_cos(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = crt_arg_f64(ctx, 0)?;
    crt_ret_f64(ctx, x.cos())
}

fn crt_tan(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = crt_arg_f64(ctx, 0)?;
    crt_ret_f64(ctx, x.tan())
}

fn crt_atan(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = crt_arg_f64(ctx, 0)?;
    crt_ret_f64(ctx, x.atan())
}

fn crt_atan2(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let y = crt_arg_f64(ctx, 0)?;
    let x = crt_arg_f64(ctx, 2)?;
    crt_ret_f64(ctx, y.atan2(x))
}

fn crt_pow(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = crt_arg_f64(ctx, 0)?;
    let y = crt_arg_f64(ctx, 2)?;
    crt_ret_f64(ctx, x.powf(y))
}

fn crt_exp(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = crt_arg_f64(ctx, 0)?;
    crt_ret_f64(ctx, x.exp())
}

fn crt_log(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = crt_arg_f64(ctx, 0)?;
    crt_ret_f64(ctx, x.ln())
}

fn crt_log10(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = crt_arg_f64(ctx, 0)?;
    crt_ret_f64(ctx, x.log10())
}

fn crt_fmod(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = crt_arg_f64(ctx, 0)?;
    let y = crt_arg_f64(ctx, 2)?;
    crt_ret_f64(ctx, x % y)
}

/// `_isnan(double)`: 1 se o argumento é NaN, 0 caso contrário.
/// Retorno `int` em eax (não via ST(0)).
fn crt_isnan(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = crt_arg_f64(ctx, 0)?;
    Ok(u32::from(x.is_nan()))
}

/// `_finite(double)`: 1 se o argumento é finito (nem NaN nem ±inf).
fn crt_finite(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = crt_arg_f64(ctx, 0)?;
    Ok(u32::from(x.is_finite()))
}

/// `_isinf(double)`: 1 se o argumento é ±inf, 0 caso contrário.
fn crt_isinf(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = crt_arg_f64(ctx, 0)?;
    Ok(u32::from(x.is_infinite()))
}

/// `_ftol`: converte o `double` em ST(0) para `long` (truncamento),
/// devolve em EAX e desempilha ST(0). Helper do compilador MSVC para
/// `(long)double`.
fn crt_ftol(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = ctx.fpu_pop_f64();
    // Trunca para zero; fora do alcance de i32, satura (o CRT real é UB).
    let v = if x.is_nan() {
        0i32
    } else if x >= 2147483647.0 {
        i32::MAX
    } else if x <= -2147483648.0 {
        i32::MIN
    } else {
        x as i32
    };
    Ok(v as u32)
}

/// Família `_CI*`: helpers do compilador MSVC para as funções
/// transcendentais de `double`. Diferente das versões `sin`/`cos` (que
/// recebem o argumento na pilha, cdecl), as `_CI*` recebem o argumento
/// na pilha x87 (ST(0)) e devolvem o resultado em ST(0) — 0 argumentos
/// na pilha. As de 2 argumentos (`_CIatan2`, `_CIpow`, `_CIfmod`)
/// recebem ST(0)=2º arg, ST(1)=1º arg (o compilador faz `fld a; fld b`).
macro_rules! crt_ci_1 {
    ($name:ident, $op:expr) => {
        fn $name(ctx: &mut dyn HleContext) -> EmuResult<u32> {
            let x = ctx.fpu_pop_f64();
            ctx.fpu_push_f64($op(x));
            Ok(0)
        }
    };
}
crt_ci_1!(crt_ci_acos, f64::acos);
crt_ci_1!(crt_ci_asin, f64::asin);
crt_ci_1!(crt_ci_atan, f64::atan);
crt_ci_1!(crt_ci_cos, f64::cos);
crt_ci_1!(crt_ci_sin, f64::sin);
crt_ci_1!(crt_ci_tan, f64::tan);
crt_ci_1!(crt_ci_cosh, f64::cosh);
crt_ci_1!(crt_ci_sinh, f64::sinh);
crt_ci_1!(crt_ci_tanh, f64::tanh);
crt_ci_1!(crt_ci_exp, f64::exp);
crt_ci_1!(crt_ci_log, f64::ln);
crt_ci_1!(crt_ci_log10, f64::log10);
crt_ci_1!(crt_ci_sqrt, f64::sqrt);
crt_ci_1!(crt_ci_fabs, f64::abs);

fn crt_ci_atan2(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let x = ctx.fpu_pop_f64();
    let y = ctx.fpu_pop_f64();
    ctx.fpu_push_f64(y.atan2(x));
    Ok(0)
}

fn crt_ci_pow(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let y = ctx.fpu_pop_f64();
    let x = ctx.fpu_pop_f64();
    ctx.fpu_push_f64(x.powf(y));
    Ok(0)
}

fn crt_ci_fmod(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let y = ctx.fpu_pop_f64();
    let x = ctx.fpu_pop_f64();
    ctx.fpu_push_f64(x % y);
    Ok(0)
}

fn crt_initterm(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // _initterm(void (**pfbegin)(void), void (**pfend)(void)):
    // chama cada ponteiro não-nulo no intervalo.
    let mut begin = ctx.arg32(0)?;
    let end = ctx.arg32(1)?;
    while begin < end && begin != 0 {
        let f = ctx.memory_read_u32(begin)?;
        if f != 0 {
            let _ = ctx.call_guest(f, &[]);
        }
        begin = begin.wrapping_add(4);
    }
    Ok(0)
}

fn crt_getmainargs(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // __getmainargs(int *argc, char ***argv, char ***envp, int expand, _startupinfo*)
    let argc_ptr = ctx.arg32(0)?;
    let argv_ptr = ctx.arg32(1)?;
    let envp_ptr = ctx.arg32(2)?;
    // Uma única string de argumento (o nome do módulo).
    let name = ctx.module_path();
    let s = ctx.guest_write_str(&name);
    let argv_arr = ctx.guest_alloc(8, 4);
    ctx.memory_write_u32(argv_arr, s)?;
    ctx.memory_write_u32(argv_arr.wrapping_add(4), 0)?;
    let env_arr = ctx.guest_alloc(4, 4);
    ctx.memory_write_u32(env_arr, 0)?;
    if argc_ptr != 0 {
        ctx.memory_write_u32(argc_ptr, 1)?;
    }
    if argv_ptr != 0 {
        ctx.memory_write_u32(argv_ptr, argv_arr)?;
    }
    if envp_ptr != 0 {
        ctx.memory_write_u32(envp_ptr, env_arr)?;
    }
    Ok(0)
}

fn crt_exit(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let code = ctx.arg32(0)?;
    let ret = ctx.memory_read_u32(ctx.regs().esp).unwrap_or(0);
    diag_log(format!(
        "guest_exit via=crt-exit code={code} caller_ret={ret:#010x} eip={:#010x}",
        ctx.regs().eip
    ));
    ctx.request_exit(code);
    Ok(0)
}

fn crt_abort(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ret = ctx.memory_read_u32(ctx.regs().esp).unwrap_or(0);
    diag_log(format!(
        "guest_exit via=crt-abort code=3 caller_ret={ret:#010x} eip={:#010x}",
        ctx.regs().eip
    ));
    ctx.request_exit(3);
    Ok(0)
}

/// Disposições do SEH (`EXCEPTION_DISPOSITION`).
const EXCEPTION_CONTINUE_EXECUTION: u32 = 0;
const EXCEPTION_CONTINUE_SEARCH: u32 = 1;

/// Nível "fim" da scope table MSVC (`TRYLEVEL_END`).
const SEH_TRYLEVEL_END: i32 = -1;

fn crt_xcpt_filter(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // int _XcptFilter(unsigned long xcptnum, PEXCEPTION_POINTERS pxcptinfo).
    // Filtro do CRT (MSVC, espelhado no Wine): devolve
    // EXCEPTION_EXECUTE_HANDLER (1) para os códigos de exceção de hardware
    // que o CRT sabe tratar, e EXCEPTION_CONTINUE_SEARCH (0) para os
    // demais (ex.: a exceção C++ 0xE06D7363 e códigos de RaiseException do
    // usuário). O pxcptinfo não afeta a decisão.
    let code = ctx.arg32(0)?;
    Ok(match code {
        0x8000_0001 // EXCEPTION_GUARD_PAGE
        | 0x8000_0002 // EXCEPTION_DATATYPE_MISALIGNMENT
        | 0x8000_0003 // EXCEPTION_BREAKPOINT
        | 0x8000_0004 // EXCEPTION_SINGLE_STEP
        | 0xC000_0005 // EXCEPTION_ACCESS_VIOLATION
        | 0xC000_0008 // EXCEPTION_INVALID_HANDLE
        | 0xC000_001D // EXCEPTION_ILLEGAL_INSTRUCTION
        | 0xC000_0025 // EXCEPTION_NONCONTINUABLE_EXCEPTION
        | 0xC000_0026 // EXCEPTION_INVALID_DISPOSITION
        | 0xC000_008C // EXCEPTION_ARRAY_BOUNDS_EXCEEDED
        | 0xC000_008D // EXCEPTION_FLT_DENORMAL_OPERAND
        | 0xC000_008E // EXCEPTION_FLT_DIVIDE_BY_ZERO
        | 0xC000_008F // EXCEPTION_FLT_INEXACT_RESULT
        | 0xC000_0090 // EXCEPTION_FLT_INVALID_OPERATION
        | 0xC000_0091 // EXCEPTION_FLT_OVERFLOW
        | 0xC000_0092 // EXCEPTION_FLT_STACK_CHECK
        | 0xC000_0093 // EXCEPTION_FLT_UNDERFLOW
        | 0xC000_0094 // EXCEPTION_INT_DIVIDE_BY_ZERO
        | 0xC000_0095 // EXCEPTION_INT_OVERFLOW
        | 0xC000_0096 // EXCEPTION_PRIV_INSTRUCTION
        | 0xC000_00FD // EXCEPTION_STACK_OVERFLOW
        => 1, // EXCEPTION_EXECUTE_HANDLER
        _ => 0, // EXCEPTION_CONTINUE_SEARCH
    })
}

/// Desenrola os níveis SEH de `frame` até `target` (exclusivo), chamando
/// os handlers `__finally` (entradas com Filter == 0) de cada nível.
/// É o `msvcrt_local_unwind2` do ReactOS: lê o trylevel atual do frame,
/// avança para o nível envolvente e chama o handler antes de passar ao
/// próximo. O trylevel é atualizado ANTES da chamada (o handler pode
/// lançar). Limitado a 64 níveis (tabela corrompida não trava).
fn seh_local_unwind(
    ctx: &mut dyn HleContext,
    frame: u32,
    scope_table: u32,
    target: i32,
    frame_ebp: u32,
) -> EmuResult<()> {
    for _ in 0..64 {
        let cur = ctx.memory_read_u32(frame + 12)? as i32;
        if cur == SEH_TRYLEVEL_END || cur == target || cur < 0 {
            break;
        }
        let entry = scope_table + (cur as u32) * 12;
        let enclosing = ctx.memory_read_u32(entry)? as i32;
        let filter = ctx.memory_read_u32(entry + 4)?;
        let handler = ctx.memory_read_u32(entry + 8)?;
        // Avança o trylevel antes de chamar o handler.
        ctx.memory_write_u32(frame + 12, enclosing as u32)?;
        if filter == 0 && handler != 0 {
            // __finally: roda com ebp = ebp do frame (acessa os locais
            // da função). call_guest restaura o ebp depois.
            ctx.regs_mut().ebp = frame_ebp;
            let _ = ctx.call_guest(handler, &[]);
        }
        if enclosing == cur {
            break; // tabela corrompida (sem progresso): para aqui
        }
    }
    Ok(())
}

fn crt_except_handler3(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // int _except_handler3(PEXCEPTION_RECORD rec, PEXCEPTION_REGISTRATION frame,
    //                      PCONTEXT context, PVOID dispatcher).
    // Handler SEH3 do MSVC (ReactOS dll/win32/msvcrt/except_i386.c).
    // O frame é MSVCRT_EXCEPTION_FRAME {Next(+0), Handler(+4),
    // ScopeTable(+8), TryLevel(+12), _ebp(+16)}; cada entrada da scope
    // table tem 12 bytes {EnclosingLevel, Filter, Handler}.
    //
    // No Windows real, ao achar o __except o handler NÃO retorna: ele
    // salta direto para o handler. Aqui o handler é chamado via
    // `call_guest` (que restaura os regs ao voltar), então a transferência
    // é sinalizada pelo CONTEXT: `_except_handler3` escreve o endereço do
    // handler em Context.Eip (+0xB8) e o ebp do frame em Context.Ebp
    // (+0xB4) e devolve ExceptionContinueSearch (1); `dispatch_exception`
    // aplica os dois.
    let rec = ctx.arg32(0)?;
    let frame = ctx.arg32(1)?;
    let context = ctx.arg32(2)?;
    let flags = ctx.memory_read_u32(rec + 4)?;
    let scope_table = ctx.memory_read_u32(frame + 8)?;
    let frame_ebp = ctx.memory_read_u32(frame + 16)?;
    // Fase de unwind (EXCEPTION_UNWINDING): roda os __finally de todos
    // os níveis e continua a busca.
    if flags & 0x2 != 0 {
        seh_local_unwind(ctx, frame, scope_table, SEH_TRYLEVEL_END, frame_ebp)?;
        return Ok(EXCEPTION_CONTINUE_SEARCH);
    }
    // Fase de busca: EXCEPTION_POINTERS {rec, context} para os filtros.
    let except_ptrs = ctx.guest_alloc(8, 4);
    ctx.memory_write_u32(except_ptrs, rec)?;
    ctx.memory_write_u32(except_ptrs + 4, context)?;
    let mut level = ctx.memory_read_u32(frame + 12)? as i32;
    let mut guard = 0;
    while level != SEH_TRYLEVEL_END && level >= 0 && guard < 64 {
        guard += 1;
        let entry = scope_table + (level as u32) * 12;
        let enclosing = ctx.memory_read_u32(entry)? as i32;
        let filter = ctx.memory_read_u32(entry + 4)?;
        let handler = ctx.memory_read_u32(entry + 8)?;
        if filter == 0 {
            // __finally: não participa da busca; tenta o nível envolvente.
            level = enclosing;
            continue;
        }
        // Avalia o filtro: constante (1 = EXECUTE_HANDLER,
        // 0xFFFFFFFF = CONTINUE_EXECUTION) ou função do guest, que devolve
        // a disposição (0 = CONTINUE_SEARCH, 1 = EXECUTE_HANDLER,
        // -1 = CONTINUE_EXECUTION).
        let disposition: i32 = match filter {
            1 => 1,            // EXECUTE_HANDLER (constante)
            0xFFFF_FFFF => -1, // CONTINUE_EXECUTION (constante)
            f => {
                // Filtro do guest: int filter(PEXCEPTION_POINTERS), com
                // ebp = ebp do frame (o filtro acessa os locais da função).
                ctx.regs_mut().ebp = frame_ebp;
                ctx.call_guest(f, &[except_ptrs]).unwrap_or(0) as i32
            }
        };
        match disposition {
            1 => {
                // EXECUTE_HANDLER: desenrola os __finally acima do nível
                // achado, aponta o trylevel para o nível envolvente e
                // transfere o controle para o handler via o CONTEXT.
                seh_local_unwind(ctx, frame, scope_table, level, frame_ebp)?;
                ctx.memory_write_u32(frame + 12, enclosing as u32)?;
                ctx.memory_write_u32(context + 0xB8, handler)?;
                ctx.memory_write_u32(context + 0xB4, frame_ebp)?;
                ctx.guest_free(except_ptrs);
                return Ok(EXCEPTION_CONTINUE_SEARCH);
            }
            -1 => {
                // CONTINUE_EXECUTION: retoma na instrução que falhou.
                ctx.guest_free(except_ptrs);
                return Ok(EXCEPTION_CONTINUE_EXECUTION);
            }
            _ => {
                // CONTINUE_SEARCH: tenta o nível envolvente.
                level = enclosing;
            }
        }
    }
    ctx.guest_free(except_ptrs);
    Ok(EXCEPTION_CONTINUE_SEARCH)
}

// --- wrappers de string/memória ---

fn crt_strlen(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let p = ctx.arg32(0)?;
    Ok(ctx.memory_read_cstr(p, 1 << 20)?.len() as u32)
}

fn crt_strcat(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let dst = ctx.arg32(0)?;
    let src = ctx.arg32(1)?;
    let d = ctx.memory_read_cstr(dst, 1 << 20)?;
    let s = ctx.memory_read_cstr(src, 1 << 20)?;
    let mut out = d.clone();
    out.extend_from_slice(&s);
    out.push(0);
    ctx.memory_write_buf(dst, &out)?;
    Ok(dst)
}

fn crt_memset(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let dst = ctx.arg32(0)?;
    let val = ctx.arg32(1)? as u8;
    let n = ctx.arg32(2)? as usize;
    let buf = vec![val; n];
    ctx.memory_write_buf(dst, &buf)?;
    Ok(dst)
}

fn crt_memmove(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let dst = ctx.arg32(0)?;
    let src = ctx.arg32(1)?;
    let n = ctx.arg32(2)? as usize;
    let mut buf = vec![0u8; n];
    ctx.memory_read_buf(src, &mut buf)?;
    ctx.memory_write_buf(dst, &buf)?;
    Ok(dst)
}

fn crt_sprintf(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // sprintf com expansão real do formato (o Batman formata caminhos e
    // mensagens com %s/%d; copiar o formato literal quebra tudo).
    let dst = ctx.arg32(0)?;
    let fmt = ctx.arg32(1)?;
    if dst == 0 || fmt == 0 {
        return Ok(0);
    }
    let f = ctx.memory_read_cstr(fmt, 4096)?;
    let mut s = crt_format(ctx, &f, FmtSrc::Stack, 2)?;
    s.push(0);
    let n = (s.len() - 1) as u32;
    ctx.memory_write_buf(dst, &s)?;
    Ok(n)
}

fn crt_free(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // free(p): devolve o bloco à free-list (via `crt_free_ptr`, que
    // entende o header de 8 bytes do `malloc`). NULL é no-op.
    let p = ctx.arg32(0)?;
    crt_free_ptr(ctx, p);
    Ok(0)
}

fn crt_new(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // ??2@YAPAXI@Z = operator new(size_t)
    let size = ctx.arg32(0)?;
    Ok(ctx.guest_alloc(size, 8))
}

fn crt_atoi(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let p = ctx.arg32(0)?;
    let s = ctx.memory_read_cstr(p, 64)?;
    let text = String::from_utf8_lossy(&s);
    let n: i32 = text.trim().parse().unwrap_or(0);
    Ok(n as u32)
}

// --- stdio (FILE*) ---
//
// O Batman abre `oserror.log` ("wt") no BASE_InitModule e usa a família
// stdio para log/config. O FILE* é um `_iobuf` do MSVC (32 bytes) alocado
// no heap do guest; o handle do VFS fica em `_file` (+16) e as outras
// funções stdio o recuperam de lá — sem estado no host, o FILE* é opaco e
// autocontido. `_flag` (+12): _IOREAD=0x1, _IOWRT=0x2, _IOEOF=0x10,
// _IOERR=0x20. O arquivo `oserror.log` é criado na raiz do jogo (é a saída
// do próprio jogo, como no Windows real — não é um arquivo extraído).

const CRT_IOREAD: u32 = 0x0001;
const CRT_IOWRT: u32 = 0x0002;
const CRT_IOEOF: u32 = 0x0010;
const CRT_IOERR: u32 = 0x0020;
const CRT_FILE_SIZE: u32 = 32;

fn crt_file_handle(ctx: &mut dyn HleContext, fp: u32) -> EmuResult<u32> {
    if fp == 0 {
        return Ok(0);
    }
    ctx.memory_read_u32(fp + 16)
}

fn crt_file_set_flag(ctx: &mut dyn HleContext, fp: u32, set: u32, clear: u32) {
    if fp == 0 {
        return;
    }
    let f = ctx.memory_read_u32(fp + 12).unwrap_or(0);
    let _ = ctx.memory_write_u32(fp + 12, (f & !clear) | set);
}

fn crt_fopen(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let path_ptr = ctx.arg32(0)?;
    let mode_ptr = ctx.arg32(1)?;
    if path_ptr == 0 || mode_ptr == 0 {
        return Ok(0);
    }
    let path = String::from_utf8_lossy(&ctx.memory_read_cstr(path_ptr, 260)?).into_owned();
    let mode = String::from_utf8_lossy(&ctx.memory_read_cstr(mode_ptr, 16)?).into_owned();
    let plus = mode.contains('+');
    let (mut read, mut write) = (false, false);
    let (mut open_create, mut open_truncate, mut append) = (false, false, false);
    match mode.chars().next().unwrap_or('\0') {
        'r' => {
            read = true;
            if plus {
                write = true;
                // "r+": o arquivo precisa existir; file_open(create=true)
                // criaria. Prova a existência e reabre leitura+escrita.
                let probe = ctx.file_open(&path, false, false);
                if probe == 0 {
                    return Ok(0);
                }
                let _ = ctx.file_close(probe);
                open_create = true;
            }
        }
        'w' => {
            write = true;
            open_create = true;
            open_truncate = true;
            if plus {
                read = true;
            }
        }
        'a' => {
            write = true;
            open_create = true;
            append = true;
            if plus {
                read = true;
            }
        }
        _ => return Ok(0),
    }
    let h = ctx.file_open(&path, open_create, open_truncate);
    if h == 0 {
        return Ok(0);
    }
    if append {
        let _ = ctx.file_seek(h, 0, 2);
    }
    let fp = ctx.guest_alloc(CRT_FILE_SIZE, 8);
    if fp == 0 {
        let _ = ctx.file_close(h);
        return Ok(0);
    }
    ctx.memory_write_buf(fp, &[0u8; 32])?;
    let mut flag = 0u32;
    if read {
        flag |= CRT_IOREAD;
    }
    if write {
        flag |= CRT_IOWRT;
    }
    ctx.memory_write_u32(fp + 12, flag)?;
    ctx.memory_write_u32(fp + 16, h)?;
    Ok(fp)
}

fn crt_fclose(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let fp = ctx.arg32(0)?;
    if fp == 0 {
        return Ok(0xFFFF_FFFF); // EOF
    }
    let h = crt_file_handle(ctx, fp)?;
    if h == 0 {
        return Ok(0xFFFF_FFFF);
    }
    let _ = ctx.file_close(h);
    ctx.memory_write_u32(fp + 16, 0)?;
    Ok(0)
}

fn crt_fread(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let dst = ctx.arg32(0)?;
    let size = ctx.arg32(1)? as usize;
    let count = ctx.arg32(2)? as usize;
    let fp = ctx.arg32(3)?;
    if size == 0 || count == 0 || dst == 0 {
        return Ok(0);
    }
    let h = crt_file_handle(ctx, fp)?;
    if h == 0 {
        return Ok(0);
    }
    let total = size.saturating_mul(count);
    match ctx.file_read(h, total) {
        Some(data) => {
            let n = data.len();
            if !data.is_empty() {
                ctx.memory_write_buf(dst, &data)?;
            }
            if n < total {
                crt_file_set_flag(ctx, fp, CRT_IOEOF, 0);
            }
            Ok((n / size) as u32)
        }
        None => {
            crt_file_set_flag(ctx, fp, CRT_IOERR, 0);
            Ok(0)
        }
    }
}

fn crt_fwrite(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let src = ctx.arg32(0)?;
    let size = ctx.arg32(1)? as usize;
    let count = ctx.arg32(2)? as usize;
    let fp = ctx.arg32(3)?;
    if size == 0 || count == 0 || src == 0 {
        return Ok(0);
    }
    let h = crt_file_handle(ctx, fp)?;
    if h == 0 {
        return Ok(0);
    }
    let total = size.saturating_mul(count);
    let mut buf = vec![0u8; total];
    ctx.memory_read_buf(src, &mut buf)?;
    let n = ctx.file_write(h, &buf);
    Ok((n / size) as u32)
}

fn crt_fseek(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let fp = ctx.arg32(0)?;
    let offset = ctx.arg32(1)? as i32 as i64;
    let whence = ctx.arg32(2)?;
    let h = crt_file_handle(ctx, fp)?;
    if h == 0 {
        return Ok(0xFFFF_FFFF);
    }
    match ctx.file_seek(h, offset, whence) {
        Some(_) => {
            crt_file_set_flag(ctx, fp, 0, CRT_IOEOF);
            Ok(0)
        }
        None => Ok(0xFFFF_FFFF),
    }
}

fn crt_ftell(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let fp = ctx.arg32(0)?;
    let h = crt_file_handle(ctx, fp)?;
    if h == 0 {
        return Ok(0xFFFF_FFFF);
    }
    Ok(ctx.file_tell(h).map(|p| p as u32).unwrap_or(0xFFFF_FFFF))
}

fn crt_rewind(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let fp = ctx.arg32(0)?;
    let h = crt_file_handle(ctx, fp)?;
    if h != 0 {
        let _ = ctx.file_seek(h, 0, 0);
        crt_file_set_flag(ctx, fp, 0, CRT_IOEOF | CRT_IOERR);
    }
    Ok(0)
}

fn crt_feof(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let fp = ctx.arg32(0)?;
    if fp == 0 {
        return Ok(1);
    }
    if crt_file_flag(ctx, fp) & CRT_IOEOF != 0 {
        return Ok(1);
    }
    let h = crt_file_handle(ctx, fp)?;
    if h == 0 {
        return Ok(1);
    }
    match (ctx.file_tell(h), ctx.file_size(h)) {
        (Some(t), Some(s)) => Ok(u32::from(t >= s)),
        _ => Ok(0),
    }
}

fn crt_ferror(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let fp = ctx.arg32(0)?;
    if fp == 0 {
        return Ok(1);
    }
    Ok(u32::from(crt_file_flag(ctx, fp) & CRT_IOERR != 0))
}

fn crt_fflush(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let fp = ctx.arg32(0)?;
    if fp == 0 {
        return Ok(0);
    }
    let h = crt_file_handle(ctx, fp)?;
    if h == 0 {
        return Ok(0xFFFF_FFFF);
    }
    Ok(u32::from(!ctx.file_flush(h)) * 0xFFFF_FFFF)
}

fn crt_fgetc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let fp = ctx.arg32(0)?;
    let h = crt_file_handle(ctx, fp)?;
    if h == 0 {
        return Ok(0xFFFF_FFFF);
    }
    match ctx.file_read(h, 1) {
        Some(d) if !d.is_empty() => Ok(d[0] as u32),
        Some(_) => {
            crt_file_set_flag(ctx, fp, CRT_IOEOF, 0);
            Ok(0xFFFF_FFFF)
        }
        None => {
            crt_file_set_flag(ctx, fp, CRT_IOERR, 0);
            Ok(0xFFFF_FFFF)
        }
    }
}

fn crt_fputc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let c = ctx.arg32(0)? as u8;
    let fp = ctx.arg32(1)?;
    let h = crt_file_handle(ctx, fp)?;
    if h == 0 {
        return Ok(0xFFFF_FFFF);
    }
    if ctx.file_write(h, &[c]) == 1 {
        Ok(c as u32)
    } else {
        Ok(0xFFFF_FFFF)
    }
}

fn crt_fgets(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let dst = ctx.arg32(0)?;
    let n = ctx.arg32(1)? as usize;
    let fp = ctx.arg32(2)?;
    if dst == 0 || n == 0 {
        return Ok(0);
    }
    let h = crt_file_handle(ctx, fp)?;
    if h == 0 {
        return Ok(0);
    }
    let mut buf = Vec::new();
    while buf.len() + 1 < n {
        match ctx.file_read(h, 1) {
            Some(d) if !d.is_empty() => {
                let b = d[0];
                buf.push(b);
                if b == b'\n' {
                    break;
                }
            }
            _ => break,
        }
    }
    if buf.is_empty() {
        crt_file_set_flag(ctx, fp, CRT_IOEOF, 0);
        return Ok(0);
    }
    buf.push(0);
    ctx.memory_write_buf(dst, &buf)?;
    Ok(dst)
}

fn crt_fputs(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let s = ctx.arg32(0)?;
    let fp = ctx.arg32(1)?;
    if s == 0 {
        return Ok(0xFFFF_FFFF);
    }
    let h = crt_file_handle(ctx, fp)?;
    if h == 0 {
        return Ok(0xFFFF_FFFF);
    }
    let text = ctx.memory_read_cstr(s, 1 << 20)?;
    if ctx.file_write(h, &text) == text.len() {
        Ok(0)
    } else {
        Ok(0xFFFF_FFFF)
    }
}

fn crt_fileno(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let fp = ctx.arg32(0)?;
    crt_file_handle(ctx, fp)
}

/// Fonte dos varargs de um printf: na pilha do chamador (`arg32`) ou
/// num `va_list` (ponteiro para os slots na pilha do chamador original).
enum FmtSrc {
    Stack,
    VaList(u32),
}

/// Expande um formato printf. `first_arg` é o índice do primeiro vararg
/// (arg32) quando `src` é `Stack`. `%f` lê o double como 2 slots
/// (little-endian).
fn crt_format(
    ctx: &mut dyn HleContext,
    fmt: &[u8],
    src: FmtSrc,
    first_arg: u32,
) -> EmuResult<Vec<u8>> {
    // Lê o próximo slot de 32 bits (arg da pilha ou slot do va_list).
    let mut ai = first_arg;
    macro_rules! next_arg {
        () => {{
            let v = match src {
                FmtSrc::Stack => {
                    let v = ctx.arg32(ai)?;
                    ai += 1;
                    v
                }
                FmtSrc::VaList(p) => {
                    let v = ctx.memory_read_u32(p.wrapping_add(ai * 4))?;
                    ai += 1;
                    v
                }
            };
            v
        }};
    }
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < fmt.len() {
        let c = fmt[i];
        if c != b'%' {
            out.push(c);
            i += 1;
            continue;
        }
        i += 1;
        if i >= fmt.len() {
            break;
        }
        if fmt[i] == b'%' {
            out.push(b'%');
            i += 1;
            continue;
        }
        let mut flag_minus = false;
        let mut flag_plus = false;
        let mut flag_space = false;
        let mut flag_zero = false;
        let mut flag_hash = false;
        while i < fmt.len() {
            match fmt[i] {
                b'-' => flag_minus = true,
                b'+' => flag_plus = true,
                b' ' => flag_space = true,
                b'0' => flag_zero = true,
                b'#' => flag_hash = true,
                _ => break,
            }
            i += 1;
        }
        let mut width: Option<usize> = None;
        if i < fmt.len() && fmt[i] == b'*' {
            width = Some(next_arg!() as usize);
            i += 1;
        } else {
            let mut w = 0usize;
            let mut has = false;
            while i < fmt.len() && fmt[i].is_ascii_digit() {
                w = w * 10 + (fmt[i] - b'0') as usize;
                has = true;
                i += 1;
            }
            if has {
                width = Some(w);
            }
        }
        let mut prec: Option<usize> = None;
        if i < fmt.len() && fmt[i] == b'.' {
            i += 1;
            if i < fmt.len() && fmt[i] == b'*' {
                prec = Some(next_arg!() as usize);
                i += 1;
            } else {
                let mut p = 0usize;
                let mut has = false;
                while i < fmt.len() && fmt[i].is_ascii_digit() {
                    p = p * 10 + (fmt[i] - b'0') as usize;
                    has = true;
                    i += 1;
                }
                prec = Some(if has { p } else { 0 });
            }
        }
        while i < fmt.len() && matches!(fmt[i], b'h' | b'l' | b'L' | b'j' | b't' | b'z') {
            i += 1;
        }
        if i >= fmt.len() {
            break;
        }
        let spec = fmt[i];
        i += 1;
        let mut piece: Vec<u8> = Vec::new();
        let mut is_number = false;
        match spec {
            b'd' | b'i' => {
                let v = next_arg!() as i32;
                is_number = true;
                let mut s = format!("{v}");
                if v >= 0 {
                    if flag_plus {
                        s = format!("+{s}");
                    } else if flag_space {
                        s = format!(" {s}");
                    }
                }
                piece = s.into_bytes();
            }
            b'u' => {
                let v = next_arg!();
                is_number = true;
                piece = format!("{v}").into_bytes();
            }
            b'x' | b'X' => {
                let v = next_arg!();
                is_number = true;
                let mut s = if spec == b'x' {
                    format!("{v:x}")
                } else {
                    format!("{v:X}")
                };
                if flag_hash && v != 0 {
                    s = if spec == b'x' {
                        format!("0x{s}")
                    } else {
                        format!("0X{s}")
                    };
                }
                piece = s.into_bytes();
            }
            b'o' => {
                let v = next_arg!();
                is_number = true;
                piece = format!("{v:o}").into_bytes();
            }
            b'c' => {
                let v = next_arg!() as u8;
                piece = vec![v];
            }
            b's' => {
                let p = next_arg!();
                let mut s = if p == 0 {
                    b"(null)".to_vec()
                } else {
                    ctx.memory_read_cstr(p, 1 << 20).unwrap_or_default()
                };
                if let Some(pr) = prec {
                    s.truncate(pr);
                }
                piece = s;
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' => {
                let lo = next_arg!() as u64;
                let hi = next_arg!() as u64;

                is_number = true;
                let v = f64::from_bits(lo | (hi << 32));
                let p = prec.unwrap_or(6);
                let s = match spec {
                    b'e' | b'E' => format!("{v:.p$e}"),
                    b'g' | b'G' => format!("{v:.p$}"),
                    _ => format!("{v:.p$}"),
                };
                piece = s.into_bytes();
            }
            b'p' => {
                let v = next_arg!();
                is_number = true;
                piece = format!("{v:08X}").into_bytes();
            }
            b'n' => {
                let p = next_arg!();
                if p != 0 {
                    let _ = ctx.memory_write_u32(p, out.len() as u32);
                }
                continue;
            }
            _ => {
                piece = vec![b'%', spec];
            }
        }
        if let Some(w) = width {
            if piece.len() < w {
                let pad = w - piece.len();
                let padch = if flag_zero && !flag_minus && is_number {
                    b'0'
                } else {
                    b' '
                };
                if flag_minus {
                    piece.extend(std::iter::repeat_n(b' ', pad));
                } else if padch == b'0'
                    && (piece.first() == Some(&b'-')
                        || piece.first() == Some(&b'+')
                        || piece.first() == Some(&b' '))
                {
                    // Zero-padding depois do sinal.
                    let mut padded = vec![piece[0]];
                    padded.extend(std::iter::repeat_n(b'0', pad));
                    padded.extend_from_slice(&piece[1..]);
                    piece = padded;
                } else {
                    let mut padded = vec![padch; pad];
                    padded.extend_from_slice(&piece);
                    piece = padded;
                }
            }
        }
        out.extend_from_slice(&piece);
    }
    Ok(out)
}

fn crt_fprintf(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let fp = ctx.arg32(0)?;
    let fmt_ptr = ctx.arg32(1)?;
    if fp == 0 || fmt_ptr == 0 {
        return Ok(0xFFFF_FFFF);
    }
    let h = crt_file_handle(ctx, fp)?;
    if h == 0 {
        return Ok(0xFFFF_FFFF);
    }
    let fmt = ctx.memory_read_cstr(fmt_ptr, 4096)?;
    let text = crt_format(ctx, &fmt, FmtSrc::Stack, 2)?;
    let n = ctx.file_write(h, &text);
    Ok(n as u32)
}

fn crt_vsnprintf(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // _vsnprintf(buf, count, fmt, va): no MSVC 6 (o do jogo) devolve -1 se
    // não couber; senão o nº de chars (sem o NUL).
    let dst = ctx.arg32(0)?;
    let count = ctx.arg32(1)? as usize;
    let fmt_ptr = ctx.arg32(2)?;
    let va = ctx.arg32(3)?;
    if dst == 0 || fmt_ptr == 0 || count == 0 {
        return Ok(0xFFFF_FFFF);
    }
    let fmt = ctx.memory_read_cstr(fmt_ptr, 4096)?;
    let mut s = crt_format(ctx, &fmt, FmtSrc::VaList(va), 0)?;
    if s.len() >= count {
        // Não cabe: trunca e devolve -1 (MSVC 6).
        s.truncate(count - 1);
        s.push(0);
        ctx.memory_write_buf(dst, &s)?;
        return Ok(0xFFFF_FFFF);
    }
    s.push(0);
    let n = (s.len() - 1) as u32;
    ctx.memory_write_buf(dst, &s)?;
    Ok(n)
}

fn crt_vsprintf(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let dst = ctx.arg32(0)?;
    let fmt_ptr = ctx.arg32(1)?;
    let va = ctx.arg32(2)?;
    if dst == 0 || fmt_ptr == 0 {
        return Ok(0);
    }
    let fmt = ctx.memory_read_cstr(fmt_ptr, 4096)?;
    let mut s = crt_format(ctx, &fmt, FmtSrc::VaList(va), 0)?;
    s.push(0);
    let n = (s.len() - 1) as u32;
    ctx.memory_write_buf(dst, &s)?;
    Ok(n)
}

fn crt_snprintf(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // _snprintf(buf, count, fmt, ...): como _vsnprintf com varargs na pilha.
    let dst = ctx.arg32(0)?;
    let count = ctx.arg32(1)? as usize;
    let fmt_ptr = ctx.arg32(2)?;
    if dst == 0 || fmt_ptr == 0 || count == 0 {
        return Ok(0xFFFF_FFFF);
    }
    let fmt = ctx.memory_read_cstr(fmt_ptr, 4096)?;
    let mut s = crt_format(ctx, &fmt, FmtSrc::Stack, 3)?;
    if s.len() >= count {
        s.truncate(count - 1);
        s.push(0);
        ctx.memory_write_buf(dst, &s)?;
        return Ok(0xFFFF_FFFF);
    }
    s.push(0);
    let n = (s.len() - 1) as u32;
    ctx.memory_write_buf(dst, &s)?;
    Ok(n)
}

fn crt_file_flag(ctx: &mut dyn HleContext, fp: u32) -> u32 {
    if fp == 0 {
        return 0;
    }
    ctx.memory_read_u32(fp + 12).unwrap_or(0)
}

// --- tempo e aleatórios ---

fn crt_time(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let out = ctx.arg32(0)?;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(0);
    if out != 0 {
        let _ = ctx.memory_write_u32(out, secs);
    }
    Ok(secs)
}

fn crt_time64(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let out = ctx.arg32(0)?;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if out != 0 {
        let _ = ctx.memory_write_u32(out, secs as u32);
        let _ = ctx.memory_write_u32(out + 4, (secs >> 32) as u32);
    }
    ctx.regs_mut().edx = (secs >> 32) as u32;
    Ok(secs as u32)
}

fn crt_clock(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // clock(): ms desde o início do processo (CLOCKS_PER_SEC=1000 no MSVC).
    Ok(ctx.tick_count())
}

// rand/srand do MSVC: LCG seed = seed*214013 + 2531011; retorno
// (seed>>16) & 0x7FFF. Semente global (o jogo é single-thread).
static CRT_RAND_SEED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

fn crt_srand(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let seed = ctx.arg32(0)?;
    CRT_RAND_SEED.store(seed, std::sync::atomic::Ordering::Relaxed);
    Ok(0)
}

fn crt_rand(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let s = CRT_RAND_SEED
        .load(std::sync::atomic::Ordering::Relaxed)
        .wrapping_mul(214013)
        .wrapping_add(2531011);
    CRT_RAND_SEED.store(s, std::sync::atomic::Ordering::Relaxed);
    Ok((s >> 16) & 0x7FFF)
}

// --- heap (malloc/free) ---
//
// malloc/calloc/realloc usam o heap do guest (`guest_alloc`, bump). Cada
// bloco tem um header de 8 bytes com o tamanho (para o realloc saber
// quanto copiar); o ponteiro devolvido é base+8 (ainda alinhado a 8).
// `free` é no-op (o bump allocator não reutiliza), como já era.

fn crt_malloc_size(ctx: &mut dyn HleContext, size: u32) -> EmuResult<u32> {
    let total = size.wrapping_add(8);
    let p = ctx.guest_alloc(total, 8);
    if p == 0 {
        return Ok(0);
    }
    ctx.memory_write_u32(p, size)?;
    ctx.memory_write_u32(p + 4, 0)?;
    Ok(p + 8)
}

fn crt_malloc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let size = ctx.arg32(0)?;
    crt_malloc_size(ctx, size)
}

/// Libera um ponteiro do CRT (`malloc`/`calloc`/`new`): o bloco real do
/// `malloc` começa 8 bytes antes (header com o tamanho, ver
/// `crt_malloc_size`). Valida o header (tamanho guardado == tamanho
/// alocado - 8) para não liberar o bloco errado quando o ponteiro não
/// veio do malloc; nesse caso tenta o endereço direto (bloco cru, ex.:
/// `operator new`, que usa `guest_alloc` sem header).
fn crt_free_ptr(ctx: &mut dyn HleContext, p: u32) {
    if p == 0 {
        return;
    }
    if p >= 8 {
        let base = p - 8;
        let stored = ctx.memory_read_u32(base).unwrap_or(u32::MAX);
        if ctx.is_live_alloc(base) && ctx.heap_size(base) == stored.wrapping_add(8) {
            ctx.guest_free(base);
            return;
        }
    }
    ctx.guest_free(p);
}

fn crt_calloc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let num = ctx.arg32(0)?;
    let size = ctx.arg32(1)?;
    let total = num.saturating_mul(size);
    let p = crt_malloc_size(ctx, total)?;
    if p != 0 && total > 0 {
        ctx.memory_write_buf(p, &vec![0u8; total as usize])?;
    }
    Ok(p)
}

fn crt_realloc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    let size = ctx.arg32(1)?;
    if ptr == 0 {
        return crt_malloc_size(ctx, size);
    }
    if size == 0 {
        // realloc(p, 0) == free(p).
        crt_free_ptr(ctx, ptr);
        return Ok(0);
    }
    let old_size = ctx.memory_read_u32(ptr.wrapping_sub(8)).unwrap_or(0) as usize;
    let new_p = crt_malloc_size(ctx, size)?;
    if new_p == 0 {
        return Ok(0);
    }
    // Copia o mínimo entre o tamanho antigo e o novo (com teto defensivo
    // caso o ponteiro não venha do malloc e o header seja lixo).
    let copy = old_size.min(size as usize).min(1 << 26);
    if copy > 0 {
        let mut buf = vec![0u8; copy];
        if ctx.memory_read_buf(ptr, &mut buf).is_ok() {
            let _ = ctx.memory_write_buf(new_p, &buf);
        }
    }
    // O bloco antigo é liberado (antes vazava).
    crt_free_ptr(ctx, ptr);
    Ok(new_p)
}

fn crt_msize(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    if ptr == 0 {
        return Ok(0);
    }
    Ok(ctx.memory_read_u32(ptr.wrapping_sub(8)).unwrap_or(0))
}

// --- ctype e strings ---

fn crt_tolower(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let c = ctx.arg32(0)? as u8;
    Ok(if c.is_ascii_uppercase() {
        (c + 32) as u32
    } else {
        c as u32
    })
}

fn crt_toupper(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let c = ctx.arg32(0)? as u8;
    Ok(if c.is_ascii_lowercase() {
        (c - 32) as u32
    } else {
        c as u32
    })
}

macro_rules! crt_is {
    ($name:ident, $pred:expr) => {
        fn $name(ctx: &mut dyn HleContext) -> EmuResult<u32> {
            let c = ctx.arg32(0)? as u8;
            let p: fn(u8) -> bool = $pred;
            Ok(u32::from(p(c)))
        }
    };
}

crt_is!(crt_isalpha, |c: u8| c.is_ascii_alphabetic());
crt_is!(crt_isdigit, |c: u8| c.is_ascii_digit());
crt_is!(crt_isalnum, |c: u8| c.is_ascii_alphanumeric());
crt_is!(crt_isspace, |c: u8| c.is_ascii_whitespace());
crt_is!(crt_isupper, |c: u8| c.is_ascii_uppercase());
crt_is!(crt_islower, |c: u8| c.is_ascii_lowercase());
crt_is!(crt_isprint, |c: u8| (0x20..=0x7e).contains(&c));
crt_is!(crt_isxdigit, |c: u8| c.is_ascii_hexdigit());
crt_is!(crt_isgraph, |c: u8| (0x21..=0x7e).contains(&c));
crt_is!(crt_ispunct, |c: u8| c.is_ascii_punctuation());
crt_is!(crt_iscntrl, |c: u8| c.is_ascii_control());

fn crt_strcmp(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let a = ctx.arg32(0)?;
    let b = ctx.arg32(1)?;
    let sa = if a == 0 {
        Vec::new()
    } else {
        ctx.memory_read_cstr(a, 1 << 20)?
    };
    let sb = if b == 0 {
        Vec::new()
    } else {
        ctx.memory_read_cstr(b, 1 << 20)?
    };
    Ok(crt_strcmp_bytes(&sa, &sb))
}

fn crt_strcmp_bytes(a: &[u8], b: &[u8]) -> u32 {
    let n = a.len().min(b.len());
    for i in 0..n {
        if a[i] != b[i] {
            return (a[i] as i32 - b[i] as i32) as u32;
        }
    }
    (a.len() as i32 - b.len() as i32) as u32
}

fn crt_strncmp(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let a = ctx.arg32(0)?;
    let b = ctx.arg32(1)?;
    let n = ctx.arg32(2)? as usize;
    let mut sa = if a == 0 {
        Vec::new()
    } else {
        ctx.memory_read_cstr(a, 1 << 20)?
    };
    let mut sb = if b == 0 {
        Vec::new()
    } else {
        ctx.memory_read_cstr(b, 1 << 20)?
    };
    sa.truncate(n);
    sb.truncate(n);
    Ok(crt_strcmp_bytes(&sa, &sb))
}

fn crt_stricmp(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let a = ctx.arg32(0)?;
    let b = ctx.arg32(1)?;
    let mut sa = if a == 0 {
        Vec::new()
    } else {
        ctx.memory_read_cstr(a, 1 << 20)?
    };
    let mut sb = if b == 0 {
        Vec::new()
    } else {
        ctx.memory_read_cstr(b, 1 << 20)?
    };
    sa.make_ascii_lowercase();
    sb.make_ascii_lowercase();
    Ok(crt_strcmp_bytes(&sa, &sb))
}

fn crt_strcpy(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let dst = ctx.arg32(0)?;
    let src = ctx.arg32(1)?;
    if dst == 0 || src == 0 {
        return Ok(dst);
    }
    let mut s = ctx.memory_read_cstr(src, 1 << 20)?;
    s.push(0);
    ctx.memory_write_buf(dst, &s)?;
    Ok(dst)
}

fn crt_strncpy(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let dst = ctx.arg32(0)?;
    let src = ctx.arg32(1)?;
    let n = ctx.arg32(2)? as usize;
    if dst == 0 || src == 0 || n == 0 {
        return Ok(dst);
    }
    let s = ctx.memory_read_cstr(src, 1 << 20)?;
    let mut out = vec![0u8; n];
    let m = s.len().min(n);
    out[..m].copy_from_slice(&s[..m]);
    ctx.memory_write_buf(dst, &out)?;
    Ok(dst)
}

fn crt_wcstombs(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `size_t wcstombs(char *mbstr, const wchar_t *wcstr, size_t count)`:
    // converte a string wide para multibyte no locale "C" (só ASCII é
    // conversível; qualquer unidade > 0x7F é erro). O ctor do
    // CInputDI5Device do Batman (input_vf.dll, 0x6754e790) usa para
    // converter o GUID formatado por StringFromGUID2 para char, logo
    // depois do `StringFromGUID2`. Devolve os bytes escritos SEM o NUL,
    // ou (size_t)-1 em erro; se `count` corta antes do NUL, o resultado
    // não é terminado e devolve `count`; com `mbstr` NULL devolve os
    // bytes necessários (sem o NUL).
    let dst = ctx.arg32(0)?;
    let src = ctx.arg32(1)?;
    let count = ctx.arg32(2)? as usize;
    if src == 0 {
        return Ok(u32::MAX); // (size_t)-1
    }
    let w = ctx.memory_read_wide(src, 1 << 20)?;
    if w.iter().any(|&c| c > 0x7F) {
        return Ok(u32::MAX); // (size_t)-1: não conversível no locale "C"
    }
    if dst == 0 {
        return Ok(w.len() as u32);
    }
    let mut out: Vec<u8> = w.iter().map(|&c| c as u8).collect();
    out.push(0);
    let m = out.len().min(count);
    if m > 0 {
        ctx.memory_write_buf(dst, &out[..m])?;
    }
    let written = if m < out.len() { m } else { out.len() - 1 };
    Ok(written as u32)
}

fn crt_splitpath(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `void _splitpath(const char *path, char *drive, char *dir,
    // char *fname, char *ext)` (MSVC; mesma semântica do Wine em
    // dlls/msvcrt/dir.c): divide o caminho em drive ("C:"), diretório
    // (da raiz até a última barra, inclusive), nome base (sem extensão)
    // e extensão (com o ponto). Cada ponteiro de saída pode ser NULL —
    // só os componentes pedidos são escritos, sempre terminados em NUL.
    // Como o `_splitpath` real, não verifica o tamanho dos buffers (o
    // chamador deve dar _MAX_DRIVE/_MAX_DIR/_MAX_FNAME/_MAX_EXT); o
    // componente é escrito inteiro. O Batman (Base_vf.dll, helpers de
    // varredura de diretório em 0x66e96b7f e 0x66e9837f) chama para
    // separar os arquivos encontrados — no celular o run morreu com
    // `import não implementado: MSVCRT.dll!_splitpath` aos ~619.4M na
    // tela de idioma. Retorno void (eax 0); com `path` NULL o MSVC
    // setaria errno=EINVAL sem escrever nada — o HLE não tem estado de
    // errno do guest (não existe `__p__errno`/`_errno` implementado),
    // então retorna sem tocar as saídas.
    let path = ctx.arg32(0)?;
    let drive = ctx.arg32(1)?;
    let dir = ctx.arg32(2)?;
    let fname = ctx.arg32(3)?;
    let ext = ctx.arg32(4)?;
    if path == 0 {
        return Ok(0);
    }
    let p = ctx.memory_read_cstr(path, 1 << 20)?;
    // Drive: letra + ':' no início.
    let mut rest: &[u8] = &p;
    let mut drive_s: &[u8] = b"";
    if rest.len() >= 2 && rest[0].is_ascii_alphabetic() && rest[1] == b':' {
        drive_s = &rest[..2];
        rest = &rest[2..];
    }
    // Diretório: do início até a última '/' ou '\', inclusive.
    let (dir_s, file): (&[u8], &[u8]) = match rest.iter().rposition(|&c| c == b'/' || c == b'\\') {
        Some(i) => (&rest[..=i], &rest[i + 1..]),
        None => (&rest[..0], rest),
    };
    // Extensão: último '.' do último componente, com o ponto. Um ponto
    // na primeira posição do nome (".txt") dá fname vazio e ext ".txt";
    // ponto em componente de diretório ("a.b/c") não conta.
    let (fname_s, ext_s): (&[u8], &[u8]) = match file.iter().rposition(|&c| c == b'.') {
        Some(i) => (&file[..i], &file[i..]),
        None => (file, &file[..0]),
    };
    for (ptr, comp) in [
        (drive, drive_s),
        (dir, dir_s),
        (fname, fname_s),
        (ext, ext_s),
    ] {
        if ptr != 0 {
            let mut out = comp.to_vec();
            out.push(0);
            ctx.memory_write_buf(ptr, &out)?;
        }
    }
    Ok(0)
}

fn crt_strchr(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let s = ctx.arg32(0)?;
    let c = ctx.arg32(1)? as u8;
    if s == 0 {
        return Ok(0);
    }
    let text = ctx.memory_read_cstr(s, 1 << 20)?;
    for (i, &b) in text.iter().enumerate() {
        if b == c {
            return Ok(s + i as u32);
        }
    }
    if c == 0 {
        return Ok(s + text.len() as u32);
    }
    Ok(0)
}

fn crt_strrchr(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let s = ctx.arg32(0)?;
    let c = ctx.arg32(1)? as u8;
    if s == 0 {
        return Ok(0);
    }
    let text = ctx.memory_read_cstr(s, 1 << 20)?;
    let mut found = 0u32;
    for (i, &b) in text.iter().enumerate() {
        if b == c {
            found = s + i as u32;
        }
    }
    if c == 0 {
        return Ok(s + text.len() as u32);
    }
    Ok(found)
}

fn crt_strstr(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let h = ctx.arg32(0)?;
    let n = ctx.arg32(1)?;
    if h == 0 || n == 0 {
        return Ok(0);
    }
    let hay = ctx.memory_read_cstr(h, 1 << 20)?;
    let nee = ctx.memory_read_cstr(n, 1 << 20)?;
    if nee.is_empty() {
        return Ok(h);
    }
    if hay.len() < nee.len() {
        return Ok(0);
    }
    for i in 0..=(hay.len() - nee.len()) {
        if hay[i..i + nee.len()] == nee[..] {
            return Ok(h + i as u32);
        }
    }
    Ok(0)
}

fn crt_strdup(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let s = ctx.arg32(0)?;
    if s == 0 {
        return Ok(0);
    }
    let mut text = ctx.memory_read_cstr(s, 1 << 20)?;
    text.push(0);
    let p = crt_malloc_size(ctx, text.len() as u32)?;
    if p != 0 {
        ctx.memory_write_buf(p, &text)?;
    }
    Ok(p)
}

fn crt_memchr(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let p = ctx.arg32(0)?;
    let c = ctx.arg32(1)? as u8;
    let n = ctx.arg32(2)? as usize;
    if p == 0 || n == 0 {
        return Ok(0);
    }
    let mut buf = vec![0u8; n];
    ctx.memory_read_buf(p, &mut buf)?;
    for (i, &b) in buf.iter().enumerate() {
        if b == c {
            return Ok(p + i as u32);
        }
    }
    Ok(0)
}

fn crt_memcmp(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let a = ctx.arg32(0)?;
    let b = ctx.arg32(1)?;
    let n = ctx.arg32(2)? as usize;
    if n == 0 {
        return Ok(0);
    }
    let mut ba = vec![0u8; n];
    let mut bb = vec![0u8; n];
    ctx.memory_read_buf(a, &mut ba)?;
    ctx.memory_read_buf(b, &mut bb)?;
    for i in 0..n {
        if ba[i] != bb[i] {
            return Ok((ba[i] as i32 - bb[i] as i32) as u32);
        }
    }
    Ok(0)
}

// strtok: estado global (próximo ponteiro), como o CRT single-thread.
static CRT_STRTOK_NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn crt_strtok(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let s = ctx.arg32(0)?;
    let delim_ptr = ctx.arg32(1)?;
    let delims = if delim_ptr == 0 {
        Vec::new()
    } else {
        ctx.memory_read_cstr(delim_ptr, 256)?
    };
    let mut cur = if s != 0 {
        s
    } else {
        CRT_STRTOK_NEXT.load(std::sync::atomic::Ordering::Relaxed)
    };
    if cur == 0 {
        return Ok(0);
    }
    // Pula delimitadores.
    loop {
        let b = ctx.memory_read_u8(cur).unwrap_or(0);
        if b == 0 {
            CRT_STRTOK_NEXT.store(0, std::sync::atomic::Ordering::Relaxed);
            return Ok(0);
        }
        if !delims.contains(&b) {
            break;
        }
        cur += 1;
    }
    let start = cur;
    loop {
        let b = ctx.memory_read_u8(cur).unwrap_or(0);
        if b == 0 {
            CRT_STRTOK_NEXT.store(0, std::sync::atomic::Ordering::Relaxed);
            return Ok(start);
        }
        if delims.contains(&b) {
            ctx.memory_write_buf(cur, &[0])?;
            CRT_STRTOK_NEXT.store(cur + 1, std::sync::atomic::Ordering::Relaxed);
            return Ok(start);
        }
        cur += 1;
    }
}

fn crt_atol(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let p = ctx.arg32(0)?;
    if p == 0 {
        return Ok(0);
    }
    let s = ctx.memory_read_cstr(p, 64)?;
    let text = String::from_utf8_lossy(&s);
    let n: i32 = text.trim().parse().unwrap_or(0);
    Ok(n as u32)
}

/// Escaneia um `double` no estilo C (`atof`/`strtod`): ignora espaço
/// inicial, aceita sinal, dígitos com ponto, expoente `e`, e `inf`/`nan`.
/// Devolve (valor, nº de bytes consumidos). O C para no primeiro char
/// inválido; o `parse` do Rust rejeitaria o resto, daí o scan manual.
fn parse_c_double(s: &str) -> (f64, usize) {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && (b[i] as char).is_whitespace() {
        i += 1;
    }
    let start = i;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let rest = &s[i..];
    let lower = rest.to_ascii_lowercase();
    if lower.starts_with("inf") {
        let v = if s[start..].starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
        let n = if lower.starts_with("infinity") { 8 } else { 3 };
        return (v, i + n);
    }
    if lower.starts_with("nan") {
        return (f64::NAN, i + 3);
    }
    let mut digits = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return (0.0, 0);
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let mut edigits = 0;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
            edigits += 1;
        }
        if edigits > 0 {
            i = j;
        }
    }
    let v: f64 = s[start..i].parse().unwrap_or(0.0);
    (v, i)
}

/// `atof(str)`: converte a string para `double` (retorno em ST(0)).
fn crt_atof(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let p = ctx.arg32(0)?;
    if p == 0 {
        return crt_ret_f64(ctx, 0.0);
    }
    let s = ctx.memory_read_cstr(p, 256)?;
    let text = String::from_utf8_lossy(&s);
    let (v, _) = parse_c_double(&text);
    crt_ret_f64(ctx, v)
}

/// `strtod(str, endptr)`: como `atof`, mas escreve em `*endptr` o
/// endereço logo após o número (ou o endereço original se não houver).
fn crt_strtod(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let p = ctx.arg32(0)?;
    let endptr = ctx.arg32(1)?;
    if p == 0 {
        return crt_ret_f64(ctx, 0.0);
    }
    let s = ctx.memory_read_cstr(p, 256)?;
    let text = String::from_utf8_lossy(&s);
    let (v, n) = parse_c_double(&text);
    if endptr != 0 {
        ctx.memory_write_u32(endptr, p + n as u32)?;
    }
    crt_ret_f64(ctx, v)
}

fn crt_strlwr(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let p = ctx.arg32(0)?;
    if p == 0 {
        return Ok(0);
    }
    let mut s = ctx.memory_read_cstr(p, 1 << 20)?;
    s.make_ascii_lowercase();
    s.push(0);
    ctx.memory_write_buf(p, &s)?;
    Ok(p)
}

fn crt_strupr(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let p = ctx.arg32(0)?;
    if p == 0 {
        return Ok(0);
    }
    let mut s = ctx.memory_read_cstr(p, 1 << 20)?;
    s.make_ascii_uppercase();
    s.push(0);
    ctx.memory_write_buf(p, &s)?;
    Ok(p)
}

// Variáveis de ambiente do CRT (compartilhadas com
// Get/SetEnvironmentVariableA do kernel32).
static CRT_ENV: std::sync::Mutex<Option<std::collections::HashMap<String, String>>> =
    std::sync::Mutex::new(None);

fn crt_env_ensure_defaults() {
    // Todo processo Windows nasce com estas variáveis; sem elas o CRT e
    // os jogos que leem `TEMP`/`SystemRoot`/`Path` não acham nada.
    if let Ok(mut g) = CRT_ENV.lock() {
        if g.is_none() {
            let mut m = std::collections::HashMap::new();
            m.insert("SystemRoot".to_string(), "C:\\WINDOWS".to_string());
            m.insert("windir".to_string(), "C:\\WINDOWS".to_string());
            m.insert("SystemDrive".to_string(), "C:".to_string());
            m.insert("TEMP".to_string(), "C:\\WINDOWS\\TEMP".to_string());
            m.insert("TMP".to_string(), "C:\\WINDOWS\\TEMP".to_string());
            m.insert(
                "Path".to_string(),
                "C:\\WINDOWS\\SYSTEM32;C:\\WINDOWS".to_string(),
            );
            m.insert(
                "COMSPEC".to_string(),
                "C:\\WINDOWS\\SYSTEM32\\CMD.EXE".to_string(),
            );
            m.insert("PATHEXT".to_string(), ".COM;.EXE;.BAT;.CMD".to_string());
            *g = Some(m);
        }
    }
}

fn crt_env_get(name: &str) -> Option<String> {
    crt_env_ensure_defaults();
    let g = CRT_ENV.lock().ok()?;
    g.as_ref()?.get(name).cloned()
}

fn crt_env_set(name: &str, value: Option<&str>) {
    crt_env_ensure_defaults();
    if let Ok(mut g) = CRT_ENV.lock() {
        let m = g.get_or_insert_with(std::collections::HashMap::new);
        match value {
            Some(v) => {
                m.insert(name.to_string(), v.to_string());
            }
            None => {
                m.remove(name);
            }
        }
    }
}

/// Todas as variáveis, ordenadas por nome (ordem determinística — o
/// Windows devolve-as em ordem arbitrária).
fn crt_env_all() -> Vec<(String, String)> {
    crt_env_ensure_defaults();
    let g = CRT_ENV.lock().unwrap_or_else(|e| e.into_inner());
    match g.as_ref() {
        Some(m) => {
            let mut v: Vec<(String, String)> =
                m.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            v.sort();
            v
        }
        None => Vec::new(),
    }
}

fn crt_putenv(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // _putenv("NOME=VALOR") / _putenv("NOME=") apaga. Devolve 0 ou -1.
    let p = ctx.arg32(0)?;
    if p == 0 {
        return Ok(0xFFFF_FFFF);
    }
    let s = String::from_utf8_lossy(&ctx.memory_read_cstr(p, 1024)?).into_owned();
    match s.find('=') {
        Some(eq) => {
            let name = &s[..eq];
            let value = &s[eq + 1..];
            if value.is_empty() {
                crt_env_set(name, None);
            } else {
                crt_env_set(name, Some(value));
            }
            Ok(0)
        }
        None => Ok(0xFFFF_FFFF),
    }
}

static CRT_ENV_BUF: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn crt_getenv(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // _getenv(nome): ponteiro para o valor (buffer estático do CRT) ou NULL.
    let p = ctx.arg32(0)?;
    if p == 0 {
        return Ok(0);
    }
    let name = String::from_utf8_lossy(&ctx.memory_read_cstr(p, 260)?).into_owned();
    match crt_env_get(&name) {
        Some(v) => {
            let mut buf = CRT_ENV_BUF.load(std::sync::atomic::Ordering::Relaxed);
            if buf == 0 {
                buf = ctx.guest_alloc(4096, 4);
                CRT_ENV_BUF.store(buf, std::sync::atomic::Ordering::Relaxed);
            }
            if buf == 0 {
                return Ok(0);
            }
            let mut b = v.into_bytes();
            b.push(0);
            ctx.memory_write_buf(buf, &b)?;
            Ok(buf)
        }
        None => Ok(0),
    }
}

fn crt_getpid(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // _getpid: mesmo PID de GetCurrentProcessId.
    Ok(0x1234)
}

// _chkesp/_chkstk/__security_check_cookie: verificações de pilha/buffer do
// MSVC. No emulador a pilha já é uma região mapeada e o ESP é gerenciado
// pelo interpretador — não há nada para sondar ou verificar.
fn crt_noop(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

// --- scanf ---
//
// sscanf/fscanf: analisa a entrada conforme o formato e grava nos
// ponteiros dos varargs. Suporta %d %i %u %x %o %f %lf %s %c %[...] %n %%,
// largura, supressão (%*) e espaços. Devolve o nº de itens atribuídos
// (EOF=-1 se a entrada acabar antes de qualquer conversão).

struct Scanf<'a> {
    input: &'a [u8],
    pos: usize,
}

impl<'a> Scanf<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.input.len() && self.input[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn parse_int(&mut self, base: u32) -> Option<i64> {
        let start = self.pos;
        let mut neg = false;
        if self.pos < self.input.len()
            && (self.input[self.pos] == b'-' || self.input[self.pos] == b'+')
        {
            neg = self.input[self.pos] == b'-';
            self.pos += 1;
        }
        let mut b = base;
        if b == 0 {
            // %i: detecta a base.
            if self.pos + 1 < self.input.len()
                && self.input[self.pos] == b'0'
                && (self.input[self.pos + 1] == b'x' || self.input[self.pos + 1] == b'X')
            {
                b = 16;
                self.pos += 2;
            } else if self.pos < self.input.len() && self.input[self.pos] == b'0' {
                b = 8;
            } else {
                b = 10;
            }
        } else if b == 16
            && self.pos + 1 < self.input.len()
            && self.input[self.pos] == b'0'
            && (self.input[self.pos + 1] == b'x' || self.input[self.pos + 1] == b'X')
        {
            self.pos += 2;
        }
        let digits = self.pos;
        while self.pos < self.input.len() {
            let c = self.input[self.pos];
            let d = match c {
                b'0'..=b'9' => (c - b'0') as u32,
                b'a'..=b'f' => (c - b'a' + 10) as u32,
                b'A'..=b'F' => (c - b'A' + 10) as u32,
                _ => break,
            };
            if d >= b {
                break;
            }
            self.pos += 1;
        }
        if self.pos == digits {
            self.pos = start;
            return None;
        }
        let text = std::str::from_utf8(&self.input[digits..self.pos]).ok()?;
        let v = i64::from_str_radix(text, b).ok()?;
        Some(if neg { -v } else { v })
    }

    fn parse_float(&mut self) -> Option<f64> {
        let start = self.pos;
        if self.pos < self.input.len()
            && (self.input[self.pos] == b'-' || self.input[self.pos] == b'+')
        {
            self.pos += 1;
        }
        let mut seen = false;
        while self.pos < self.input.len()
            && (self.input[self.pos].is_ascii_digit() || self.input[self.pos] == b'.')
        {
            seen = true;
            self.pos += 1;
        }
        if self.pos < self.input.len()
            && (self.input[self.pos] == b'e' || self.input[self.pos] == b'E')
        {
            let mut j = self.pos + 1;
            if j < self.input.len() && (self.input[j] == b'-' || self.input[j] == b'+') {
                j += 1;
            }
            if j < self.input.len() && self.input[j].is_ascii_digit() {
                self.pos = j;
                while self.pos < self.input.len() && self.input[self.pos].is_ascii_digit() {
                    self.pos += 1;
                }
                seen = true;
            }
        }
        if !seen {
            self.pos = start;
            return None;
        }
        std::str::from_utf8(&self.input[start..self.pos])
            .ok()?
            .parse::<f64>()
            .ok()
    }
}

fn crt_scanf_parse(
    ctx: &mut dyn HleContext,
    input: &[u8],
    fmt: &[u8],
    first_out: u32,
) -> EmuResult<(u32, usize)> {
    let mut sc = Scanf { input, pos: 0 };
    let mut fi = 0usize;
    let mut ai = first_out;
    let mut assigned: u32 = 0;
    let mut eof = false;
    while fi < fmt.len() {
        let c = fmt[fi];
        if c.is_ascii_whitespace() {
            sc.skip_ws();
            fi += 1;
            continue;
        }
        if c != b'%' {
            if sc.pos >= input.len() {
                eof = true;
                break;
            }
            if input[sc.pos] != c {
                break;
            }
            sc.pos += 1;
            fi += 1;
            continue;
        }
        fi += 1;
        if fi >= fmt.len() {
            break;
        }
        if fmt[fi] == b'%' {
            if sc.pos >= input.len() || input[sc.pos] != b'%' {
                break;
            }
            sc.pos += 1;
            fi += 1;
            continue;
        }
        let mut suppress = false;
        if fmt[fi] == b'*' {
            suppress = true;
            fi += 1;
        }
        let mut width: Option<usize> = None;
        {
            let mut w = 0usize;
            let mut has = false;
            while fi < fmt.len() && fmt[fi].is_ascii_digit() {
                w = w * 10 + (fmt[fi] - b'0') as usize;
                has = true;
                fi += 1;
            }
            if has {
                width = Some(w);
            }
        }
        let mut is_long = false;
        let mut is_short = false;
        if fi < fmt.len() && (fmt[fi] == b'l' || fmt[fi] == b'h') {
            is_long = fmt[fi] == b'l';
            is_short = fmt[fi] == b'h';
            fi += 1;
            if fi < fmt.len() && fmt[fi] == b'l' {
                fi += 1;
            }
        }
        if fi >= fmt.len() {
            break;
        }
        let spec = fmt[fi];
        fi += 1;
        let out_ptr = if suppress {
            0
        } else {
            let p = ctx.arg32(ai)?;
            ai += 1;
            p
        };
        let limit = |sc: &Scanf| -> usize {
            match width {
                Some(w) => (sc.pos + w).min(input.len()),
                None => input.len(),
            }
        };
        match spec {
            b'd' | b'i' | b'u' | b'x' | b'X' | b'o' => {
                sc.skip_ws();
                let base = match spec {
                    b'd' | b'u' => 10,
                    b'x' | b'X' => 16,
                    b'o' => 8,
                    _ => 0,
                };
                let end = limit(&sc);
                let mut sub = Scanf {
                    input: &input[..end],
                    pos: sc.pos,
                };
                match sub.parse_int(base) {
                    Some(v) => {
                        sc.pos = sub.pos;
                        if !suppress && out_ptr != 0 {
                            if is_short {
                                ctx.memory_write_buf(out_ptr, &(v as i16).to_le_bytes())?;
                            } else if is_long {
                                ctx.memory_write_buf(out_ptr, &(v as i32).to_le_bytes())?;
                            } else {
                                ctx.memory_write_buf(out_ptr, &(v as u32).to_le_bytes())?;
                            }
                            assigned += 1;
                        }
                    }
                    None => break,
                }
            }
            b'f' | b'e' | b'E' | b'g' | b'G' => {
                sc.skip_ws();
                let end = limit(&sc);
                let mut sub = Scanf {
                    input: &input[..end],
                    pos: sc.pos,
                };
                match sub.parse_float() {
                    Some(v) => {
                        sc.pos = sub.pos;
                        if !suppress && out_ptr != 0 {
                            if is_long {
                                ctx.memory_write_buf(out_ptr, &v.to_le_bytes())?;
                            } else {
                                ctx.memory_write_buf(out_ptr, &(v as f32).to_le_bytes())?;
                            }
                            assigned += 1;
                        }
                    }
                    None => break,
                }
            }
            b's' => {
                sc.skip_ws();
                let end = limit(&sc);
                let start = sc.pos;
                while sc.pos < end && !input[sc.pos].is_ascii_whitespace() {
                    sc.pos += 1;
                }
                if sc.pos == start {
                    break;
                }
                if !suppress && out_ptr != 0 {
                    ctx.memory_write_buf(out_ptr, &input[start..sc.pos])?;
                    ctx.memory_write_buf(out_ptr + (sc.pos - start) as u32, &[0])?;
                    assigned += 1;
                }
            }
            b'c' => {
                let n = width.unwrap_or(1);
                let end = (sc.pos + n).min(input.len());
                if sc.pos >= end {
                    break;
                }
                if !suppress && out_ptr != 0 {
                    ctx.memory_write_buf(out_ptr, &input[sc.pos..end])?;
                    assigned += 1;
                }
                sc.pos = end;
            }
            b'[' => {
                // Conjunto de caracteres: [abc], [^abc], [a-z].
                let mut negate = false;
                if fi < fmt.len() && fmt[fi] == b'^' {
                    negate = true;
                    fi += 1;
                }
                let mut set = [false; 256];
                let mut first = true;
                while fi < fmt.len() && (fmt[fi] != b']' || first) {
                    first = false;
                    if fi + 2 < fmt.len() && fmt[fi + 1] == b'-' && fmt[fi + 2] != b']' {
                        let lo = fmt[fi];
                        let hi = fmt[fi + 2];
                        for ch in lo..=hi {
                            set[ch as usize] = true;
                        }
                        fi += 3;
                    } else {
                        set[fmt[fi] as usize] = true;
                        fi += 1;
                    }
                }
                if fi < fmt.len() {
                    fi += 1; // o ']'
                }
                let end = limit(&sc);
                let start = sc.pos;
                while sc.pos < end && (set[input[sc.pos] as usize] != negate) {
                    sc.pos += 1;
                }
                if sc.pos == start {
                    break;
                }
                if !suppress && out_ptr != 0 {
                    ctx.memory_write_buf(out_ptr, &input[start..sc.pos])?;
                    ctx.memory_write_buf(out_ptr + (sc.pos - start) as u32, &[0])?;
                    assigned += 1;
                }
            }
            b'n' => {
                if !suppress && out_ptr != 0 {
                    ctx.memory_write_buf(out_ptr, &(sc.pos as u32).to_le_bytes())?;
                }
            }
            _ => break,
        }
        if sc.pos >= input.len() && fi < fmt.len() {
            eof = true;
        }
    }
    if assigned == 0 && (eof || sc.pos >= input.len()) {
        return Ok((0xFFFF_FFFF, sc.pos));
    }
    Ok((assigned, sc.pos))
}

fn crt_sscanf(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let s = ctx.arg32(0)?;
    let fmt_ptr = ctx.arg32(1)?;
    if s == 0 || fmt_ptr == 0 {
        return Ok(0xFFFF_FFFF);
    }
    let input = ctx.memory_read_cstr(s, 1 << 20)?;
    let fmt = ctx.memory_read_cstr(fmt_ptr, 4096)?;
    let (n, _) = crt_scanf_parse(ctx, &input, &fmt, 2)?;
    Ok(n)
}

fn crt_fscanf(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let fp = ctx.arg32(0)?;
    let fmt_ptr = ctx.arg32(1)?;
    if fp == 0 || fmt_ptr == 0 {
        return Ok(0xFFFF_FFFF);
    }
    let h = crt_file_handle(ctx, fp)?;
    if h == 0 {
        return Ok(0xFFFF_FFFF);
    }
    let start = ctx.file_tell(h).unwrap_or(0);
    let size = ctx.file_size(h).unwrap_or(0);
    let rest = size.saturating_sub(start) as usize;
    let chunk = rest.min(1 << 20);
    let data = ctx.file_read(h, chunk).unwrap_or_default();
    let fmt = ctx.memory_read_cstr(fmt_ptr, 4096)?;
    let (n, consumed) = crt_scanf_parse(ctx, &data, &fmt, 2)?;
    // Reposiciona no ponto consumido (a leitura avançou o chunk todo).
    let _ = ctx.file_seek(h, (start as u64 + consumed as u64) as i64, 0);
    Ok(n)
}

fn crt_unlink(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let path_ptr = ctx.arg32(0)?;
    if path_ptr == 0 {
        return Ok(0xFFFF_FFFF);
    }
    let path = String::from_utf8_lossy(&ctx.memory_read_cstr(path_ptr, 260)?).into_owned();
    if ctx.file_remove(&path) {
        Ok(0)
    } else {
        Ok(0xFFFF_FFFF)
    }
}

fn crt_access(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // _access(path, mode): 0=existência, 2=escrita, 4=leitura, 6=leitura+escrita.
    let path_ptr = ctx.arg32(0)?;
    if path_ptr == 0 {
        return Ok(0xFFFF_FFFF);
    }
    let path = String::from_utf8_lossy(&ctx.memory_read_cstr(path_ptr, 260)?).into_owned();
    let attrs = ctx.file_attributes(&path);
    if attrs == 0xFFFF_FFFF {
        return Ok(0xFFFF_FFFF);
    }
    Ok(0)
}

// localtime/gmtime: devolvem um `struct tm` do MSVC (9 ints, 36 bytes) num
// buffer estático no guest (mesmo ponteiro a cada chamada, como o CRT).
// Os 9 primeiros ints do `struct tm` da glibc têm o mesmo layout; usa a
// `localtime_r`/`gmtime_r` do host, que respeita o fuso horário do sistema.
static CRT_TM_BUF: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn crt_tm_alloc(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let cur = CRT_TM_BUF.load(std::sync::atomic::Ordering::Relaxed);
    if cur != 0 {
        return Ok(cur);
    }
    let p = ctx.guest_alloc(36, 4);
    if p != 0 {
        CRT_TM_BUF.store(p, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(p)
}

fn crt_tm_write(ctx: &mut dyn HleContext, dst: u32, t: &libc::tm) -> EmuResult<()> {
    let vals = [
        t.tm_sec, t.tm_min, t.tm_hour, t.tm_mday, t.tm_mon, t.tm_year, t.tm_wday, t.tm_yday,
        t.tm_isdst,
    ];
    for (i, v) in vals.iter().enumerate() {
        ctx.memory_write_u32(dst + (i as u32) * 4, *v as u32)?;
    }
    Ok(())
}

fn crt_localtime(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let p = ctx.arg32(0)?;
    let t: libc::time_t = if p == 0 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as libc::time_t)
            .unwrap_or(0)
    } else {
        ctx.memory_read_u32(p)? as i32 as libc::time_t
    };
    let dst = crt_tm_alloc(ctx)?;
    if dst == 0 {
        return Ok(0);
    }
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::localtime_r(&t, &mut tm) };
    if r.is_null() {
        return Ok(0);
    }
    crt_tm_write(ctx, dst, &tm)?;
    Ok(dst)
}

fn crt_gmtime(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let p = ctx.arg32(0)?;
    let t: libc::time_t = if p == 0 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as libc::time_t)
            .unwrap_or(0)
    } else {
        ctx.memory_read_u32(p)? as i32 as libc::time_t
    };
    let dst = crt_tm_alloc(ctx)?;
    if dst == 0 {
        return Ok(0);
    }
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::gmtime_r(&t, &mut tm) };
    if r.is_null() {
        return Ok(0);
    }
    crt_tm_write(ctx, dst, &tm)?;
    Ok(dst)
}

/// Lê um INI (via VFS) e devolve o valor de `seção/chave`, ou None.
///
/// O jogo lê `config.ini` (`Data/config.ini`) com
/// `GetPrivateProfileStringA/IntA` (resolução, som, teclas...). Antes o
/// StringA só devolvia o default; o IntA nem existia.
fn ini_get_value(ctx: &mut dyn HleContext, file: &str, app: &str, key: &str) -> Option<String> {
    let h = ctx.file_open(file, false, false);
    if h == 0 {
        return None;
    }
    let data = ctx.file_read_all(h).unwrap_or_default();
    let _ = ctx.file_close(h);
    let text = String::from_utf8_lossy(&data);
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            if let Some(end) = line.find(']') {
                section = line[1..end].trim().to_string();
            }
            continue;
        }
        if let Some(eq) = line.find('=') {
            let k = line[..eq].trim();
            if section.eq_ignore_ascii_case(app) && k.eq_ignore_ascii_case(key) {
                let mut v = line[eq + 1..].trim().to_string();
                // Comentário inline (; ou #) depois do valor.
                if let Some(c) = v.find([';', '#']) {
                    v = v[..c].trim().to_string();
                }
                return Some(v);
            }
        }
    }
    None
}

fn get_private_profile_string_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetPrivateProfileStringA(app, key, def, out, n, file).
    let app_ptr = ctx.arg32(0)?;
    let key_ptr = ctx.arg32(1)?;
    let def = ctx.arg32(2)?;
    let out = ctx.arg32(3)?;
    let n = ctx.arg32(4)? as usize;
    let file_ptr = ctx.arg32(5)?;
    if out == 0 || n == 0 {
        return Ok(0);
    }
    let mut s: Vec<u8> = Vec::new();
    if app_ptr != 0 && key_ptr != 0 && file_ptr != 0 {
        let app = String::from_utf8_lossy(&ctx.memory_read_cstr(app_ptr, 260)?).into_owned();
        let key = String::from_utf8_lossy(&ctx.memory_read_cstr(key_ptr, 260)?).into_owned();
        let file = String::from_utf8_lossy(&ctx.memory_read_cstr(file_ptr, 260)?).into_owned();
        if let Some(v) = ini_get_value(ctx, &file, &app, &key) {
            s = v.into_bytes();
        }
    }
    if s.is_empty() && def != 0 {
        s = ctx.memory_read_cstr(def, n)?;
    }
    let m = s.len().min(n.saturating_sub(1));
    ctx.memory_write_buf(out, &s[..m])?;
    ctx.memory_write_buf(out.wrapping_add(m as u32), &[0])?;
    Ok(m as u32)
}

fn get_private_profile_int_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetPrivateProfileIntA(app, key, def, file): inteiro ou o default.
    let app_ptr = ctx.arg32(0)?;
    let key_ptr = ctx.arg32(1)?;
    let def = ctx.arg32(2)? as i32;
    let file_ptr = ctx.arg32(3)?;
    if app_ptr != 0 && key_ptr != 0 && file_ptr != 0 {
        let app = String::from_utf8_lossy(&ctx.memory_read_cstr(app_ptr, 260)?).into_owned();
        let key = String::from_utf8_lossy(&ctx.memory_read_cstr(key_ptr, 260)?).into_owned();
        let file = String::from_utf8_lossy(&ctx.memory_read_cstr(file_ptr, 260)?).into_owned();
        if let Some(v) = ini_get_value(ctx, &file, &app, &key) {
            let t = v.trim();
            let n = if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                i32::from_str_radix(h, 16).unwrap_or(def)
            } else {
                t.parse::<i32>().unwrap_or(def)
            };
            return Ok(n as u32);
        }
    }
    Ok(def as u32)
}

fn get_private_profile_section_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetPrivateProfileSectionA(app, lpReturnedString, nSize, lpFileName):
    // todas as `key=value` da seção, cada uma NUL-terminada, lista
    // fechada por NUL extra. Devolve os bytes escritos (sem o NUL final).
    let app_ptr = ctx.arg32(0)?;
    let out = ctx.arg32(1)?;
    let n = ctx.arg32(2)? as usize;
    let file_ptr = ctx.arg32(3)?;
    if out == 0 || n == 0 || app_ptr == 0 || file_ptr == 0 {
        return Ok(0);
    }
    let app = String::from_utf8_lossy(&ctx.memory_read_cstr(app_ptr, 260)?).into_owned();
    let file = String::from_utf8_lossy(&ctx.memory_read_cstr(file_ptr, 260)?).into_owned();
    let mut text = String::new();
    let h = ctx.file_open(&file, false, false);
    if h != 0 {
        if let Some(data) = ctx.file_read_all(h) {
            text = String::from_utf8_lossy(&data).into_owned();
        }
        let _ = ctx.file_close(h);
    }
    let mut blob: Vec<u8> = Vec::new();
    let mut in_section = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if let Some(end) = t.find(']') {
                in_section = t[1..end].eq_ignore_ascii_case(&app);
                continue;
            }
        }
        if in_section && !t.is_empty() && !t.starts_with(';') {
            blob.extend_from_slice(t.as_bytes());
            blob.push(0);
        }
    }
    blob.push(0);
    let m = blob.len().min(n);
    ctx.memory_write_buf(out, &blob[..m])?;
    // Bytes escritos excluindo o NUL final da lista.
    Ok(m.saturating_sub(1) as u32)
}

fn write_private_profile_string_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `WritePrivateProfileStringA(app, key, value, file)`: escreve (ou
    // apaga) `key=value` na seção `[app]` do INI. O Batman chama durante
    // o init (o SND salva uma preferência); sem ele o jogo aborta com
    // `UnimplementedImport`. `value==NULL` apaga a chave; `key==NULL`
    // apaga a seção inteira. Devolve != 0 em caso de sucesso.
    let app_ptr = ctx.arg32(0)?;
    let key_ptr = ctx.arg32(1)?;
    let val_ptr = ctx.arg32(2)?;
    let file_ptr = ctx.arg32(3)?;
    if app_ptr == 0 || file_ptr == 0 {
        return Ok(0);
    }
    let app = String::from_utf8_lossy(&ctx.memory_read_cstr(app_ptr, 260)?).into_owned();
    let file = String::from_utf8_lossy(&ctx.memory_read_cstr(file_ptr, 260)?).into_owned();
    let key = if key_ptr != 0 {
        Some(String::from_utf8_lossy(&ctx.memory_read_cstr(key_ptr, 260)?).into_owned())
    } else {
        None
    };
    let value = if val_ptr != 0 {
        Some(String::from_utf8_lossy(&ctx.memory_read_cstr(val_ptr, 1024)?).into_owned())
    } else {
        None
    };
    // Lê o conteúdo atual (vazio se o arquivo não existe).
    let mut text = String::new();
    {
        let h = ctx.file_open(&file, false, false);
        if h != 0 {
            if let Some(data) = ctx.file_read_all(h) {
                text = String::from_utf8_lossy(&data).into_owned();
            }
            let _ = ctx.file_close(h);
        }
    }
    let mut out: Vec<String> = Vec::new();
    let mut section = String::new();
    let mut in_target = false;
    let mut section_found = false;
    let mut key_done = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if let Some(end) = t.find(']') {
                // Fecha a seção-alvo: se a chave não existia, insere
                // antes da próxima seção.
                if in_target && !key_done {
                    if let (Some(k), Some(v)) = (&key, &value) {
                        out.push(format!("{k}={v}"));
                        key_done = true;
                    }
                }
                section = t[1..end].trim().to_string();
                in_target = section.eq_ignore_ascii_case(&app);
                if in_target {
                    section_found = true;
                }
            }
        }
        if in_target {
            if let Some(k) = &key {
                if let Some(eq) = t.find('=') {
                    if t[..eq].trim().eq_ignore_ascii_case(k) {
                        // Apaga a chave (value==NULL) ou a substitui.
                        if let Some(v) = &value {
                            out.push(format!("{k}={v}"));
                        }
                        key_done = true;
                        continue;
                    }
                }
            } else {
                // key==NULL: apaga a seção inteira.
                continue;
            }
        }
        out.push(line.to_string());
    }
    if in_target && !key_done {
        if let (Some(k), Some(v)) = (&key, &value) {
            out.push(format!("{k}={v}"));
        }
    }
    if !section_found {
        if let (Some(k), Some(v)) = (&key, &value) {
            if !out.is_empty() {
                out.push(String::new());
            }
            out.push(format!("[{app}]"));
            out.push(format!("{k}={v}"));
        }
    }
    let mut new_text = out.join("\n");
    if !new_text.is_empty() {
        new_text.push('\n');
    }
    let h = ctx.file_open(&file, true, true);
    if h == 0 {
        return Ok(0);
    }
    ctx.file_write(h, new_text.as_bytes());
    let _ = ctx.file_close(h);
    Ok(1)
}

/// Classe de prioridade do processo (NORMAL por padrão).
static PRIORITY_CLASS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x20);

fn set_priority_class(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // BOOL SetPriorityClass(HANDLE hProcess, DWORD dwPriorityClass).
    // Classes válidas: IDLE 0x40, BELOW_NORMAL 0x4000, NORMAL 0x20,
    // ABOVE_NORMAL 0x8000, HIGH 0x80, REALTIME 0x100. O escalonador do
    // emulador não reordena por prioridade — o valor é guardado e lido
    // de volta por GetPriorityClass.
    let _handle = ctx.arg32(0)?;
    let class = ctx.arg32(1)?;
    match class {
        0x40 | 0x4000 | 0x20 | 0x8000 | 0x80 | 0x100 => {
            PRIORITY_CLASS.store(class, std::sync::atomic::Ordering::Relaxed);
            Ok(1)
        }
        _ => {
            ctx.set_last_error(87); // ERROR_INVALID_PARAMETER
            Ok(0)
        }
    }
}

fn get_priority_class(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let _handle = ctx.arg32(0)?;
    Ok(PRIORITY_CLASS.load(std::sync::atomic::Ordering::Relaxed))
}

static CRT_ERROR_MODE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn set_error_mode(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // SetErrorMode(mode): devolve o modo anterior.
    let mode = ctx.arg32(0)?;
    Ok(CRT_ERROR_MODE.swap(mode, std::sync::atomic::Ordering::Relaxed))
}

fn disable_thread_library_calls(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // DisableThreadLibraryCalls(hModule): o DllMain não recebe mais
    // notificações de thread. Devolve TRUE.
    Ok(1)
}

/// Objeto nomeado existente nesta máquina, se o tipo casa
/// (0=semáforo, 1=evento, 2=mutex). Nome de outro tipo é
/// `Err(())` — o Windows devolve ERROR_INVALID_HANDLE. O mapa
/// nome->handle vive no `Machine` (antes era global e vazava
/// handles entre execuções no mesmo processo).
fn named_sync_existing(ctx: &mut dyn HleContext, name: &str, kind: u8) -> Result<Option<u32>, ()> {
    if name.is_empty() {
        return Ok(None);
    }
    match ctx.named_sync_handle(name) {
        Some(h) if ctx.sync_kind(h) == Some(kind) => Ok(Some(h)),
        Some(_) => Err(()),
        None => Ok(None),
    }
}

/// Nome (arg `n`) de um `Create*` de sincronização, ou vazio.
fn sync_create_name(ctx: &mut dyn HleContext, n: u32) -> EmuResult<String> {
    let name_ptr = ctx.arg32(n)?;
    if name_ptr == 0 {
        return Ok(String::new());
    }
    Ok(String::from_utf8_lossy(&ctx.memory_read_cstr(name_ptr, 260)?).into_owned())
}

fn create_semaphore(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // CreateSemaphoreA(attrs, initial, max, name).
    let initial = ctx.arg32(1)? as i32;
    let max = ctx.arg32(2)? as i32;
    let name = sync_create_name(ctx, 3)?;
    match named_sync_existing(ctx, &name, 0) {
        Ok(Some(h)) => {
            ctx.set_last_error(183); // ERROR_ALREADY_EXISTS
            return Ok(h);
        }
        Err(()) => {
            ctx.set_last_error(6); // ERROR_INVALID_HANDLE
            return Ok(0);
        }
        Ok(None) => {}
    }
    let h = ctx.create_sync(0, initial, max);
    ctx.register_named_sync(&name, h);
    ev_trace(ctx, "CreateSemaphore", h, initial as u32);
    Ok(h)
}

fn create_event_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // CreateEventA(attrs, manualReset, initialState, name).
    // O `bManualReset` era ignorado e todo evento se comportava como
    // manual-reset: um evento auto-reset sinalizado uma vez ficava
    // sinalizado para sempre (o `WaitForSingleObject` seguinte voltava
    // imediatamente sem novo disparo). Isso quebra o padrão canônico de
    // streaming do DirectSound, que usa eventos auto-reset.
    let manual_reset = ctx.arg32(1)? != 0;
    let initial = ctx.arg32(2)? as i32;
    let name = sync_create_name(ctx, 3)?;
    match named_sync_existing(ctx, &name, 1) {
        Ok(Some(h)) => {
            ctx.set_last_error(183);
            return Ok(h);
        }
        Err(()) => {
            ctx.set_last_error(6);
            return Ok(0);
        }
        Ok(None) => {}
    }
    let h = ctx.create_event(manual_reset, initial);
    ctx.register_named_sync(&name, h);
    ev_trace(
        ctx,
        "CreateEvent",
        h,
        (manual_reset as u32) | ((initial as u32) << 8),
    );
    Ok(h)
}

fn release_mutex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let handle = ctx.arg32(0)?;
    ev_trace(ctx, "ReleaseMutex", handle, 0);
    if ctx.release_sync(handle, 1) {
        Ok(1)
    } else {
        // Não-dono (ou handle inválido): ERROR_NOT_OWNER.
        ctx.set_last_error(288);
        Ok(0)
    }
}

fn release_semaphore(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let (rh, rn) = (ctx.arg32(0)?, ctx.arg32(1)?);
    ev_trace(ctx, "ReleaseSemaphore", rh, rn);
    // ReleaseSemaphore(handle, releaseCount, lpPreviousCount).
    let handle = ctx.arg32(0)?;
    let n = ctx.arg32(1)? as i32;
    let prev = ctx.arg32(2)?;
    let old = ctx.sync_count(handle);
    if ctx.release_sync(handle, n) {
        if prev != 0 {
            ctx.memory_write_u32(prev, old.unwrap_or(0) as u32)?;
        }
        Ok(1)
    } else {
        // Excederia o máximo (ou n<=0/handle inválido): nada muda.
        ctx.set_last_error(298); // ERROR_TOO_MANY_POSTS
        Ok(0)
    }
}

fn create_mutex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // CreateMutexA(attrs, bInitialOwner, lpName): nome existente
    // devolve o MESMO handle + ERROR_ALREADY_EXISTS (detecção de
    // outra instância); bInitialOwner dá posse à thread criadora.
    let initial_owner = ctx.arg32(1)? != 0;
    let name = sync_create_name(ctx, 2)?;
    match named_sync_existing(ctx, &name, 2) {
        Ok(Some(h)) => {
            ctx.set_last_error(183); // ERROR_ALREADY_EXISTS
            return Ok(h);
        }
        Err(()) => {
            ctx.set_last_error(6);
            return Ok(0);
        }
        Ok(None) => {}
    }
    ctx.set_last_error(0);
    let h = ctx.create_mutex_owned(initial_owner);
    ctx.register_named_sync(&name, h);
    ev_trace(ctx, "CreateMutex", h, initial_owner as u32);
    Ok(h)
}

fn get_current_directory_a_real(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    get_current_directory_a(ctx)
}

// ---- msvcrt: buracos da Fase 2 (ACHADO-038) ----

fn crt_memcpy(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // memcpy(dst, src, n): cópia em blocos (n grande não aloca tudo);
    // sobreposição se comporta como memmove (buffer intermediário
    // quando as faixas se cruzam).
    let dst = ctx.arg32(0)?;
    let src = ctx.arg32(1)?;
    let n = ctx.arg32(2)? as usize;
    if n == 0 || dst == src {
        return Ok(dst);
    }
    // Cópia em blocos de 4 KiB (n gigante não aloca n bytes no host:
    // um memcpy com n=0xFFFFFFFF derrubava o processo). Sobreposição
    // copia na direção segura, como memmove: dst<src para frente,
    // dst>src para trás.
    if dst < src {
        let mut done = 0usize;
        while done < n {
            let chunk = (n - done).min(4096);
            let mut buf = vec![0u8; chunk];
            ctx.memory_read_buf(src + done as u32, &mut buf)?;
            ctx.memory_write_buf(dst + done as u32, &buf)?;
            done += chunk;
        }
    } else {
        let mut remaining = n;
        while remaining > 0 {
            let chunk = remaining.min(4096);
            let off = remaining - chunk;
            let mut buf = vec![0u8; chunk];
            ctx.memory_read_buf(src + off as u32, &mut buf)?;
            ctx.memory_write_buf(dst + off as u32, &buf)?;
            remaining -= chunk;
        }
    }
    Ok(dst)
}

fn crt_qsort(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // qsort(base, num, width, compar): ordena índices host-side
    // chamando o comparador guest via call_guest (cdecl, 2 ponteiros).
    let base = ctx.arg32(0)?;
    let num = ctx.arg32(1)? as usize;
    let width = ctx.arg32(2)? as usize;
    let compar = ctx.arg32(3)?;
    if base == 0 || num < 2 || width == 0 || compar == 0 {
        return Ok(0);
    }
    // Teto de alocação: num*width absurdo (ou além da memória do
    // guest) não pode derrubar o host com uma alocação gigante —
    // qsort real crasharia no guest; aqui simplesmente não ordena.
    let Some(total) = num.checked_mul(width) else {
        return Ok(0);
    };
    if total > 256 * 1024 * 1024 || !ctx.is_mapped(base, total) {
        return Ok(0);
    }
    // Lê todos os elementos num buffer plano (sort estável por
    // índice original em empate — qsort não garante, mas
    // determinismo ajuda os testes).
    let mut elems = vec![0u8; total];
    ctx.memory_read_buf(base, &mut elems)?;
    let mut idx: Vec<usize> = (0..num).collect();
    // Insertion sort com comparador guest: O(n²) comparações, mas
    // cada uma é um call_guest — para os tamanhos de jogo (centenas)
    // é aceitável e simples de manter correto com erro do comparador.
    // Para n grande usa merge sort iterativo abaixo.
    if num <= 256 {
        for i in 1..num {
            let mut j = i;
            while j > 0 {
                let a = base + (idx[j - 1] * width) as u32;
                let b = base + (idx[j] * width) as u32;
                let r = ctx.call_guest(compar, &[a, b]).unwrap_or(0) as i32;
                if r <= 0 {
                    break;
                }
                idx.swap(j - 1, j);
                j -= 1;
            }
        }
    } else {
        // Merge sort bottom-up.
        let mut tmp = idx.clone();
        let mut run = 1usize;
        while run < num {
            let mut lo = 0usize;
            while lo < num {
                let mid = (lo + run).min(num);
                let hi = (lo + 2 * run).min(num);
                let (mut i, mut j, mut k) = (lo, mid, lo);
                while i < mid && j < hi {
                    let a = base + (idx[i] * width) as u32;
                    let b = base + (idx[j] * width) as u32;
                    let r = ctx.call_guest(compar, &[a, b]).unwrap_or(0) as i32;
                    if r <= 0 {
                        tmp[k] = idx[i];
                        i += 1;
                    } else {
                        tmp[k] = idx[j];
                        j += 1;
                    }
                    k += 1;
                }
                while i < mid {
                    tmp[k] = idx[i];
                    i += 1;
                    k += 1;
                }
                while j < hi {
                    tmp[k] = idx[j];
                    j += 1;
                    k += 1;
                }
                lo += 2 * run;
            }
            std::mem::swap(&mut idx, &mut tmp);
            run *= 2;
        }
    }
    for (pos, &src_i) in idx.iter().enumerate() {
        ctx.memory_write_buf(
            base + (pos * width) as u32,
            &elems[src_i * width..(src_i + 1) * width],
        )?;
    }
    Ok(0)
}

fn crt_bsearch(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // bsearch(key, base, num, width, compar) -> ponteiro ou NULL.
    let key = ctx.arg32(0)?;
    let base = ctx.arg32(1)?;
    let num = ctx.arg32(2)? as usize;
    let width = ctx.arg32(3)? as usize;
    let compar = ctx.arg32(4)?;
    if key == 0 || base == 0 || width == 0 || compar == 0 {
        return Ok(0);
    }
    if num
        .checked_mul(width)
        .map(|total| total > 256 * 1024 * 1024 || !ctx.is_mapped(base, total))
        .unwrap_or(true)
    {
        return Ok(0);
    }
    let (mut lo, mut hi) = (0usize, num);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let elem = base + (mid * width) as u32;
        let r = ctx.call_guest(compar, &[key, elem]).unwrap_or(0) as i32;
        match r.cmp(&0) {
            std::cmp::Ordering::Equal => return Ok(elem),
            std::cmp::Ordering::Less => hi = mid,
            std::cmp::Ordering::Greater => lo = mid + 1,
        }
    }
    Ok(0)
}

/// Núcleo strtol/strtoul: espaços, sinal, prefixo 0x (base 0/16),
/// 0 inicial octal (base 0), dígitos da base; saturação em
/// LONG_MAX/LONG_MIN (strtol) ou ULONG_MAX (strtoul, sinal nega em
/// módulo 2^32). Devolve (valor, bytes consumidos).
fn crt_strto_common(s: &[u8], base_arg: u32, signed: bool) -> (u32, usize) {
    let mut i = 0usize;
    while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
        i += 1;
    }
    let mut neg = false;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    let mut base = base_arg;
    // Posição do '0' de um prefixo 0x: "0x" sem dígito hex é a
    // conversão do "0" sozinho (endptr aponta para o 'x').
    let mut hex_prefix_zero: Option<usize> = None;
    if base == 0 {
        if i + 1 < s.len() && s[i] == b'0' && (s[i + 1] == b'x' || s[i + 1] == b'X') {
            base = 16;
            hex_prefix_zero = Some(i);
            i += 2;
        } else if i < s.len() && s[i] == b'0' {
            base = 8;
        } else {
            base = 10;
        }
    } else if base == 16
        && i + 1 < s.len()
        && s[i] == b'0'
        && (s[i + 1] == b'x' || s[i + 1] == b'X')
    {
        hex_prefix_zero = Some(i);
        i += 2;
    }
    if !(2..=36).contains(&base) {
        return (0, 0);
    }
    let start_digits = i;
    let mut val: u64 = 0;
    let mut overflow = false;
    while i < s.len() {
        let c = s[i];
        let d = match c {
            b'0'..=b'9' => (c - b'0') as u32,
            b'a'..=b'z' => (c - b'a') as u32 + 10,
            b'A'..=b'Z' => (c - b'A') as u32 + 10,
            _ => break,
        };
        if d >= base {
            break;
        }
        val = val
            .checked_mul(base as u64)
            .and_then(|v| v.checked_add(d as u64))
            .unwrap_or_else(|| {
                overflow = true;
                u64::MAX
            });
        if val > 0xFFFF_FFFF {
            overflow = true;
        }
        i += 1;
    }
    if i == start_digits {
        // "0x" sem dígitos: converteu o "0", endptr no 'x'. Fora
        // isso, nenhuma conversão: endptr = nptr.
        return match hex_prefix_zero {
            Some(zero) => (0, zero + 1),
            None => (0, 0),
        };
    }
    let out = if signed {
        if overflow || (!neg && val > i32::MAX as u64) {
            if neg {
                i32::MIN as u32
            } else {
                i32::MAX as u32
            }
        } else if neg && val > 0x8000_0000 {
            i32::MIN as u32
        } else if neg {
            (val as u32).wrapping_neg()
        } else {
            val as u32
        }
    } else if overflow {
        u32::MAX
    } else if neg {
        (val as u32).wrapping_neg()
    } else {
        val as u32
    };
    (out, i)
}

fn crt_strtol_impl(ctx: &mut dyn HleContext, signed: bool) -> EmuResult<u32> {
    let nptr = ctx.arg32(0)?;
    let endptr = ctx.arg32(1)?;
    let base = ctx.arg32(2)?;
    if nptr == 0 {
        if endptr != 0 {
            ctx.memory_write_u32(endptr, 0)?;
        }
        return Ok(0);
    }
    let s = ctx.memory_read_cstr(nptr, 512)?;
    let (val, consumed) = crt_strto_common(&s, base, signed);
    if endptr != 0 {
        ctx.memory_write_u32(endptr, nptr + consumed as u32)?;
    }
    Ok(val)
}

fn crt_strtol(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    crt_strtol_impl(ctx, true)
}

fn crt_strtoul(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    crt_strtol_impl(ctx, false)
}

fn crt_itoa(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // _itoa(value, str, radix) / itoa: devolve str.
    let value = ctx.arg32(0)? as i32;
    let dst = ctx.arg32(1)?;
    let radix = ctx.arg32(2)?;
    if dst == 0 || !(2..=36).contains(&radix) {
        return Ok(dst);
    }
    let neg = radix == 10 && value < 0;
    // MSVC: radix != 10 trata o valor como unsigned (_itoa(-1,16)
    // é "ffffffff", não "-1").
    let mut v = if radix == 10 {
        (value as i64).unsigned_abs() as u32
    } else {
        value as u32
    };
    let mut digits = Vec::new();
    loop {
        let d = (v % radix) as u8;
        digits.push(if d < 10 { b'0' + d } else { b'a' + d - 10 });
        v /= radix;
        if v == 0 {
            break;
        }
    }
    if neg {
        digits.push(b'-');
    }
    digits.reverse();
    digits.push(0);
    ctx.memory_write_buf(dst, &digits)?;
    Ok(dst)
}

fn crt_beginthreadex(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // _beginthreadex(security, stack_size, start, arglist, initflag,
    // thrdaddr): como CreateThread (initflag CREATE_SUSPENDED=0x4).
    let stack_size = ctx.arg32(1)?;
    let start = ctx.arg32(2)?;
    let arg = ctx.arg32(3)?;
    let flags = ctx.arg32(4)?;
    let tid_ptr = ctx.arg32(5)?;
    let (handle, tid) = ctx.spawn_thread_ex(start, arg, stack_size, flags & 0x4 != 0);
    if tid_ptr != 0 {
        ctx.memory_write_u32(tid_ptr, tid)?;
    }
    Ok(handle)
}

/// Módulo HLE de `msvcrt.dll` (CRT compartilhada do MSVC).
pub fn msvcrt_module() -> HleModule {
    let g = |name: &'static str, args: u32, handler: emu_api::hle::HleHandler| HleFunction {
        dll: "msvcrt.dll",
        name,
        convention: CallingConvention::Cdecl,
        stack_args: args,
        handler,
    };
    HleModule {
        dll: "msvcrt.dll",
        functions: vec![
            g("_except_handler3", 4, crt_except_handler3),
            g("__p__fmode", 0, crt_pf_mode),
            g("__p__commode", 0, crt_pf_commode),
            g("_adjust_fdiv", 0, crt_adjust_fdiv),
            g("__setusermatherr", 1, crt_setusermatherr),
            g("_initterm", 2, crt_initterm),
            g("__dllonexit", 3, crt_dllonexit),
            g("floor", 2, crt_floor),
            g("ceil", 2, crt_ceil),
            g("sqrt", 2, crt_sqrt),
            g("fabs", 2, crt_fabs),
            g("sin", 2, crt_sin),
            g("cos", 2, crt_cos),
            g("tan", 2, crt_tan),
            g("atan", 2, crt_atan),
            g("atan2", 4, crt_atan2),
            g("pow", 4, crt_pow),
            g("exp", 2, crt_exp),
            g("log", 2, crt_log),
            g("log10", 2, crt_log10),
            g("fmod", 4, crt_fmod),
            g("_isnan", 2, crt_isnan),
            g("_finite", 2, crt_finite),
            g("_isinf", 2, crt_isinf),
            g("_ftol", 0, crt_ftol),
            g("_CIacos", 0, crt_ci_acos),
            g("_CIasin", 0, crt_ci_asin),
            g("_CIatan", 0, crt_ci_atan),
            g("_CIatan2", 0, crt_ci_atan2),
            g("_CIcos", 0, crt_ci_cos),
            g("_CIsin", 0, crt_ci_sin),
            g("_CItan", 0, crt_ci_tan),
            g("_CIcosh", 0, crt_ci_cosh),
            g("_CIsinh", 0, crt_ci_sinh),
            g("_CItanh", 0, crt_ci_tanh),
            g("_CIexp", 0, crt_ci_exp),
            g("_CIlog", 0, crt_ci_log),
            g("_CIlog10", 0, crt_ci_log10),
            g("_CIpow", 0, crt_ci_pow),
            g("_CIsqrt", 0, crt_ci_sqrt),
            g("_CIfabs", 0, crt_ci_fabs),
            g("_CIfmod", 0, crt_ci_fmod),
            g("__getmainargs", 5, crt_getmainargs),
            g("_acmdln", 0, crt_acmdln),
            g("__set_app_type", 1, crt_set_app_type),
            g("_controlfp", 2, crt_controlfp),
            g("abort", 0, crt_abort),
            g("_XcptFilter", 2, crt_xcpt_filter),
            g("_exit", 1, crt_exit),
            g("exit", 1, crt_exit),
            g("free", 1, crt_free),
            g("sprintf", 2, crt_sprintf),
            g("fopen", 2, crt_fopen),
            g("fclose", 1, crt_fclose),
            g("fread", 4, crt_fread),
            g("fwrite", 4, crt_fwrite),
            g("fseek", 3, crt_fseek),
            g("ftell", 1, crt_ftell),
            g("rewind", 1, crt_rewind),
            g("feof", 1, crt_feof),
            g("ferror", 1, crt_ferror),
            g("fflush", 1, crt_fflush),
            g("fgetc", 1, crt_fgetc),
            g("fputc", 2, crt_fputc),
            g("fgets", 3, crt_fgets),
            g("fputs", 2, crt_fputs),
            g("fprintf", 2, crt_fprintf),
            g("_vsnprintf", 4, crt_vsnprintf),
            g("vsnprintf", 4, crt_vsnprintf),
            g("vsprintf", 3, crt_vsprintf),
            g("_snprintf", 3, crt_snprintf),
            g("snprintf", 3, crt_snprintf),
            g("_fileno", 1, crt_fileno),
            g("time", 1, crt_time),
            g("_time64", 1, crt_time64),
            g("clock", 0, crt_clock),
            g("srand", 1, crt_srand),
            g("rand", 0, crt_rand),
            g("localtime", 1, crt_localtime),
            g("gmtime", 1, crt_gmtime),
            g("malloc", 1, crt_malloc),
            g("calloc", 2, crt_calloc),
            g("realloc", 2, crt_realloc),
            g("_msize", 1, crt_msize),
            g("_unlink", 1, crt_unlink),
            g("remove", 1, crt_unlink),
            g("_access", 2, crt_access),
            g("tolower", 1, crt_tolower),
            g("toupper", 1, crt_toupper),
            g("isalpha", 1, crt_isalpha),
            g("isdigit", 1, crt_isdigit),
            g("isalnum", 1, crt_isalnum),
            g("isspace", 1, crt_isspace),
            g("isupper", 1, crt_isupper),
            g("islower", 1, crt_islower),
            g("isprint", 1, crt_isprint),
            g("isxdigit", 1, crt_isxdigit),
            g("isgraph", 1, crt_isgraph),
            g("ispunct", 1, crt_ispunct),
            g("iscntrl", 1, crt_iscntrl),
            g("strcmp", 2, crt_strcmp),
            g("strncmp", 3, crt_strncmp),
            g("_stricmp", 2, crt_stricmp),
            g("stricmp", 2, crt_stricmp),
            g("strcmpi", 2, crt_stricmp),
            g("_strcmpi", 2, crt_stricmp),
            g("strcpy", 2, crt_strcpy),
            g("strncpy", 3, crt_strncpy),
            g("wcstombs", 3, crt_wcstombs),
            g("_splitpath", 5, crt_splitpath),
            g("strchr", 2, crt_strchr),
            g("strrchr", 2, crt_strrchr),
            g("strstr", 2, crt_strstr),
            g("_strdup", 1, crt_strdup),
            g("strdup", 1, crt_strdup),
            g("memchr", 3, crt_memchr),
            g("memcmp", 3, crt_memcmp),
            g("strtok", 2, crt_strtok),
            g("atol", 1, crt_atol),
            g("atof", 1, crt_atof),
            g("strtod", 2, crt_strtod),
            g("_strlwr", 1, crt_strlwr),
            g("_strupr", 1, crt_strupr),
            g("_putenv", 1, crt_putenv),
            g("_getenv", 1, crt_getenv),
            g("_getpid", 0, crt_getpid),
            g("getpid", 0, crt_getpid),
            g("sscanf", 2, crt_sscanf),
            g("fscanf", 2, crt_fscanf),
            g("_chkesp", 0, crt_noop),
            g("_chkstk", 0, crt_noop),
            g("__security_check_cookie", 0, crt_noop),
            g("??2@YAPAXI@Z", 1, crt_new),
            g("memset", 3, crt_memset),
            g("memmove", 3, crt_memmove),
            g("memcpy", 3, crt_memcpy),
            g("qsort", 4, crt_qsort),
            g("bsearch", 5, crt_bsearch),
            g("strtol", 3, crt_strtol),
            g("strtoul", 3, crt_strtoul),
            g("_ftol2", 0, crt_ftol),
            g("_itoa", 3, crt_itoa),
            g("itoa", 3, crt_itoa),
            g("_beginthreadex", 6, crt_beginthreadex),
            g("strlen", 1, crt_strlen),
            g("strcat", 2, crt_strcat),
            g("atoi", 1, crt_atoi),
        ],
    }
}

/// Módulo HLE de `kernel32` (extras usados pelo Batman/Batman engine).
pub fn kernel32_extra_module() -> HleModule {
    let g = |name: &'static str, args: u32, handler: emu_api::hle::HleHandler| HleFunction {
        dll: "kernel32.dll",
        name,
        convention: CallingConvention::Stdcall,
        stack_args: args,
        handler,
    };
    HleModule {
        dll: "kernel32.dll",
        functions: vec![
            g("GetPrivateProfileStringA", 6, get_private_profile_string_a),
            g(
                "GetPrivateProfileSectionA",
                4,
                get_private_profile_section_a,
            ),
            g("GetPrivateProfileIntA", 4, get_private_profile_int_a),
            g(
                "WritePrivateProfileStringA",
                4,
                write_private_profile_string_a,
            ),
            g("SetPriorityClass", 2, set_priority_class),
            g("GetPriorityClass", 1, get_priority_class),
            g("CreateSemaphoreA", 4, create_semaphore),
            g("CreateMutexA", 3, create_mutex),
            g("GetCurrentDirectoryA", 2, get_current_directory_a_real),
            g("GetTempPathA", 2, get_temp_path_a),
            g("GetTempFileNameA", 4, get_temp_file_name_a),
            g("SetErrorMode", 1, set_error_mode),
            g("DisableThreadLibraryCalls", 1, disable_thread_library_calls),
        ],
    }
}
