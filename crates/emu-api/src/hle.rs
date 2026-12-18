//! ABI de chamadas HLE (Host-Level Emulation).
//!
//! Em vez de rodar um Windows inteiro, o código do jogo é executado e as
//! chamadas às DLLs do sistema são **interceptadas** e implementadas
//! nativamente. Cada import vira um *thunk*: um endereço especial no espaço do
//! guest que, ao ser executado, devolve o controle ao host.

use crate::cpu::Registers;
use crate::error::{EmuError, EmuResult};
use crate::Address;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// Convenção de chamada de uma função HLE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallingConvention {
    /// `WINAPI` em Win32: o chamado limpa a pilha.
    Stdcall,
    /// O chamador limpa a pilha.
    Cdecl,
    /// `this` em `ecx` (objetos COM do MSVC).
    Thiscall,
    /// `fastcall` do MSVC (`ecx`, `edx`).
    Fastcall,
}

/// Categoria de um handle do guest (para os serviços de SO do `HleContext`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandleTag {
    StdIn,
    StdOut,
    StdErr,
    File,
    Event,
    Mutex,
    Semaphore,
    Other,
}

/// Descritor de uma função HLE.
pub struct HleFunction {
    pub dll: &'static str,
    pub name: &'static str,
    pub convention: CallingConvention,
    /// Número de argumentos na pilha (para `stdcall`/`cdecl`).
    pub stack_args: u32,
    pub handler: HleHandler,
}

/// Assinatura de uma função HLE.
///
/// Recebe o contexto HLE (que já dá acesso aos registradores). O valor de
/// retorno vai para `eax`.
pub type HleHandler = fn(&mut dyn HleContext) -> EmuResult<u32>;

/// Estado de um dispositivo `waveOut` aberto (winmm, ACHADO-054).
/// Vive no `Machine` (não em static): relançar o jogo não herda
/// dispositivos da sessão anterior.
#[derive(Debug, Clone, Default)]
pub struct WaveOutDevice {
    pub handle: u32,
    pub rate: u32,
    pub channels: u16,
    pub bits: u16,
    /// Volume `waveOutSetVolume`: palavra baixa = esquerdo, alta = direito.
    pub volume: u32,
    /// Callback do `waveOutOpen` + tipo (`CALLBACK_*` já mascarado) e instância.
    pub callback: u32,
    pub callback_kind: u32,
    pub instance: u32,
    /// Instante virtual (µs) em que a fila atual começou a tocar.
    pub epoch_us: Option<u64>,
    /// Instante virtual em que a fila esgota (fim do último buffer).
    pub queued_until_us: u64,
    /// Tempo total pausado dentro da fila atual (µs).
    pub paused_total_us: u64,
    pub pause_start_us: Option<u64>,
    /// Buffers aguardando conclusão, com as amostras decodificadas
    /// retidas na fila do dispositivo: só a parte já vencida na
    /// linha do tempo virtual é empurrada ao mixer (pelo `poll`), de
    /// modo que `waveOutPause`/`waveOutReset` não deixam áudio já
    /// misturado tocando durante a pausa.
    pub pending: Vec<WavePending>,
}

/// Um `WAVEHDR` enfileirado no dispositivo waveOut virtual.
#[derive(Debug, Clone, Default)]
pub struct WavePending {
    /// Endereço do `WAVEHDR` no guest.
    pub hdr: u32,
    /// Instante virtual (µs) em que o buffer começa a tocar.
    pub start_us: u64,
    /// Instante virtual (µs) em que o buffer termina.
    pub end_us: u64,
    /// Amostras PCM decodificadas (intercaladas), ainda não
    /// empurradas ao mixer além de `released_frames`.
    pub samples: Vec<i16>,
    /// Frames já empurrados ao mixer.
    pub released_frames: usize,
}

/// Estado de um dispositivo MCI aberto (`mciSendCommand/String`).
#[derive(Debug, Clone, Default)]
pub struct MciDevice {
    pub id: u32,
    pub alias: String,
    /// `cdaudio` / `waveaudio` / `sequencer` / outro (minúsculas).
    pub kind: String,
    pub element: String,
    /// `MCI_MODE_*` corrente (play/pause/stop...).
    pub mode: u32,
    pub length_ms: u64,
    /// Posição (ms) no início do play corrente / quando pausado.
    pub position_base_ms: u64,
    pub play_start_us: Option<u64>,
    pub play_to_ms: Option<u64>,
    /// `MCI_FORMAT_*` (0 = milissegundos).
    pub time_format: u32,
    /// Formato do WAV do elemento (waveaudio), para tocar de verdade.
    pub wav_rate: u32,
    pub wav_channels: u16,
    pub wav_bits: u16,
}

/// Estado winmm de áudio (waveOut + MCI) de uma máquina.
#[derive(Debug, Clone, Default)]
pub struct WinmmState {
    pub next_wave_handle: u32,
    pub wave: Vec<WaveOutDevice>,
    pub next_mci_id: u32,
    pub mci: Vec<MciDevice>,
}

/// Serviços que o HLE expõe a todas as DLLs do sistema.
///
/// É implementado pelo `Machine` (em `emu-core`); este crate não depende dele.
pub trait HleContext {
    /// Lê um argumento de 32 bits da pilha do guest (`stdcall`).
    fn arg32(&self, index: u32) -> EmuResult<u32>;

    /// Empilha um `f64` no topo da pilha x87 (retorno `double` de HLE,
    /// ex. `floor`/`sqrt`). Implementação padrão: não faz nada.
    fn fpu_push_f64(&mut self, _v: f64) {}

    /// Desempilha e devolve `st(0)` (ex. `_ftol`). Implementação padrão: 0.0.
    fn fpu_pop_f64(&mut self) -> f64 {
        0.0
    }

    /// Control/status word x87 vivos (diagnóstico de exceção float:
    /// as máscaras FCW dizem se a exceção devia ter trapado).
    /// Implementação padrão: (0, 0).
    fn fpu_control_status(&self) -> (u16, u16) {
        (0, 0)
    }

    /// Registradores atuais.
    fn regs(&self) -> &Registers;

    /// Acesso mutável aos registradores (retorno em `eax`).
    fn regs_mut(&mut self) -> &mut Registers;

    /// Leitura tipada auxiliar.
    fn memory_read_u32(&mut self, addr: Address) -> EmuResult<u32>;

    /// Escrita tipada auxiliar.
    fn memory_write_u32(&mut self, addr: Address, v: u32) -> EmuResult<()>;

    /// Lê bytes do guest.
    fn memory_read_buf(&mut self, addr: Address, dst: &mut [u8]) -> EmuResult<()>;

