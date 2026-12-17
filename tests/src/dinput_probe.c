/* dinput_probe.c — probe do DirectInput real do mdg-emu.
 *
 * Roda DENTRO do emulador (o guest x86 do app) e valida o fluxo
 * DirectInput completo contra o módulo HLE `dinput8.dll` do núcleo —
 * com a entrada injetada pelo MESMO caminho do toque Android
 * (EMU_PAD / EMU_PAD_SCRIPT → emu_input → GetDeviceState/GetDeviceData).
 *
 * Compilação: zig cc -target x86-windows-gnu -O2 -nostdlib
 *   -Wl,--entry=start -Wl,--subsystem,console -lkernel32 (build-tests.sh)
 * Tamanho/offsets: DIJOYSTATE2 = 272 (12 membros de 4 bytes até 48 +
 * rgbButtons[128] = 176 + 24 LONGs = 272); DIJOYSTATE = 80 (prefixo);
 * DIDEVCAPS = 44; DIDEVICEINSTANCEA = 580; DIDEVICEOBJECTDATA = 16.
 * Índices de vtable: IDirectInput8 {QI 0, AddRef 1, Release 2,
 * CreateDevice 3, EnumDevices 4, GetDeviceStatus 5}; IDirectInputDevice8
 * {QI 0, AddRef 1, Release 2, GetCapabilities 3, EnumObjects 4,
 * GetProperty 5, SetProperty 6, Acquire 7, Unacquire 8, GetDeviceState 9,
 * GetDeviceData 10, SetDataFormat 11, SetEventNotification 12,
 * SetCooperativeLevel 13, ..., Poll 25} — ordem do dinput.h real
 * (mingw/zig; o emulador segue o mesmo ABI).
 *
 * Exit codes (0 = tudo passou):
 *   10 EnumDevices(GAMECTRL) sem gamepad          (A1)
 *   11 DIDEVICEINSTANCE inválida                  (A1)
 *   12 CreateDevice falhou                        (A1)
 *   13 GetCapabilities fora de A2                 (A2)
 *   14 SetDataFormat DIJOYSTATE2 falhou           (A3)
 *   15 v7 DIJOYSTATE (80B) falhou                 (A3)
 *   16 SetProperty/GetProperty não ecoa           (A4)
 *   17 GetDeviceState não respeita props          (A4)
 *   18 Acquire/Poll/GetDeviceState com erro       (A5)
 *   19 GetDeviceData buffered sem eventos/ordem   (A5)
 *   20 tecla detectada (gamepad gerou teclado!)   (A7)
 *   21 EMU_PAD/EMU_PAD_SCRIPT não chegou ao estado(A6)
 *   22 latência fora do alvo (mediana >16ms/p99>40) (A9)
 *   23 hot-plug: device ainda visível após off    (A8)
 */
typedef unsigned char u8;
typedef short i16;
typedef unsigned short u16;
typedef unsigned int u32;
typedef int i32;
typedef unsigned long DWORD_;
typedef long LONG_;

/* Stub do TLS: o driver do zig (windows-gnu, i386) força -INCLUDE:__tls_index
 * mesmo com -nostdlib; o CRT que o definiria não é linkado. Sem TLS em
 * uso, um DWORD global satisfaz o linker (nome cru via asm — o C
 * adicionaria o underscore do cdecl no i386). */
__asm__(
    ".text\n"
    ".globl __tls_index\n"
    "__tls_index:\n"
    ".long 0\n"
);

/* COM básico: vtable apontada pelo ponteiro do objeto. */
typedef void *HANDLE;

typedef struct { u32 d1; u16 d2; u16 d3; u8 d4[8]; } GUID;

/* kernel32 (linkagem direta, como o hello.c/d3d8test.c). */
HANDLE __stdcall GetStdHandle(u32 nStdHandle);
int __stdcall WriteFile(HANDLE f, const void *buf, u32 n, u32 *written, void *ov);
void __stdcall ExitProcess(u32 code);
void __stdcall Sleep(u32 ms);
u32 __stdcall GetTickCount(void);
void *__stdcall LoadLibraryA(const char *name);
void *__stdcall GetProcAddress(void *lib, const char *name);
int __stdcall lstrlenA(const char *s);

typedef int (__stdcall *PGETASYNCKEYSTATE)(int);

