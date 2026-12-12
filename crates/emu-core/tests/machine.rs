//! Testes de integração do `Machine`: monta um pequeno programa x86 à mão na
//! memória do guest e verifica o resultado. Não depende de PE.

use emu_api::cpu::{CpuBackend, Registers, StepResult};
use emu_api::memory::GuestMemory;

fn write_code(m: &mut emu_core::Machine, base: u32, code: &[u8]) {
    m.mem
        .map_region(
            base,
            0x1000,
            emu_api::memory::perms::READ
                | emu_api::memory::perms::WRITE
                | emu_api::memory::perms::EXEC,
        )
        .unwrap();
    m.mem.write(base, code).unwrap();
}

#[test]
fn soma_e_sai() {
    let mut m = emu_core::Machine::new().unwrap();
    // mov eax, 40 ; add eax, 2 ; push eax ; call exit  => mas sem exit real.
    // Usamos um endereço de retorno sentinela e HLT.
    //   mov eax, 40   -> b8 28 00 00 00
    //   add eax, 2    -> 83 c0 02
    //   hlt           -> f4
    let code = [0xB8, 0x28, 0x00, 0x00, 0x00, 0x83, 0xC0, 0x02, 0xF4];
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, 0x0030_0800);

    let res = m.run(1000).unwrap();
    assert_eq!(res, StepResult::Exit(0));
    assert_eq!(m.regs.eax, 42);
}

#[test]
fn get_version_returns_xp_dword() {
    // `GetVersion()` não recebe argumentos: devolve o DWORD 0x0A28_0105
    // (XP 5.1.2600) em eax e só desempilha o endereço de retorno.
    // Regressão: o handler era compartilhado com `GetVersionExA` e lia
    // arg0 como ponteiro de struct — com arg0 = 0, a leitura em
    // 0x00000000 abortava o run na primeira chamada (Antz travava no
    // entry point; o `insn` impresso era o teto do budget, não o real).
    let mut m = emu_core::Machine::new().unwrap();
    let thunk = m.thunks.register("kernel32.dll", "GetVersion");
    // call thunk ; hlt
    let rel = (thunk as i64 - (0x1000 + 5) as i64) as i32;
    let mut code = vec![0xE8u8];
    code.extend_from_slice(&rel.to_le_bytes());
    code.push(0xF4);
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, 0x0030_0800);
    let res = m.run(1000).unwrap();
    assert_eq!(res, StepResult::Exit(0));
    assert_eq!(m.regs.eax, 0x0A28_0105);
    // stdcall com 0 args: só o endereço de retorno foi desempilhado.
    assert_eq!(m.regs.esp, 0x0030_0800);
}

#[test]
fn get_version_ex_a_fills_struct() {
    // `GetVersionExA(&OSVERSIONINFOA)`: devolve != 0 e preenche major 5,
    // minor 1, build 2600, platform 2 (NT).
    let mut m = emu_core::Machine::new().unwrap();
    let thunk = m.thunks.register("kernel32.dll", "GetVersionExA");
    // push 0x00301000 ; call thunk ; hlt
    let rel = (thunk as i64 - (0x1000 + 10) as i64) as i32;
    let mut code = vec![0x68u8, 0x00, 0x10, 0x30, 0x00, 0xE8];
    code.extend_from_slice(&rel.to_le_bytes());
    code.push(0xF4);
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x3000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    // OSVERSIONINFOA com dwOSVersionInfoSize = 276.
    m.mem.write_u32(0x0030_1000, 276).unwrap();
    m.start(0x1000, 0x0030_0800);
    let res = m.run(1000).unwrap();
    assert_eq!(res, StepResult::Exit(0));
    assert_eq!(m.regs.eax, 1);
    assert_eq!(m.mem.read_u32(0x0030_1004).unwrap(), 5); // major
    assert_eq!(m.mem.read_u32(0x0030_1008).unwrap(), 1); // minor
    assert_eq!(m.mem.read_u32(0x0030_100c).unwrap(), 2600); // build
    assert_eq!(m.mem.read_u32(0x0030_1010).unwrap(), 2); // platform NT
    assert_eq!(m.regs.esp, 0x0030_0800);
}

#[test]
fn cmdline_args_appended_to_guest_command_line() {
    // `EMU_CMDLINE` (campo `cmdline_args`): os argumentos vão para a linha
    // de comando do guest após o caminho do exe, entre aspas. Jogos como o
    // Antz exigem um `-C<n>` e saem com 123 sem ele.
    let mut m = emu_core::Machine::new().unwrap();
    m.cmdline_args = "-C3".to_string();
    let code = [0xF4u8]; // hlt
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, 0x0030_0800);
    let mut bytes = Vec::new();
    let mut p = m.cmd_line_ptr;
    loop {
        let b = m.mem.read_u8(p).unwrap();
        if b == 0 {
            break;
        }
        bytes.push(b);
        p += 1;
    }
    assert_eq!(
        String::from_utf8(bytes).unwrap(),
        "\"C:\\game\\game.exe\" -C3"
    );
}

#[test]
fn set_windows_hook_ex_a_installs_and_unhooks() {
    // O Antz instala WH_KEYBOARD_LL (13) ou WH_KEYBOARD (2) no WinMain;
    // sem o handler o run abortava em `UnimplementedImport`. O emulador
    // não tem loop de hooks — o hook é registrado (handle único, a
    // partir de 0xC001) e o Unhook valida o handle; o proc do jogo nunca
    // é chamado.
    let mut m = emu_core::Machine::new().unwrap();
    m.mem
        .map_region(
            0x0030_0000,
            0x3000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, 0x0030_0000);
    // Pilha: [ret][idHook][lpfn][hmod][dwThreadId]
    let mut call = |m: &mut emu_core::Machine, name: &str, args: &[u32]| -> u32 {
        let mut sp = 0x0030_0000u32;
        for &v in args.iter().rev() {
            sp -= 4;
            m.mem.write_u32(sp, v).unwrap();
        }
        sp -= 4;
        m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
        m.regs.esp = sp;
        let f = m.hle.resolve("user32.dll", name).unwrap().handler;
        f(m).unwrap()
    };
    let h1 = call(&mut m, "SetWindowsHookExA", &[2, 0x0040_1000, 0, 0]);
    assert_eq!(h1, 0x0000_C001);
    let h2 = call(&mut m, "SetWindowsHookExA", &[13, 0x0040_2000, 0, 0]);
    assert_eq!(h2, 0x0000_C002);
    assert_ne!(h1, h2);
    assert_eq!(call(&mut m, "UnhookWindowsHookEx", &[h1]), 1);
    assert_eq!(call(&mut m, "UnhookWindowsHookEx", &[h1]), 0);
    assert_eq!(call(&mut m, "UnhookWindowsHookEx", &[0x9999]), 0);
    assert_eq!(call(&mut m, "CallNextHookEx", &[h2, 0, 0, 0]), 0);
    assert_eq!(call(&mut m, "UnhookWindowsHookEx", &[h2]), 1);
}

