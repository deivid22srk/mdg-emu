/* d3d8test.c - PE de teste: cria o dispositivo D3D8, limpa e apresenta.
 * Freestanding (sem CRT). Carrega d3d8.dll dinamicamente. */
typedef void* HWND;
typedef void* HINSTANCE;
typedef unsigned int UINT;
typedef unsigned long DWORD;
typedef int BOOL;
typedef long HRESULT;
typedef unsigned long long UINT64;

/* IUnknown/COM: a vtable começa no objeto. */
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

/* D3DPRESENT_PARAMETERS (D3D8) - apenas os campos que importam para o boot. */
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

/* Assinaturas COM (thiscall): o `this` vem em ecx. A vtable é indexada. */
typedef HRESULT(__thiscall* CreateDeviceFn)(IDirect3D8*, UINT, UINT, HWND, DWORD,
                                            D3DPRESENT_PARAMETERS*,
                                            IDirect3DDevice8**);
typedef HRESULT(__stdcall* BeginSceneFn)(IDirect3DDevice8*);
typedef HRESULT(__stdcall* EndSceneFn)(IDirect3DDevice8*);
/* Clear(Count, pRects, Flags, Color, Z, Stencil) e
 * Present(pSourceRect, pDestRect, hDestWindowOverride, pDirtyRegion):
 * assinaturas reais do D3D8 — com args faltando o stdcall desequilibra
 * a pilha e o binário gerado (mingw) faultava em vez de sair limpo. */
typedef HRESULT(__stdcall* ClearFn)(IDirect3DDevice8*, DWORD, void*, DWORD,
                                    DWORD, float, DWORD);
typedef HRESULT(__stdcall* PresentFn)(IDirect3DDevice8*, void*, void*, HWND,
                                      void*);
typedef HRESULT(__stdcall* ReleaseFn)(void*);

/* O entry-point do PE é `start` (linker --entry=start, subsystem console). */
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
    /* vtable[15] = CreateDevice */
    CreateDeviceFn CreateDevice = (CreateDeviceFn)d3d->vtable[15];
    HRESULT hr = CreateDevice(d3d, 0, 1 /*HAL*/, 0, 0x40 /*SOFTWARE_VP*/, &pp, &dev);
    if (hr != 0 || !dev) {
        ExitProcess(13);
    }

    /* BeginScene (vtable[36]) / Clear (vtable[38]) / EndScene (37) / Present (17) */
    BeginSceneFn BeginScene = (BeginSceneFn)dev->vtable[36];
    ClearFn Clear = (ClearFn)dev->vtable[38];
    EndSceneFn EndScene = (EndSceneFn)dev->vtable[37];
    PresentFn Present = (PresentFn)dev->vtable[17];

    BeginScene(dev);
    Clear(dev, 0, 0, 0x1 /*TARGET*/ | 0x2 /*ZBUFFER*/, 0, 1.0f, 0);
    EndScene(dev);
    Present(dev, 0, 0, 0, 0);

    ExitProcess(0);
}