    /// Escreve bytes no guest.
    fn memory_write_buf(&mut self, addr: Address, src: &[u8]) -> EmuResult<()>;

    /// Lê um `u8` do guest.
    fn memory_read_u8(&mut self, addr: Address) -> EmuResult<u8>;

    /// Lê uma string C do guest.
    fn memory_read_cstr(&mut self, addr: Address, max: usize) -> EmuResult<Vec<u8>> {
        let mut out = Vec::new();
        let mut cur = addr;
        while out.len() < max {
            let b = self.memory_read_u8(cur)?;
            if b == 0 {
                break;
            }
            out.push(b);
            cur = cur.wrapping_add(1);
        }
        Ok(out)
    }

    /// Informa se a região está mapeada.
    fn is_mapped(&mut self, addr: Address, len: usize) -> bool;

    /// Mapeia/altera permissões de uma região do guest.
    fn map_region(&mut self, addr: Address, len: usize, perms: u32) -> EmuResult<()>;

    /// Despacha uma exceção SEH com o código dado. Retorna `true` se algum
    /// handler capturou. Usa a cadeia `fs:[0]`.
    fn dispatch_exception(&mut self, code: u32) -> bool;

    // ---- Serviços de SO usados pelos handlers de kernel32 ----

    /// Aloca um handle para um recurso.
    fn alloc_handle(&mut self, tag: HandleTag) -> u32;

    /// Devolve a categoria de um handle.
    fn handle_tag(&self, handle: u32) -> Option<HandleTag>;

    /// Fecha um handle.
    fn close_handle(&mut self, handle: u32) -> bool;

    /// Último erro (`GetLastError`).
    fn last_error(&self) -> u32;

    /// Define o último erro (`SetLastError`).
    fn set_last_error(&mut self, value: u32);

    /// Escreve bytes na saída padrão de diagnóstico.
    fn write_stdout(&mut self, bytes: &[u8]);

    /// Registra o código de saída do guest.
    fn request_exit(&mut self, code: u32);

    /// Endereço-base do módulo principal.
    fn main_module_base(&self) -> Address;

    /// Ponteiro para a linha de comando do guest.
    fn command_line_ptr(&self) -> Address;

    /// HWND da janela principal (0 se ainda não criada).
    fn main_hwnd(&self) -> Address;

    /// Define o HWND da janela principal.
    fn set_main_hwnd(&mut self, hwnd: Address);

    /// Resultado do último `EndDialog` (o valor com que o diálogo modal
    /// foi encerrado), se algum diálogo já terminou.
    fn dialog_result(&self) -> Option<u32>;

    /// Registra o resultado de `EndDialog`.
    fn set_dialog_result(&mut self, result: u32);

    /// `WndProc` do guest (capturado em `RegisterClassExA`/`CreateWindowExA`).
    fn wndproc(&self) -> Address;

    /// Define o `WndProc` do guest.
    fn set_wndproc(&mut self, proc: Address);

    /// Agenda a injeção das mensagens de ativação (`WM_ACTIVATE`/
    /// `WM_SETFOCUS`/`WM_PAINT`) para depois que o engine abrir um `.stream`.
    fn schedule_activate(&mut self, hwnd: u32);

    /// Enfileira uma mensagem sintética `(hwnd, msg, wparam, lparam)`.
    fn post_msg(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32);

    /// Posição absoluta do cursor do host (toque no Android via
    /// `emu-input`), se já posicionada alguma vez. O `GetCursorPos` do
    /// user32 HLE prefere-a à guardada por `SetCursorPos`.
    fn cursor_pos(&self) -> Option<(i32, i32)> {
        None
    }

    /// Botão do mouse real pressionado agora (0 = esquerdo, 1 = direito,
    /// 2 = meio). Padrão: nenhum. Alimenta `GetKeyState`/`GetAsyncKeyState`.
    fn mouse_button(&self, _index: usize) -> bool {
        false
    }
    /// Retira a próxima mensagem da fila.
    fn pop_msg(&mut self) -> Option<(u32, u32, u32, u32)>;

    /// Espia a próxima mensagem da fila SEM retirá-la (o `PeekMessage`
    /// com `PM_NOREMOVE`).
    ///
    /// Implementação padrão: drena a fila e a re-enfileira na mesma ordem,
    /// devolvendo a primeira mensagem. É O(n) na fila, mas a fila tem
    /// poucas mensagens (uma handful) e a chamada é síncrona (o guest não
    /// roda durante um handler HLE), então a ordem é preservada. Quem tem
    /// acesso direto à fila (ex. o `Machine`) pode sobrescrever com um
    /// `front()` O(1) — a sobrescrita vive em `crates/emu-core/src/lib.rs`
    /// (não aqui).
    fn peek_msg(&mut self) -> Option<(u32, u32, u32, u32)> {
        let mut msgs = Vec::new();
        while let Some(m) = self.pop_msg() {
            msgs.push(m);
        }
        let first = msgs.first().copied();
        for (hwnd, msg, wparam, lparam) in msgs {
            self.post_msg(hwnd, msg, wparam, lparam);
        }
        first
    }