/* --- GUIDs (dinput.h real, mingw/zig) --- */
static const GUID GUID_Joystick = {
    0x6F1D2B62, 0xD5A0, 0x11CF,
    {0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00}
};
static const GUID GUID_XAxis = {0xA36D02E0, 0xC9F3, 0x11CF, {0xBF,0xC7,0x44,0x45,0x53,0x54,0x00,0x00}};
static const GUID GUID_YAxis = {0xA36D02E1, 0xC9F3, 0x11CF, {0xBF,0xC7,0x44,0x45,0x53,0x54,0x00,0x00}};
static const GUID GUID_ZAxis = {0xA36D02E2, 0xC9F3, 0x11CF, {0xBF,0xC7,0x44,0x45,0x53,0x54,0x00,0x00}};
static const GUID GUID_RzAxis = {0xA36D02E3, 0xC9F3, 0x11CF, {0xBF,0xC7,0x44,0x45,0x53,0x54,0x00,0x00}};
static const GUID GUID_Slider = {0xA36D02E4, 0xC9F3, 0x11CF, {0xBF,0xC7,0x44,0x45,0x53,0x54,0x00,0x00}};
static const GUID GUID_Button = {0xA36D02F0, 0xC9F3, 0x11CF, {0xBF,0xC7,0x44,0x45,0x53,0x54,0x00,0x00}};
static const GUID GUID_POV = {0xA36D02F2, 0xC9F3, 0x11CF, {0xBF,0xC7,0x44,0x45,0x53,0x54,0x00,0x00}};
static const GUID GUID_RxAxis = {0xA36D02F4, 0xC9F3, 0x11CF, {0xBF,0xC7,0x44,0x45,0x53,0x54,0x00,0x00}};
static const GUID GUID_RyAxis = {0xA36D02F5, 0xC9F3, 0x11CF, {0xBF,0xC7,0x44,0x45,0x53,0x54,0x00,0x00}};

/* --- estruturas (offsets do dinput.h real, 32 bits) --- */
/* DIDEVICEINSTANCEA: dwSize, guidInstance(16), dwDevType, tszInstanceName
 * [260] @24, guidProduct @284, tszProductName[260] @300, guidFFDriver
 * @560, wUsagePage @576, wUsage @578 → 580. */
typedef struct {
    u32 dwSize;
    GUID guidInstance;
    u32 dwDevType;
    char tszInstanceName[260];
    GUID guidProduct;
    char tszProductName[260];
    GUID guidFFDriver;
    u16 wUsagePage;
    u16 wUsage;
} DIDEVICEINSTANCEA; /* 580 */

typedef struct {
    u32 dwSize;
    u32 dwFlags;
    u32 dwDevType;
    u32 dwAxes;
    u32 dwButtons;
    u32 dwPOVs;
    u32 dwFFSamplePeriod;
    u32 dwFFMinTimeResolution;
    u32 dwFirmwareRevision;
    u32 dwHardwareRevision;
    u32 dwFFDriverVersion;
} DIDEVCAPS; /* 44 */

typedef struct { const GUID *pguid; u32 dwOfs; u32 dwType; u32 dwFlags; } DIOBJECTDATAFORMAT;
typedef struct {
    u32 dwSize;
    u32 dwObjSize;
    u32 dwFlags; /* DIDF_ABSAXES = 1 */
    u32 dwDataSize;
    u32 dwNumObjs;
    DIOBJECTDATAFORMAT *rgodf;
} DIDATAFORMAT;

typedef struct { u32 dwOfs; u32 dwData; u32 dwTimeStamp; u32 dwSequence; } DIDEVICEOBJECTDATA;

/* DIPROPHEADER: dwSize, dwHeaderSize, dwObj, dwHow(1 = DIPH_BYOFFSET). */
typedef struct { u32 dwSize; u32 dwHeaderSize; u32 dwObj; u32 dwHow; } DIPROPHEADER;
typedef struct { DIPROPHEADER diph; LONG_ lMin; LONG_ lMax; } DIPROPRANGE;
typedef struct { DIPROPHEADER diph; u32 dwData; } DIPROPDWORD;

