//! `emu-win32-ui` — HLE de user32/gdi32 mínimo (janela e mensagens).
//!
//! M5: `RegisterClass`/`CreateWindowEx`/loop de mensagens. A janela real é do
//! backend de plataforma; aqui registramos o `WndProc` do guest e sintetizamos
//! mensagens (não há input real ainda). O GDI mínimo vem junto.

#![deny(unsafe_op_in_unsafe_fn)]

use emu_api::hle::{CallingConvention, HleContext, HleFunction, HleHandler, HleModule};
use emu_api::EmuResult;

/// HWND sintético da janela principal.
const MAIN_HWND: u32 = 0x0001_0000;
/// HINSTANCE sintético.
const HINSTANCE: u32 = 0x0040_0000;

fn get_active_window(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(if ctx.main_hwnd() != 0 {
        ctx.main_hwnd()
    } else {
        MAIN_HWND
    })
}

fn get_foreground_window(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    get_active_window(ctx)
}

fn register_class_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Atom sintético não-zero = sucesso.
    Ok(0xC001)
}

fn register_class_ex_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // WNDCLASSEX: cbSize(0), style(4), lpfnWndProc(8), ...
    let wc = ctx.arg32(0)?;
    if wc != 0 {
        if let Ok(proc) = ctx.memory_read_u32(wc + 8) {
            if std::env::var("EMU_TRACE").is_ok() {
                eprintln!("[RegisterClassExA] wc={wc:#x} wndproc={proc:#x}");
            }
            ctx.set_wndproc(proc);
        }
    }
    Ok(0xC001)
}

fn create_window_ex_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    ctx.set_main_hwnd(MAIN_HWND);
    // A ativação (WM_ACTIVATE/WM_SETFOCUS/WM_PAINT) é agendada no `Machine` e
    // injetada só depois que o engine abrir o `*.stream` do nível — evita
    // renderizar o primeiro frame com o mundo RenderWare ainda vazio.
    ctx.schedule_activate(MAIN_HWND);
    Ok(MAIN_HWND)
}

fn destroy_window(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    ctx.set_main_hwnd(0);
    Ok(1)
}

fn def_window_proc(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

fn get_client_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let rect = ctx.arg32(1)?;
    let (w, h) = ctx.display_size();
    if rect != 0 {
        ctx.memory_write_u32(rect, 0)?;
        ctx.memory_write_u32(rect + 4, 0)?;
        ctx.memory_write_u32(rect + 8, w)?;
        ctx.memory_write_u32(rect + 12, h)?;
    }
    Ok(1)
}

fn get_window_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    get_client_rect(ctx)
}

fn adjust_window_rect(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn adjust_window_rect_ex(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn get_system_metrics(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let index = ctx.arg32(0)?;
    let (w, h) = ctx.display_size();
    let v = match index {
        0 => w,  // SM_CXSCREEN
        1 => h,  // SM_CYSCREEN
        4 => 24, // SM_CYCAPTION
        5 => 3,  // SM_CXBORDER
        6 => 3,  // SM_CYBORDER
        16 => 1, // SM_MOUSEPRESENT
        _ => 0,
    };
    Ok(v)
}

fn enum_display_settings_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // BOOL EnumDisplaySettingsA(lpszDeviceName, iModeNum, lpDevMode)
    let mode_num = ctx.arg32(1)?;
    let mode = ctx.arg32(2)?;
    if mode == 0 {
        return Ok(0);
    }
    // Lista de resoluções comuns; o índice escolhe uma. ENUM_CURRENT_SETTINGS
    // (0xFFFFFFFF) devolve o modo atual.
    let modes: &[(u32, u32, u32)] = &[
        (640, 480, 60),
        (800, 600, 60),
        (1024, 768, 60),
        (1280, 720, 60),
        (1280, 1024, 60),
        (1600, 900, 60),
        (1920, 1080, 60),
    ];
    let idx = if mode_num == 0xFFFF_FFFF {
        3
    } else {
        mode_num as usize
    };
    // Fora da lista: não há mais modos — devolver 0. Antes caía no modo
    // nativo como "último recurso" e devolvia 1 para QUALQUER índice, então
    // o Batman enumerava modos para sempre (~2M chamadas de
    // EnumDisplaySettingsA num loop sem fim).
    let (w, h, hz) = match modes.get(idx) {
        Some(m) => *m,
        None => return Ok(0),
    };
    // DEVMODEA: dmBitsPerPel=0x68, dmPelsWidth=0x6c, dmPelsHeight=0x70,
    // dmDisplayFrequency=0x78.
    ctx.memory_write_u32(mode.wrapping_add(0x68), 32)?;
    ctx.memory_write_u32(mode.wrapping_add(0x6c), w)?;
    ctx.memory_write_u32(mode.wrapping_add(0x70), h)?;
    ctx.memory_write_u32(mode.wrapping_add(0x78), hz)?;
    Ok(1)
}

fn change_display_settings_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0) // DISP_CHANGE_SUCCESSFUL
}