    /// Chama o `WndProc` do guest com `(hwnd, msg, wparam, lparam)` e devolve o
    /// resultado. Usado pelo `DispatchMessageA`.
    fn call_wndproc(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> EmuResult<u32>;

    /// Resolução da tela virtual `(largura, altura)`.
    fn display_size(&self) -> (u32, u32);

    /// Chama uma função do guest (stdcall) a partir de um handler HLE.
    ///
    /// Usado por `_initterm` (construtores estáticos), `WndProc` e callbacks.
    /// `args` são os argumentos na ordem de chamada (arg0 primeiro).
    fn call_guest(&mut self, addr: Address, args: &[u32]) -> EmuResult<u32>;

    /// Cria uma thread cooperativa (não executa imediatamente).
    ///
    /// Devolve um handle. O escalonador do `Machine` alterna entre as threads.
    fn spawn_thread(&mut self, entry: Address, arg: Address) -> Address;

    /// Pede ao escalonador para ceder a vez a outra thread na próxima parada.
    fn request_yield(&mut self);

    /// Informa se um objeto nomeado (mutex/evento) já existe.
    fn named_object_exists(&self, name: &str) -> bool;

    /// Registra um objeto nomeado.
    fn register_named_object(&mut self, name: &str);

    /// Handle do objeto de sincronização nomeado nesta máquina
    /// (`CreateMutexA`/`OpenEventA` por nome). O estado é por
    /// `Machine` — um mapa global vazaria handles de uma execução
    /// para outra no mesmo processo (relaunch no Android, testes).
    fn named_sync_handle(&self, _name: &str) -> Option<u32> {
        None
    }

    /// Registra `name -> handle` nesta máquina.
    fn register_named_sync(&mut self, _name: &str, _handle: u32) {}

    /// Bloqueia a thread atual à espera de um handle.
    fn block_current_thread(&mut self, handle: u32);

    /// Bloqueia a thread atual à espera de um handle, com deadline em
    /// milissegundos de relógio virtual: quando a deadline expira (e as
    /// outras threads já tiveram sua vez — ver `deadline_may_expire` no
    /// `Machine`), o wait retorna `WAIT_TIMEOUT` (0x102). `INFINITE`
    /// (0xFFFF_FFFF) = sem deadline. Implementação padrão: bloqueia sem
    /// deadline (comportamento antigo — o wait só retorna quando o objeto
    /// é sinalizado).
    fn block_current_thread_timeout(&mut self, handle: u32, timeout_ms: u32) {
        let _ = timeout_ms;
        self.block_current_thread(handle);
    }

    /// Avança o relógio virtual em `micros` (usado por `Sleep`/timeouts).
    fn advance_clock(&mut self, micros: u64);

    /// Estado de uma thread: 0=pronta, 1=bloqueada, 2=terminada.
    fn thread_state(&self, handle: u32) -> Option<u8>;

    /// Marca uma thread como terminada e acorda quem a esperava.
    fn thread_terminated(&mut self, handle: u32);

    /// Suspende uma thread (`SuspendThread`): incrementa o contador de
    /// suspensão e devolve o valor anterior; 0xFFFF_FFFF se o handle é
    /// inválido (ou a thread já terminou). O pseudo-handle -2
    /// (`GetCurrentThread()`) é a thread atual. O escalonador não roda
    /// uma thread com o contador > 0. Implementação padrão: falha
    /// (0xFFFF_FFFF).
    fn suspend_thread(&mut self, _handle: u32) -> u32 {
        0xFFFF_FFFF
    }

    /// Retoma uma thread (`ResumeThread`): decrementa o contador de
    /// suspensão (se > 0) e devolve o valor anterior; 0xFFFF_FFFF se o
    /// handle é inválido (ou a thread já terminou). Se o contador já era
    /// 0, devolve 0 sem mudar nada. Implementação padrão: falha
    /// (0xFFFF_FFFF).
    fn resume_thread(&mut self, _handle: u32) -> u32 {
        0xFFFF_FFFF
    }

    /// Cria um objeto de sincronização: `kind` 0=semáforo (count inicial e
    /// máximo), 1=evento (count != 0 = sinalizado), 2=mutex. Devolve o handle.
    /// Eventos criados aqui são manual-reset (o comportamento histórico).
    fn create_sync(&mut self, kind: u8, initial: i32, _max: i32) -> u32;

    /// Cria um evento Win32 (`CreateEventA`): `manual_reset` é o
    /// `bManualReset` do chamador. A implementação padrão trata todo
    /// evento como manual-reset (o comportamento histórico); `Machine`
    /// guarda o flag e implementa auto-reset de verdade.
    fn create_event(&mut self, _manual_reset: bool, initial: i32) -> u32 {
        self.create_sync(1, initial, i32::MAX)
    }

    /// Estado atual (`count`) de um objeto de sincronização, se existir.
    fn sync_count(&self, handle: u32) -> Option<i32>;

    /// Tenta **adquirir** (decrementar) um objeto de sincronização. Devolve
    /// `true` se conseguiu (era sinalizado). Semáforo: count -= 1. Mutex: fica
    /// "não sinalizado". Evento manual-reset: continua sinalizado. Evento
    /// auto-reset: consome o sinal (count = 0), como no Windows.
    fn try_acquire_sync(&mut self, handle: u32) -> bool;

    /// Libera `n` de um semáforo (ou sinaliza evento/mutex).
    fn release_sync(&mut self, handle: u32, n: i32) -> bool;

    /// Zera o estado de um evento (`ResetEvent`); devolve false quando o
    /// handle não é um evento (ou não existe). Implementação padrão: sem
    /// suporte.
    fn reset_sync(&mut self, handle: u32) -> bool {
        let _ = handle;
        false
    }

    // ---- Fase 2 do roadmap: núcleo Win32 (threads/sync/mensagens) ----
    //
    // Métodos com implementação padrão conservadora; o `Machine`
    // (emu-core) sobrescreve todos com a semântica real. Os padrões
    // existem para não quebrar contextos de teste mínimos.

    /// TID real da thread corrente (`GetCurrentThreadId`).
    fn current_thread_id(&self) -> u32 {
        0x1238
    }

    /// Handle real da thread corrente (0 = principal no modelo atual).
    fn current_thread_handle(&self) -> u32 {
        0xFFFF_FFFE
    }

    /// TID de uma thread pelo handle (`None` = handle desconhecido;
    /// o pseudo-handle -2 é a thread corrente).
    fn thread_id_of(&self, _handle: u32) -> Option<u32> {
        None
    }

    /// `CreateThread` completo: pilha pedida (0 = padrão) e
    /// `CREATE_SUSPENDED`. Devolve `(handle, tid)`.
    fn spawn_thread_ex(
        &mut self,
        entry: Address,
        arg: Address,
        _stack_size: u32,
        _suspended: bool,
    ) -> (Address, u32) {
        (self.spawn_thread(entry, arg), 0x1238)
    }

    /// `ExitThread`: termina **só** a thread corrente com `code`.
    /// Padrão antigo: encerra o processo (só contextos mínimos).
    fn exit_current_thread(&mut self, code: u32) {
        self.request_exit(code);
    }

    /// `TerminateThread(handle, code)`: mata a thread alvo.
    fn terminate_thread(&mut self, _handle: u32, _code: u32) -> bool {
        false
    }

    /// Código de saída de uma thread: `None` = handle desconhecido,
    /// `Some(None)` = ainda ativa (STILL_ACTIVE), `Some(Some(c))` =
    /// terminou com `c`.
    fn thread_exit_code(&self, handle: u32) -> Option<Option<u32>> {
        match self.thread_state(handle) {
            Some(2) => Some(Some(0)),
            Some(_) => Some(None),
            None => None,
        }
    }

    /// `SetThreadPriority` real (o escalonador usa o valor).
    fn set_thread_priority(&mut self, _handle: u32, _prio: i32) -> bool {
        false
    }

    /// `GetThreadPriority` real (`None` = handle inválido).
    fn get_thread_priority(&self, _handle: u32) -> Option<i32> {
        None
    }

    /// Espera por um conjunto de objetos (`WaitForMultipleObjects` /
    /// `MsgWaitForMultipleObjects` e variantes Ex). Devolve o valor
    /// Win32 (`WAIT_OBJECT_0+i`, `WAIT_ABANDONED_0+i`, `WAIT_TIMEOUT`,
    /// `WAIT_IO_COMPLETION`, `WAIT_OBJECT_0+n` p/ mensagem, ou
    /// `WAIT_FAILED`). Quando bloqueia, o valor devolvido é o preset
    /// que o escalonador corrige ao acordar a thread.
    /// `msg_wake_mask`: `Some(mask)` = também acorda por mensagem na
    /// fila da thread (QS_*); `alertable` = entrega APCs.
    fn wait_for_objects(
        &mut self,
        _handles: &[u32],
        _wait_all: bool,
        _timeout_ms: u32,
        _alertable: bool,
        _msg_wake_mask: Option<u32>,
        _msg_input_available: bool,
    ) -> u32 {
        0xFFFF_FFFF // WAIT_FAILED
    }

    /// Marca o wait bloqueado da thread corrente como "interno" do
    /// handler: ao acordar, o escalonador NÃO sobrescreve `eax` com o
    /// resultado do wait — o retorno do handler é o valor final. É o
    /// caso do `GetOverlappedResult(bWait=TRUE)`, que espera o evento
    /// do OVERLAPPED mas devolve TRUE/FALSE próprio: sem isto o wake
    /// gravava `WAIT_OBJECT_0` (0) por cima do `Ok(1)` e a função
    /// parecia falhar justamente no sucesso.
    fn wait_preserve_return(&mut self) {}

    /// Aquisição com distinção de abandono: 0 = adquirido,
    /// 1 = adquirido abandonado (mutex cujo dono morreu),
    /// -1 = não sinalizado, -2 = handle inválido/não-sync.
    fn try_acquire_sync_ex(&mut self, handle: u32) -> i32 {
        if self.sync_count(handle).is_none() {
            -2
        } else if self.try_acquire_sync(handle) {
            0
        } else {
            -1
        }
    }

    /// Tipo de um objeto de sync: 0=semáforo, 1=evento, 2=mutex.
    fn sync_kind(&self, _handle: u32) -> Option<u8> {
        None
    }

    /// `PulseEvent`: acorda os waiters e reseta o evento.
    fn pulse_event(&mut self, _handle: u32) -> bool {
        false
    }

    /// Cria mutex com dono inicial (`CreateMutexA` bInitialOwner).
    fn create_mutex_owned(&mut self, initial_owner: bool) -> u32 {
        self.create_sync(2, if initial_owner { 0 } else { 1 }, 1)
    }

    /// `QueueUserAPC(routine, thread, arg)`.
    fn queue_user_apc(&mut self, routine: u32, thread: u32, arg: u32) -> bool {
        self.queue_user_apc_args(routine, thread, &[arg])
    }

    /// APC com vários argumentos (rotina de conclusão de
    /// `ReadFileEx`/`WriteFileEx`: erro, bytes, OVERLAPPED*).
    fn queue_user_apc_args(&mut self, _routine: u32, _thread: u32, _args: &[u32]) -> bool {
        false
    }

    /// Entrega os APCs pendentes da thread corrente (chama as rotinas
    /// guest). Devolve `true` se algum rodou.
    fn deliver_apcs(&mut self) -> bool {
        false
    }

    /// `SleepEx(ms, TRUE)`: dorme alertável; devolve
    /// `WAIT_IO_COMPLETION` (0xC0) se um APC rodou, senão
    /// `WAIT_TIMEOUT` (258). INFINITE bloqueia até chegar APC.
    fn sleep_alertable(&mut self, timeout_ms: u32) -> u32 {
        if self.deliver_apcs() {
            return 0xC0;
        }
        if timeout_ms != 0xFFFF_FFFF {
            self.advance_clock(timeout_ms as u64 * 1000);
        }
        self.request_yield();
        258
    }

    /// `InitializeCriticalSection` no endereço guest `addr`.
    fn cs_init(&mut self, _addr: u32) {}
    /// `InitializeCriticalSectionAndSpinCount`/`Ex`: idem, com spin.
    fn cs_init_spin(&mut self, addr: u32, _spin: u32) {
        self.cs_init(addr);
    }
    /// `EnterCriticalSection`: adquire ou bloqueia a thread corrente.
    fn cs_enter(&mut self, _addr: u32) {}
    /// `TryEnterCriticalSection`: `true` se adquiriu sem bloquear.
    fn cs_try_enter(&mut self, _addr: u32) -> bool {
        true
    }
    /// `LeaveCriticalSection`.
    fn cs_leave(&mut self, _addr: u32) {}
    /// `DeleteCriticalSection`.
    fn cs_delete(&mut self, _addr: u32) {}

    /// Retira a próxima mensagem da fila **da thread corrente** que
    /// casa com `(hwnd, min, max)` (0/0 = todas; WM_QUIT ignora o
    /// filtro, como no Windows). Mensagens fora do filtro ficam.
    fn pop_msg_filtered(
        &mut self,
        _hwnd: u32,
        _min: u32,
        _max: u32,
    ) -> Option<(u32, u32, u32, u32)> {
        self.pop_msg()
    }

    /// Como `pop_msg_filtered`, sem retirar.
    fn peek_msg_filtered(
        &mut self,
        _hwnd: u32,
        _min: u32,
        _max: u32,
    ) -> Option<(u32, u32, u32, u32)> {
        self.peek_msg()
    }

    /// Mensagens pendentes na fila da thread corrente (p/ MsgWait).
    fn msg_queue_len(&self) -> usize {
        0
    }

    /// `PostThreadMessageA(idThread, msg, w, l)`: posta mensagem de
    /// thread (hwnd NULL) na fila da thread com esse TID. `false` se
    /// o TID não existe (ou a thread já terminou).
    fn post_msg_to_thread(&mut self, _tid: u32, _msg: u32, _wparam: u32, _lparam: u32) -> bool {
        false
    }

    /// `GetMessage` com fila vazia: bloqueia a thread corrente até
    /// chegar mensagem que case com o filtro; o escalonador preenche
    /// a struct `msg_ptr` e o retorno ao acordar. Devolve o preset.
    fn block_for_message(&mut self, _msg_ptr: u32, _hwnd: u32, _min: u32, _max: u32) -> u32 {
        self.request_yield();
        1
    }

    /// `SetTimer(hwnd, id, elapse, func)`: agenda WM_TIMER real.
    /// Devolve o id efetivo (0 = falha).
    fn set_user_timer(&mut self, _hwnd: u32, id: u32, _elapse_ms: u32, _func: u32) -> u32 {
        id
    }

    /// `KillTimer(hwnd, id)`.
    fn kill_user_timer(&mut self, _hwnd: u32, _id: u32) -> bool {
        false
    }

    /// Registra a thread corrente como dona de `hwnd` (roteamento
    /// de `PostMessage` para a fila da dona).
    fn register_hwnd_owner(&mut self, _hwnd: u32) {}

    /// `CreateFile` com acesso/compartilhamento/disposição honestos.
    /// `Err(código Win32)` em falha (2, 32, 80, ...).
    fn file_open_ex(
        &mut self,
        path: &str,
        _access: u32,
        _share: u32,
        create: bool,
        truncate: bool,
    ) -> Result<u32, u32> {
        let h = self.file_open(path, create, truncate);
        if h == 0 {
            Err(2)
        } else {
            Ok(h)
        }
    }

    /// `SetFilePointer` 64 bits: nova posição absoluta.
    fn file_seek64(&mut self, handle: u32, dist: i64, method: u32) -> Option<u64> {
        self.file_seek(handle, dist, method).map(|v| v as u64)
    }

    /// `GetFileSize` 64 bits.
    fn file_size64(&mut self, handle: u32) -> Option<u64> {
        self.file_size(handle).map(|v| v as u64)
    }

    /// `CreateFileMappingA` com tamanho (0 = tamanho do arquivo;
    /// handle -1 = mapping anônimo de `size` bytes) e `flProtect`
    /// (PAGE_READONLY/PAGE_READWRITE/...: view só-leitura não propaga
    /// escrita para o arquivo).
    fn file_mapping_create_ex(&mut self, handle: u32, _size: u64, _protect: u32) -> u32 {
        self.file_mapping_create(handle)
    }

    /// `MapViewOfFile` com offset/tamanho 64 bits e `dwDesiredAccess`
    /// (FILE_MAP_READ/WRITE/COPY).
    fn file_mapping_view_ex(&mut self, mapping: u32, offset: u64, len: u64, _access: u32) -> u32 {
        self.file_mapping_view(mapping, offset as u32, len as u32)
    }

    /// `FlushViewOfFile`: propaga a view para o arquivo.
    fn file_mapping_flush_view(&mut self, _addr: u32) -> bool {
        false
    }

    /// Caminho completo da chave de um handle de registro.
    fn registry_handle_path(&self, _handle: u32) -> Option<String> {
        None
    }

    /// `RegEnumValueA`: `(nome, tipo, dados)` por índice.
    fn registry_enum_value(&mut self, _handle: u32, _index: u32) -> Option<(String, u32, Vec<u8>)> {
        None
    }

    /// `RegEnumKeyExA`: nome da subchave por índice.
    fn registry_enum_key(&mut self, _handle: u32, _index: u32) -> Option<String> {
        None
    }

    /// `RegDeleteValueA`.
    fn registry_delete_value(&mut self, _handle: u32, _name: &str) -> bool {
        false
    }

    /// `RegDeleteKeyA`: devolve código de erro Win32 (0 = ok).
    fn registry_delete_key(&mut self, _handle: u32, _sub: &str) -> u32 {
        0
    }

    /// `RegQueryInfoKeyA`: `(nº subchaves, nº valores)`.
    fn registry_query_info(&mut self, _handle: u32) -> Option<(u32, u32)> {
        None
    }

    /// Despacha exceção com `ExceptionInformation` completo
    /// (AV: `[0]`=0 read/1 write/8 DEP, `[1]`=endereço).
    fn dispatch_exception_ex(&mut self, code: u32, _info: &[u32]) -> bool {
        self.dispatch_exception(code)
    }

    /// `SetUnhandledExceptionFilter`: guarda e devolve o anterior.
    fn set_unhandled_filter(&mut self, _filter: u32) -> u32 {
        0
    }

    /// Filtro de exceção não tratada instalado (0 = nenhum).
    fn unhandled_filter(&self) -> u32 {
        0
    }

    // ---- Objetos COM (D3D8 etc.) ----

    /// Cria um objeto COM no guest com uma vtable de thunks.
    fn create_com(
        &mut self,
        kind: &'static str,
        methods: &'static [&'static str],
        data: &[u32],
    ) -> Address;