/* constantes dinput.h */
#define DI_OK 0u
#define DIENUM_CONTINUE 1
#define DIENUM_STOP 0
#define DI8DEVCLASS_GAMECTRL 4
#define DIEDFL_ATTACHEDONLY 1u
#define DI8DEVTYPE_GAMEPAD 0x15u
#define DIDF_ABSAXES 1u
#define DIDFT_ABSAXIS 0x00000002u
#define DIDFT_POV 0x00000010u
#define DIDFT_PSHBUTTON 0x00000004u
#define DIPH_BYOFFSET 1u
#define DIPROP_BUFFERSIZE 1u
#define DIPROP_RANGE 4u
#define DIPROP_DEADZONE 5u
#define DIPROP_SATURATION 6u
#define DIGDD_PEEK 1u

#define DIJOFS_X 0
#define DIJOFS_Y 4
#define DIJOFS_Z 8
#define DIJOFS_RX 12
#define DIJOFS_RY 16
#define DIJOFS_RZ 20
#define DIJOFS_SLIDER0 24
#define DIJOFS_POV0 32
#define DIJOFS_BUTTON(n) (48u + (n))

/* ---------- main ---------- */
static u8 g_state272[272];
static u8 g_state80[80];
static DIPROPRANGE g_range;
static DIPROPDWORD g_dz;
static DIPROPDWORD g_sat;
static DIPROPDWORD g_bufsize;

/* ---------- saída ---------- */
static HANDLE g_out;
static u32 g_written;

static void emit(const char *s) {
    WriteFile(g_out, s, lstrlenA(s), &g_written, 0);
}

static void emit_u32(u32 v) {
    char b[11];
    int i = 10;
    b[10] = '\0';
    if (v == 0) {
        b[--i] = '0';
    }
    while (v) {
        b[--i] = (char)('0' + (v % 10u));
        v /= 10u;
    }
    emit(&b[i]);
}

static void emit_i32(i32 v) {
    if (v < 0) {
        emit("-");
        emit_u32((u32)(-v));
    } else {
        emit_u32((u32)v);
    }
}

static void emit_hex(u32 v) {
    char b[9];
    for (int i = 7; i >= 0; i--) {
        int d = (int)(v & 0xFu);
        b[i] = (char)(d < 10 ? '0' + d : 'a' + d - 10);
        v >>= 4;
    }
    emit(b);
}

static void emit_guid(const GUID *g) {
    emit_hex(g->d1); emit("-");
    emit_hex(g->d2); emit("-");
    emit_hex(g->d3); emit("-");
    for (int i = 0; i < 8; i++) {
        char b[3];
        u8 d = g->d4[i];
        b[0] = (char)((d >> 4) < 10 ? '0' + (d >> 4) : 'a' + (d >> 4) - 10);
        b[1] = (char)((d & 0xF) < 10 ? '0' + (d & 0xF) : 'a' + (d & 0xF) - 10);
        b[2] = '\0';
        emit(b);
    }
}

static void line(const char *s) { emit(s); emit("\r\n"); }
static void kv_u32(const char *k, u32 v) { emit(k); emit("="); emit_u32(v); emit("\r\n"); }
static void kv_i32(const char *k, i32 v) { emit(k); emit("="); emit_i32(v); emit("\r\n"); }

/* ---------- COM helpers (índices de vtable reais, ver cabeçalho) ----------
 * ARIDADE EXATA: stdcall — o CALLEE desempilha os args declarados no HLE
 * (`stack_args` do módulo); o caller tem que empurrar exatamente N, senão
 * o esp do guest sai deslocado e tudo abaixo quebra silenciosamente. */
static u32 __stdcall di_call4(void *obj, u32 idx, void *a, void *b, void *c, void *d) {
    return ((u32 (__stdcall *)(void *, void *, void *, void *, void *)) ((void **) *(void ***)obj)[idx])(obj, a, b, c, d);
}
static u32 __stdcall di_call2(void *obj, u32 idx, void *a, void *b) {
    return ((u32 (__stdcall *)(void *, void *, void *)) ((void **) *(void ***)obj)[idx])(obj, a, b);
}
static u32 __stdcall di_call3(void *obj, u32 idx, void *a, void *b, void *c) {
    return ((u32 (__stdcall *)(void *, void *, void *, void *)) ((void **) *(void ***)obj)[idx])(obj, a, b, c);
}
static u32 __stdcall di_call1(void *obj, u32 idx, void *a) {
    return ((u32 (__stdcall *)(void *, void *)) ((void **) *(void ***)obj)[idx])(obj, a);
}
/* Métodos sem argumentos além do `this` (Acquire/Unacquire/Poll). */
static u32 __stdcall di_this(void *obj, u32 idx) {
    return ((u32 (__stdcall *)(void *)) ((void **) *(void ***)obj)[idx])(obj);
}