#[test]
fn wsprintf_a_formats() {
    // wsprintfA(out, fmt, ...) formata %d %s %c %u %x %% com largura.
    let mut m = emu_core::Machine::new().unwrap();
    let code = [0x90u8]; // nop
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x3000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.mem.write(0x0030_1000, b"hi\0").unwrap();
    m.mem
        .write(0x0030_1100, b"x=%d s=%s c=%c u=%u h=%08x %% done\0")
        .unwrap();
    m.start(0x1000, 0x0030_0000);
    // Pilha: [ret][out][fmt][42]["hi"]['A'][7][0xAB]
    let mut sp = 0x0030_0000u32;
    for v in [0xABu32, 7, b'A' as u32, 0x0030_1000, 42, 0x0030_1100, 0x0030_2000] {
        sp -= 4;
        m.mem.write_u32(sp, v).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let f = m.hle.resolve("user32.dll", "wsprintfA").unwrap().handler;
    let ret = f(&mut m).unwrap();
    let mut bytes = Vec::new();
    let mut p = 0x0030_2000u32;
    loop {
        let b = m.mem.read_u8(p).unwrap();
        if b == 0 {
            break;
        }
        bytes.push(b);
        p += 1;
    }
    let s = String::from_utf8(bytes).unwrap();
    assert_eq!(s, "x=42 s=hi c=A u=7 h=000000ab % done");
    assert_eq!(ret, s.len() as u32);
}

#[test]
fn wsprintf_a_copia_bytes_nao_ascii_sem_expandir() {
    // Regressão (Antz, ao carregar o .trk): a tabela SFX 0xb45d40 tem as
    // entradas 21/22 sem preencher (0xCC, stack fill do jogo) porque o
    // .trk skatebd0.trk tem só 1 SFX tipo 5 e o reorder espera 3; o loop
    // 0x4baaec usa a entrada como formato do wsprintfA (49 bytes: 48x
    // 0xCC + 'Z'). A versão anterior convertia o formato com
    // `String::from_utf8_lossy`, expandindo cada 0xCC para os 3 bytes
    // UTF-8 do U+FFFD (EF BD BF) — a saída virava 145 bytes e estourava
    // o buffer de 64 bytes do jogo, corrompendo o contador do loop e
    // faltando em 0x82b0ce98. No Windows real o wsprintfA é byte a byte
    // (ANSI): 49 bytes entram, 49 bytes saem, sem estouro.
    let mut m = emu_core::Machine::new().unwrap();
    let code = [0x90u8]; // nop
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x3000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    // Buffer de saída de 64 bytes + guarda, pré-preenchidos com 0xAA.
    let out = 0x0030_2000u32;
    for p in out..out + 0x80 {
        m.mem.write_u8(p, 0xAA).unwrap();
    }
    // Formato lixo do Antz: 48x 0xCC + 'Z' (49 bytes).
    let mut fmt = vec![0xCCu8; 48];
    fmt.push(b'Z');
    fmt.push(0);
    m.mem.write(0x0030_1100, &fmt).unwrap();
    m.start(0x1000, 0x0030_0000);
    // Pilha: [ret][out][fmt]
    let mut sp = 0x0030_0000u32;
    for v in [0x0030_1100u32, out] {
        sp -= 4;
        m.mem.write_u32(sp, v).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let f = m.hle.resolve("user32.dll", "wsprintfA").unwrap().handler;
    let ret = f(&mut m).unwrap();
    assert_eq!(ret, 49);
    // Saída byte a byte, sem expansão.
    let mut bytes = Vec::new();
    for p in out..out + 49 {
        bytes.push(m.mem.read_u8(p).unwrap());
    }
    assert_eq!(bytes, fmt[..49]);
    // NUL terminador e resto do buffer + guarda intactos (sem estouro).
    assert_eq!(m.mem.read_u8(out + 49).unwrap(), 0);
    for p in out + 50..out + 0x80 {
        assert_eq!(m.mem.read_u8(p).unwrap(), 0xAA, "estouro em {p:#x}");
    }
    // %s com argumento não-ASCII também é byte a byte.
    let mut fmt2 = b"s=%s\0".to_vec();
    m.mem.write(0x0030_1100, &fmt2).unwrap();
    let mut arg = vec![0xCCu8; 4];
    arg.push(0);
    m.mem.write(0x0030_1200, &arg).unwrap();
    for p in out..out + 0x80 {
        m.mem.write_u8(p, 0xAA).unwrap();
    }
    let mut sp = 0x0030_0000u32;
    for v in [0x0030_1200u32, 0x0030_1100, out] {
        sp -= 4;
        m.mem.write_u32(sp, v).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let ret = f(&mut m).unwrap();
    assert_eq!(ret, 6); // "s=" + 4x 0xCC
    let mut bytes = Vec::new();
    for p in out..out + 6 {
        bytes.push(m.mem.read_u8(p).unwrap());
    }
    assert_eq!(bytes, vec![b's', b'=', 0xCC, 0xCC, 0xCC, 0xCC]);
    assert_eq!(m.mem.read_u8(out + 6).unwrap(), 0);
    // %c com byte não-ASCII sai como 1 byte, não 2 (UTF-8 de U+00CC).
    fmt2 = b"[%c]\0".to_vec();
    m.mem.write(0x0030_1100, &fmt2).unwrap();
    for p in out..out + 0x80 {
        m.mem.write_u8(p, 0xAA).unwrap();
    }
    let mut sp = 0x0030_0000u32;
    for v in [0xCCu32, 0x0030_1100, out] {
        sp -= 4;
        m.mem.write_u32(sp, v).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let ret = f(&mut m).unwrap();
    assert_eq!(ret, 3);
    let mut bytes = Vec::new();
    for p in out..out + 3 {
        bytes.push(m.mem.read_u8(p).unwrap());
    }
    assert_eq!(bytes, vec![b'[', 0xCC, b']']);
    assert_eq!(m.mem.read_u8(out + 3).unwrap(), 0);
}

#[test]
fn lstrcat_a_concatena_e_lstrcpy_a_copia() {
    // Regressão (Antz, ao carregar o .trk da pista): o jogo monta
    // caminhos com `lstrcatA`/`lstrcpyA` e o run abortava com
    // `UnimplementedImport KERNEL32.dll!lstrcatA`.
    let mut m = emu_core::Machine::new().unwrap();
    let code = [0x90u8]; // nop
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x3000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    // lstrcatA(dst="C:\game\", src="track.trk") -> "C:\game\track.trk".
    m.mem.write(0x0030_2000, b"C:\\game\\\0").unwrap();
    m.mem.write(0x0030_1000, b"track.trk\0").unwrap();
    m.start(0x1000, 0x0030_0000);
    let mut sp = 0x0030_0000u32;
    for v in [0x0030_1000u32, 0x0030_2000] {
        sp -= 4;
        m.mem.write_u32(sp, v).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let f = m.hle.resolve("kernel32.dll", "lstrcatA").unwrap().handler;
    let ret = f(&mut m).unwrap();
    assert_eq!(ret, 0x0030_2000);
    let mut bytes = Vec::new();
    let mut p = 0x0030_2000u32;
    loop {
        let b = m.mem.read_u8(p).unwrap();
        if b == 0 {
            break;
        }
        bytes.push(b);
        p += 1;
    }
    assert_eq!(String::from_utf8(bytes).unwrap(), "C:\\game\\track.trk");
    // lstrcpyA(dst, src="hello") -> "hello".
    m.mem.write(0x0030_2100, b"lixo\0").unwrap();
    m.mem.write(0x0030_1100, b"hello\0").unwrap();
    let mut sp = 0x0030_0000u32;
    for v in [0x0030_1100u32, 0x0030_2100] {
        sp -= 4;
        m.mem.write_u32(sp, v).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let f = m.hle.resolve("kernel32.dll", "lstrcpyA").unwrap().handler;
    let ret = f(&mut m).unwrap();
    assert_eq!(ret, 0x0030_2100);
    let mut bytes = Vec::new();
    let mut p = 0x0030_2100u32;
    loop {
        let b = m.mem.read_u8(p).unwrap();
        if b == 0 {
            break;
        }
        bytes.push(b);
        p += 1;
    }
    assert_eq!(String::from_utf8(bytes).unwrap(), "hello");
}

#[test]
fn dialog_box_param_a_headless() {
    // Diálogo modal headless: o proc guest é chamado com WM_INITDIALOG e
    // depois WM_COMMAND/IDOK; sem EndDialog o resultado é 1 (IDOK).
    let mut m = emu_core::Machine::new().unwrap();
    // proc: grava `msg` em 0x0030_2f00, devolve 1, ret 16 (stdcall, 4 args).
    let proc: [u8; 17] = [
        0x8B, 0x44, 0x24, 0x08, // mov eax,[esp+8]
        0xA3, 0x00, 0x2F, 0x30, 0x00, // mov [0x00302f00],eax
        0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax,1
        0xC2, 0x10, 0x00, // ret 16
    ];
    write_code(&mut m, 0x2000, &proc);
    let code = [0xF4u8]; // hlt
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x4000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, 0x0030_0000);
    // Pilha: [ret][hInstance][template=101][parent][proc=0x2000][init=0]
    let mut sp = 0x0030_0000u32;
    for v in [0u32, 0x2000, 0, 101, 0x0040_0000] {
        sp -= 4;
        m.mem.write_u32(sp, v).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let f = m
        .hle
        .resolve("user32.dll", "DialogBoxParamA")
        .unwrap()
        .handler;
    let ret = f(&mut m).unwrap();
    assert_eq!(ret, 1);
    assert_eq!(m.mem.read_u32(0x0030_2F00).unwrap(), 0x111); // último = WM_COMMAND
    // EndDialog registra o resultado para DialogBoxParamA devolver.
    let mut sp = 0x0030_0000u32;
    for v in [7u32, 0x0000_C002] {
        sp -= 4;
        m.mem.write_u32(sp, v).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    let f = m.hle.resolve("user32.dll", "EndDialog").unwrap().handler;
    assert_eq!(f(&mut m).unwrap(), 1);
    assert_eq!(m.dialog_result, Some(7));
    // SendDlgItemMessageA: estado real dos controles do diálogo
    // (round 8). Combo vazio: GETCOUNT 0, GETCURSEL CB_ERR (-1);
    // ADDSTRING anexa e devolve o índice (lParam inválido vira "").
    let f = m
        .hle
        .resolve("user32.dll", "SendDlgItemMessageA")
        .unwrap()
        .handler;
    for (msg, expected) in [(0x147u32, 0xFFFF_FFFFu32), (0x146, 0), (0x143, 0)] {
        let mut sp = 0x0030_0000u32;
        for v in [0u32, 0, msg, 1000, 0x0000_C002] {
            sp -= 4;
            m.mem.write_u32(sp, v).unwrap();
        }
        sp -= 4;
        m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
        m.regs.esp = sp;
        assert_eq!(f(&mut m).unwrap(), expected, "msg={msg:#x}");
    }
}

#[test]
fn heap_validate_returns_true() {
    // HeapValidate(hHeap, dwFlags, lpMem): lpMem==NULL valida o heap
    // inteiro (TRUE); um bloco vivo também é TRUE (round 6: a validação
    // é real — ponteiro desconhecido/liberado é FALSE, ver
    // `win32_heap_free.rs`).
    let mut m = emu_core::Machine::new().unwrap();
    m.mem
        .map_region(
            0x0030_0000,
            0x4000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, 0x0030_0000);
    let f = m
        .hle
        .resolve("kernel32.dll", "HeapValidate")
        .unwrap()
        .handler;
    // Pilha: [ret][hHeap][dwFlags][lpMem=0].
    let mut sp = 0x0030_0000u32;
    for v in [0u32, 0, 0] {
        sp -= 4;
        m.mem.write_u32(sp, v).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    assert_eq!(f(&mut m).unwrap(), 1);
}

#[test]
fn load_bitmap_a_cache_por_recurso() {
    // LoadBitmapA: mesmo recurso -> mesmo handle; outro recurso ->
    // outro handle (round 8: cache por (hInstance, nome)).
    let mut m = emu_core::Machine::new().unwrap();
    let f = m
        .hle
        .resolve("user32.dll", "LoadBitmapA")
        .unwrap()
        .handler;
    let mut call = |m: &mut emu_core::Machine, args: &[u32]| -> u32 {
        let mut sp = 0x0030_0000u32;
        for &v in args.iter().rev() {
            sp -= 4;
            m.mem.write_u32(sp, v).unwrap();
        }
        sp -= 4;
        m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
        m.regs.esp = sp;
        f(m).unwrap()
    };
    m.mem
        .map_region(
            0x0030_0000,
            0x3000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, 0x0030_0000);
    let b1 = call(&mut m, &[0x0040_0000, 101]);
    assert!(b1 >= 0x0001_3000, "bitmap={b1:#x}");
    assert_eq!(call(&mut m, &[0x0040_0000, 101]), b1);
    assert_ne!(call(&mut m, &[0x0040_0000, 102]), b1);
    assert_eq!(call(&mut m, &[0x0040_0000, 0]), 0); // nome nulo
}

#[test]
fn enable_window_tracks_state() {
    // EnableWindow(hwnd, bEnable): devolve TRUE quando a janela já estava
    // habilitada antes (0 quando já estava desabilitada); janelas nascem
    // habilitadas.
    let mut m = emu_core::Machine::new().unwrap();
    m.mem
        .map_region(
            0x0030_0000,
            0x3000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, 0x0030_0000);
    let mut call = |m: &mut emu_core::Machine, args: &[u32]| -> u32 {
        let mut sp = 0x0030_0000u32;
        for &v in args.iter().rev() {
            sp -= 4;
            m.mem.write_u32(sp, v).unwrap();
        }
        sp -= 4;
        m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
        m.regs.esp = sp;
        let f = m
            .hle
            .resolve("user32.dll", "EnableWindow")
            .unwrap()
            .handler;
        f(m).unwrap()
    };
    assert_eq!(call(&mut m, &[0x0001_0000, 1]), 1); // já habilitada
    assert_eq!(call(&mut m, &[0x0001_0000, 0]), 1); // estava habilitada
    assert_eq!(call(&mut m, &[0x0001_0000, 1]), 0); // estava desabilitada
    assert_eq!(call(&mut m, &[0x0001_0000, 1]), 1); // já habilitada
}

#[test]
fn set_active_window_returns_main_hwnd() {
    // SetActiveWindow(NULL): 0, sem mudar nada (round 8: o handler lê
    // o hwnd da pilha, então a pilha precisa existir).
    let mut m = emu_core::Machine::new().unwrap();
    m.mem
        .map_region(
            0x0030_0000,
            0x3000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, 0x0030_0000);
    let f = m
        .hle
        .resolve("user32.dll", "SetActiveWindow")
        .unwrap()
        .handler;
    let mut sp = 0x0030_0000u32;
    for &v in [0u32].iter().rev() {
        sp -= 4;
        m.mem.write_u32(sp, v).unwrap();
    }
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;
    assert_eq!(f(&mut m).unwrap(), 0);
}

#[test]
fn get_focus_returns_main_hwnd() {
    let mut m = emu_core::Machine::new().unwrap();
    let f = m
        .hle
        .resolve("user32.dll", "GetFocus")
        .unwrap()
        .handler;
    assert_eq!(f(&mut m).unwrap(), 0);
}

#[test]
fn call_hle_write_file() {
    let mut m = emu_core::Machine::new().unwrap();
    // Programa: WriteFile(stdout=0xF0000011, msg, 5, &written) e ret.
    //   push 0           68 00 00 00 00      (lpOverlapped)
    //   push 0x00400000  68 00 00 40 00      (lpNumberOfBytesWritten)
    //   push 5           6a 05               (nBytes=5)
    //   push 0x00400010  68 10 00 40 00      (buf)
    //   push 0xF0000011  68 11 00 00 F0      -- 0xF0000011 como imem precisa b8+push
    //   call thunk? Não: chamamos GetStdHandle via thunk é complexo aqui.
    // Simplificamos: chamamos o handler direto com a pilha preparada.
    let code = [0x90u8]; // nop
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x3000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.mem.write(0x0030_1000, b"hello").unwrap();
    m.mem.write(0x0030_2000, &0u32.to_le_bytes()).unwrap();
    m.start(0x1000, 0x0030_0000);

    // Monta a pilha como o guest faria para WriteFile(h,buf,n,&w,ov).
    // Layout final esperado (stdcall): [ret][h][buf][n][&w][ov]
    let mut sp = 0x0030_0000u32;
    // Empilha os argumentos de trás para frente.
    for v in [0u32, 0x0030_2000, 5, 0x0030_1000, 0xF000_0011] {
        sp -= 4;
        m.mem.write_u32(sp, v).unwrap();
    }
    // Endereço de retorno por último (fica no topo, menor endereço).
    sp -= 4;
    m.mem.write_u32(sp, 0xDEAD_BEEF).unwrap();
    m.regs.esp = sp;

    // Chama o handler HLE diretamente.
    let f = m.hle.resolve("kernel32.dll", "WriteFile").unwrap().handler;
    let ret = f(&mut m).unwrap();
    assert_eq!(ret, 1);
    assert_eq!(&m.stdout, b"hello");

    let _ = m.interp.name();
    let mut r = Registers::default();
    let _ = m.interp.step(&mut r, &mut m.mem);
}

#[test]
fn com_stdcall_this_na_pilha_com_outro_objeto_em_ecx() {
    // Regressão (Antz Extreme Racing, após o logo): o jogo chama
    // `IDirect3DDevice8:61` em `stdcall` — `this` empilhado como 1º
    // argumento — com a textura em `ecx` (`push tex; push stage; push dev;
    // call [vtable+0xf4]`). O `call_com` classificava como `thiscall`
    // porque `ecx` continha OUTRO objeto COM (a textura), usava o `this`
    // errado e limpava 1 argumento a menos: a pilha ficava 4 bytes
    // deslocada e o `ret` do helper pulava para 0 (`falha de memória em
    // 0x00000000`). Sem o fix o run aborta em `MemoryFault`; com o fix a
    // pilha volta equilibrada e a textura é ligada no stage 0.
    let mut m = emu_core::Machine::new().unwrap();
    let device = m
        .create_com_object("IDirect3DDevice8", emu_d3d8::IDIRECT3DDEVICE8, vec![0; 4])
        .unwrap();
    // data da textura: [w, h, níveis, fmt, gpu, válido, bits, bits_size].
    let texture = m
        .create_com_object(
            "IDirect3DTexture8",
            emu_d3d8::IDIRECT3DTEXTURE8,
            vec![64, 64, 1, 21, 0, 1, 0, 0],
        )
        .unwrap();

    // main (0x1000): xor ebp,ebp ; call f ; hlt
    // f (0x1008):    push ebp ; mov ebp,esp
    //                mov eax,device ; mov ecx,texture ; xor esi,esi
    //                push ecx ; push esi ; push eax
    //                mov edx,[eax] ; call [edx+0xf4]
    //                pop ebp ; ret
    let mut code = vec![0x31u8, 0xED, 0xE8, 0x01, 0x00, 0x00, 0x00, 0xF4];
    code.extend_from_slice(&[0x55, 0x89, 0xE5]);
    code.push(0xB8);
    code.extend_from_slice(&device.to_le_bytes());
    code.push(0xB9);
    code.extend_from_slice(&texture.to_le_bytes());
    code.extend_from_slice(&[
        0x31, 0xF6, // xor esi,esi
        0x51, // push ecx
        0x56, // push esi
        0x50, // push eax
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0xF4, 0x00, 0x00, 0x00, // call [edx+0xf4]
        0x5D, // pop ebp
        0xC3, // ret
    ]);
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    let stack_top = 0x0030_0800u32;
    m.start(0x1000, stack_top);

    let res = m.run(1000).unwrap();
    assert_eq!(res, StepResult::Exit(0));
    assert_eq!(m.regs.esp, stack_top);
    assert_eq!(m.bound_textures[0], Some(texture));
}

#[test]
fn device_present_limpa_4_args_como_o_d3d8_real() {
    // Regressão (Antz Extreme Racing, após o primeiro Present): o jogo
    // chama `IDirect3DDevice8:15` (`Present`) em `stdcall` com os 4 args
    // NULL + device (`push %ebp` ×4 + `push %eax`, 0x4f9a39–0x4f9a52) —
    // a assinatura real do D3D8 (`Present(src, dst, hwnd, dirty)`). O
    // handler do device limpava só 3 args e a pilha ficava 4 bytes
    // deslocada: o epílogo da função 0x4f97b0 (`pop edi/esi/ebp/ebx; ret`,
    // sem `leave`) desempilhava deslocado e o `ret` pulava para 0
    // (`falha de memória em 0x00000000`). Sem o fix o run aborta em
    // `MemoryFault`; com o fix a pilha volta equilibrada e o frame é
    // apresentado (a swap chain já limpava 4 — o device estava errado).
    let mut m = emu_core::Machine::new().unwrap();
    let device = m
        .create_com_object("IDirect3DDevice8", emu_d3d8::IDIRECT3DDEVICE8, vec![0; 4])
        .unwrap();

    // main (0x1000): xor ebp,ebp ; call f ; hlt
    // f (0x1008):    push ebx/ebp/esi/edi ; xor ebp,ebp
    //                mov eax,device ; push ebp ×4 ; push eax
    //                mov edx,[eax] ; call [edx+0x3c]
    //                pop edi/esi/ebp/ebx ; ret
    let mut code = vec![0x31u8, 0xED, 0xE8, 0x01, 0x00, 0x00, 0x00, 0xF4];
    code.extend_from_slice(&[
        0x53, // push ebx
        0x55, // push ebp
        0x56, // push esi
        0x57, // push edi
        0x31, 0xED, // xor ebp,ebp
    ]);
    code.push(0xB8);
    code.extend_from_slice(&device.to_le_bytes());
    code.extend_from_slice(&[
        0x55, // push ebp (dirty=NULL)
        0x55, // push ebp (hwnd=NULL)
        0x55, // push ebp (dst=NULL)
        0x55, // push ebp (src=NULL)
        0x50, // push eax (this=device)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x3C, 0x00, 0x00, 0x00, // call [edx+0x3c] (Present)
        0x5F, // pop edi
        0x5E, // pop esi
        0x5D, // pop ebp
        0x5B, // pop ebx
        0xC3, // ret
    ]);
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    let stack_top = 0x0030_0800u32;
    m.start(0x1000, stack_top);

    let res = m.run(1000).unwrap();
    assert_eq!(res, StepResult::Exit(0));
    assert_eq!(m.regs.esp, stack_top);
    assert_eq!(m.frames, 1);
    assert_eq!(m.counters.present, 1);
}

#[test]
fn call_com_com_pilha_rasa_nao_le_alem_do_topo() {
    // Regressão (d3d8test genérico, programa D3D8 mínimo sem código de
    // jogo): o `call_com` lia 8 args incondicionalmente da pilha. Com
    // `esp` perto do topo da pilha mapeada (0x200000), os slots além do
    // topo não existem e a leitura dava fault (`falha de memória em
    // 0x00200000 (Read)`) — no d3d8test, o CreateDevice com 6 args tinha
    // `args[6]` em 0x200000, e o BeginScene (0 args, thiscall) tinha
    // `[esp+4]` em 0x200000. Os 3 jogos nunca batiam nisso porque a
    // pilha deles é funda quando chamam COM.
    // O fix: slots fora da pilha mapeada viram 0 (o método só lê
    // `args[0..n]`, e os args reais estão sempre dentro da pilha; e 0
    // nunca é um objeto COM, então o `first` clampado não confunde a
    // heurística stdcall/thiscall).
    // O teste chama o BeginScene (slot 34, 0 args) duas vezes com a
    // pilha encostada no topo: em `stdcall` (f, `this` empilhado —
    // `args[2]` cai em 0x200000) e em `thiscall` (main, pilha vazia —
    // `[esp+4]` E `args[0]` caem em 0x200000). Sem o fix o run aborta
    // em `MemoryFault`; com o fix os dois BeginScene rodam e a pilha
    // volta equilibrada.
    let mut m = emu_core::Machine::new().unwrap();
    let device = m
        .create_com_object("IDirect3DDevice8", emu_d3d8::IDIRECT3DDEVICE8, vec![0; 4])
        .unwrap();

    // main (0x1000): xor ebp,ebp ; call f
    //                mov eax,device ; mov ecx,eax ; mov edx,[eax]
    //                call [edx+0x88] (BeginScene, thiscall) ; hlt
    // f (0x1017):    push ebp ; mov ebp,esp
    //                mov eax,device ; push eax
    //                mov edx,[eax] ; call [edx+0x88] (BeginScene, stdcall)
    //                pop ebp ; ret
    let mut code = vec![
        0x31, 0xED, // xor ebp,ebp
        0xE8, 0x10, 0x00, 0x00, 0x00, // call f (0x1017, rel32=0x10)
        0xB8, // mov eax,device
    ];
    code.extend_from_slice(&device.to_le_bytes());
    code.extend_from_slice(&[
        0x89, 0xC1, // mov ecx,eax
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x88, 0x00, 0x00, 0x00, // call [edx+0x88] (BeginScene, slot 34)
        0xF4, // hlt
        // f (0x1017):
        0x55, // push ebp
        0x89, 0xE5, // mov ebp,esp
        0xB8, // mov eax,device
    ]);
    code.extend_from_slice(&device.to_le_bytes());
    code.extend_from_slice(&[
        0x50, // push eax (this=device)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x88, 0x00, 0x00, 0x00, // call [edx+0x88] (BeginScene, slot 34)
        0x5D, // pop ebp
        0xC3, // ret
    ]);
    write_code(&mut m, 0x1000, &code);
    // Pilha de 4 KiB terminando exatamente em 0x200000 (nada mapeado
    // acima): o topo da pilha do d3d8test.
    m.mem
        .map_region(
            0x001f_f000,
            0x1000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    let stack_top = 0x0020_0000u32;
    m.start(0x1000, stack_top);

    let res = m.run(1000).unwrap();
    assert_eq!(res, StepResult::Exit(0));
    assert_eq!(m.regs.esp, stack_top);
    assert_eq!(m.counters.begin_scene, 2);
}

#[test]
fn get_device_caps_nao_transborda_o_buffer_de_caps() {
    // Regressão (Madagascar, após o DebugSetMute): o jogo chama
    // `IDirect3DDevice8:7` (`GetDeviceCaps`) com o buffer de caps no fundo
    // do frame de `0x52628c` (`[ebp-0xe8]`, 212 bytes = sizeof(D3DCAPS8)).
    // O handler zerava 256 bytes e transbordava 44 bytes por cima do
    // display mode, do out-param, do ebp salvo, do endereço de retorno e
    // dos argumentos — `arg4` (`[ebp+0x14]`) virava 0 e o loop da tabela
    // falhava em `mov (%ecx),%eax` (0x526315, `falha de memória em
    // 0x00000000`). Sem o fix as sentinelas logo após o offset 212 são
    // zeradas; com o fix elas ficam intactas e os campos de caps são
    // preenchidos.
    let mut m = emu_core::Machine::new().unwrap();
    let device = m
        .create_com_object("IDirect3DDevice8", emu_d3d8::IDIRECT3DDEVICE8, vec![0; 4])
        .unwrap();

    // main (0x1000): xor ebp,ebp ; call f ; hlt
    // f (0x1008):    push ebp ; mov ebp,esp
    //                mov eax,device ; mov ecx,caps
    //                push ecx ; push eax
    //                mov edx,[eax] ; call [edx+0x1c]
    //                pop ebp ; ret
    let caps = 0x0030_1000u32;
    let mut code = vec![0x31u8, 0xED, 0xE8, 0x01, 0x00, 0x00, 0x00, 0xF4];
    code.extend_from_slice(&[0x55, 0x89, 0xE5]);
    code.push(0xB8);
    code.extend_from_slice(&device.to_le_bytes());
    code.push(0xB9);
    code.extend_from_slice(&caps.to_le_bytes());
    code.extend_from_slice(&[
        0x51, // push ecx (caps)
        0x50, // push eax (this)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x1C, 0x00, 0x00, 0x00, // call [edx+0x1c] (GetDeviceCaps)
        0x5D, // pop ebp
        0xC3, // ret
    ]);
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    // Sentinelas logo após o fim do D3DCAPS8 (offset 0xD4 = 212): os 44
    // bytes que o bug zerava (até o offset 256).
    for off in (0xD4u32..0x100).step_by(4) {
        m.mem.write_u32(caps + off, 0xDEAD_BEEF).unwrap();
    }
    // Lixo dentro do struct, para confirmar que ele é zerado + preenchido.
    m.mem.write_u32(caps + 0x10, 0xAAAA_AAAA).unwrap();
    let stack_top = 0x0030_0800u32;
    m.start(0x1000, stack_top);

    let res = m.run(1000).unwrap();
    assert_eq!(res, StepResult::Exit(0));
    assert_eq!(m.regs.esp, stack_top);
    // Campos de caps preenchidos.
    assert_eq!(m.mem.read_u32(caps).unwrap(), 1);
    assert_eq!(m.mem.read_u32(caps + 0x0c).unwrap(), 0x0008_0000);
    assert_eq!(m.mem.read_u32(caps + 0x58).unwrap(), 4096);
    assert_eq!(m.mem.read_u32(caps + 0x5c).unwrap(), 4096);
    // O struct foi zerado (o lixo em +0x10 sumiu).
    assert_eq!(m.mem.read_u32(caps + 0x10).unwrap(), 0);
    // Sentinelas intactas: nada além de 212 bytes foi escrito.
    for off in (0xD4u32..0x100).step_by(4) {
        assert_eq!(
            m.mem.read_u32(caps + off).unwrap(),
            0xDEAD_BEEF,
            "sentinela em caps+{off:#x} foi sobrescrita"
        );
    }
}

#[test]
fn create_device_guarda_o_factory_em_data0_para_o_get_direct3d() {
    // Regressão (Madagascar, após o fix do GetDeviceCaps): o `CreateDevice`
    // criava o device com `data[0] = 0`, mas o comentário diz que `data[0]`
    // é o IDirect3D8 — e o `GetDirect3D` do device (slot 6) devolve
    // `com_data(this, 0)`. O jogo (`0x52628c`) chama `GetDirect3D` e usa o
    // objeto para o `CheckDeviceFormat` (slot 10); com `data[0] = 0` o
    // `[ebp-4]` ficava 0 e o loop falhava em `mov (%eax),%edx` (0x5262f2,
    // `falha de memória em 0x00000000`). Sem o fix o `GetDirect3D`
    // devolve 0; com o fix devolve o factory que criou o device.
    let mut m = emu_core::Machine::new().unwrap();
    let factory = m
        .create_com_object("IDirect3D8", emu_d3d8::IDIRECT3D8, vec![0; 4])
        .unwrap();

    // main (0x1000): xor ebp,ebp ; call f ; hlt
    // f (0x1008):    push ebp ; mov ebp,esp
    //                mov eax,factory
    //                push device_out ; push 0(params) ; push 0(flags)
    //                push 0(hwnd) ; push 1(type=HAL) ; push 0(adapter)
    //                push eax ; mov edx,[eax] ; call [edx+0x3c] (CreateDevice)
    //                mov eax,[device_out]
    //                push d3d_out ; push eax
    //                mov edx,[eax] ; call [edx+0x18] (GetDirect3D)
    //                pop ebp ; ret
    let device_out = 0x0030_1000u32;
    let d3d_out = 0x0030_1004u32;
    let mut code = vec![0x31u8, 0xED, 0xE8, 0x01, 0x00, 0x00, 0x00, 0xF4];
    code.extend_from_slice(&[0x55, 0x89, 0xE5]);
    code.push(0xB8);
    code.extend_from_slice(&factory.to_le_bytes());
    code.push(0x68);
    code.extend_from_slice(&device_out.to_le_bytes());
    code.extend_from_slice(&[
        0x6A, 0x00, // push 0 (params)
        0x6A, 0x00, // push 0 (flags)
        0x6A, 0x00, // push 0 (hwnd)
        0x6A, 0x01, // push 1 (type=HAL)
        0x6A, 0x00, // push 0 (adapter)
        0x50, // push eax (this=factory)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x3C, 0x00, 0x00, 0x00, // call [edx+0x3c] (CreateDevice)
        0xA1, // mov eax,[device_out]
    ]);
    code.extend_from_slice(&device_out.to_le_bytes());
    code.push(0x68);
    code.extend_from_slice(&d3d_out.to_le_bytes());
    code.extend_from_slice(&[
        0x50, // push eax (this=device)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x18, 0x00, 0x00, 0x00, // call [edx+0x18] (GetDirect3D)
        0x5D, // pop ebp
        0xC3, // ret
    ]);
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    let stack_top = 0x0030_0800u32;
    m.start(0x1000, stack_top);

    let res = m.run(1000).unwrap();
    assert_eq!(res, StepResult::Exit(0));
    assert_eq!(m.regs.esp, stack_top);
    let device = m.mem.read_u32(device_out).unwrap();
    assert_ne!(device, 0, "CreateDevice não devolveu o device");
    assert_eq!(
        m.mem.read_u32(d3d_out).unwrap(),
        factory,
        "GetDirect3D devolveu 0 em vez do factory"
    );
}

#[test]
fn surface_get_device_devolve_o_device_que_criou_a_textura() {
    // Regressão (Madagascar, após o fix do GetDeviceCaps): a função
    // 0x52d08b chama `IDirect3DSurface8:3` (`GetDevice`) na superfície
    // do nível 0 de uma textura e usa o device para criar uma
    // `ImageSurface` — `mov (%esi),%eax` / `mov (%eax),%ecx` (0x52d208,
    // `falha de memória em 0x00000000`). O handler do `GetDevice`
    // (surface8/texture8/resource_buffer8, slot 3) devolvia S_OK sem
    // escrever o out-param: nenhum recurso guardava o device que o
    // criou. Sem o fix os out-params ficam 0; com o fix devolvem o
    // device, e o `GetContainer` da superfície devolve a textura pai
    // (o jogo pede o `IID_IDirect3DBaseTexture8` em 0x52d177).
    let mut m = emu_core::Machine::new().unwrap();
    let factory = m
        .create_com_object("IDirect3D8", emu_d3d8::IDIRECT3D8, vec![0; 4])
        .unwrap();

    let device_out = 0x0030_1000u32;
    let tex_out = 0x0030_1004u32;
    let surf_out = 0x0030_1008u32;
    let dev1_out = 0x0030_100cu32;
    let dev2_out = 0x0030_1010u32;
    let cont_out = 0x0030_1014u32;
    let rt_out = 0x0030_1018u32;
    let dev3_out = 0x0030_101cu32;
    let vb_out = 0x0030_1020u32;
    let dev4_out = 0x0030_1024u32;

    // main (0x1000): xor ebp,ebp ; call f ; hlt
    // f (0x1008):    push ebp ; mov ebp,esp
    //                CreateDevice -> [device_out]
    //                CreateTexture(64,64,1,0,0x15,1) -> [tex_out]
    //                tex->GetSurfaceLevel(0) -> [surf_out]
    //                surf->GetDevice -> [dev1_out]
    //                tex->GetDevice -> [dev2_out]
    //                surf->GetContainer(0) -> [cont_out]
    //                CreateRenderTarget(64,64,0x15,0) -> [rt_out]
    //                rt->GetDevice -> [dev3_out]
    //                CreateVertexBuffer(64,0,0x144,1) -> [vb_out]
    //                vb->GetDevice -> [dev4_out]
    //                pop ebp ; ret
    let mut code = vec![0x31u8, 0xED, 0xE8, 0x01, 0x00, 0x00, 0x00, 0xF4];
    code.extend_from_slice(&[0x55, 0x89, 0xE5]);
    // CreateDevice(adapter=0, type=1, hwnd=0, flags=0, params=0, &device)
    code.push(0xB8);
    code.extend_from_slice(&factory.to_le_bytes());
    code.push(0x68);
    code.extend_from_slice(&device_out.to_le_bytes());
    code.extend_from_slice(&[
        0x6A, 0x00, // push 0 (params)
        0x6A, 0x00, // push 0 (flags)
        0x6A, 0x00, // push 0 (hwnd)
        0x6A, 0x01, // push 1 (type=HAL)
        0x6A, 0x00, // push 0 (adapter)
        0x50, // push eax (this=factory)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x3C, 0x00, 0x00, 0x00, // call [edx+0x3c] (CreateDevice)
    ]);
    // CreateTexture(64, 64, 1, 0, 0x15, 1, &tex)
    code.push(0xA1);
    code.extend_from_slice(&device_out.to_le_bytes());
    code.push(0x68);
    code.extend_from_slice(&tex_out.to_le_bytes());
    code.extend_from_slice(&[
        0x6A, 0x01, // push 1 (pool)
        0x6A, 0x15, // push 0x15 (fmt=A8R8G8B8)
        0x6A, 0x00, // push 0 (usage)
        0x6A, 0x01, // push 1 (levels)
        0x6A, 0x40, // push 64 (h)
        0x6A, 0x40, // push 64 (w)
        0x50, // push eax (this=device)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x50, 0x00, 0x00, 0x00, // call [edx+0x50] (CreateTexture)
    ]);
    // tex->GetSurfaceLevel(0, &surf)
    code.push(0xA1);
    code.extend_from_slice(&tex_out.to_le_bytes());
    code.push(0x68);
    code.extend_from_slice(&surf_out.to_le_bytes());
    code.extend_from_slice(&[
        0x6A, 0x00, // push 0 (level)
        0x50, // push eax (this=tex)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x3C, 0x00, 0x00, 0x00, // call [edx+0x3c] (GetSurfaceLevel)
    ]);
    // surf->GetDevice(&dev1)
    code.push(0xA1);
    code.extend_from_slice(&surf_out.to_le_bytes());
    code.push(0x68);
    code.extend_from_slice(&dev1_out.to_le_bytes());
    code.extend_from_slice(&[
        0x50, // push eax (this=surf)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x0C, 0x00, 0x00, 0x00, // call [edx+0xc] (GetDevice)
    ]);
    // tex->GetDevice(&dev2)
    code.push(0xA1);
    code.extend_from_slice(&tex_out.to_le_bytes());
    code.push(0x68);
    code.extend_from_slice(&dev2_out.to_le_bytes());
    code.extend_from_slice(&[
        0x50, // push eax (this=tex)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x0C, 0x00, 0x00, 0x00, // call [edx+0xc] (GetDevice)
    ]);
    // surf->GetContainer(0, &cont)
    code.push(0xA1);
    code.extend_from_slice(&surf_out.to_le_bytes());
    code.push(0x68);
    code.extend_from_slice(&cont_out.to_le_bytes());
    code.extend_from_slice(&[
        0x6A, 0x00, // push 0 (riid)
        0x50, // push eax (this=surf)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x1C, 0x00, 0x00, 0x00, // call [edx+0x1c] (GetContainer)
    ]);
    // CreateRenderTarget(64, 64, 0x15, 0, 0, &rt): o D3D8 real tem 6
    // parâmetros (Width, Height, Format, MultiSample, Lockable,
    // ppSurface) — o `Lockable` é o 5º. O teste antigo empilhava só 5
    // (sem Lockable), casando com a implementação antiga que lia args[4]
    // como out e limpava 5.
    code.push(0xA1);
    code.extend_from_slice(&device_out.to_le_bytes());
    code.push(0x68);
    code.extend_from_slice(&rt_out.to_le_bytes());
    code.extend_from_slice(&[
        0x6A, 0x00, // push 0 (lockable)
        0x6A, 0x00, // push 0 (multisample)
        0x6A, 0x15, // push 0x15 (fmt)
        0x6A, 0x40, // push 64 (h)
        0x6A, 0x40, // push 64 (w)
        0x50, // push eax (this=device)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x64, 0x00, 0x00, 0x00, // call [edx+0x64] (CreateRenderTarget)
    ]);
    // rt->GetDevice(&dev3)
    code.push(0xA1);
    code.extend_from_slice(&rt_out.to_le_bytes());
    code.push(0x68);
    code.extend_from_slice(&dev3_out.to_le_bytes());
    code.extend_from_slice(&[
        0x50, // push eax (this=rt)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x0C, 0x00, 0x00, 0x00, // call [edx+0xc] (GetDevice)
    ]);
    // CreateVertexBuffer(64, 0, 0x144, 1, &vb)
    code.push(0xA1);
    code.extend_from_slice(&device_out.to_le_bytes());
    code.push(0x68);
    code.extend_from_slice(&vb_out.to_le_bytes());
    code.extend_from_slice(&[
        0x6A, 0x01, // push 1 (pool)
        0x68, 0x44, 0x01, 0x00, 0x00, // push 0x144 (fvf)
        0x6A, 0x00, // push 0 (usage)
        0x6A, 0x40, // push 64 (len)
        0x50, // push eax (this=device)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x5C, 0x00, 0x00, 0x00, // call [edx+0x5c] (CreateVertexBuffer)
    ]);
    // vb->GetDevice(&dev4)
    code.push(0xA1);
    code.extend_from_slice(&vb_out.to_le_bytes());
    code.push(0x68);
    code.extend_from_slice(&dev4_out.to_le_bytes());
    code.extend_from_slice(&[
        0x50, // push eax (this=vb)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x0C, 0x00, 0x00, 0x00, // call [edx+0xc] (GetDevice)
        0x5D, // pop ebp
        0xC3, // ret
    ]);
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    let stack_top = 0x0030_0800u32;
    m.start(0x1000, stack_top);

    let res = m.run(1000).unwrap();
    assert_eq!(res, StepResult::Exit(0));
    assert_eq!(m.regs.esp, stack_top);
    let device = m.mem.read_u32(device_out).unwrap();
    let tex = m.mem.read_u32(tex_out).unwrap();
    let surf = m.mem.read_u32(surf_out).unwrap();
    let rt = m.mem.read_u32(rt_out).unwrap();
    let vb = m.mem.read_u32(vb_out).unwrap();
    assert_ne!(device, 0, "CreateDevice não devolveu o device");
    assert_ne!(tex, 0, "CreateTexture não devolveu a textura");
    assert_ne!(surf, 0, "GetSurfaceLevel não devolveu a superfície");
    assert_ne!(rt, 0, "CreateRenderTarget não devolveu a superfície");
    assert_ne!(vb, 0, "CreateVertexBuffer não devolveu o buffer");
    assert_eq!(
        m.mem.read_u32(dev1_out).unwrap(),
        device,
        "surface GetDevice devolveu 0 em vez do device"
    );
    assert_eq!(
        m.mem.read_u32(dev2_out).unwrap(),
        device,
        "texture GetDevice devolveu 0 em vez do device"
    );
    assert_eq!(
        m.mem.read_u32(cont_out).unwrap(),
        tex,
        "surface GetContainer devolveu 0 em vez da textura pai"
    );
    assert_eq!(
        m.mem.read_u32(dev3_out).unwrap(),
        device,
        "render-target GetDevice devolveu 0 em vez do device"
    );
    assert_eq!(
        m.mem.read_u32(dev4_out).unwrap(),
        device,
        "vertex-buffer GetDevice devolveu 0 em vez do device"
    );
}

#[test]
fn device_copy_rects_limpa_5_args_como_o_d3d8_real() {
    // Regressão (Madagascar, após o fix do `GetDevice`): o helper
    // 0x52d001 chama `IDirect3DDevice8:28` (`CopyRects`) em `stdcall`
    // com os 5 args + device (`push edi/edx/edi/edi/ecx/eax`, 0x52d038–
    // 0x52d03d) — a assinatura real do D3D8 (`CopyRects(src, srcRects,
    // cRects, dst, dstRects)`). O handler limpava só 4 args e a pilha
    // ficava 4 bytes deslocada: o `pop %ebx` pegava o arg4, o
    // `pop %edi`/`pop %esi` desempilhavam deslocados e o `ret` (0x52d069)
    // pulava para o `edi` salvo (0x1ff714, endereço de pilha) em vez do
    // retorno 0x52646c (`falha de memória em 0x00000000`, eip=0x001ff716).
    // Sem o fix a pilha volta desequilibrada (ou o run aborta); com o
    // fix ela volta equilibrada. Mesmo padrão do Present (Antz).
    let mut m = emu_core::Machine::new().unwrap();
    let factory = m
        .create_com_object("IDirect3D8", emu_d3d8::IDIRECT3D8, vec![0; 4])
        .unwrap();

    let device_out = 0x0030_1000u32;
    let surf1_out = 0x0030_1004u32;
    let surf2_out = 0x0030_1008u32;

    // main (0x1000): xor ebp,ebp ; call f ; hlt
    // f (0x1008):    push ebp ; mov ebp,esp
    //                CreateDevice -> [device_out]
    //                CreateImageSurface(64,64,0x15) -> [surf1_out]
    //                CreateImageSurface(64,64,0x15) -> [surf2_out]
    //                dev->CopyRects(surf1, 0, 0, surf2, 0)
    //                pop ebp ; ret
    let mut code = vec![0x31u8, 0xED, 0xE8, 0x01, 0x00, 0x00, 0x00, 0xF4];
    code.extend_from_slice(&[0x55, 0x89, 0xE5]);
    // CreateDevice(adapter=0, type=1, hwnd=0, flags=0, params=0, &device)
    code.push(0xB8);
    code.extend_from_slice(&factory.to_le_bytes());
    code.push(0x68);
    code.extend_from_slice(&device_out.to_le_bytes());
    code.extend_from_slice(&[
        0x6A, 0x00, // push 0 (params)
        0x6A, 0x00, // push 0 (flags)
        0x6A, 0x00, // push 0 (hwnd)
        0x6A, 0x01, // push 1 (type=HAL)
        0x6A, 0x00, // push 0 (adapter)
        0x50, // push eax (this=factory)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x3C, 0x00, 0x00, 0x00, // call [edx+0x3c] (CreateDevice)
    ]);
    // CreateImageSurface(64, 64, 0x15, &surf1)
    code.push(0xA1);
    code.extend_from_slice(&device_out.to_le_bytes());
    code.push(0x68);
    code.extend_from_slice(&surf1_out.to_le_bytes());
    code.extend_from_slice(&[
        0x6A, 0x15, // push 0x15 (fmt)
        0x6A, 0x40, // push 64 (h)
        0x6A, 0x40, // push 64 (w)
        0x50, // push eax (this=device)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x6C, 0x00, 0x00, 0x00, // call [edx+0x6c] (CreateImageSurface)
    ]);
    // CreateImageSurface(64, 64, 0x15, &surf2)
    code.push(0xA1);
    code.extend_from_slice(&device_out.to_le_bytes());
    code.push(0x68);
    code.extend_from_slice(&surf2_out.to_le_bytes());
    code.extend_from_slice(&[
        0x6A, 0x15, // push 0x15 (fmt)
        0x6A, 0x40, // push 64 (h)
        0x6A, 0x40, // push 64 (w)
        0x50, // push eax (this=device)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x6C, 0x00, 0x00, 0x00, // call [edx+0x6c] (CreateImageSurface)
    ]);
    // dev->CopyRects(surf1, 0, 0, surf2, 0)
    code.push(0xA1);
    code.extend_from_slice(&device_out.to_le_bytes());
    code.extend_from_slice(&[
        0x6A, 0x00, // push 0 (pDestRects)
    ]);
    code.push(0xA1);
    code.extend_from_slice(&surf2_out.to_le_bytes());
    code.extend_from_slice(&[
        0x50, // push eax (pDestSurface=surf2)
        0x6A, 0x00, // push 0 (cRects)
        0x6A, 0x00, // push 0 (pSourceRects)
    ]);
    code.push(0xA1);
    code.extend_from_slice(&surf1_out.to_le_bytes());
    code.extend_from_slice(&[
        0x50, // push eax (pSourceSurface=surf1)
    ]);
    code.push(0xA1);
    code.extend_from_slice(&device_out.to_le_bytes());
    code.extend_from_slice(&[
        0x50, // push eax (this=device)
        0x8B, 0x10, // mov edx,[eax]
        0xFF, 0x92, 0x70, 0x00, 0x00, 0x00, // call [edx+0x70] (CopyRects)
        0x5D, // pop ebp
        0xC3, // ret
    ]);
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    let stack_top = 0x0030_0800u32;
    m.start(0x1000, stack_top);

    let res = m.run(1000).unwrap();
    assert_eq!(res, StepResult::Exit(0));
    assert_eq!(m.regs.esp, stack_top);
    assert_ne!(m.mem.read_u32(surf1_out).unwrap(), 0);
    assert_ne!(m.mem.read_u32(surf2_out).unwrap(), 0);
}

/// O contador prova quantas instruções o interpretador executou: sem JIT,
/// `mov eax,40 ; add eax,2 ; hlt` são exatamente 3 passos interpretados.
/// Valores esperados fixos (não derivados do código sob teste).
#[test]
fn contador_de_interpretadas_sem_jit() {
    let mut m = emu_core::Machine::new().unwrap();
    let code = [0xB8, 0x28, 0x00, 0x00, 0x00, 0x83, 0xC0, 0x02, 0xF4];
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, 0x0030_0800);
    let res = m.run(1000).unwrap();
    assert_eq!(res, StepResult::Exit(0));
    assert_eq!(m.regs.eax, 42);
    assert_eq!(m.interp_instructions, 3);
}

/// Modo JIT-only sem JIT disponível neste host: a primeira instrução para
/// com erro claro (endereço + opcode do `mov eax,40`), `fault_eip` aponta
/// para ela e o contador fica em 0 — nada foi interpretado.
#[test]
fn jit_only_sem_jit_para_com_eip_opcode_e_zero_interpretadas() {
    let mut m = emu_core::Machine::new().unwrap();
    m.jit_only = true;
    let code = [0xB8, 0x28, 0x00, 0x00, 0x00, 0x83, 0xC0, 0x02, 0xF4];
    write_code(&mut m, 0x1000, &code);
    m.mem
        .map_region(
            0x0030_0000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, 0x0030_0800);
    let err = m.run(1000).unwrap_err().to_string();
    assert!(err.contains("JIT-only"), "erro: {err}");
    assert!(err.contains("eip=0x00001000"), "erro: {err}");
    assert!(err.contains("opcode=[b8 28 00 00 00]"), "erro: {err}");
    assert_eq!(m.fault_eip, 0x1000);
    assert_eq!(m.interp_instructions, 0);
    assert_eq!(m.regs.eax, 0, "nenhuma instrução pode ter executado");
}

/// JIT-only × verify: o verify reexecuta no interpretador por construção,
/// então a combinação é recusada antes de qualquer execução.
#[test]
fn jit_only_com_verify_eh_recusado() {
    let mut m = emu_core::Machine::new().unwrap();
    m.jit_only = true;
    m.verify_jit = true;
    write_code(&mut m, 0x1000, &[0x90, 0xF4]);
    m.start(0x1000, 0x0030_0800);
    let err = m.run(1000).unwrap_err().to_string();
    assert!(err.contains("incompatível"), "erro: {err}");
    assert_eq!(m.interp_instructions, 0);
}

/// Mouse fake cronometrado (`EMU_FAKE_MOUSE`): ao atingir a instrução
/// alvo, o loop posta WM_MOUSEMOVE+WM_LBUTTONDOWN+WM_LBUTTONUP com o
/// lParam empacotado (x | y<<16) na fila do hwnd principal — é o
/// caminho que destrava menus por mouse (sb4.exe) em capturas/testes.
#[test]
fn fake_mouse_injeta_move_down_up() {
    let mut m = emu_core::Machine::new().unwrap();
    write_code(&mut m, 0x1000, &[0xEB, 0xFE]); // jmp $
    m.mem
        .map_region(
            0x0030_0000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, 0x0030_0800);
    m.main_hwnd = 0x0001_0000;
    m.frames = 1;
    m.fake_mouse = vec![(0, 100, 50)];
    let _ = m.run(200_000);
    let lp = 100u32 | (50u32 << 16);
    assert!(
        m.msg_queue.contains(&(0x0001_0000, 0x0200, 0, lp)),
        "fila: {:?}",
        m.msg_queue
    );
    assert!(m.msg_queue.contains(&(0x0001_0000, 0x0201, 1, lp)));
    assert!(m.msg_queue.contains(&(0x0001_0000, 0x0202, 0, lp)));
    assert!(m.fake_mouse.is_empty(), "entrada devia ser consumida");
}

/// Mouse real (host/JNI → `emu-input`): o poll do loop principal posta
/// WM_MOUSEMOVE na mudança de posição e WM_LBUTTONDOWN/UP na transição
/// do botão — o caminho dos menus por mouse no Android.
#[test]
fn mouse_real_posta_move_e_clique() {
    emu_input::reset_all();
    let mut m = emu_core::Machine::new().unwrap();
    write_code(&mut m, 0x1000, &[0xEB, 0xFE]); // jmp $
    m.mem
        .map_region(
            0x0030_0000,
            0x2000,
            emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
        )
        .unwrap();
    m.start(0x1000, 0x0030_0800);
    m.main_hwnd = 0x0001_0000;
    m.frames = 1;
    emu_input::set_mouse_pos(120, 60);
    emu_input::set_mouse_button(0, true);
    let _ = m.run(200_000);
    let lp = 120u32 | (60u32 << 16);
    assert!(
        m.msg_queue.contains(&(0x0001_0000, 0x0200, 0, lp)),
        "fila: {:?}",
        m.msg_queue
    );
    assert!(m.msg_queue.contains(&(0x0001_0000, 0x0201, 1, lp)));
    // Liberar e rodar mais: deve postar o UP.
    emu_input::set_mouse_button(0, false);
    let _ = m.run(200_000);
    assert!(m.msg_queue.contains(&(0x0001_0000, 0x0202, 0, lp)));
    emu_input::reset_all();
}