    /// Tipo (`kind`) de um objeto COM pelo `this`.
    fn com_kind(&self, this: Address) -> Option<String>;

    /// Lê um campo de dados de um objeto COM.
    fn com_data(&self, this: Address, index: usize) -> u32;

    /// Escreve um campo de dados de um objeto COM.
    fn com_set_data(&mut self, this: Address, index: usize, value: u32);

    // ---- Arquivos (delegado à tabela de arquivos do VFS) ----

    /// Abre um arquivo. Devolve handle (0 em falha).
    fn file_open(&mut self, path: &str, create: bool, truncate: bool) -> u32;
    /// Lê até `max` bytes de um handle.
    fn file_read(&mut self, handle: u32, max: usize) -> Option<Vec<u8>>;
    /// Lê o arquivo inteiro do handle (para `CreateFileMappingA`).
    fn file_read_all(&mut self, handle: u32) -> Option<Vec<u8>>;

    /// Registra um *file mapping* (`CreateFileMappingA`) com os bytes mapeados,
    /// devolvendo um handle de mapping (0 em falha).
    fn file_mapping_create(&mut self, handle: u32) -> u32;

    /// Mapeia um view do mapping na memória do guest (`MapViewOfFile`): devolve
    /// o endereço do guest com o conteúdo copiado.
    fn file_mapping_view(&mut self, mapping: u32, offset: u32, len: u32) -> u32;