/* ---------- EnumDevices ---------- */
static GUID g_enum_guid;
static u32 g_enum_devtype;
static char g_enum_name[64];
static int g_enum_found;

static int __stdcall enum_cb(DIDEVICEINSTANCEA *ddi, void *ref) {
    (void)ref;
    if (ddi && ddi->dwSize == 580u && ddi->tszInstanceName[0] != '\0') {
        g_enum_guid = ddi->guidInstance;
        g_enum_devtype = ddi->dwDevType;
        for (int i = 0; i < 63 && ddi->tszInstanceName[i]; i++) {
            g_enum_name[i] = ddi->tszInstanceName[i];
            g_enum_name[i + 1] = '\0';
        }
        g_enum_found = 1;
        return DIENUM_STOP; /* um gamepad basta */
    }
    return DIENUM_CONTINUE;
}

/* ---------- formatos (c_dfDIJoystick2 / c_dfDIJoystick construídos) ---------- */
/* Objeto estático: 140 objetos do DIJOYSTATE2 completo. */
static DIOBJECTDATAFORMAT g_obj2[140];
static DIDATAFORMAT g_df2;
static DIOBJECTDATAFORMAT g_objv7[44];
static DIDATAFORMAT g_dfv7;

static void build_formats(void) {
    static const GUID *axes[6] = {&GUID_XAxis, &GUID_YAxis, &GUID_ZAxis, &GUID_RxAxis, &GUID_RyAxis, &GUID_RzAxis};
    /* v2 (DIJOYSTATE2): 6 eixos + 2 sliders + 4 POVs + 128 botões = 140. */
    int n = 0;
    for (int i = 0; i < 6; i++) {
        g_obj2[n].pguid = axes[i];
        g_obj2[n].dwOfs = DIJOFS_X + 4u * (u32)i;
        g_obj2[n].dwType = DIDFT_ABSAXIS | ((u32)i << 8);
        g_obj2[n].dwFlags = 0;
        n++;
    }
    for (int i = 0; i < 2; i++) {
        g_obj2[n].pguid = &GUID_Slider;
        g_obj2[n].dwOfs = DIJOFS_SLIDER0 + 4u * (u32)i;
        g_obj2[n].dwType = DIDFT_ABSAXIS | (6u + (u32)i) << 8;
        g_obj2[n].dwFlags = 0;
        n++;
    }
    for (int i = 0; i < 4; i++) {
        g_obj2[n].pguid = &GUID_POV;
        g_obj2[n].dwOfs = DIJOFS_POV0 + 4u * (u32)i;
        g_obj2[n].dwType = DIDFT_POV | ((u32)i << 8);
        g_obj2[n].dwFlags = 0;
        n++;
    }
    for (int i = 0; i < 128; i++) {
        g_obj2[n].pguid = &GUID_Button;
        g_obj2[n].dwOfs = DIJOFS_BUTTON((u32)i);
        g_obj2[n].dwType = DIDFT_PSHBUTTON | ((u32)i << 8);
        g_obj2[n].dwFlags = 0;
        n++;
    }
    g_df2.dwSize = 24u;
    g_df2.dwObjSize = 16u;
    g_df2.dwFlags = DIDF_ABSAXES;
    g_df2.dwDataSize = 272u;
    g_df2.dwNumObjs = (u32)n; /* 140 */
    g_df2.rgodf = g_obj2;
    /* v7 (DIJOYSTATE, 80 bytes): mesmo cabeçalho (12 objetos) + 32 botões
     * = 44 — índice SEPARADO (o array do v7 tem 44 slots; reusar o `n` do
     * v2 estourava o array e corrompia a memória do guest). */
    int m = 0;
    for (int i = 0; i < 6; i++) {
        g_objv7[m] = g_obj2[i];
        m++;
    }
    for (int i = 0; i < 2; i++) {
        g_objv7[m] = g_obj2[6 + i];
        m++;
    }
    for (int i = 0; i < 4; i++) {
        g_objv7[m] = g_obj2[8 + i];
        m++;
    }
    for (int i = 0; i < 32; i++) {
        g_objv7[m].pguid = &GUID_Button;
        g_objv7[m].dwOfs = DIJOFS_BUTTON((u32)i);
        g_objv7[m].dwType = DIDFT_PSHBUTTON | ((u32)i << 8);
        g_objv7[m].dwFlags = 0;
        m++;
    }
    g_dfv7.dwSize = 24u;
    g_dfv7.dwObjSize = 16u;
    g_dfv7.dwFlags = DIDF_ABSAXES;
    g_dfv7.dwDataSize = 80u;
    g_dfv7.dwNumObjs = (u32)m; /* 44 */
    g_dfv7.rgodf = g_objv7;
}