fn show_window(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

fn update_window(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn invalidate_rect(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn validate_rect(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn get_window_long_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Devolve 0; o jogo guarda o `this`/WndProc depois de SetWindowLongA.
    let _index = ctx.arg32(1)?;
    let (w, h) = ctx.display_size();
    let _ = (w, h);
    Ok(0)
}

fn set_window_long_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

fn get_cursor_pos(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let pt = ctx.arg32(0)?;
    if pt != 0 {
        let (w, h) = ctx.display_size();
        ctx.memory_write_u32(pt, w / 2)?;
        ctx.memory_write_u32(pt + 4, h / 2)?;
    }
    Ok(1)
}

fn set_cursor_pos(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn client_to_screen(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let _hwnd = ctx.arg32(0)?;
    let pt = ctx.arg32(1)?;
    if pt != 0 {
        // Já está em coordenadas de tela; nada a fazer.
        let _ = ctx.memory_read_u32(pt)?;
    }
    Ok(1)
}

fn message_box_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Registra o texto para diagnóstico.
    let text = ctx.arg32(1)?;
    let caption = ctx.arg32(2)?;
    let t = ctx
        .memory_read_cstr(text, 512)
        .map(|b| String::from_utf8_lossy(&b).into_owned());
    let c = ctx
        .memory_read_cstr(caption, 512)
        .map(|b| String::from_utf8_lossy(&b).into_owned());
    eprintln!("[MessageBoxA] titulo={c:?} texto={t:?}");
    Ok(1)
}

fn show_cursor(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

fn set_capture(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

fn get_menu(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

fn char_upper_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let ptr = ctx.arg32(0)?;
    if ptr != 0 {
        let len = ctx.arg32(1)?;
        // Se lpString é um ponteiro, converte os `len` bytes; se é um char, idem.
        let mut buf = vec![0u8; len as usize];
        if ctx.memory_read_buf(ptr, &mut buf).is_ok() {
            for b in &mut buf {
                b.make_ascii_uppercase();
            }
            let _ = ctx.memory_write_buf(ptr, &buf);
        }
        return Ok(ptr);
    }
    Ok(0)
}

fn map_virtual_key_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

fn system_parameters_info_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn pt_in_rect(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Sempre "dentro"; suficiente para o menu responder.
    let _ = ctx.arg32(0)?;
    Ok(1)
}

fn set_window_pos(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

/// `MoveWindow(hwnd, x, y, w, h, repaint)`: move/redimensiona a janela.
/// O Batman chama na inicialização da janela; devolve TRUE (1).
fn move_window(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn is_iconic(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

fn load_icon_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0001_0001)
}

fn load_cursor_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0001_0002)
}

/// `LoadBitmapA(hInstance, lpBitmapName)`: devolve um HBITMAP falso
/// (o bitmap nunca é desenhado — o diálogo é headless).
fn load_bitmap_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0001_0003)
}

fn get_dc(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0002_0000)
}

fn release_dc(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn fill_rect(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn set_rect(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn get_stock_object(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0003_0000)
}

fn wsprintf_w(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // Não formatamos; devolve 0 (o jogo raramente depende disso no menu).
    Ok(0)
}

/// `wsprintfA(lpOut, lpFmt, ...)`: formata como sprintf e devolve o número
/// de caracteres (sem o NUL). Variádico (__cdecl): o chamador limpa a
/// pilha; o HLE só desempilha o endereço de retorno (registrado com 0
/// args). Suporta %s %c %d %i %u %x %X %% com largura/preenchimento.
/// (Antz Extreme Racing usa para montar strings como "Processing
/// Textures"; sem isso o run abortava em `UnimplementedImport`.)
///
/// Opera sobre BYTES, não sobre `String` (UTF-8): no Windows real o
/// `wsprintfA` é byte a byte (ANSI) — um byte 0xCC do formato é copiado
/// como um único byte 0xCC, não expandido para os 3 bytes UTF-8 do
/// U+FFFD. A versão anterior usava `String::from_utf8_lossy`, que
/// expandia cada byte não-ASCII para 3 bytes; com o formato lixo de
/// 49 bytes (0xCC) da tabela SFX do Antz (entradas 21/22 sem preencher,
/// .trk com só 1 SFX tipo 5), a saída virava 145 bytes e estourava o
/// buffer de 64 bytes do jogo, corrompendo o contador do loop e
/// faltando em 0x82b0ce98. `%s`/`%c` também são byte a byte (precisão
/// de %s limita bytes, como no C ANSI).
fn wsprintf_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let out = ctx.arg32(0)?;
    let fmt_ptr = ctx.arg32(1)?;
    let fmt = ctx.memory_read_cstr(fmt_ptr, 4096)?;
    let mut result: Vec<u8> = Vec::new();
    let mut arg_idx = 2u32;
    let mut it = fmt.iter().copied().peekable();
    while let Some(c) = it.next() {
        if c != b'%' {
            result.push(c);
            continue;
        }
        if it.peek() == Some(&b'%') {
            it.next();
            result.push(b'%');
            continue;
        }
        let mut left = false;
        let mut zero = false;
        loop {
            match it.peek() {
                Some(b'-') => {
                    left = true;
                    it.next();
                }
                Some(b'0') => {
                    zero = true;
                    it.next();
                }
                Some(b'+') | Some(b' ') | Some(b'#') => {
                    it.next();
                }
                _ => break,
            }
        }
        let mut width_digits: Vec<u8> = Vec::new();
        while let Some(&d) = it.peek() {
            if d.is_ascii_digit() {
                width_digits.push(d);
                it.next();
            } else {
                break;
            }
        }
        let width: usize = std::str::from_utf8(&width_digits)
            .unwrap_or("")
            .parse()
            .unwrap_or(0);
        let mut prec: Option<usize> = None;
        if it.peek() == Some(&b'.') {
            it.next();
            let mut prec_digits: Vec<u8> = Vec::new();
            while let Some(&d) = it.peek() {
                if d.is_ascii_digit() {
                    prec_digits.push(d);
                    it.next();
                } else {
                    break;
                }
            }
            prec = std::str::from_utf8(&prec_digits)
                .unwrap_or("")
                .parse()
                .ok();
        }
        let spec = it.next().unwrap_or(0);
        let arg = ctx.arg32(arg_idx)?;
        arg_idx += 1;
        let mut piece: Vec<u8> = match spec {
            b's' => {
                let s = ctx.memory_read_cstr(arg, 8192)?;
                match prec {
                    Some(p) => s.into_iter().take(p).collect(),
                    None => s,
                }
            }
            b'c' => vec![arg as u8],
            b'd' | b'i' => (arg as i32).to_string().into_bytes(),
            b'u' => arg.to_string().into_bytes(),
            b'x' => format!("{arg:x}").into_bytes(),
            b'X' => format!("{arg:X}").into_bytes(),
            _ => vec![b'%', spec],
        };
        if piece.len() < width {
            let pad = width - piece.len();
            let padch = if zero && !left { b'0' } else { b' ' };
            if left {
                piece.resize(piece.len() + pad, padch);
            } else {
                let mut p = vec![padch; pad];
                p.append(&mut piece);
                piece = p;
            }
        }
        result.extend_from_slice(&piece);
    }
    let len = result.len() as u32;
    ctx.memory_write_buf(out, &result)?;
    ctx.memory_write_buf(out.wrapping_add(len), &[0])?;
    Ok(len)
}

/// HWND falso do diálogo modal headless (distinto do hook `0xC001`).
const DIALOG_HWND: u32 = 0x0000_C002;

/// `DialogBoxParamA(hInstance, lpTemplateName, hWndParent, lpDialogFunc, dwInitParam)`:
/// diálogo modal SEM UI (o emulador é headless). Chama o proc do jogo com
/// WM_INITDIALOG e depois simula o usuário pressionando "Start Game"
/// (WM_COMMAND/IDOK). O proc chama `EndDialog`, que registra o resultado;
/// devolvemos esse resultado (1 = IDOK se o proc não terminou o diálogo).
/// (Antz Extreme Racing: diálogo 101 "Supersonic Presents:" — escolha de
/// placa/modo de vídeo; sem isso o boot parava em `UnimplementedImport`.)
fn dialog_box_param_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let proc = ctx.arg32(3)?;
    let init_param = ctx.arg32(4)?;
    const WM_INITDIALOG: u32 = 0x110;
    const WM_COMMAND: u32 = 0x111;
    const IDOK: u32 = 1;
    if proc != 0 {
        ctx.call_guest(proc, &[DIALOG_HWND, WM_INITDIALOG, 0, init_param])?;
        ctx.call_guest(proc, &[DIALOG_HWND, WM_COMMAND, IDOK, 0])?;
    }
    Ok(ctx.dialog_result().unwrap_or(IDOK))
}

/// `EndDialog(hDlg, nResult)`: encerra o diálogo modal; o resultado fica
/// guardado para `DialogBoxParamA` devolver. Devolve TRUE.
fn end_dialog(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let result = ctx.arg32(1)?;
    ctx.set_dialog_result(result);
    Ok(1)
}

/// `SendDlgItemMessageA(hDlg, nIDDlgItem, Msg, wParam, lParam)`: controles
/// de diálogo não são janelas reais aqui — devolve valores plausíveis para
/// os combos do diálogo de setup (CB_GETCURSEL=0 = primeiro item,
/// CB_GETCOUNT=1, CB_ADDSTRING=0).
fn send_dlg_item_message_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let msg = ctx.arg32(2)?;
    let wparam = ctx.arg32(3)?;
    let lparam = ctx.arg32(4)?;
    const CB_ADDSTRING: u32 = 0x143;
    const CB_GETCOUNT: u32 = 0x146;
    const CB_GETCURSEL: u32 = 0x147;
    const CB_GETLBTEXT: u32 = 0x148;
    const CB_SETCURSEL: u32 = 0x14E;
    const CB_RESETCONTENT: u32 = 0x14B;
    const BM_GETCHECK: u32 = 0xF0;
    const BM_SETCHECK: u32 = 0xF1;
    const WM_GETTEXT: u32 = 0x0D;
    const WM_SETTEXT: u32 = 0x0C;
    Ok(match msg {
        CB_GETCURSEL => 0,
        CB_GETCOUNT => 1,
        CB_ADDSTRING | CB_SETCURSEL | CB_RESETCONTENT | BM_GETCHECK | BM_SETCHECK => 0,
        CB_GETLBTEXT => {
            if lparam != 0 {
                ctx.memory_write_buf(lparam, &[0])?;
            }
            0
        }
        WM_GETTEXT => {
            if lparam != 0 && wparam > 0 {
                ctx.memory_write_buf(lparam, &[0])?;
            }
            0
        }
        WM_SETTEXT => 1,
        _ => 0,
    })
}