    /// Libera um view de mapping (`UnmapViewOfFile`).
    fn file_mapping_unview(&mut self, addr: u32) -> bool;
    /// Escreve bytes num handle; devolve quantos foram escritos.
    fn file_write(&mut self, handle: u32, data: &[u8]) -> usize;
    /// Move o ponteiro (`SetFilePointer`): method 0=BEGIN,1=CURRENT,2=END.
    fn file_seek(&mut self, handle: u32, dist: i64, method: u32) -> Option<u32>;
    /// Posição atual do ponteiro.
    fn file_tell(&mut self, handle: u32) -> Option<u32>;
    /// Tamanho do arquivo.
    fn file_size(&mut self, handle: u32) -> Option<u32>;
    /// Trunca no ponteiro atual (`SetEndOfFile`).
    fn file_set_end(&mut self, handle: u32) -> bool;
    /// Flush.
    fn file_flush(&mut self, handle: u32) -> bool;
    /// Fecha um handle de arquivo.
    fn file_close(&mut self, handle: u32) -> bool;
    /// Atributos de um caminho.
    fn file_attributes(&self, path: &str) -> u32;

    /// Existência p/ disposições do CreateFile (mesmo alcance do open,
    /// incluindo fallbacks de leitura do VFS).
    fn file_exists(&mut self, path: &str) -> bool {
        self.file_attributes(path) != 0xFFFF_FFFF
    }
    /// Metadados `(attributes, size_lo, size_hi)`.
    fn file_metadata(&self, path: &str) -> Option<(u32, u32, u32)>;
    /// Cria um diretório.
    fn file_create_dir(&self, path: &str) -> bool;
    /// Remove um arquivo.
    fn file_remove(&self, path: &str) -> bool;
    /// Remove um diretório (só se vazio), para `RemoveDirectoryA/W` —
    /// instaladores limpam as pastas temporárias que criaram.
    fn file_remove_dir(&self, _path: &str) -> bool {
        false
    }
    /// Primeira entrada de uma enumeração: `(handle, nome, atributos, tamanho)`.
    fn file_find_first(&mut self, pattern: &str) -> Option<(u32, String, u32, u32)>;
    /// Próxima entrada: `(nome, atributos, tamanho)`.
    fn file_find_next(&mut self, handle: u32) -> Option<(String, u32, u32)>;
    /// Fecha uma enumeração.
    fn file_find_close(&mut self, handle: u32) -> bool;