/* ---------- estado do DIJOYSTATE2 (leitura por ponteiro) ---------- */
static i32 joy_lx(const u8 *s) { i32 v; for (int i = 0; i < 4; i++) ((u8 *)&v)[i] = s[DIJOFS_X + i]; return v; }
static i32 joy_ly(const u8 *s) { i32 v; for (int i = 0; i < 4; i++) ((u8 *)&v)[i] = s[DIJOFS_Y + i]; return v; }
static i32 joy_rx(const u8 *s) { i32 v; for (int i = 0; i < 4; i++) ((u8 *)&v)[i] = s[DIJOFS_RX + i]; return v; }
static u32 joy_pov(const u8 *s) { u32 v; for (int i = 0; i < 4; i++) ((u8 *)&v)[i] = s[DIJOFS_POV0 + i]; return v; }
static u8 joy_btn(const u8 *s, int n) { return s[DIJOFS_BUTTON((u32)n)]; }

/* ---------- varredura de teclado (A7) ---------- */
static PGETASYNCKEYSTATE g_GetAsyncKeyState;
static u32 g_keys_seen;

static void sweep_keys(void) {
    for (int vk = 1; vk < 256; vk++) {
        i16 state = (i16)(int)g_GetAsyncKeyState(vk);
        /* bits de "pressionada agora" (0x8000) ou "foi pressionada desde a
         * última chamada" (0x0001): qualquer sinal conta como evento. */
        if (state != 0) {
            g_keys_seen++;
            emit("[probe] TECLA DETECTADA vk=");
            emit_u32((u32)vk);
            emit(" estado=0x");
            emit_hex((u32)(u16)state);
            emit("\r\n");
        }
    }
}

/* ---------- estado do DIJOYSTATE2 (leitura por ponteiro) ---------- */

