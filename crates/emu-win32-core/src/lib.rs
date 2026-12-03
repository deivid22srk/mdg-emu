//! `emu-win32-core` — HLE de kernel32 (M3: conjunto mínimo).
//!
//! Threads/heap/tempo/SEH completos vêm no M4. Cada handler recebe o
//! [`HleContext`] e o estado da CPU, e devolve o valor de retorno em `eax`.

#![deny(unsafe_op_in_unsafe_fn)]

use emu_api::hle::{CallingConvention, HandleTag, HleContext, HleFunction, HleHandler, HleModule};
use emu_api::EmuResult;

fn get_std_handle(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let which = ctx.arg32(0)?;
    Ok(match which as i32 {
        -10 => 0xF000_0010,
        -11 => 0xF000_0011,
        -12 => 0xF000_0012,
        _ => 0,
    })
}

fn write_file(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let handle = ctx.arg32(0)?;
    let buf = ctx.arg32(1)?;
    let count = ctx.arg32(2)?;
    let written_ptr = ctx.arg32(3)?;
    let mut data = vec![0u8; count as usize];
    ctx.memory_read_buf(buf, &mut data)?;
    let is_console = matches!(
        ctx.handle_tag(handle),
        Some(HandleTag::StdOut) | Some(HandleTag::StdErr)
    );
    if is_console {
        ctx.write_stdout(&data);
    }
    if written_ptr != 0 {
        ctx.memory_write_u32(written_ptr, count)?;
    }
    Ok(1)
}

fn exit_process(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let code = ctx.arg32(0)?;
    ctx.request_exit(code);
    Ok(0)
}

fn exit_thread(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let code = ctx.arg32(0)?;
    ctx.request_exit(code);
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

fn get_tick_count(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

fn get_current_process_id(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x1234)
}

fn get_current_thread_id(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x1238)
}

fn get_current_process(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0xFFFF_FFFF)
}

fn get_command_line_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0020_1000)
}

fn get_module_handle_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(ctx.main_module_base())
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

fn is_bad_code_ptr(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

fn get_startup_info_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    for i in 0..17 {
        ctx.memory_write_u32(ptr + i * 4, 0)?;
    }
    Ok(0)
}

fn debug_string_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    let s = ctx.memory_read_cstr(ptr, 1024)?;
    eprintln!("[OutputDebugString] {}", String::from_utf8_lossy(&s));
    Ok(0)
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

/// Registro das funções mínimas (imports usados pelo PE de teste).
pub fn module() -> HleModule {
    HleModule {
        dll: "kernel32.dll",
        functions: vec![
            f("GetStdHandle", 1, get_std_handle),
            f("WriteFile", 5, write_file),
            f("ExitProcess", 1, exit_process),
            f("ExitThread", 1, exit_thread),
            f("GetLastError", 0, get_last_error),
            f("SetLastError", 1, set_last_error),
            f("GetTickCount", 0, get_tick_count),
            f("GetCurrentProcessId", 0, get_current_process_id),
            f("GetCurrentThreadId", 0, get_current_thread_id),
            f("GetCurrentProcess", 0, get_current_process),
            f("GetCommandLineA", 0, get_command_line_a),
            f("GetModuleHandleA", 1, get_module_handle_a),
            f("IsBadReadPtr", 2, is_bad_read_ptr),
            f("IsBadWritePtr", 2, is_bad_write_ptr),
            f("IsBadCodePtr", 1, is_bad_code_ptr),
            f("GetStartupInfoA", 1, get_startup_info_a),
            f("OutputDebugStringA", 1, debug_string_a),
        ],
    }
}