    // ---- Registro virtual (advapi32) ----

    /// Abre (ou cria) uma chave de registro. Devolve handle (0 em falha).
    fn registry_open(&mut self, path: &str) -> u32;
    /// Cria abre uma chave, devolvendo handle.
    fn registry_create(&mut self, path: &str) -> u32;
    /// Fecha um handle de chave.
    fn registry_close(&mut self, handle: u32);
    /// Lê um valor: `(tipo, bytes)`.
    fn registry_get(&mut self, handle: u32, name: &str) -> Option<(u32, Vec<u8>)>;
    /// Escreve um valor.
    fn registry_set(&mut self, handle: u32, name: &str, ty: u32, data: Vec<u8>);

    /// Registra/retorna um handle de módulo carregado.
    fn load_library(&mut self, name: &str) -> u32;

    /// Carrega um módulo do guest (DLL do jogo). Devolve a base, se for do jogo.
    fn load_guest_module(&mut self, name: &str) -> Option<u32>;

    /// Resolve `DLL!função` para o endereço do thunk HLE (0 se desconhecido).
    fn resolve_import(&mut self, dll: &str, func: &str) -> Address;

    /// Identifica a DLL de um handle de módulo.
    fn library_name(&self, handle: u32) -> Option<String>;

    // ---- Serviços adicionais de runtime ----

    /// Aloca memória dentro do espaço do guest (heap/`malloc`).
    fn guest_alloc(&mut self, size: u32, align: u32) -> Address;

    /// Libera um bloco alocado por `guest_alloc` e o devolve à free-list
    /// para reuso (round 6: o alocador deixou de ser só bump). Devolve
    /// `true` se o endereço era a base de um bloco vivo conhecido;
    /// `false` se era desconhecido (já liberado ou nunca alocado — nada
    /// é feito). As páginas continuam mapeadas (não há decommit).
    fn guest_free(&mut self, _addr: Address) -> bool {
        false
    }

    /// `true` se `addr` é a base de um bloco vivo alocado por
    /// `guest_alloc` (para `HeapValidate`). Implementação padrão: `false`.
    fn is_live_alloc(&self, _addr: Address) -> bool {
        false
    }

    /// Descarrega um módulo carregado por `load_library` (para
    /// `FreeLibrary`): remove o handle de `loaded_libs`. Devolve `true`
    /// se o handle existia. Implementação padrão: `false`.
    fn unload_library(&mut self, _handle: u32) -> bool {
        false
    }

    /// Define os atributos de um caminho (`SetFileAttributesA`): guarda
    /// um override que `file_attributes`/`file_metadata` leem de volta.
    /// Devolve `false` se o caminho não existe. Padrão: `false`.
    fn set_file_attributes(&mut self, _path: &str, _attrs: u32) -> bool {
        false
    }

    /// Resolve um caminho Windows para o caminho do host (para
    /// `GetDiskFreeSpaceExA` usar `statvfs`). `None` se não resolve.
    /// Padrão: `None`.
    fn host_path(&self, _win_path: &str) -> Option<std::path::PathBuf> {
        None
    }

    /// Rótulo do volume montado no drive `drive` (letra maiúscula),
    /// quando há um meio real por trás (ISO9660 montado no VFS).
    /// `None` = sem meio montado; o chamador
    /// (`GetVolumeInformationA/W`) cai para o perfil de
    /// compatibilidade / rótulo genérico. Padrão: `None`.
    fn volume_label(&self, _drive: u8) -> Option<String> {
        None
    }

    /// Estado winmm (waveOut/MCI) da máquina, se houver um.
    /// Padrão: `None` (handlers devolvem `MMSYSERR_NODRIVER`).
    fn winmm_state(&mut self) -> Option<&mut WinmmState> {
        None
    }

    /// Aloca um índice TLS.
    fn tls_alloc(&mut self) -> u32;

    /// Lê um valor TLS.
    fn tls_get(&self, index: u32) -> u32;

    /// Escreve um valor TLS.
    fn tls_set(&mut self, index: u32, value: u32);

    /// Libera um índice TLS.
    fn tls_free(&mut self, index: u32);

    /// Tamanho de uma alocação do guest (para `HeapSize`). 0 se desconhecido.
    fn heap_size(&self, addr: Address) -> u32;
    /// Relógio virtual em microssegundos.
    fn now_micros(&self) -> u64;

    /// Cria um timer multimídia (`timeSetEvent`): `delay_ms` é o período
    /// em ms (0 é tratado como 1), `callback` é a função do guest ou o
    /// handle de evento, `user` é o `dwUser`, e `flags` é
    /// `TIME_ONESHOT(0)|TIME_PERIODIC(1)` combinado com
    /// `TIME_CALLBACK_FUNCTION(0x00)|TIME_CALLBACK_EVENT_SET(0x10)|
    /// TIME_CALLBACK_EVENT_PULSE(0x20)`. Devolve um id != 0, ou 0 se o
    /// timer não pôde ser criado. Implementação padrão: falha (0).
    fn timer_set_event(&mut self, _delay_ms: u32, _callback: u32, _user: u32, _flags: u32) -> u32 {
        0
    }

    /// Cancela um timer multimídia (`timeKillEvent`): devolve `true` se
    /// o id existia. Implementação padrão: `false`.
    fn timer_kill_event(&mut self, _id: u32) -> bool {
        false
    }