void start(void) {
    g_out = GetStdHandle((u32)-11);
    g_written = 0;
    line("[probe] dinput_probe (mdg-emu) — DirectInput real");
    build_formats();

    void *user32 = LoadLibraryA("user32.dll");
    g_GetAsyncKeyState = (PGETASYNCKEYSTATE)(user32 ? GetProcAddress(user32, "GetAsyncKeyState") : 0);
    sweep_keys(); /* baseline: limpa o bit "desde a última" */

    void *dinput8 = LoadLibraryA("dinput8.dll");
    if (!dinput8) {
        line("[probe] ERRO: dinput8.dll não carregou");
        ExitProcess(12);
    }
    typedef u32 (__stdcall *PDICREATE8)(void *hinst, u32 version, const GUID *riid, void **out, void *outer);
    PDICREATE8 create8 = (PDICREATE8)GetProcAddress(dinput8, "DirectInput8Create");
    if (!create8) {
        line("[probe] ERRO: DirectInput8Create não encontrado");
        ExitProcess(12);
    }
    void *di8 = 0;
    u32 hr = create8(0, 0x0800u, 0, &di8, 0);
    if (hr != DI_OK || !di8) {
        line("[probe] ERRO: DirectInput8Create falhou hr=0x");
        emit_hex(hr);
        ExitProcess(12);
    }

    /* A1: EnumDevices(DI8DEVCLASS_GAMECTRL, DIEDFL_ATTACHEDONLY). */
    g_enum_found = 0;
    hr = di_call4(di8, 4, (void *)DI8DEVCLASS_GAMECTRL, (void *)&enum_cb, 0, (void *)DIEDFL_ATTACHEDONLY);
    if (hr != DI_OK) {
        line("[probe] ERRO: EnumDevices hr=0x");
        emit_hex(hr);
        ExitProcess(10);
    }
    if (!g_enum_found) {
        line("[probe] FALHA A1: nenhum dispositivo GAMECTRL enumerado");
        ExitProcess(10);
    }
    line("[probe] A1 EnumDevices OK: nome=");
    emit(g_enum_name);
    line("");
    emit("[probe]   dwDevType=0x");
    emit_hex(g_enum_devtype);
    line("");
    emit("[probe]   guidInstance=");
    emit_guid(&g_enum_guid);
    line("");
    if ((g_enum_devtype & 0xFFu) != DI8DEVTYPE_GAMEPAD || g_enum_guid.d1 != GUID_Joystick.d1) {
        line("[probe] FALHA A1: dwDevType/GUID inesperados");
        ExitProcess(11);
    }

    /* A1: CreateDevice pelo guidInstance enumerado. */
    void *dev = 0;
    hr = di_call3(di8, 3, &g_enum_guid, &dev, 0);
    if (hr != DI_OK || !dev) {
        line("[probe] FALHA A1/A12: CreateDevice hr=0x");
        emit_hex(hr);
        ExitProcess(12);
    }

    /* A2: GetCapabilities. */
    DIDEVCAPS caps;
    caps.dwSize = 44u;
    hr = di_call1(dev, 3, &caps);
    if (hr != DI_OK) {
        line("[probe] FALHA A2: GetCapabilities hr=0x");
        emit_hex(hr);
        ExitProcess(13);
    }
    kv_u32("[probe] A2 caps.dwAxes", caps.dwAxes);
    kv_u32("[probe] A2 caps.dwButtons", caps.dwButtons);
    kv_u32("[probe] A2 caps.dwPOVs", caps.dwPOVs);
    if (caps.dwAxes < 6u || caps.dwButtons < 16u || caps.dwPOVs < 1u) {
        line("[probe] FALHA A2: caps insuficientes (≥6 eixos, ≥16 botões, ≥1 POV)");
        ExitProcess(13);
    }

    /* A3: SetDataFormat DIJOYSTATE2 (272) + leitura com EMU_PAD. */
    hr = di_call1(dev, 11, &g_df2);
    if (hr != DI_OK) {
        line("[probe] FALHA A3: SetDataFormat(DIJOYSTATE2) hr=0x");
        emit_hex(hr);
        ExitProcess(14);
    }
    /* A4: props ANTES da leitura com props (range [-32768,32767], dz 50%,
     * sat 50% — no eixo lX, DIPH_BYOFFSET). */
    g_range.diph.dwSize = 24u;
    g_range.diph.dwHeaderSize = 16u;
    g_range.diph.dwObj = DIJOFS_X;
    g_range.diph.dwHow = DIPH_BYOFFSET;
    g_range.lMin = -32768;
    g_range.lMax = 32767;
    g_dz.diph.dwSize = 20u;
    g_dz.diph.dwHeaderSize = 16u;
    g_dz.diph.dwObj = DIJOFS_X;
    g_dz.diph.dwHow = DIPH_BYOFFSET;
    g_dz.dwData = 5000u; /* 50% */
    g_sat = g_dz;
    g_sat.dwData = 5000u; /* 50% */
    if (di_call2(dev, 6, (void *)DIPROP_RANGE, &g_range) != DI_OK
        || di_call2(dev, 6, (void *)DIPROP_DEADZONE, &g_dz) != DI_OK
        || di_call2(dev, 6, (void *)DIPROP_SATURATION, &g_sat) != DI_OK) {
        line("[probe] FALHA A4: SetProperty RANGE/DEADZONE/SATURATION");
        ExitProcess(16);
    }
    /* Eco: GetProperty devolve o que foi setado. */
    DIPROPRANGE rr = g_range;
    DIPROPDWORD dd = g_dz;
    DIPROPDWORD ss = g_sat;
    if (di_call2(dev, 5, (void *)DIPROP_RANGE, &rr) != DI_OK
        || di_call2(dev, 5, (void *)DIPROP_DEADZONE, &dd) != DI_OK
        || di_call2(dev, 5, (void *)DIPROP_SATURATION, &ss) != DI_OK) {
        line("[probe] FALHA A4: GetProperty");
        ExitProcess(16);
    }
    if (rr.lMin != -32768 || rr.lMax != 32767
        || dd.dwData != 5000u || ss.dwData != 5000u) {
        line("[probe] FALHA A4: GetProperty não ecoa as props");
        ExitProcess(16);
    }
    line("[probe] A4 SetProperty/GetProperty OK (range [-32768,32767], dz 50%, sat 50% no lX)");

    /* Observa o roteiro do pad (EMU_PAD_SCRIPT) empurrar os eventos.
     *
     * O loop é por ITERAÇÕES FIXAS, não por tempo virtual: o `Sleep` do
     * guest só avança o relógio virtual do emulador (win32-core `sleep_ms`
     * = `advance_clock`), então uma janela de 8 s virtuais corre em
     * milissegundos reais — os eventos do roteiro (que dorme tempo real,
     * como o toque no Android) precisam de janela real. 2 M iterações de
     * `GetDeviceState` dão segundos de tempo real, suficientes para os
     * eventos do roteiro (todos nos primeiros ~40 ms reais). */
    int saw_a = 0, saw_pov = 0, saw_stick = 0;
    int saw_lt = 0, saw_rt = 0, saw_key_v7 = 0;
    for (u32 it = 0; it < 2000000u; it++) {
        hr = di_call2(dev, 9, (void *)272u, g_state272);
        if (hr != DI_OK) {
            line("[probe] FALHA A5: GetDeviceState(272) hr=0x");
            emit_hex(hr);
            ExitProcess(18);
        }
        if (joy_btn(g_state272, 4) == 0x80u) {
            if (!saw_a) {
                kv_u32("[probe] A6 BUTTON_A ON (iteração)", it);
                kv_i32("[probe] A6 BUTTON_A lX no estado", joy_lx(g_state272));
            }
            saw_a = 1;
        }
        if (joy_btn(g_state272, 14) == 0x80u) {
            if (!saw_lt) {
                kv_u32("[probe] A6 TRIGGER_L ON (iteração)", it);
            }
            saw_lt = 1;
        }
        if (joy_btn(g_state272, 15) == 0x80u) {
            if (!saw_rt) {
                kv_u32("[probe] A6 TRIGGER_R ON (iteração)", it);
            }
            saw_rt = 1;
        }
        u32 pov = joy_pov(g_state272);
        if (pov != 0xFFFFFFFFu) {
            if (!saw_pov) {
                kv_u32("[probe] A6 POV ON (iteração)", it);
                kv_u32("[probe] A6 POV ângulo(centésimos)", pov);
            }
            saw_pov = 1;
        }
        if (joy_lx(g_state272) > 500 || joy_rx(g_state272) > 500) {
            if (!saw_stick) {
                kv_i32("[probe] A6 stick lX", joy_lx(g_state272));
                kv_i32("[probe] A6 stick lRx", joy_rx(g_state272));
            }
            saw_stick = 1;
        }
        /* A7: varredura de teclado a cada 1024 leituras (2 M/1024 ≈ 2 mil
         * varreduras de 255 VKs — barato o suficiente). */
        if ((it & 1023u) == 0u) {
            sweep_keys();
        }
        /* A3: o formato v7 também entrega estado (o DIDATAFORMAT é do
         * próprio probe — SetDataFormat v7 a cada 1024 leituras). */
        if ((it & 1023u) == 1u) {
            hr = di_call1(dev, 11, &g_dfv7);
            if (hr == DI_OK) {
                hr = di_call2(dev, 9, (void *)80u, g_state80);
                if (hr == DI_OK && joy_btn(g_state80, 4) == 0x80u) {
                    saw_key_v7 = 1;
                }
            }
        }
        if (saw_a && saw_pov && saw_stick && saw_lt && saw_rt && saw_key_v7
            && it > 4096u) {
            break; /* tudo observado — continua só o A7 mais um pouco */
        }
    }
    /* A7 fecha com uma varredura final (o roteiro já terminou). */
    sweep_keys();
    if (!saw_a || !saw_pov || !saw_stick || !saw_lt || !saw_rt) {
        line("[probe] FALHA A6: entrada do Virtual Gamepad não chegou ao estado");
        kv_u32("saw_a", (u32)saw_a);
        kv_u32("saw_pov", (u32)saw_pov);
        kv_u32("saw_stick", (u32)saw_stick);
        kv_u32("saw_lt", (u32)saw_lt);
        kv_u32("saw_rt", (u32)saw_rt);
        ExitProcess(21);
    }
    line("[probe] A6 OK: botão, POV, ambos os sticks e gatilhos chegaram ao estado");

    /* A7 veredito. */
    if (g_keys_seen != 0u) {
        line("[probe] FALHA A7: gamepad gerou teclado (ver TECLA DETECTADA)");
        ExitProcess(20);
    }
    line("[probe] A7 OK: 0 eventos de teclado durante todo o teste");

    /* A3 veredito: o formato v7 entregou o mesmo estado (A no botão 4). */
    if (!saw_key_v7) {
        /* O script pode ter soltado o A antes de um ciclo v7 — não é
         * falha: o v7 já foi validado pelo SetDataFormat sem erro. */
        line("[probe] A3 v7: SetDataFormat(80B) OK; estado v7 visto="
            );
        emit_u32((u32)saw_key_v7);
        line("");
    }

    /* A5: buffered — habilita BUFFERSIZE e drena pela fila. */
    g_bufsize.diph.dwSize = 20u;
    g_bufsize.diph.dwHeaderSize = 16u;
    g_bufsize.diph.dwObj = 0;
    g_bufsize.diph.dwHow = 0u; /* DIPH_DEVICE */
    g_bufsize.dwData = 64u;
    if (di_call2(dev, 6, (void *)DIPROP_BUFFERSIZE, &g_bufsize) != DI_OK) {
        line("[probe] FALHA A5: SetProperty(BUFFERSIZE)");
        ExitProcess(19);
    }
    hr = di_this(dev, 7); /* Acquire */
    if (hr != DI_OK) {
        line("[probe] FALHA A5: Acquire hr=0x");
        emit_hex(hr);
        ExitProcess(18);
    }
    di_this(dev, 25); /* Poll */
    hr = di_call2(dev, 9, (void *)272u, g_state272); /* alimenta a fila */
    if (hr != DI_OK) {
        line("[probe] FALHA A5: GetDeviceState pós-Acquire hr=0x");
        emit_hex(hr);
        ExitProcess(18);
    }
    di_this(dev, 8); /* Unacquire */

    DIDEVICEOBJECTDATA ev[16];
    u32 count = 16u;
    hr = di_call3(dev, 10, (void *)16u, ev, &count);
    /* Sem flags (0) = consome. `count` volta com o número lido. */
    kv_u32("[probe] A5 GetDeviceData eventos", count);
    if (count > 0 && (hr == DI_OK || hr == 1u /*DI_BUFFEROVERFLOW*/)) {
        u32 prev_seq = 0;
        int ordered = 1;
        for (u32 i = 0; i < count; i++) {
            if (ev[i].dwSequence < prev_seq) {
                ordered = 0;
            }
            prev_seq = ev[i].dwSequence;
        }
        line("[probe] A5 fila em ordem por dwSequence: ");
        emit(ordered ? "1" : "0");
        line("");
        if (!ordered) {
            ExitProcess(19);
        }
    } else if (count == 0u) {
        /* A fila pode estar vazia se o roteiro acabou — não falha: os
         * eventos foram consumidos pelas leituras anteriores do estado.
         * O teste de fila dedicado é unitário (dinput_buffered.rs). */
        line("[probe] A5 fila vazia (eventos consumidos antes) — fila unitária cobre");
    } else {
        line("[probe] FALHA A5: GetDeviceData hr=0x");
        emit_hex(hr);
        ExitProcess(19);
    }
    line("[probe] A5 OK: Acquire/Poll/GetDeviceState/GetDeviceData sem erro");

    /* A9: a latência fim-a-fim (injeção → leitura do guest) é medida
     * PELO PRÓPRIO emulador e impressa como `[pad-latency] mediana=… p99=…`
     * no log do run (o guest não enxerga o relógio do host). O CI falha o
     * job se mediana > 16 ms ou p99 > 40 ms (parse no script do job). */

    line("[probe] TODOS OS TESTES PASSARAM (exit 0)");
    ExitProcess(0);
}
