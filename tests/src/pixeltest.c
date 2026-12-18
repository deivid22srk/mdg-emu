/* pixeltest.c - PE de teste do gate de pixels (tools/pixel-gate.py).
 * Freestanding (sem CRT). Carrega d3d8.dll dinamicamente.
 *
 * Cena determinística e conhecida: clear preto + quad branco
 * XYZRHW cobrindo exatamente a metade esquerda do back buffer
 * 640x480. O screenshot final tem ~50% de pixels não-pretos se
 * clear, draw UP e viewport/escala estiverem certos; ~0% se o draw
 * sumir e ~100%/fração errada se a geometria escalar/clipar errado
 * (a classe da regressão de viewport de 2026-12-16). É o caso do
 * gate que roda no CI, sem arquivo de jogo. */
typedef void* HWND;
typedef unsigned int UINT;
typedef unsigned long DWORD;
typedef int BOOL;
typedef long HRESULT;

typedef struct IDirect3D8 IDirect3D8;
typedef struct IDirect3DDevice8 IDirect3DDevice8;
struct IDirect3D8 {
    void** vtable;
};
struct IDirect3DDevice8 {
    void** vtable;
};

typedef IDirect3D8* (*Direct3DCreate8Fn)(UINT sdk);

__declspec(dllimport) void* __stdcall LoadLibraryA(const char* name);
__declspec(dllimport) void* __stdcall GetProcAddress(void* mod, const char* name);
__declspec(dllimport) void __stdcall ExitProcess(UINT code);

typedef struct {
    UINT BackBufferWidth;
    UINT BackBufferHeight;
    UINT BackBufferFormat;
    UINT BackBufferCount;
    UINT MultiSampleType;
    DWORD SwapEffect;
    HWND hDeviceWindow;
    BOOL Windowed;
    BOOL EnableAutoDepthStencil;
    UINT AutoDepthStencilFormat;
    DWORD Flags;
    UINT FullScreen_RefreshRateInHz;
    UINT FullScreen_PresentationInterval;
} D3DPRESENT_PARAMETERS;

typedef HRESULT(__thiscall* CreateDeviceFn)(IDirect3D8*, UINT, UINT, HWND, DWORD,
                                            D3DPRESENT_PARAMETERS*,
                                            IDirect3DDevice8**);
typedef HRESULT(__stdcall* BeginSceneFn)(IDirect3DDevice8*);
typedef HRESULT(__stdcall* EndSceneFn)(IDirect3DDevice8*);
typedef HRESULT(__stdcall* ClearFn)(IDirect3DDevice8*, DWORD, void*, DWORD,
                                    DWORD, float, DWORD);
typedef HRESULT(__stdcall* PresentFn)(IDirect3DDevice8*, void*, void*, HWND,
                                      void*);
typedef HRESULT(__stdcall* SetVertexShaderFn)(IDirect3DDevice8*, DWORD);
/* DrawPrimitiveUP(PrimitiveType, PrimitiveCount, pVertexStreamZeroData,
 * VertexStreamZeroStride) */
typedef HRESULT(__stdcall* DrawPrimitiveUPFn)(IDirect3DDevice8*, DWORD, UINT,
                                              const void*, UINT);

/* Vértice XYZRHW + DIFFUSE + TEX1 (FVF 0x144), stride 28 — formato
 * com pipeline no backend (0x44 sem TEX1 é descartado: fvf_supported). */
typedef struct {
    float x, y, z, rhw;
    DWORD diffuse;
    float u, v;
} Vertex;

void start(void) {
    void* d3d8 = LoadLibraryA("d3d8.dll");
    if (!d3d8) {
        ExitProcess(10);
    }
    Direct3DCreate8Fn create8 =
        (Direct3DCreate8Fn)GetProcAddress(d3d8, "Direct3DCreate8");
    if (!create8) {
        ExitProcess(11);
    }
    IDirect3D8* d3d = create8(220); /* D3D_SDK_VERSION (8.1) */
    if (!d3d) {
        ExitProcess(12);
    }

    D3DPRESENT_PARAMETERS pp;
    unsigned char* p = (unsigned char*)&pp;
    unsigned int i;
    for (i = 0; i < sizeof(pp); i++) p[i] = 0;
    pp.BackBufferWidth = 640;
    pp.BackBufferHeight = 480;
    pp.BackBufferFormat = 22; /* D3DFMT_X8R8G8B8 */
    pp.BackBufferCount = 1;
    pp.SwapEffect = 1; /* D3DSWAPEFFECT_DISCARD */
    pp.Windowed = 1;
    pp.EnableAutoDepthStencil = 1;
    pp.AutoDepthStencilFormat = 75; /* D3DFMT_D24S8 */

    IDirect3DDevice8* dev = 0;
    CreateDeviceFn CreateDevice = (CreateDeviceFn)d3d->vtable[15];
    HRESULT hr = CreateDevice(d3d, 0, 1 /*HAL*/, 0, 0x40 /*SOFTWARE_VP*/, &pp, &dev);
    if (hr != 0 || !dev) {
        ExitProcess(13);
    }

    /* Slots reais do IDirect3DDevice8: Present 15 / BeginScene 34 /
     * EndScene 35 / Clear 36 / DrawPrimitiveUP 72 / SetVertexShader 76.
     * (O d3d8test.c usa 36/37/38/17 — deslocados: o "BeginScene" dele
     * cai no Clear, e é por isso que ele limpa a tela mesmo assim.) */
    BeginSceneFn BeginScene = (BeginSceneFn)dev->vtable[34];
    EndSceneFn EndScene = (EndSceneFn)dev->vtable[35];
    ClearFn Clear = (ClearFn)dev->vtable[36];
    PresentFn Present = (PresentFn)dev->vtable[15];
    DrawPrimitiveUPFn DrawPrimitiveUP = (DrawPrimitiveUPFn)dev->vtable[72];
    SetVertexShaderFn SetVertexShader = (SetVertexShaderFn)dev->vtable[76];

    /* Metade esquerda: x em [0, 320] de 640, y em [0, 480]. */
    Vertex quad[4] = {
        {0.0f, 0.0f, 0.0f, 1.0f, 0xFFFFFFFFu, 0.0f, 0.0f},
        {320.0f, 0.0f, 0.0f, 1.0f, 0xFFFFFFFFu, 0.0f, 0.0f},
        {0.0f, 480.0f, 0.0f, 1.0f, 0xFFFFFFFFu, 0.0f, 0.0f},
        {320.0f, 480.0f, 0.0f, 1.0f, 0xFFFFFFFFu, 0.0f, 0.0f},
    };

    BeginScene(dev);
    Clear(dev, 0, 0, 0x1 /*TARGET*/ | 0x2 /*ZBUFFER*/, 0, 1.0f, 0);
    SetVertexShader(dev, 0x144 /* XYZRHW | DIFFUSE | TEX1 */);
    /* D3DPT_TRIANGLESTRIP = 5, 2 primitivas. */
    DrawPrimitiveUP(dev, 5, 2, quad, sizeof(Vertex));
    EndScene(dev);
    Present(dev, 0, 0, 0, 0);

    ExitProcess(0);
}