    /// Avança o relógio virtual e devolve os ticks (`GetTickCount`).
    fn tick_count(&self) -> u32;

    /// Total de instruções guest executadas até aqui (0 por padrão).
    /// A implementação real devolve o contador monotônico da máquina;
    /// serve para gatilhos de teste por orçamento (ex.: o clique tardio
    /// de `EMU_MOUSE_CLICK`, que só dispara depois de `after` insn).
    fn executed(&self) -> u64 {
        0
    }

    /// Nome do módulo principal (caminho do exe).
    fn module_path(&self) -> String;

    /// Lê uma `WCHAR*` (UTF-16) do guest até NUL.
    fn memory_read_wide(&mut self, addr: Address, max: usize) -> EmuResult<Vec<u16>> {
        let mut out = Vec::new();
        let mut cur = addr;
        while out.len() < max {
            let lo = self.memory_read_u8(cur)? as u16;
            let hi = self.memory_read_u8(cur + 1)? as u16;
            let w = lo | (hi << 8);
            if w == 0 {
                break;
            }
            out.push(w);
            cur = cur.wrapping_add(2);
        }
        Ok(out)
    }

    /// Escreve bytes no guest e devolve o endereço.
    fn guest_write_str(&mut self, s: &str) -> Address {
        let bytes = s.as_bytes();
        let addr = self.guest_alloc(bytes.len() as u32 + 1, 1);
        if addr != 0 {
            let _ = self.memory_write_buf(addr, bytes);
            let _ = self.memory_write_buf(addr + bytes.len() as u32, &[0]);
        }
        addr
    }

    // ---- D3DX8 (o dispatch COM do device não é alcançável de um handler
    // HLE — estas pontes vivem no `Machine`) ----

    /// Cria uma textura D3D8 (`IDirect3DTexture8`) pelo device — usado
    /// pelo `D3DXCreateTexture*`. Implementação padrão: erro (o `Machine`
    /// implementa de verdade).
    fn d3d_create_texture(
        &mut self,
        device: Address,
        width: u32,
        height: u32,
        levels: u32,
        usage: u32,
        format: u32,
        pool: u32,
    ) -> EmuResult<Address> {
        let _ = (device, width, height, levels, usage, format, pool);
        Err(crate::EmuError::Internal(
            "d3d_create_texture não implementado neste contexto".into(),
        ))
    }

    /// Envia o nível de uma textura D3D8 (`IDirect3DTexture8`) à GPU —
    /// usado pelo `D3DXCreateTextureFromFile*` (após preencher o buffer
    /// do guest) e pelo `D3DXLoadSurfaceFromFile` (via a textura pai da
    /// superfície). Implementação padrão: erro.
    fn d3d_upload_texture(&mut self, texture: Address, level: u32) -> EmuResult<()> {
        let _ = (texture, level);
        Err(crate::EmuError::Internal(
            "d3d_upload_texture não implementado neste contexto".into(),
        ))
    }
}

/// Normaliza um nome de DLL para a chave do índice (a mesma regra do
/// `resolve` original): só o nome-base (sem caminho), sem o sufixo
/// `.dll`/`.DLL`, em minúsculas ASCII.
fn norm_dll_name(s: &str) -> String {
    norm_dll_slice(s).to_ascii_lowercase()
}

/// A parte da normalização que é só recorte (sem caixa): nome-base sem
/// caminho e sem o sufixo `.dll`/`.DLL`. Devolve uma fatia do original —
/// é o que permite o `resolve` do caminho quente não alocar (Fase 4,
/// ACHADO-051: antes eram 2 `String` por chamada de import).
fn norm_dll_slice(s: &str) -> &str {
    // Só o nome-base: o guest pode passar o caminho completo
    // (`C:\WINDOWS\SYSTEM32\dinput8.dll`).
    let base = s.rsplit(['\\', '/']).next().unwrap_or(s);
    base.trim_end_matches(".dll").trim_end_matches(".DLL")
}