/// `SetFocus(hWnd)`: devolve o próprio HWND (não há foco real).
fn set_focus(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(ctx.arg32(0)?)
}

/// `EnableWindow(hWnd, bEnable)`: devolve TRUE (não há janela real).
fn enable_window(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

/// `SetActiveWindow(hWnd)`: devolve o HWND ativo anterior (a janela
/// principal, ou 0 se ainda não criada).
fn set_active_window(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(ctx.main_hwnd())
}

/// `GetFocus()`: devolve o HWND com foco (a janela principal, ou 0).
fn get_focus(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(ctx.main_hwnd())
}

fn get_last_active_popup(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(ctx.main_hwnd())
}

fn get_window_text_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

fn set_window_text_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn get_parent(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

fn is_window(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn get_dlg_item(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

fn set_foreground_window(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn bring_window_to_top(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn get_key_state(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(auto_key_state(ctx.arg32(0)?))
}

fn get_async_key_state(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(auto_key_state(ctx.arg32(0)?))
}

/// `SetWindowsHookExA(idHook, lpfn, hmod, dwThreadId)`: instala um hook de
/// teclado/mouse. O emulador não tem um loop de hooks do Windows — o
/// teclado chega via DirectInput/WM_KEYDOWN — então devolvemos um HHOOK
/// falso não-nulo para o jogo seguir como se o hook estivesse instalado.
/// O proc do jogo nunca é chamado pelo emulador.
/// (Antz Extreme Racing instala WH_KEYBOARD_LL (13) ou WH_KEYBOARD (2)
/// no WinMain; sem isso o run abortava em `UnimplementedImport`.)
fn set_windows_hook_ex_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0000_C001)
}

/// `UnhookWindowsHookEx(hhk)`: remove o hook. Aceita o handle falso.
fn unhook_windows_hook_ex(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

/// `CallNextHookEx(hhk, nCode, wParam, lParam)`: passa o evento ao próximo
/// hook da cadeia. O proc do jogo nunca roda aqui; devolve 0.
fn call_next_hook_ex(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

/// Estado de tecla para `GetKeyState`/`GetAsyncKeyState`.
///
/// Com `EMU_AUTOENTER`, a tecla ENTER (`VK_RETURN=0x0D`) é reportada como
/// pressionada em pulsos, para avançar telas de "pressione uma tecla" (intro/
/// menu) sem input real. Sem a variável, nenhuma tecla está pressionada.
fn auto_key_state(vk: u32) -> u32 {
    if std::env::var("EMU_AUTOENTER").is_err() || vk != 0x0D {
        return 0;
    }
    use std::sync::atomic::{AtomicU32, Ordering};
    static PULSE: AtomicU32 = AtomicU32::new(0);
    // Pressiona por 8 leituras a cada 256 (~1% do tempo). O bit 0x8000 indica
    // pressionada; o bit 0x1 indica que foi pressionada desde a última leitura.
    let n = PULSE.fetch_add(1, Ordering::Relaxed);
    if n % 256 < 8 {
        0x8000
    } else {
        0
    }
}

fn screen_to_client(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn get_sys_color(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0000_0000) // preto
}

fn set_cursor(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

fn find_window_a(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0)
}

fn get_desktop_window(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(0x0000_0001)
}

fn end_paint(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn dispatch_message(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // MSG* é o arg0 de DispatchMessageA.
    let msg = ctx.arg32(0)?;
    if msg == 0 {
        return Ok(0);
    }
    let hwnd = ctx.memory_read_u32(msg)?;
    let message = ctx.memory_read_u32(msg + 4)?;
    let wparam = ctx.memory_read_u32(msg + 8)?;
    let lparam = ctx.memory_read_u32(msg + 12)?;
    let r = ctx.call_wndproc(hwnd, message, wparam, lparam)?;
    Ok(r)
}

fn peek_message_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static AUTOENTER: AtomicU32 = AtomicU32::new(0);
    // PeekMessageA(lpMsg, hWnd, wMsgFilterMin, wMsgFilterMax, wRemoveMsg)
    let msg = ctx.arg32(0)?;
    let remove = ctx.arg32(4)?;
    // Modo de teste: injeta ENTER periodicamente para pular a intro/menu.
    // A injeção POSTA na fila (em vez de escrever direto na struct), para
    // sobreviver ao par Peek+Get do RenderWare: o Peek com PM_NOREMOVE
    // espia sem consumir, e o GetMessage devolve a mensagem real.
    if std::env::var("EMU_AUTOENTER").is_ok() {
        let n = AUTOENTER.fetch_add(1, Ordering::Relaxed);
        if n % 256 == 200 {
            ctx.post_msg(ctx.main_hwnd(), 0x0100, 0x0D, 0); // WM_KEYDOWN VK_RETURN
        }
    }
    // wRemoveMsg: PM_REMOVE (1) tira da fila, PM_NOREMOVE (0) só espia.
    // Antes o handler ignorava o flag e SEMPRE tirava — com PM_NOREMOVE a
    // mensagem era consumida pelo Peek e perdida para o GetMessage, e o
    // DispatchMessage só despachava WM_NULL (o menu do Antz nunca abria).
    // (Os filtros wMsgFilterMin/Max continuam ignorados, como antes: o
    // loop do RenderWare usa 0,0 — todas as mensagens.)
    let next = if remove != 0 { ctx.pop_msg() } else { ctx.peek_msg() };
    let Some((hwnd, message, wparam, lparam)) = next else {
        return Ok(0); // nada na fila
    };
    if msg != 0 {
        ctx.memory_write_u32(msg, hwnd)?;
        ctx.memory_write_u32(msg + 4, message)?;
        ctx.memory_write_u32(msg + 8, wparam)?;
        ctx.memory_write_u32(msg + 12, lparam)?;
        ctx.memory_write_u32(msg + 16, 0)?; // time
        ctx.memory_write_u32(msg + 20, 0)?; // pt.x
        ctx.memory_write_u32(msg + 24, 0)?; // pt.y
    }
    Ok(1)
}

fn get_message_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // GetMessageA(lpMsg, hWnd, wMsgFilterMin, wMsgFilterMax): devolve a
    // próxima mensagem REAL da fila. Antes sempre devolvia um WM_NULL
    // falso — a mensagem que o PeekMessage tinha consumido era perdida e o
    // DispatchMessage só despachava WM_NULL (o menu do Antz nunca abria).
    // Fila vazia: WM_NULL + yield (o GetMessage real bloquearia até chegar
    // uma mensagem; aqui ceder a vez mantém o loop vivo e as threads do
    // engine rodam). WM_QUIT (0x0012): escreve a struct e devolve 0 — é o
    // sinal de fim do loop no Win32 real.
    let msg = ctx.arg32(0)?;
    let Some((hwnd, message, wparam, lparam)) = ctx.pop_msg() else {
        if msg != 0 {
            let hwnd = ctx.main_hwnd();
            ctx.memory_write_u32(msg, hwnd)?; // hwnd
            ctx.memory_write_u32(msg + 4, 0)?; // message = WM_NULL
            ctx.memory_write_u32(msg + 8, 0)?; // wParam
            ctx.memory_write_u32(msg + 12, 0)?; // lParam
            ctx.memory_write_u32(msg + 16, 0)?; // time
            ctx.memory_write_u32(msg + 20, 0)?; // pt.x
            ctx.memory_write_u32(msg + 24, 0)?; // pt.y
        }
        ctx.request_yield();
        return Ok(1);
    };
    if msg != 0 {
        ctx.memory_write_u32(msg, hwnd)?;
        ctx.memory_write_u32(msg + 4, message)?;
        ctx.memory_write_u32(msg + 8, wparam)?;
        ctx.memory_write_u32(msg + 12, lparam)?;
        ctx.memory_write_u32(msg + 16, 0)?; // time
        ctx.memory_write_u32(msg + 20, 0)?; // pt.x
        ctx.memory_write_u32(msg + 24, 0)?; // pt.y
    }
    if message == 0x0012 {
        // WM_QUIT
        return Ok(0);
    }
    Ok(1)
}

fn translate_message(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn post_quit_message(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // PostQuitMessage(nExitCode): enfileira WM_QUIT; o GetMessage devolve
    // 0 quando o retira, encerrando o loop. Antes era no-op (nunca postava).
    let code = ctx.arg32(0)?;
    ctx.post_msg(ctx.main_hwnd(), 0x0012, code, 0); // WM_QUIT
    Ok(0)
}

fn post_message_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `PostMessageA(hwnd, msg, wparam, lparam)`: enfileira a mensagem para o
    // loop de mensagens entregar via `PeekMessageA` e `DispatchMessageA`. Antes
    // era no-op, o que engolia notificações que o jogo posta para si mesmo.
    let hwnd = ctx.arg32(0)?;
    let msg = ctx.arg32(1)?;
    let wparam = ctx.arg32(2)?;
    let lparam = ctx.arg32(3)?;
    let hwnd = if hwnd != 0 { hwnd } else { ctx.main_hwnd() };
    ctx.post_msg(hwnd, msg, wparam, lparam);
    Ok(1)
}

fn send_message_a(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    // `SendMessageA(hwnd, msg, wparam, lparam)`: entrega imediatamente ao
    // `WndProc` (comportamento síncrono). Também pode ser `HWND_BROADCAST` (0xffff).
    let hwnd = ctx.arg32(0)?;
    let msg = ctx.arg32(1)?;
    let wparam = ctx.arg32(2)?;
    let lparam = ctx.arg32(3)?;
    let hwnd = if hwnd != 0 { hwnd } else { ctx.main_hwnd() };
    ctx.call_wndproc(hwnd, msg, wparam, lparam)
}

fn f(name: &'static str, stack_args: u32, handler: HleHandler) -> HleFunction {
    HleFunction {
        dll: "user32.dll",
        name,
        convention: CallingConvention::Stdcall,
        stack_args,
        handler,
    }
}

/// Módulo HLE de user32.
pub fn module() -> HleModule {
    HleModule {
        dll: "user32.dll",
        functions: vec![
            f("GetActiveWindow", 0, get_active_window),
            f("GetForegroundWindow", 0, get_foreground_window),
            f("RegisterClassA", 1, register_class_a),
            f("RegisterClassExA", 1, register_class_ex_a),
            f("CreateWindowExA", 12, create_window_ex_a),
            f("DestroyWindow", 1, destroy_window),
            f("DefWindowProcA", 4, def_window_proc),
            f("GetClientRect", 2, get_client_rect),
            f("GetWindowRect", 2, get_window_rect),
            f("AdjustWindowRect", 3, adjust_window_rect),
            f("AdjustWindowRectEx", 4, adjust_window_rect_ex),
            f("GetSystemMetrics", 1, get_system_metrics),
            f("EnumDisplaySettingsA", 3, enum_display_settings_a),
            f("ChangeDisplaySettingsA", 2, change_display_settings_a),
            f("ShowWindow", 2, show_window),
            f("UpdateWindow", 1, update_window),
            f("InvalidateRect", 3, invalidate_rect),
            f("ValidateRect", 2, validate_rect),
            f("GetWindowLongA", 2, get_window_long_a),
            f("SetWindowLongA", 3, set_window_long_a),
            f("GetCursorPos", 1, get_cursor_pos),
            f("SetCursorPos", 2, set_cursor_pos),
            f("ClientToScreen", 2, client_to_screen),
            f("MessageBoxA", 4, message_box_a),
            f("ShowCursor", 1, show_cursor),
            f("SetCapture", 1, set_capture),
            f("ReleaseCapture", 0, release_dc),
            f("GetMenu", 1, get_menu),
            f("CharUpperA", 1, char_upper_a),
            f("MapVirtualKeyA", 2, map_virtual_key_a),
            f("SystemParametersInfoA", 4, system_parameters_info_a),
            f("PtInRect", 2, pt_in_rect),
            f("SetWindowPos", 7, set_window_pos),
            f("MoveWindow", 6, move_window),
            f("IsIconic", 1, is_iconic),
            f("LoadIconA", 2, load_icon_a),
            f("LoadCursorA", 2, load_cursor_a),
            f("LoadBitmapA", 2, load_bitmap_a),
            // GDI mínimo
            f("GetDC", 1, get_dc),
            f("ReleaseDC", 2, release_dc),
            f("FillRect", 3, fill_rect),
            f("SetRect", 5, set_rect),
            f("GetStockObject", 1, get_stock_object),
            f("wsprintfW", 0, wsprintf_w),
            f("wsprintfA", 0, wsprintf_a),
            f("GetLastActivePopup", 1, get_last_active_popup),
            f("GetWindowTextA", 3, get_window_text_a),
            f("SetWindowTextA", 2, set_window_text_a),
            f("GetParent", 1, get_parent),
            f("IsWindow", 1, is_window),
            f("GetDlgItem", 2, get_dlg_item),
            f("SetForegroundWindow", 1, set_foreground_window),
            f("BringWindowToTop", 1, bring_window_to_top),
            f("GetKeyState", 1, get_key_state),
            f("GetAsyncKeyState", 1, get_async_key_state),
            f("SetWindowsHookExA", 4, set_windows_hook_ex_a),
            f("UnhookWindowsHookEx", 1, unhook_windows_hook_ex),
            f("CallNextHookEx", 4, call_next_hook_ex),
            f("DialogBoxParamA", 5, dialog_box_param_a),
            f("EndDialog", 2, end_dialog),
            f("SendDlgItemMessageA", 5, send_dlg_item_message_a),
            f("SetFocus", 1, set_focus),
            f("EnableWindow", 2, enable_window),
            f("SetActiveWindow", 1, set_active_window),
            f("GetFocus", 0, get_focus),
            f("ScreenToClient", 2, screen_to_client),
            f("GetSysColor", 1, get_sys_color),
            f("SetCursor", 1, set_cursor),
            f("FindWindowA", 2, find_window_a),
            f("GetDesktopWindow", 0, get_desktop_window),
            f("EndPaint", 2, end_paint),
            f("DispatchMessageA", 1, dispatch_message),
            f("PeekMessageA", 5, peek_message_a),
            f("GetMessageA", 4, get_message_a),
            f("TranslateMessage", 1, translate_message),
            f("PostQuitMessage", 1, post_quit_message),
            f("PostMessageA", 4, post_message_a),
            f("SendMessageA", 4, send_message_a),
            f("GetMessageW", 4, get_message_a),
            f("PeekMessageW", 5, peek_message_a),
        ],
    }
}

/// Módulo HLE de gdi32 (mínimo).
pub fn gdi_module() -> HleModule {
    HleModule {
        dll: "gdi32.dll",
        functions: vec![
            HleFunction {
                dll: "gdi32.dll",
                name: "GetStockObject",
                convention: CallingConvention::Stdcall,
                stack_args: 1,
                handler: get_stock_object,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "GetDeviceCaps",
                convention: CallingConvention::Stdcall,
                stack_args: 2,
                handler: get_device_caps,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "DescribePixelFormat",
                convention: CallingConvention::Stdcall,
                stack_args: 4,
                handler: describe_pixel_format,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "ChoosePixelFormat",
                convention: CallingConvention::Stdcall,
                stack_args: 2,
                handler: choose_pixel_format,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "SetPixelFormat",
                convention: CallingConvention::Stdcall,
                stack_args: 3,
                handler: set_pixel_format,
            },
            HleFunction {
                dll: "gdi32.dll",
                name: "SwapBuffers",
                convention: CallingConvention::Stdcall,
                stack_args: 1,
                handler: swap_buffers,
            },
        ],
    }
}

/// `DescribePixelFormat(hdc, ipfd, nbytes, ppfd)`: preenche um
/// PIXELFORMATDESCRIPTOR mínimo (32bpp, double-buffer, OpenGL) e devolve
/// o número de formatos (1). O Batman usa na inicialização OpenGL.
fn describe_pixel_format(ctx: &mut dyn HleContext) -> EmuResult<u32> {
    let nbytes = ctx.arg32(2)?;
    let ppfd = ctx.arg32(3)?;
    if ppfd != 0 && nbytes >= 40 {
        let mut pfd = [0u8; 40];
        pfd[0] = 40;
        pfd[1] = 1;
        pfd[4] = 0x25; // DRAW_TO_WINDOW | SUPPORT_OPENGL | DOUBLEBUFFER
        pfd[9] = 32; // cColorBits
        pfd[24] = 24; // cDepthBits
        ctx.memory_write_buf(ppfd, &pfd)?;
    }
    Ok(1)
}

fn choose_pixel_format(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn set_pixel_format(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn swap_buffers(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(1)
}

fn get_device_caps(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
    Ok(32)
}

/// Constante pública para o `emu-core` (HINSTANCE sintético).
pub const MAIN_HINSTANCE: u32 = HINSTANCE;