/// Hash (FNV-1a) da chave normalizada `(dll, função)`, calculado sobre os
/// bytes em minúsculas ASCII sem materializar nenhuma `String`. O índice
/// é chaveado por este hash; colisões são resolvidas verificando os
/// nomes de verdade nos candidatos (ordem de registro).
fn resolve_key_hash(dll: &str, name: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |b: u8| {
        h ^= b.to_ascii_lowercase() as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for &b in norm_dll_slice(dll).as_bytes() {
        feed(b);
    }
    feed(0xFF);
    for &b in name.as_bytes() {
        feed(b);
    }
    h
}

/// Hasher identidade p/ o índice do `resolve`: a chave já é o hash FNV
/// do nome normalizado — passar pelo SipHash do `HashMap` padrão só
/// custava (medido: o bench do `resolve` não melhorava sem isto).
#[derive(Default)]
struct IdentityHasher(u64);

impl Hasher for IdentityHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = n;
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

/// Registro central de funções HLE, resolvidas na hora do import.
#[derive(Default)]
pub struct HleRegistry {
    pub modules: Vec<HleModule>,
    /// Índice `hash(dll normalizada, função) → candidatos (módulo, função)`
    /// em ordem de registro, mantido por `add_module`. O `resolve` do
    /// caminho quente (`call_hle`, ~200k chamadas não-COM em 1 bi de
    /// instruções) fazia uma varredura linear com ~21 alocações de
    /// `String` por chamada; depois o índice por `(String, String)`
    /// reduziu a 2 alocações (normalizar a DLL + baixar a caixa da
    /// função). Agora a chave é só o hash FNV dos bytes normalizados —
    /// zero alocação no acerto, e os candidatos são verificados pelo nome
    /// (colisão de hash não resolve função errada). Semântica idêntica: o
    /// primeiro registro que casa vence. No `miss` do índice o `resolve`
    /// cai na varredura original — cobre módulos empurrados direto em
    /// `modules` sem passar por `add_module` (o campo é público).
    index: HashMap<u64, Vec<(usize, usize)>, BuildHasherDefault<IdentityHasher>>,
}

/// Um módulo HLE (uma DLL do sistema).
pub struct HleModule {
    pub dll: &'static str,
    pub functions: Vec<HleFunction>,
}

impl HleRegistry {
    /// Cria um registro vazio.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adiciona um módulo.
    pub fn add_module(&mut self, module: HleModule) {
        let m = self.modules.len();
        for (f, func) in module.functions.iter().enumerate() {
            // Primeiro registro vence (mesma ordem da varredura original):
            // se já há candidato com o mesmo nome normalizado, não entra.
            let key = resolve_key_hash(module.dll, func.name);
            let dup = self.index.get(&key).is_some_and(|cands| {
                cands.iter().any(|&(cm, cf)| {
                    let cmod = if cm == m { &module } else { &self.modules[cm] };
                    norm_dll_slice(cmod.dll).eq_ignore_ascii_case(norm_dll_slice(module.dll))
                        && cmod.functions[cf].name.eq_ignore_ascii_case(func.name)
                })
            });
            if !dup {
                self.index.entry(key).or_default().push((m, f));
            }
        }
        self.modules.push(module);
    }

    /// Resolve um import `(dll, nome)`. Casa sem diferenciar maiúsculas e
    /// ignorando o sufixo `.dll`. Sem alocação no acerto do índice.
    pub fn resolve(&self, dll: &str, name: &str) -> Option<&HleFunction> {
        if let Some(cands) = self.index.get(&resolve_key_hash(dll, name)) {
            for &(m, f) in cands {
                let module = &self.modules[m];
                if norm_dll_slice(module.dll).eq_ignore_ascii_case(norm_dll_slice(dll))
                    && module.functions[f].name.eq_ignore_ascii_case(name)
                {
                    return Some(&module.functions[f]);
                }
            }
        }
        self.resolve_slow(dll, name)
    }

    /// Varredura original (fallback do `resolve` quando o índice não tem
    /// a chave — ex.: módulo empurrado direto em `modules`).
    fn resolve_slow(&self, dll: &str, name: &str) -> Option<&HleFunction> {
        let want = norm_dll_name(dll);
        // Uma DLL pode estar dividida em vários módulos (ex.: kernel32 no
        // `module()` e no `kernel32_extra_module()`): procura em TODOS os
        // módulos com esse nome, não só no primeiro. Antes, `SetPriorityClass`
        // (só no extra) nunca resolvia porque o `find` parava no módulo
        // principal — e o Batman morria com UnimplementedImport.
        self.modules
            .iter()
            .filter(|m| norm_dll_name(m.dll) == want)
            .find_map(|m| {
                m.functions
                    .iter()
                    .find(|f| f.name.eq_ignore_ascii_case(name))
            })
    }

    /// Lista as funções de um módulo (para diagnóstico).
    pub fn functions_of(&self, dll: &str) -> Option<&[HleFunction]> {
        self.modules
            .iter()
            .find(|m| m.dll.eq_ignore_ascii_case(dll))
            .map(|m| m.functions.as_slice())
    }
}

/// Erro amigável para import ausente (falha rápida e clara, seção 6.3).
pub fn missing_import(dll: &str, function: &str) -> EmuError {
    EmuError::UnimplementedImport {
        dll: dll.to_string(),
        function: function.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::CallingConvention;
    use super::*;

    fn dummy_handler(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
        Ok(0)
    }

    fn func(name: &'static str) -> HleFunction {
        HleFunction {
            dll: "",
            name,
            convention: CallingConvention::Stdcall,
            stack_args: 0,
            handler: dummy_handler,
        }
    }

    fn registry() -> HleRegistry {
        let mut r = HleRegistry::new();
        r.add_module(HleModule {
            dll: "kernel32.dll",
            functions: vec![func("HeapAlloc"), func("HeapFree")],
        });
        // Mesmo DLL dividido em dois módulos: a função só existe no extra.
        r.add_module(HleModule {
            dll: "kernel32.dll",
            functions: vec![func("SetPriorityClass")],
        });
        r.add_module(HleModule {
            dll: "winmm.dll",
            functions: vec![func("mmioOpenA")],
        });
        r
    }

    #[test]
    fn resolve_index_igual_a_varredura() {
        let r = registry();
        let queries = [
            ("kernel32.dll", "HeapAlloc"),
            ("KERNEL32.DLL", "heapalloc"),
            ("kernel32", "HeapFree"),
            (r"C:\WINDOWS\SYSTEM32\kernel32.dll", "HeapAlloc"),
            ("kernel32.dll", "SetPriorityClass"),
            ("KERNEL32", "setpriorityclass"),
            ("winmm.dll", "mmioOpenA"),
            ("WINMM.DLL", "MMIOOPENA"),
            ("winmm", "mmioOpenA"),
            ("kernel32.dll", "HeapInexistente"),
            ("dinput8.dll", "DirectInput8Create"),
            ("", "HeapAlloc"),
        ];
        for (dll, name) in queries {
            let fast = r.resolve(dll, name).map(|f| f.name);
            let slow = r.resolve_slow(dll, name).map(|f| f.name);
            assert_eq!(fast, slow, "resolve({dll:?}, {name:?})");
        }
        // Primeiro módulo vence quando a função existe nos dois.
        let mut r2 = HleRegistry::new();
        r2.add_module(HleModule {
            dll: "a.dll",
            functions: vec![HleFunction {
                dll: "a.dll",
                name: "Dup",
                convention: CallingConvention::Stdcall,
                stack_args: 1,
                handler: dummy_handler,
            }],
        });
        r2.add_module(HleModule {
            dll: "a.dll",
            functions: vec![HleFunction {
                dll: "a.dll",
                name: "Dup",
                convention: CallingConvention::Stdcall,
                stack_args: 2,
                handler: dummy_handler,
            }],
        });
        assert_eq!(r2.resolve("a.dll", "Dup").unwrap().stack_args, 1);
    }

    /// Bench manual do caminho quente do `resolve` (Fase 4):
    /// `cargo test -p emu-api bench_resolve -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_resolve() {
        let r = registry();
        let queries = [
            ("KERNEL32.dll", "HeapAlloc"),
            ("kernel32.dll", "SetPriorityClass"),
            ("WINMM.dll", "mmioOpenA"),
        ];
        let n = 2_000_000u64;
        let t0 = std::time::Instant::now();
        let mut acc = 0usize;
        for i in 0..n {
            let (dll, name) = queries[(i % 3) as usize];
            acc += r.resolve(dll, name).map(|f| f.name.len()).unwrap_or(0);
        }
        let ns = t0.elapsed().as_nanos() as f64 / n as f64;
        println!("[bench-resolve] {ns:.1} ns/chamada acc={acc}");
    }

    #[test]
    fn resolve_cai_na_varredura_sem_add_module() {
        let mut r = registry();
        // Módulo empurrado direto em `modules` (sem `add_module`): o
        // índice não o conhece, mas o fallback resolve.
        r.modules.push(HleModule {
            dll: "extra.dll",
            functions: vec![func("ExtraFn")],
        });
        assert_eq!(
            r.resolve("extra.dll", "ExtraFn").map(|f| f.name),
            Some("ExtraFn")
        );
        assert!(r.resolve("extra.dll", "NaoExiste").is_none());
    }
}
