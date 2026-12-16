#!/usr/bin/env python3
"""Generate the mdg-emu progress map.

Reads the D3D8 COM vtable tables, the Win32 HLE module registrations, and
the DirectInput/DirectSound vtable tables from the code, combines them with
the per-method/per-function implementation status in the DATA tables below,
and writes:

  docs/progress.svg   treemap image (embedded in README.md): D3D8, Win32 HLE,
                      DirectInput/DirectSound, Missing APIs and CPU
                      instructions panels
  docs/progress.json  raw numbers behind the map
  docs/progress.md    full per-method/per-function tables

Usage (from the repo root):

    python3 tools/progress.py            # regenerate all three files
    python3 tools/progress.py --check    # exit 1 if the files are out of date

How the numbers are produced
-----------------------------
Totals come from the code, not from this file: the method lists are parsed
out of ``crates/emu-d3d8/src/objects.rs`` (one ``pub const`` table per
interface, in vtable order) and, for the vertex/index buffers, out of
``RESOURCE_BUFFER8_METHODS`` in ``crates/emu-core/src/d3d8.rs`` (its first
10 entries are the D3D8 layout; the D3D9 aliases at 10-12 are not counted).
The three ``IUnknown`` methods (``QueryInterface``/``AddRef``/``Release``)
are subtracted from every interface, so the totals match ``d3d8.h`` method
counts, not vtable slots.

The Win32 HLE totals are parsed out of the ``HleModule { dll, functions }``
literals in ``crates/emu-core/src/lib.rs``,
``crates/emu-win32-core/src/lib.rs`` and ``crates/emu-win32-ui/src/lib.rs``
(``f(...)``/``g(...)`` registrations and verbose ``HleFunction`` structs;
duplicates — a function registered in two modules — are deduped).
DirectInput/DirectSound use the same pattern: their vtable tables live in
``crates/emu-core/src/lib.rs`` and their DLL entry points
(``DirectInput8Create``, ``DirectSoundCreate8``) come from the HLE parse.

The per-method status (``done`` / ``partial`` / ``stub``) lives in the
DATA tables below. The D3D8 one was transcribed from the per-method tables
that used to live in README.md and re-verified against the dispatch in
``crates/emu-core/src/d3d8.rs`` (``device8()``, ``texture8()``,
``cube_texture8()``/``volume_texture8()`` which delegate slots 0-14 to
``texture8()``, and ``resource_buffer8()``). The Win32/DirectInput/
DirectSound ones were audited from the handler bodies and the dispatch
functions in ``crates/emu-core/src/d3d8.rs``. The script refuses to run if
any method in the parsed tables has no entry in the data tables, or if a
data table names a method that is not in the tables — so the map cannot
silently go stale when a vtable table gains a method.

DirectShow is implemented as a minimal stub (10/10 interfaces in
``crates/emu-core/src/directshow.rs`` — the graph pretends the cutscene
file loaded and finished instantly, so the Antz PlayCutscene passes
without faulting). D3DX8 has a module (``d3dx8_module()`` in
``crates/emu-core/src/d3d8.rs``) with the 12 audited exports implemented;
the FULL D3DX8 surface is ~311 functions (153 flat WINAPI exports + 158
COM methods), so the audited 12 are a small subset — see
FULL_SURFACE_D3DX8. The JIT section is not a
method count: it lists the translated instruction families with their
dynamic share of the 500M-instruction boot histogram
(``out/validate-render/jit-speed-findings.md`` §8.1).

Two scopes are tracked, and they must not be confused. (a) AUDITED: the
functions/interfaces this script classifies — the ones the 3 test games
touch or the audits covered. Percentages in the SVG/MD are over the
audited set. (b) FULL SURFACE: the complete official API of each
DLL/component, counted from the Wine ``.spec`` export lists and the
DirectX 8 SDK headers (see FULL_SURFACE_WIN32 / MISSING / the
``full_surface`` notes). The full-surface numbers are the honest
denominator; the audited percentages are NOT "percent of Windows". A DLL
with no HLE module at all (DirectDraw, DirectPlay, DirectMusic, OLEAUT32,
COMCTL32, WSOCK32, ...) is invisible to the audited scope — it only
appears in MISSING, with 0 implemented.

The CPU section (CPU_INSTRUCTIONS) tracks the x86 opcode map, not an API:
total = the complete researched ISA map (Intel SDM / Linux kernel
x86-opcode-map.txt / Wikipedia SIMD list / AMD 3DNow! manual), implemented
= what the INTERPRETER decodes AND executes correctly (prefixes included),
partial = decodes but with wrong semantics (the silent mis-decodes — e.g.
ADDSS decoded as ADDPS because decode_sse() ignores F2/F3/66), stub =
decodes to a no-op (x87 m80/BCD). The families OVERLAP by design: "0F
(2-byte)" counts all 256 op2 (including the MMX/SSE/SSE2/SSE3/3DNow! op2),
so the total 902 is a sum of families, not a partition of the ISA. The JIT
compiles fewer instructions than the interpreter (by design — 0 Sse
variants), so JIT coverage lives only in the findings, not here. See
out/validate-render/opcode-coverage-audit-findings.md and the
cpu_instructions key in progress.json.

To update the map when a method is implemented: move that method's entry
in the data tables to ``"done"`` (or ``"partial"``), adjust its ``note`` if
the behaviour changed, and run ``python3 tools/progress.py`` again. Do not
edit the generated files by hand.

Colour scale (documented in the SVG legend and in docs/progress.md)
--------------------------------------------------------------------
A tile's colour is set by the % of its methods that are implemented:

    0%   -> #d73a49 (red)
    50%  -> #e3b341 (yellow)
    100% -> #2ea043 (green)

interpolated linearly in RGB. Partial methods are NOT counted in the %;
they are listed in the tile tooltip and in docs/progress.md. Tile area is
proportional to the number of methods in the interface.

Layout follows AnyPS5's progress.svg: one squarified treemap panel on a
dark (#0d1117) card, white text, a heading with the overall percentage,
and a legend. (AnyPS5 fills each tile with one tiny cell per function;
here each tile is a solid colour from the scale above, because mdg-emu
tracks three buckets — implemented / partial / stub — instead of two.)
"""

import json
import re
import sys
from html import escape
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OBJECTS_RS = ROOT / "crates" / "emu-d3d8" / "src" / "objects.rs"
D3D8_RS = ROOT / "crates" / "emu-core" / "src" / "d3d8.rs"
OUT_DIR = ROOT / "docs"

# D3D8 interfaces, in the order their tables appear in objects.rs.
# (const name in objects.rs, display name). The vertex/index buffers have
# no table in objects.rs; they share RESOURCE_BUFFER8_METHODS in d3d8.rs.
TABLES = [
    ("IDIRECT3D8", "IDirect3D8"),
    ("IDIRECT3DDEVICE8", "IDirect3DDevice8"),
    ("IDIRECT3DSURFACE8", "IDirect3DSurface8"),
    ("IDIRECT3DSWAPCHAIN8", "IDirect3DSwapChain8"),
    ("IDIRECT3DTEXTURE8", "IDirect3DTexture8"),
    ("IDIRECT3DCUBETEXTURE8", "IDirect3DCubeTexture8"),
    ("IDIRECT3DVOLUMETEXTURE8", "IDirect3DVolumeTexture8"),
    ("IDIRECT3DVOLUME8", "IDirect3DVolume8"),
]
BUFFER_INTERFACES = ("IDirect3DVertexBuffer8", "IDirect3DIndexBuffer8")

IUnknown = ("QueryInterface", "AddRef", "Release")

# Short labels used inside the (sometimes tiny) treemap tiles. The full
# interface name is in the tile tooltip (<title>) and in docs/progress.md.
SHORT = {
    "IDirect3D8": "D3D8",
    "IDirect3DDevice8": "Device8",
    "IDirect3DSurface8": "Surface8",
    "IDirect3DSwapChain8": "SwapChain8",
    "IDirect3DTexture8": "Texture8",
    "IDirect3DCubeTexture8": "CubeTexture8",
    "IDirect3DVolumeTexture8": "VolumeTexture8",
    "IDirect3DVolume8": "Volume8",
    "IDirect3DVertexBuffer8": "VertexBuffer8",
    "IDirect3DIndexBuffer8": "IndexBuffer8",
}

# Even shorter labels for narrow tiles (used only when the SHORT label
# does not fit on its own line).
SHORT_TINY = {
    "VertexBuffer8": "VB8",
    "IndexBuffer8": "IB8",
}

STATUS_LABEL = {"done": "✅", "partial": "🟡", "stub": "❌"}

# Colour scale: red (0%) -> yellow (50%) -> green (100%).
RED = (215, 58, 73)      # #d73a49
YELLOW = (227, 179, 65)   # #e3b341
GREEN = (46, 160, 67)     # #2ea043
BG = "#0d1117"             # dark card, as in AnyPS5's progress.svg
WHITE = "#ffffff"

# --- per-method implementation status -------------------------------------
# DATA[interface][method] = {"status": "done"|"partial"|"stub", "note": str}
# Transcribed from README.md's per-method tables (since moved to
# docs/progress.md) and re-verified against crates/emu-core/src/d3d8.rs.
# Cube/volume textures share Texture8's slots 0-14 (they delegate to
# texture8()); the vertex/index buffer stubs are the fixed-value arms of
# resource_buffer8(). See the module docstring for how to update this.
DATA = {'IDirect3D8': {'CheckDepthStencilMatch': {'note': 'Refuses D32 (71), D15S1 (73) and D24X4S4 (79) with D3DERR_NOTAVAILABLE (D8VK); other depth formats succeed', 'status': 'done'},
                'CheckDeviceFormat': {'note': 'Real validation: adapter 0, HAL only, adapterfmt must be a display format; RENDERTARGET needs a display format, DEPTHSTENCIL needs D16/D24S8/D24X8/D16_LOCKABLE (D32/D15S1/D24X4S4 refused, D8VK §5.1), textures need a backend texture format, vertex/index buffers need VERTEXDATA/INDEX16/INDEX32; UNKNOWN is INVALIDCALL', 'status': 'done'},
                'CheckDeviceMultiSampleType': {'note': 'Real validation: adapter 0, HAL only, display format; only D3DMULTISAMPLE_NONE (0) — no multisampling; anything else is NOTAVAILABLE', 'status': 'done'},
                'CheckDeviceType': {'note': 'Real validation: adapter 0, HAL only, adapterfmt and backbufferfmt must be display formats (A8R8G8B8/X8R8G8B8/R5G6B5/X1R5G5B5/A1R5G5B5/A4R4G4B4); UNKNOWN is INVALIDCALL', 'status': 'done'},
                'CreateDevice': {'note': 'Creates the device and its implicit swap chain',
                                 'status': 'done'},
                'EnumAdapterModes': {'note': 'Writes the indexed mode from D3D8_MODES (8 modes; index 0 is 1024x768, 60 Hz, X8R8G8B8)', 'status': 'done'},
                'GetAdapterCount': {'note': 'Returns 1 (single adapter)', 'status': 'done'},
                'GetAdapterDisplayMode': {'note': 'Writes the display mode', 'status': 'done'},
                'GetAdapterIdentifier': {'note': 'Writes the full D3DADAPTER_IDENTIFIER8 (1068 bytes): Driver "mdg-emu" at +0, Description "mdg-emu Display" at +512, VendorId/DeviceId/Revision, fixed GUID, WHQLLevel', 'status': 'done'},
                'GetAdapterModeCount': {'note': 'Returns 8 (D3D8_MODES; index 0 is 1024x768 so Video=1 still selects it)', 'status': 'done'},
                'GetAdapterMonitor': {'note': 'Returns the constant monitor handle 1 (single virtual adapter)', 'status': 'done'},
                'GetDeviceCaps': {'note': 'Full D3DCAPS8 (212 bytes): VS 1.1, PS 1.4, max texture 4096, 8 lights, 8 texture stages (D8VK ConvertCaps8)', 'status': 'done'},
                'RegisterSoftwareDevice': {'note': 'Stores the software-device init callback '
                                                   '(data[0]); NULL is D3DERR_INVALIDCALL; the '
                                                   'callback is never invoked (no software device)',
                                           'status': 'done'}},
 'IDirect3DCubeTexture8': {'AddDirtyRect': {'note': 'S_OK by design — UnlockRect already uploads the locked face/level', 'status': 'done'},
                           'FreePrivateData': {'note': 'Removes the GUID-keyed private-data entry', 'status': 'done'},
                           'GetCubeMapSurface': {'note': 'Returns a per-face surface (face/level validated: INVALIDCALL otherwise); the surface stores the face (data[10]) and its UnlockRect uploads to that cube layer. GPU: cube-compatible image (VK_IMAGE_CREATE_CUBE_COMPATIBLE_BIT) + textureCube sampling + reflection-vector texcoords (D3DTSS_TCI_CAMERASPACEREFLECTIONVECTOR). Verified by unit tests (cube unlock + surface unlock send layer=face) and the generic D3D8 cube/volume test program (face 5 filled via the surface, sampled as cyan).',
                                                 'status': 'done'},
                           'GetDevice': {'note': 'Returns the creating device (data[8])', 'status': 'done'},
                           'GetLOD': {'note': 'Returns the stored LOD (0 by default)', 'status': 'done'},
                           'GetLevelCount': {'note': 'Real; mip dimensions are computed per level',
                                             'status': 'done'},
                           'GetLevelDesc': {'note': 'Real; mip dimensions are computed per level',
                                            'status': 'done'},
                           'GetPriority': {'note': 'Returns the stored priority (0 by default)', 'status': 'done'},
                           'GetPrivateData': {'note': 'Reads the GUID-keyed private-data list', 'status': 'done'},
                           'GetType': {'note': 'Real; mip dimensions are computed per level',
                                       'status': 'done'},
                           'LockRect': {'note': 'Real, per face', 'status': 'done'},
                           'PreLoad': {'note': 'S_OK by design — the resource is uploaded to the GPU on UnlockRect, so there is nothing to pre-load', 'status': 'done'},
                           'SetLOD': {'note': 'Stores the LOD (clamped to levels-1); only MANAGED textures honour it', 'status': 'done'},
                           'SetPriority': {'note': 'Returns the old priority; only MANAGED resources change it (D8VK rule)', 'status': 'done'},
                           'SetPrivateData': {'note': 'Stores bytes/IUnknown in the GUID-keyed private-data list (D8VK ComPrivateData)', 'status': 'done'},
                           'UnlockRect': {'note': 'Real, per face', 'status': 'done'}},
 'IDirect3DDevice8': {'ApplyStateBlock': {'note': 'Applies the recorded state block (render states, TSS, textures, material, lights, clips, shaders); unknown token returns INVALIDCALL', 'status': 'done'},
                      'BeginScene': {'note': 'Scene markers (no GPU work needed)',
                                     'status': 'done'},
                      'BeginStateBlock': {'note': 'Starts recording a state block; INVALIDCALL if already recording', 'status': 'done'},
                      'CaptureStateBlock': {'note': 'Re-captures the current state into an existing block', 'status': 'done'},
                      'Clear': {'note': 'Real per-flag clear (GPU): TARGET clears the '
                                        'color, ZBUFFER clears the depth buffer to `z` '
                                        '(render-pass clear value), STENCIL is recorded '
                                        '(no stencil buffer yet — D32_SFLOAT); a '
                                        'depth/stencil-only Clear does not wipe the color '
                                        'or the pending draws',
                                'status': 'done'},
                      'CopyRects': {'note': 'Real row-by-row copy between surfaces (format/depth validation, rects, pitch); GPU upload when the destination has a parent texture', 'status': 'done'},
                      'CreateAdditionalSwapChain': {'note': 'Real COM object; back-buffer size '
                                                            'stored for `GetBackBuffer`',
                                                    'status': 'done'},
                      'CreateCubeTexture': {'note': 'Full HLE object model (6 faces, per-face LockRect/UnlockRect, GetCubeMapSurface) with parameter validation (edge 0, edge > 4096, pool > 3, unknown format, NULL out -> D3DERR_INVALIDCALL) and clamped mip chain (levels=0 -> full chain); GPU: cube-compatible image (VK_IMAGE_CREATE_CUBE_COMPATIBLE_BIT, 6 layers, CUBE view) + textureCube sampling + reflection-vector texcoords. Verified by unit tests and the generic D3D8 cube/volume test program. Limitation: Usage=RENDERTARGET is accepted and stored, but render-to-cube-face is not supported (no SetRenderTarget to a cube face).',
                                            'status': 'done'},
                      'CreateDepthStencilSurface': {'note': 'Real surface with the requested w/h/format (D24S8=75)', 'status': 'done'},
                      'CreateImageSurface': {'note': 'Real surface with w/h/format and a guest pixel buffer (SYSTEMMEM)', 'status': 'done'},
                      'CreateIndexBuffer': {'note': 'Real guest buffer + GPU resource',
                                            'status': 'done'},
                      'CreatePixelShader': {'note': 'Real handle; PS 1.x tokens are stored and validated on SetPixelShader', 'status': 'done'},
                      # CreateQuery REMOVED 2026-12-08 (DirectShow agent, desbloqueando
                      # a regeneração): é um método D3D9 fantasma (slot 97) — o
                      # agente D3D8 já o removeu do source (d3d8-original-findings.md:
                      # "map counts 95, correct is 94"). Não existe em D3D8.
                      'CreateRenderTarget': {'note': 'Real surface with the requested w/h/format; ppSurface is args[5] (6 args, Lockable is args[4])', 'status': 'done'},
                      'CreateStateBlock': {'note': 'Captures the current state into a new block (token = guest object pointer)', 'status': 'done'},
                      'CreateTexture': {'note': 'Real GPU resource + pixel buffer; mip chain '
                                                'computed',
                                        'status': 'done'},
                      'CreateVertexBuffer': {'note': 'Real guest buffer + GPU resource',
                                             'status': 'done'},
                      'CreateVertexShader': {'note': 'Real handle; the declaration is parsed to a FVF (D3DVSD tokens) and the function tokens are stored', 'status': 'done'},
                      'CreateVolumeTexture': {'note': 'Full HLE object model (3D mip chain, LockBox/UnlockBox, GetVolumeLevel) with parameter validation (dimension 0, depth > 256, w/h > 4096, pool > 3, unknown format, NULL out -> D3DERR_INVALIDCALL) and clamped mip chain (levels=0 -> full chain over max(w,h,d)); GPU: real 3D image (VK_IMAGE_TYPE_3D) + 3D sampling in the shader; UnlockBox uploads the locked D3DBOX (offset_z/extent_depth). Verified by unit tests and the generic D3D8 cube/volume test program (slice 2 sampled as blue).',
                                              'status': 'done'},
                      'DeletePatch': {'note': 'D3D_OK — patch handles are app-managed; nothing '
                                      'is stored (arg count 2 -> 1, real COM signature)',
                                      'status': 'done'},
                      'DeletePixelShader': {'note': 'Removes the pixel shader; SetPixelShader with it afterwards returns INVALIDCALL', 'status': 'done'},
                      'DeleteStateBlock': {'note': 'Deletes the state block; INVALIDCALL for an unknown token', 'status': 'done'},
                      'DeleteVertexShader': {'note': 'Removes the vertex shader; SetVertexShader with it afterwards returns INVALIDCALL', 'status': 'done'},
                      'DrawIndexedPrimitive': {'note': 'Real draws, submitted to the GPU backend',
                                               'status': 'done'},
                      'DrawIndexedPrimitiveUP': {'note': 'Real draws, submitted to the GPU backend',
                                                 'status': 'done'},
                      'DrawPrimitive': {'note': 'Real draws, submitted to the GPU backend',
                                        'status': 'done'},
                      'DrawPrimitiveUP': {'note': 'Real draws, submitted to the GPU backend',
                                          'status': 'done'},
                      'DrawRectPatch': {'note': 'Real tessellation (Bernstein / uniform B-spline / Catmull-Rom, normals via derivatives, UV + diffuse interpolated) emitted as an indexed TriangleList through the UP path; NULL/unreadable is D3DERR_INVALIDCALL',
                                        'status': 'done'},
                      'DrawTriPatch': {'note': 'Real tessellation (barycentric Bernstein; BSPLINE/INTERPOLATE fall back to Bezier) emitted as an indexed TriangleList through the UP path; NULL/unreadable is D3DERR_INVALIDCALL',
                                       'status': 'done'},
                      'EndScene': {'note': 'Scene markers (no GPU work needed)', 'status': 'done'},
                      'EndStateBlock': {'note': 'Ends recording and writes the block token', 'status': 'done'},
                      'GetAvailableTextureMem': {'note': '64 MB minus the bytes allocated by CreateTexture/CreateVolumeTexture/CreateCubeTexture', 'status': 'done'},
                      'GetBackBuffer': {'note': "Real surface with the swap chain's real "
                                                'dimensions',
                                        'status': 'done'},
                      'GetClipPlane': {'note': 'Returns the 4 floats stored by SetClipPlane (zeros if never set)', 'status': 'done'},
                      'GetClipStatus': {'note': 'Returns the D3DCLIPSTATUS8 stored by SetClipStatus', 'status': 'done'},
                      'GetCreationParameters': {'note': 'Writes the D3DDEVICE_CREATION_PARAMETERS stored at CreateDevice', 'status': 'done'},
                      'GetCurrentTexturePalette': {'note': 'Returns the palette number stored by SetCurrentTexturePalette', 'status': 'done'},
                      'GetDepthStencilSurface': {'note': 'Returns the current depth/stencil surface (cached at SetRenderTarget), or a fresh D24S8 surface', 'status': 'done'},
                      'GetDeviceCaps': {'note': 'Full D3DCAPS8 (212 bytes), same as IDirect3D8::GetDeviceCaps', 'status': 'done'},
                      'GetDirect3D': {'note': 'Returns the `IDirect3D8` object', 'status': 'done'},
                      'GetDisplayMode': {'note': 'Real display size, 60 Hz', 'status': 'done'},
                      'GetFrontBuffer': {'note': 'Copies the real front buffer (GPU readback, BGRA8) into the destination surface (existing or fresh), converted to its format; empty surface when no frame was presented',
                                         'status': 'done'},
                      'GetGammaRamp': {'note': 'Returns the ramp set by SetGammaRamp, or the identity ramp (i*257) when never set', 'status': 'done'},
                      'GetIndices': {'note': 'Index buffer and base vertex index are stored and '
                                             'returned',
                                     'status': 'done'},
                      'GetInfo': {'note': 'Zeroes the struct and returns S_FALSE (D8VK behaviour for queries without data)', 'status': 'done'},
                      'GetLight': {'note': 'Returns the D3DLIGHT8 stored by SetLight; INVALIDCALL if never set', 'status': 'done'},
                      'GetLightEnable': {'note': 'Returns the enabled flag stored by LightEnable', 'status': 'done'},
                      'GetMaterial': {'note': 'Returns the D3DMATERIAL8 stored by SetMaterial, or the D3D8 default (Diffuse+Ambient white)', 'status': 'done'},
                      'GetPaletteEntries': {'note': 'Returns the 256 entries stored by SetPaletteEntries', 'status': 'done'},
                      'GetPixelShader': {'note': 'Returns the current pixel shader handle (0 = disabled)', 'status': 'done'},
                      'GetPixelShaderConstant': {'note': 'Returns the Vector4f constants stored by SetPixelShaderConstant', 'status': 'done'},
                      'GetPixelShaderFunction': {'note': 'Returns the PS tokens (MOREDATA protocol)', 'status': 'done'},
                      'GetRasterStatus': {'note': 'Writes D3DRASTER_STATUS (InVBlank=0, ScanLine=0)', 'status': 'done'},
                      'GetRenderState': {'note': 'Returns the stored render state, or the real D3D8 default', 'status': 'done'},
                      'GetRenderTarget': {'note': 'Returns the current render target (cached at SetRenderTarget), or a fresh back-buffer surface', 'status': 'done'},
                      'GetStreamSource': {'note': 'Stream source and stride are stored and '
                                                  'returned',
                                          'status': 'done'},
                      'GetTexture': {'note': 'Returns bound_textures[stage] (NULL when nothing is bound)', 'status': 'done'},
                      'GetTextureStageState': {'note': 'Returns the stored texture stage state, or the real D3D8 default', 'status': 'done'},
                      'GetTransform': {'note': 'World/view/projection matrices are stored and '
                                               'returned',
                                       'status': 'done'},
                      'GetVertexShader': {'note': 'Returns the current vertex shader handle or raw FVF', 'status': 'done'},
                      'GetVertexShaderConstant': {'note': 'Returns the Vector4f constants stored by SetVertexShaderConstant', 'status': 'done'},
                      'GetVertexShaderDeclaration': {'note': 'Returns the declaration tokens (MOREDATA protocol)', 'status': 'done'},
                      'GetVertexShaderFunction': {'note': 'Returns the function tokens (MOREDATA protocol)', 'status': 'done'},
                      'GetViewport': {'note': 'Viewport is stored and returned (the game sets '
                                              '1024×768; it never calls `GetViewport`)',
                                      'status': 'done'},
                      'LightEnable': {'note': 'Stores the enabled flag per light', 'status': 'done'},
                      'MultiplyTransform': {'note': 'World/view/projection matrices are stored and '
                                                    'returned',
                                            'status': 'done'},
                      'Present': {'note': 'Presents the current frame', 'status': 'done'},
                      'ProcessVertices': {'note': 'Transforms the stream-source vertices by the '
                                               'combined world×view×projection matrix (same as the '
                                               'draw path) into the destination buffer (XYZ or '
                                               'XYZRHW, DONOTCOPYDATA supported, blend weights '
                                               'preserved); INVALIDCALL on bad ranges/flags/FVFs; '
                                               'uploads the destination to the GPU',
                                               'status': 'done'},
                      'Reset': {'note': 'NULL params is D3DERR_INVALIDCALL; live D3DPOOL_DEFAULT resources (textures data[13], VB/IB data[9]) block it; otherwise recreates the implicit swap chain from D3DPRESENT_PARAMETERS, resizes the display and clears the cached RT/depth', 'status': 'done'},
                      'ResourceManagerDiscardBytes': {'note': 'D3D_OK — no managed-resource eviction; '
                                               'textures are uploaded on Unlock',
                                               'status': 'done'},
                      'SetClipPlane': {'note': 'Stores the 4 floats per clip plane index', 'status': 'done'},
                      'SetClipStatus': {'note': 'Stores the D3DCLIPSTATUS8', 'status': 'done'},
                      'SetCurrentTexturePalette': {'note': 'Stores the current texture palette number', 'status': 'done'},
                      'SetCursorPosition': {'note': 'Stores the position (data[9..10]); '
                                               'D3DCURSOR_IMMEDIATE_UPDATE has no effect without '
                                               'cursor composition',
                                               'status': 'done'},
                      'SetCursorProperties': {'note': 'Stores the hotspot (data[6..7]) and the '
                                               'cursor bitmap surface (data[8]); no cursor '
                                               'composition in the backend',
                                               'status': 'done'},
                      'SetGammaRamp': {'note': 'Stores the 768x u16 gamma ramp', 'status': 'done'},
                      'SetIndices': {'note': 'Index buffer and base vertex index are stored and '
                                             'returned',
                                     'status': 'done'},
                      'SetLight': {'note': 'Stores the D3DLIGHT8 (26 dwords) per light index', 'status': 'done'},
                      'SetMaterial': {'note': 'Stores the D3DMATERIAL8 (17 dwords)', 'status': 'done'},
                      'SetPaletteEntries': {'note': 'Stores the 256 palette entries', 'status': 'done'},
                      'SetPixelShader': {'note': 'Stores the current pixel shader handle; unknown handles return INVALIDCALL', 'status': 'done'},
                      'SetPixelShaderConstant': {'note': 'Stores Vector4f constants per register', 'status': 'done'},
                      'SetRenderState': {'note': 'Stores ALL render states (real D3D8 enum numbers and defaults); the blend trio is submitted to the GPU per draw', 'status': 'done'},
                      'SetRenderTarget': {'note': 'Stores the render target and depth/stencil surface (NULL RT falls back to the back buffer)', 'status': 'done'},
                      'SetStreamSource': {'note': 'Stream source and stride are stored and '
                                                  'returned',
                                          'status': 'done'},
                      'SetTexture': {'note': 'Binds `bound_textures[stage]`', 'status': 'done'},
                      'SetTextureStageState': {'note': 'Stores the texture stage state (real D3D8 enum numbers and defaults)', 'status': 'done'},
                      'SetTransform': {'note': 'World/view/projection matrices are stored and '
                                               'returned',
                                       'status': 'done'},
                      'SetVertexShader': {'note': 'Records the current FVF (drives UP draws, which '
                                                  'have no vertex buffer of their own)',
                                          'status': 'done'},
                      'SetVertexShaderConstant': {'note': 'Stores Vector4f constants per register', 'status': 'done'},
                      'SetViewport': {'note': 'Viewport is stored and returned (the game sets '
                                              '1024×768; it never calls `GetViewport`)',
                                      'status': 'done'},
                      'ShowCursor': {'note': 'Returns the previous visibility and stores the '
                                               'new one (data[11]); the cursor starts hidden',
                                               'status': 'done'},
                      'TestCooperativeLevel': {'note': 'D3D_OK — the device is never lost',
                                               'status': 'done'},
                      'UpdateTexture': {'note': 'Copies level 0 (HLE + GPU upload); the game '
                                                'itself never calls it — it uses `LockRect`; '
                                                'for cube/volume textures only face/slice 0 is '
                                                'copied',
                                        'status': 'done'},
                      'ValidateDevice': {'note': 'Writes *pNumPasses=1 (single pass)', 'status': 'done'}},
 'IDirect3DIndexBuffer8': {'FreePrivateData': {'note': 'Removes the GUID-keyed private-data entry', 'status': 'done'},
                           'GetDevice': {'note': 'Returns the creating device (data[5])', 'status': 'done'},
                           'GetDesc': {'note': 'Writes the real desc (Format/Type/Usage/Pool/Size); NULL out returns INVALIDCALL',
                                       'status': 'done'},
                           'GetPriority': {'note': 'Returns the stored priority (0 by default)',
                                           'status': 'done'},
                           'GetPrivateData': {'note': 'Reads the GUID-keyed private-data list', 'status': 'done'},
                           'GetType': {'note': 'Returns `VERTEXBUFFER` (6) / `INDEXBUFFER` (7)',
                                       'status': 'done'},
                           'Lock': {'note': '`Lock` returns a pointer into the real guest buffer; '
                                            '`Unlock` syncs it to the GPU (`UpdateBuffer`)',
                                    'status': 'done'},
                           'PreLoad': {'note': 'S_OK by design — the buffer is already sent to '
                                               'the GPU at Unlock',
                                       'status': 'done'},
                           'SetPriority': {'note': 'Returns the old priority; only MANAGED '
                                                   'resources change it (D8VK)',
                                             'status': 'done'},
                           'SetPrivateData': {'note': 'Stores bytes/IUnknown in the GUID-keyed private-data list (D8VK ComPrivateData)', 'status': 'done'},
                           'Unlock': {'note': '`Lock` returns a pointer into the real guest '
                                              'buffer; `Unlock` syncs it to the GPU '
                                              '(`UpdateBuffer`)',
                                      'status': 'done'}},
 'IDirect3DSurface8': {'FreePrivateData': {'note': 'Removes the GUID-keyed private-data entry', 'status': 'done'},
                       'GetContainer': {'note': 'Returns the parent texture (data[2]); surfaces without a parent return NULL', 'status': 'done'},
                       'GetDesc': {'note': 'Real dimensions (back-buffer size is carried from the '
                                           'present parameters)',
                                   'status': 'done'},
                       'GetDevice': {'note': 'Returns the creating device (data[8])', 'status': 'done'},
                       'GetPrivateData': {'note': 'Reads the GUID-keyed private-data list', 'status': 'done'},
                       'LockRect': {'note': 'Real upload path: the game writes pixels through '
                                            '`LockRect` and `UnlockRect` uploads them to the GPU '
                                            '(the RenderWare path; the game never uses device '
                                            '`UpdateTexture`)',
                                    'status': 'done'},
                       'SetPrivateData': {'note': 'Stores bytes/IUnknown in the GUID-keyed private-data list (D8VK ComPrivateData)', 'status': 'done'},
                       'UnlockRect': {'note': 'Real upload path: the game writes pixels through '
                                              '`LockRect` and `UnlockRect` uploads them to the GPU '
                                              '(the RenderWare path; the game never uses device '
                                              '`UpdateTexture`)',
                                      'status': 'done'}},
 'IDirect3DSwapChain8': {'GetBackBuffer': {'note': 'Real', 'status': 'done'},
                         'Present': {'note': 'Real', 'status': 'done'}},
 'IDirect3DTexture8': {'AddDirtyRect': {'note': 'S_OK by design — UnlockRect already uploads the locked region', 'status': 'done'},
                       'FreePrivateData': {'note': 'Removes the GUID-keyed private-data entry', 'status': 'done'},
                       'GetDevice': {'note': 'Returns the creating device (data[8])', 'status': 'done'},
                       'GetLOD': {'note': 'Returns the stored LOD (0 by default)', 'status': 'done'},
                       'GetLevelCount': {'note': 'Real; mip dimensions are computed per level',
                                         'status': 'done'},
                       'GetLevelDesc': {'note': 'Real; mip dimensions are computed per level',
                                        'status': 'done'},
                       'GetPriority': {'note': 'Returns the stored priority (0 by default)', 'status': 'done'},
                       'GetPrivateData': {'note': 'Reads the GUID-keyed private-data list', 'status': 'done'},
                       'GetSurfaceLevel': {'note': 'Real; mip dimensions are computed per level',
                                           'status': 'done'},
                       'GetType': {'note': 'Real; mip dimensions are computed per level',
                                   'status': 'done'},
                       'LockRect': {'note': 'Real; mip dimensions are computed per level',
                                    'status': 'done'},
                       'PreLoad': {'note': 'S_OK by design — the resource is uploaded to the GPU on UnlockRect/UnlockBox, so there is nothing to pre-load', 'status': 'done'},
                       'SetLOD': {'note': 'Stores the LOD (clamped to levels-1); only MANAGED textures honour it', 'status': 'done'},
                       'SetPriority': {'note': 'Returns the old priority; only MANAGED resources change it (D8VK rule)', 'status': 'done'},
                       'SetPrivateData': {'note': 'Stores bytes/IUnknown in the GUID-keyed private-data list (D8VK ComPrivateData)', 'status': 'done'},
                       'UnlockRect': {'note': 'Real; mip dimensions are computed per level',
                                      'status': 'done'}},
 'IDirect3DVertexBuffer8': {'FreePrivateData': {'note': 'Removes the GUID-keyed private-data entry', 'status': 'done'},
                            'GetDevice': {'note': 'Returns the creating device (data[5])', 'status': 'done'},
                            'GetDesc': {'note': 'Writes the real desc (Format/Type/Usage/Pool/Size/FVF); NULL out returns INVALIDCALL',
                                        'status': 'done'},
                            'GetPriority': {'note': 'Returns the stored priority (0 by default)',
                                            'status': 'done'},
                            'GetPrivateData': {'note': 'Reads the GUID-keyed private-data list', 'status': 'done'},
                            'GetType': {'note': 'Returns `VERTEXBUFFER` (6) / `INDEXBUFFER` (7)',
                                        'status': 'done'},
                            'Lock': {'note': '`Lock` returns a pointer into the real guest buffer; '
                                             '`Unlock` syncs it to the GPU (`UpdateBuffer`)',
                                     'status': 'done'},
                            'PreLoad': {'note': 'S_OK by design — the buffer is already sent to '
                                                'the GPU at Unlock',
                                        'status': 'done'},
                            'SetPriority': {'note': 'Returns the old priority; only MANAGED '
                                                    'resources change it (D8VK)',
                                              'status': 'done'},
                            'SetPrivateData': {'note': 'Stores bytes/IUnknown in the GUID-keyed private-data list (D8VK ComPrivateData)', 'status': 'done'},
                            'Unlock': {'note': '`Lock` returns a pointer into the real guest '
                                               'buffer; `Unlock` syncs it to the GPU '
                                               '(`UpdateBuffer`)',
                                       'status': 'done'}},
 'IDirect3DVolumeTexture8': {'AddDirtyBox': {'note': 'S_OK by design — UnlockBox already uploads the locked region, so the dirty mark is honoured without extra state', 'status': 'done'},
                             'FreePrivateData': {'note': 'Removes the GUID-keyed private-data entry', 'status': 'done'},
                             'GetDevice': {'note': 'Returns the creating device (data[8])', 'status': 'done'},
                             'GetLOD': {'note': 'Returns the stored LOD (0 by default)', 'status': 'done'},
                             'GetLevelCount': {'note': 'Real; mip dimensions are computed per '
                                                       'level',
                                               'status': 'done'},
                             'GetLevelDesc': {'note': 'Real; mip dimensions are computed per level',
                                              'status': 'done'},
                             'GetPriority': {'note': 'Returns the stored priority (0 by default)', 'status': 'done'},
                             'GetPrivateData': {'note': 'Reads the GUID-keyed private-data list', 'status': 'done'},
                             'GetType': {'note': 'Real; mip dimensions are computed per level',
                                         'status': 'done'},
                             'GetVolumeLevel': {'note': 'Returns the real IDirect3DVolume8 of the level (3D mip dims, 3D offsets)', 'status': 'done'},
                             'LockBox': {'note': 'Real D3DLOCKED_BOX (RowPitch/SlicePitch/pBits) with box validation; box outside the level -> INVALIDCALL', 'status': 'done'},
                             'PreLoad': {'note': 'S_OK by design — the resource is uploaded to the GPU on UnlockBox, so there is nothing to pre-load', 'status': 'done'},
                             'SetLOD': {'note': 'Stores the LOD (clamped to levels-1); only MANAGED textures honour it', 'status': 'done'},
                             'SetPriority': {'note': 'Returns the old priority; only MANAGED resources change it (D8VK rule)', 'status': 'done'},
                             'SetPrivateData': {'note': 'Stores bytes/IUnknown in the GUID-keyed private-data list (D8VK ComPrivateData)', 'status': 'done'},
                             'UnlockBox': {'note': 'Uploads the locked region to the GPU (2D projection of the box Front slice)', 'status': 'done'}},
 'IDirect3DVolume8': {'FreePrivateData': {'note': 'Removes the GUID-keyed private-data entry', 'status': 'done'},
                     'GetContainer': {'note': 'Returns the parent texture (data[2])', 'status': 'done'},
                     'GetDesc': {'note': 'Writes the real D3DVOLUME_DESC (Format/Type/Usage/Pool/Size/W/H/D)', 'status': 'done'},
                     'GetDevice': {'note': 'Returns the creating device (data[8])', 'status': 'done'},
                     'GetPrivateData': {'note': 'Reads the GUID-keyed private-data list', 'status': 'done'},
                     'LockBox': {'note': 'Real D3DLOCKED_BOX with box validation; box outside the level -> INVALIDCALL', 'status': 'done'},
                     'SetPrivateData': {'note': 'Stores bytes/IUnknown in the GUID-keyed private-data list (D8VK ComPrivateData)', 'status': 'done'},
                     'UnlockBox': {'note': 'Uploads the locked region to the GPU', 'status': 'done'}},
}


# ---------------------------------------------------------------------------
# Win32 HLE
# ---------------------------------------------------------------------------
# The Win32 API is emulated by the HLE module system: each DLL registers its
# exported functions in an `HleModule { dll, functions: vec![...] }` literal,
# either as `f("Name", stack_args, handler)` / `g("Name", stack_args, handler)`
# calls or as verbose `HleFunction { dll, name, ... }` structs.
# parse_hle() reads those registrations from the three source files, so the
# totals below come from the code, not from a hand list. The classification
# (done/partial/stub) is hand-audited from the handler bodies: having a
# handler is NOT the same as doing the real work — a handler that returns a
# fixed value is partial, and one that returns success without effect is a
# stub.
#
# Status meanings (same as the D3D8 map):
#   done    — the handler does the real work (reads/writes real state), or
#             returns a value that is genuinely correct for this emulator
#             (a fixed handle/ID/code page that is the right answer here:
#             the emulator's locale IS en-US, its code page IS 1252, its
#             double-click time IS the 500 ms default).
#   partial — the handler does part of the work, or returns a fixed /
#             approximate value that is usable but not the real answer
#             (fixed date, fixed disk space, default-only INI read, a
#             fixed cursor position, a message queue that ignores
#             PM_NOREMOVE).
#   stub    — the handler returns a value without doing the work, in a way
#             that loses information or could mislead the game (HeapFree
#             never frees, ResetEvent never resets, GetWindowLongA always
#             returns 0, DefWindowProcA returns 0 for every message).


def _w(status, note):
    """One classification entry: {"status": ..., "note": ...}."""
    return {"status": status, "note": note}


HLE_FILES = [
    ROOT / "crates/emu-core/src/lib.rs",
    ROOT / "crates/emu-win32-core/src/lib.rs",
    ROOT / "crates/emu-win32-ui/src/lib.rs",
]

# d3d8.dll / d3d8d.dll exports are covered by the D3D8 section (the DLL
# entry points Direct3DCreate8/DebugSetMute), not by the Win32 HLE section —
# compute_win32_stats() excludes them; compute_d3d8_entry_points() uses them.


def _hle_module_blocks(src):
    """Yield the source span of each `HleModule { ... }` literal.

    Brace-matched, so handler functions defined before the literal are not
    mistaken for registrations. Only the struct literal is matched (at the
    start of a line) — not the `-> HleModule {` that opens the module
    function's body.
    """
    for m in re.finditer(r"^(\s*)HleModule\s*\{", src, re.M):
        i = m.end() - 1  # the opening '{'
        depth = 0
        j = i
        while j < len(src):
            c = src[j]
            if c == "{":
                depth += 1
            elif c == "}":
                depth -= 1
                if depth == 0:
                    yield src[i : j + 1]
                    break
            j += 1


def parse_hle():
    """Parse {(dll, function)} pairs from the HLE module definitions.

    Returns a dict: dll (short name, e.g. "kernel32") -> set of function
    names. Duplicates (the same function registered in two modules, e.g.
    kernel32's GetCurrentDirectoryA in both module() and
    kernel32_extra_module()) are deduped; the duplicates are reported in
    the JSON notes.
    """
    by_dll = {}
    dups = []
    for path in HLE_FILES:
        src = path.read_text(encoding="utf-8")
        for block in _hle_module_blocks(src):
            m = re.search(r'dll:\s*"([^"]+)"', block)
            if m is None:
                continue
            dll = m.group(1)
            short = dll.removesuffix(".dll")
            names = set()
            names.update(re.findall(r'[fg]\("([^"]+)",\s*\d+', block))
            # Registrações quebra-linha (f(\n"name",\n1,\nhandler)) — o
            # padrão de uma linha só não era suficiente (ACHADO-056/W32-27:
            # SetUnhandledExceptionFilter, WritePrivateProfileStringA e
            # companhia ficavam fora da contagem).
            names.update(re.findall(r'[fg]\(\s*"([^"]+)",\s*\d+', block))
            for d2, name in re.findall(
                r'HleFunction\s*\{\s*dll:\s*"([^"]+)",\s*name:\s*"([^"]+)"', block
            ):
                if d2 == dll:
                    names.add(name)
            for name in names:
                if name in by_dll.setdefault(short, set()):
                    dups.append((short, name))
                by_dll[short].add(name)
    return by_dll, dups


# Win32 HLE classification, by DLL (short name) and function. Audited from
# the handler bodies in crates/emu-core/src/lib.rs,
# crates/emu-win32-core/src/lib.rs and crates/emu-win32-ui/src/lib.rs.
WIN32_DATA = {
    "kernel32": {
        "CopyFileA": _w("done", "Real VFS copy (guest_copy_file); empty paths set ERROR_FILE_NOT_FOUND, fail_if_exists over an existing dst sets ERROR_FILE_EXISTS (80)"),
        "CopyFileW": _w("done", "Same copy path as CopyFileA with wide paths"),
        "CreateDirectoryW": _w("done", "Creates the directory via the VFS (file_create_dir); return is the boolean result"),
        "CreateProcessA": _w("partial", "One-PE policy: returns FALSE + ERROR_NOT_SUPPORTED (installers follow their error path instead of waiting for a child handle); logs app/cmd under EMU_TRACE"),
        "DeleteFileW": _w("done", "Removes the file via the VFS (file_remove); boolean result"),
        "DosDateTimeToFileTime": _w("done", "Converts the DOS date/time bitfields to a 64-bit FILETIME (year-1980/month/day + 2s seconds since 1601 epoch math); NULL lpFileTime is ERROR_INVALID_PARAMETER (87)"),
        "FileTimeToDosDateTime": _w("done", "Inverse of DosDateTimeToFileTime: FILETIME -> DOS date/time bitfields; NULL outputs are ERROR_INVALID_PARAMETER (87)"),
        "FileTimeToLocalFileTime": _w("done", "Local time == UTC in this emulator (GetLocalTime == GetSystemTime): 64-bit copy with ERROR_INVALID_PARAMETER on NULL args"),
        "LocalFileTimeToFileTime": _w("done", "Same identity conversion as FileTimeToLocalFileTime (no timezone model)"),
        "ExpandEnvironmentStringsA": _w("done", "Expands %VAR% from the virtual environment (case-insensitive; unknown vars stay as %VAR% like Windows); returns the required size incl. NUL when the buffer is small/NULL"),
        "ExpandEnvironmentStringsW": _w("done", "Same expansion path as the A variant (shared handler)"),
        "FindResourceA": _w("done", "Real resource directory walk of the mapped PE (name/type by string or ordinal) returning the resource handle; 0 when not found"),
        "FormatMessageA": _w("partial", "No Windows message tables: empty buffer + 0 (the caller falls back to its own text); FORMAT_MESSAGE_* flags are not interpreted"),
        "FreeResource": _w("done", "The data lives in the mapped image; nothing to free — TRUE"),
        "GetDiskFreeSpaceA": _w("done", "Same host numbers as GetDiskFreeSpaceExA expressed in 4 KiB clusters (sectors-per-cluster/bytes-per-sector/free/total)"),
        "GetShortPathNameA": _w("partial", "No 8.3 alias space in this VFS: returns the long path itself (truncated to cch) plus the required length"),
        "GetSystemDefaultLCID": _w("done", "Returns 0x0409 (en-US)"),
        "GlobalAddAtomA": _w("partial", "Synthetic monotonic atoms from 0xC000 — the name->atom table is not kept, so GlobalFindAtom/GetAtomName would not round-trip"),
        "GlobalDeleteAtom": _w("done", "No-op, returns 0 (atoms are never reclaimed)"),
        "GlobalHandle": _w("done", "The handle IS the pointer (GMEM_FIXED semantics): returns the argument"),
        "GlobalMemoryStatus": _w("done", "Fills the 32-byte MEMORYSTATUS with plausible fixed values (all fields != 0; SpongeBob's requirement check needs dwAvailPhys/dwTotalPageFile/dwAvailPageFile/dwTotalVirtual != 0)"),
        "IsValidCodePage": _w("done", "TRUE for the known code-page table (437, 1252, ...), FALSE otherwise"),
        "LoadLibraryExA": _w("done", "Loads a real guest module from the VFS (load_guest_module, relocations/imports applied) and returns its base; NULL name returns the main module base; unknown names fall back to the fake library table"),
        "LoadLibraryExW": _w("done", "Same loading path as the A variant with wide paths"),
        "LoadResource": _w("done", "Maps the resource handle to the real VA in the mapped image (also accepts the Delphi (hmod, handle) two-arg convention); 0 when unknown"),
        "LocalAlloc": _w("done", "Real guest_alloc with LMEM_ZEROINIT zero-fill (the ATV/Delphi setup depends on it)"),
        "LocalFree": _w("done", "guest_free; returns NULL on success like the API"),
        "LocalReAlloc": _w("done", "New block + copy of min(old heap size, new size) with LMEM_ZEROINIT fill of the tail, like HeapReAlloc"),
        "LockResource": _w("done", "The LoadResource handle IS the pointer: resolves to the real VA (also accepts the direct HGLOBAL and the Delphi arg1)"),
        "MoveFileA": _w("done", "Copy + delete via the VFS; same-path move returns TRUE, failures set ERROR_FILE_NOT_FOUND"),
        "MoveFileW": _w("done", "Same move path as MoveFileA with wide paths"),
        "MulDiv": _w("done", "64-bit (a*b)/c with i32 wrapping return; denominator 0 returns -1 per the contract"),
        "OpenFile": _w("done", "Legacy HFILE open via the VFS (OF_READ/OF_WRITE/OF_READWRITE/OF_CREATE); fills the OFSTRUCT and returns -1 + ERROR_FILE_NOT_FOUND on failure"),
        "RemoveDirectoryA": _w("done", "Removes the directory via the VFS; failure sets ERROR_PATH_NOT_FOUND (3)"),
        "RemoveDirectoryW": _w("done", "Same removal path as the A variant"),
        "SearchPathA": _w("done", "Searches lpPath (';' list) + the emulator's standard directories and copies the resolved path (+ lpFilePart); 0 when not found"),
        "SetFileTime": _w("partial", "File timestamps are not observed by the guest yet: returns TRUE without storing the times"),
        "SizeofResource": _w("done", "Returns the size recorded for the resource handle (0 when unknown)"),
        "SleepEx": _w("done", "Advances the virtual clock by dwMilliseconds (INFINITE skips) and yields; always WAIT_TIMEOUT (258) — alertable APCs are not modeled"),
        "VerLanguageNameA": _w("partial", "Always 'English' (en-US) for any language id, truncated to cch"),
        "_lclose": _w("done", "Real VFS close; HFILE_ERROR (-1) on failure"),
        "_lcreat": _w("done", "Real VFS create/truncate open; HFILE_ERROR (-1) on failure"),
        "_llseek": _w("done", "Real VFS seek (origin 0/1/2); returns the new pointer or HFILE_ERROR"),
        "_lopen": _w("done", "Real VFS open with the OF_* mode; sets ERROR_FILE_NOT_FOUND + HFILE_ERROR on failure"),
        "_lread": _w("done", "Real VFS read returning the byte count (HFILE_ERROR on fault)"),
        "_lwrite": _w("done", "Real VFS write returning the byte count (HFILE_ERROR on fault)"),
        "GetPrivateProfileSectionA": _w("done", "Reads the INI section from the real file via the VFS and emits every key=value as a NUL-terminated list closed by an extra NUL; returns the bytes written (empty/0 on missing file or NULL args)"),
        "GetSystemTimeAsFileTimePrecise": _w("done", "Same handler as GetSystemTimeAsFileTime (the virtual clock is already the single source)"),
        "InitializeCriticalSectionAndSpinCount": _w("partial", "Same cooperative stub as InitializeCriticalSection: zeroes the 6-dword CRITICAL_SECTION (spin count ignored) and returns TRUE; no contention semantics — ACHADO-033 tracks the real implementation"),
        "CancelIo": _w("done", "Returns 1: file I/O is synchronous (ReadFileEx/WriteFileEx complete inline), so there is never a pending overlapped operation to cancel"),
        "CloseHandle": _w("done", "Closes the handle (file_close)"),
        "CompareStringA": _w("done", "Real byte-wise comparison (1/2/3); locale collation differences are edge cases"),
        "CompareStringW": _w("done", "Wide mirror of CompareStringA: real u16 comparison (1/2/3); locale collation differences are edge cases"),
        "CreateDirectoryA": _w("done", "Creates the directory via the VFS"),
        "CreateEventA": _w("done", "Creates a real sync object (manual-reset flag honoured)"),
        "CreateFileA": _w("done", "Opens the file via the VFS (create/truncate flags honoured)"),
        "CreateFileMappingA": _w("done", "Creates a real file-mapping object"),
        "CreateFileW": _w("done", "Same handler as CreateFileA (create_file_a)"),
        "CreateMutexA": _w("done", "Real named mutex; second create sets ERROR_ALREADY_EXISTS (0xB7)"),
        "CreateSemaphoreA": _w("done", "Creates a real semaphore with initial/max count"),
        "CreateThread": _w("done", "Spawns a real cooperative thread; writes the TID (0x1238)"),
        "DebugBreak": _w("done", "No-op — correct: a breakpoint in the game is ignored, the emulator never halts (no debugger is attached)"),
        "DecodePointer": _w("done", "XOR with the per-process cookie (fixed for determinism); round-trips exactly with EncodePointer"),
        "DeleteCriticalSection": _w("done", "No-op — correct: the emulator is single-threaded, there is nothing to lock"),
        "DeleteFileA": _w("done", "Removes the file via the VFS"),
        "DisableThreadLibraryCalls": _w("done", "Returns TRUE — DllMain stops receiving thread notifications (single-threaded, nothing to notify)"),
        "EncodePointer": _w("done", "XOR with the per-process cookie (fixed for determinism); EncodePointer(NULL) returns the cookie, as on Windows"),
        "EnterCriticalSection": _w("done", "No-op — correct: single-threaded, no contention is possible"),
        "ExitProcess": _w("done", "Requests the emulator exit with the game's code"),
        "ExitThread": _w("done", "Requests the emulator exit with the thread's code"),
        "FindClose": _w("done", "Closes the find handle"),
        "FindFirstFileA": _w("done", "Real directory search (file_find_first); fills WIN32_FIND_DATAA"),
        "FindNextFileA": _w("done", "Real directory search continuation"),
        "FlsAlloc": _w("done", "Allocates a real FLS index (0..127) in its own index space; FLS_OUT_OF_INDEXES when full"),
        "FlsFree": _w("done", "Frees the FLS index and zeroes its slot (own index space)"),
        "FlsGetValue": _w("done", "Reads the FLS slot (own index space)"),
        "FlsSetValue": _w("done", "Writes the FLS slot (own index space)"),
        "FlushFileBuffers": _w("done", "Flushes the file (file_flush)"),
        "FreeEnvironmentStringsA": _w("done", "Frees the block (guest_free) — the block was allocated by guest_alloc in GetEnvironmentStrings(A/W); NULL is a no-op with success"),
        "FreeEnvironmentStringsW": _w("done", "Frees the block (guest_free) — the block was allocated by guest_alloc in GetEnvironmentStrings(A/W); NULL is a no-op with success"),
        "FreeLibrary": _w("done", "Unloads the module (removes the handle from loaded_libs); unknown handle is FALSE + ERROR_INVALID_HANDLE. HLE thunks still resolve by name, so calling a function of an unloaded DLL still works — only the registration is gone"),
        "GetACP": _w("done", "Returns 1252 — the emulator's ANSI code page is 1252"),
        "GetCPInfo": _w("done", "Writes a real CPINFO (MaxCharSize=1)"),
        "GetCommandLineA": _w("done", "Returns the emulator's command-line pointer (EMU_CMDLINE)"),
        "GetCurrentDirectoryA": _w("done", "Returns the real current directory (default: the exe dir, C:\\game); SetCurrentDirectoryA changes it; small/NULL buffer returns the required size incl. NUL"),
        "GetCurrentProcess": _w("done", "Returns 0xFFFFFFFF — the correct Windows pseudo-handle"),
        "GetCurrentProcessId": _w("done", "Returns a fixed but valid/stable PID (0x1234)"),
        "GetCurrentThreadId": _w("done", "Returns a fixed but valid/stable TID (0x1238)"),
        "GetCurrentThread": _w("done", "Returns 0xFFFFFFFE — the correct Windows pseudo-handle (-2)"),
        "GetDiskFreeSpaceExA": _w("done", "Real host disk values via statvfs on the resolved guest path (drive root when the path does not resolve); falls back to the old fixed values (free 0x1000_00000000, total 0x2000_00000000) when nothing resolves"),
        "GetDoubleClickTime": _w("done", "Returns 500 — the standard Windows default"),
        "GetDriveTypeA": _w("done", "Returns 5 (DRIVE_CDROM) for D: (the Batman CD check) and 3 (DRIVE_FIXED) otherwise"),
        "GetEnvironmentStrings": _w("done", "Real wide block from the environment store (seeded with SystemRoot/windir/TEMP/Path); terminated by a double NUL"),
        "GetEnvironmentStringsW": _w("done", "Real wide block from the environment store (seeded with SystemRoot/windir/TEMP/Path); terminated by a double NUL"),
        "GetEnvironmentStringsA": _w("done", "Real ANSI block from the environment store (seeded with SystemRoot/windir/TEMP/Path); terminated by a double NUL"),
        "GetEnvironmentVariableA": _w("done", "Reads the real environment store (seeded defaults: SystemRoot/windir/TEMP/Path); SetEnvironmentVariableA mutates it; too-small buffer returns the required size"),
        "GetExitCodeProcess": _w("done", "STILL_ACTIVE (259) for the current-process pseudo-handle (-1); other handles are ERROR_INVALID_HANDLE (no CreateProcess)"),
        "GetExitCodeThread": _w("done", "STILL_ACTIVE (259) while the thread runs, 0 when terminated (state via thread_state); unknown handle is ERROR_INVALID_HANDLE"),
        "GetFileAttributesA": _w("done", "Real attributes from the VFS, plus overrides stored by SetFileAttributesA (FileTable::attr_overrides)"),
        "GetFileAttributesExA": _w("done", "Real attributes + file size (attributes honour the SetFileAttributesA override); timestamps are fixed"),
        "GetFileSize": _w("done", "Real file size (0xFFFFFFFF on error)"),
        "GetFileType": _w("done", "FILE_TYPE_CHAR (2) for std handles, FILE_TYPE_DISK (1) for open VFS files, UNKNOWN (0) for sync objects; ERROR_INVALID_HANDLE otherwise"),
        "GetFullPathNameA": _w("done", "Resolves against the CWD, normalizes . and .., uppercases the drive, writes *lpFilePart; small/NULL buffer returns the required size incl. NUL"),
        "GetLastError": _w("done", "Returns the stored last-error value"),
        "GetLocalTime": _w("done", "Real host clock (UTC — no host timezone info via std; same handler as GetSystemTime)"),
        "GetLocaleInfoA": _w("done", "Full en-US table (winnls.h): day/month names, S1159/S2359, currency, STIMEFORMAT; 0 + ERROR_INSUFFICIENT_BUFFER when the buffer is too small"),
        "GetLogicalDrives": _w("done", "Bitmask with C: and D: (D: is the CD-ROM, see GetDriveTypeA)"),
        "GetModuleFileNameA": _w("done", "Writes the real module path"),
        "GetModuleHandleA": _w("done", "Resolves the module base (mscoree special-cased to 0 so the CRT takes the right path)"),
        "GetOEMCP": _w("done", "Returns 437 — the emulator's OEM code page"),
        "GetOverlappedResult": _w("done", "Reads InternalHigh from the OVERLAPPED struct"),
        "GetPrivateProfileIntA": _w("done", "Reads the real int value from the .ini file via the VFS (hex 0x prefix supported), or the default"),
        "GetPrivateProfileStringA": _w("done", "Reads the real string value from the .ini file via the VFS, or the default"),
        "GetProcAddress": _w("done", "Resolves the import (by name or ord#N) to the HLE/com address"),
        "GetProcessHeap": _w("done", "Returns the fixed heap handle 0x00A0_0000 — it works with HeapAlloc"),
        "GetStartupInfoA": _w("done", "Real STARTUPINFOA: cb=68, lpDesktop WinSta0\\Default, display size, STARTF_USESHOWWINDOW + SW_SHOWNORMAL"),
        "GetStartupInfoW": _w("done", "Real STARTUPINFOW: cb=68, lpDesktop WinSta0\\Default (wide), display size, STARTF_USESHOWWINDOW + SW_SHOWNORMAL"),
        "GetStdHandle": _w("done", "Returns the emulator's console handles (0xF000_0010/11/12)"),
        "GetStringTypeA": _w("done", "Real ctype classification per byte"),
        "GetStringTypeW": _w("done", "Real ctype classification per wide char"),
        "GetSystemDirectoryA": _w("done", "Writes 'C:\\\\WINDOWS\\\\SYSTEM32' — the emulated Windows path"),
        "GetSystemInfo": _w("done", "Writes a full SYSTEM_INFO (x86, 4096-byte pages, 1 processor)"),
        "GetSystemMetrics": _w("done", "Same metric table as user32 (display size from ctx.display_size())"),
        "GetSystemTime": _w("done", "Real host clock (SYSTEMTIME via civil_from_days)"),
        "GetSystemTimeAsFileTime": _w("done", "Real host clock (100 ns ticks since 1601-01-01)"),
        "GetThreadLocale": _w("done", "Returns the stored thread locale (default 0x0409 en-US)"),
        "GetTickCount": _w("done", "Real virtual clock (advances with instructions and Sleep)"),
        "GetTempPathA": _w("done", "Writes 'C:\\\\WINDOWS\\\\TEMP\\\\' (trailing backslash, as Windows); returns the required size (17) when the buffer is NULL/too small"),
        "GetTempFileNameA": _w("done", "Creates a unique '<prefix><XXXX>.tmp' name (XXXX uppercase hex, counter 0x1000+) and creates the empty file via the VFS; returns the unique number"),
        "GetTimeZoneInformation": _w("done", "Real 172-byte TIMEZONE_INFORMATION (UTC: Bias 0, no DST, empty names); returns TIME_ZONE_ID_UNKNOWN (0)"),
        "GetUserDefaultLCID": _w("done", "Returns 0x0409 — the emulator's locale is en-US"),
        "GetUserDefaultUILanguage": _w("done", "Returns 0x0409 — the emulator's UI language is en-US"),
        "GetVersion": _w("done", "Returns 0x0A28_0105 — Windows XP 5.1.2600"),
        "GetVersionExA": _w("done", "Fills OSVERSIONINFOA with XP 5.1.2600, platform NT"),
        "GetVersionExW": _w("done", "Fills OSVERSIONINFOW with XP 5.1.2600, platform NT"),
        "GetVolumeInformationA": _w("done", "Writes the real volume name (BATMAN/CDFS for D:, GAME/NTFS otherwise) and serial 0x424D414E ('BMAN')"),
        "GetWindowsDirectoryA": _w("done", "Writes 'C:\\\\WINDOWS' — the emulated Windows path"),
        "GlobalAlloc": _w("done", "Real guest_alloc; GMEM_ZEROINIT honoured (Antz WAV loader allocates WAVEFORMATEX with it)"),
        "GlobalFree": _w("done", "Frees the block to the free-list (guest_free); the next GlobalAlloc/HeapAlloc/malloc of the same size reuses the address. NULL is a no-op (returns 0)"),
        "GlobalLock": _w("done", "Returns the handle itself — the handle IS the pointer (GMEM_FIXED)"),
        "GlobalReAlloc": _w("done", "Allocates a new block, copies the old contents and frees the old block (real Windows behaviour; the old block leaked before round 6)"),
        "GlobalSize": _w("done", "Returns the real size of the allocation (heap_size)"),
        "GlobalUnlock": _w("done", "Returns TRUE — unlocking a fixed pointer is a no-op that succeeds"),
        "HeapAlloc": _w("done", "Real allocation (guest_alloc, with free-list reuse of freed blocks); HEAP_ZERO_MEMORY honoured"),
        "HeapCreate": _w("done", "Returns a distinct handle per heap (tracked in HEAP_HANDLES); the memory pool is shared (guest_alloc). Before round 6 it returned the fixed process-heap handle 0x00A0_0000"),
        "HeapDestroy": _w("done", "Destroys a heap created by HeapCreate (removes the handle); the process heap cannot be destroyed (FALSE + ERROR_INVALID_PARAMETER); unknown handle is FALSE + ERROR_INVALID_HANDLE"),
        "HeapFree": _w("done", "Frees the block to the free-list (guest_free); the next alloc of the same size reuses the address. NULL is a no-op with success; unknown pointers also return success (the observable is the reuse)"),
        "HeapReAlloc": _w("done", "Allocates a new block, copies the old contents and frees the old block (real Windows behaviour; the old block leaked before round 6)"),
        "HeapSize": _w("done", "Returns the real size of the allocation"),
        "HeapValidate": _w("done", "Validates the pointer: NULL validates the whole heap (TRUE); otherwise the pointer must be the base of a live allocation (is_live_alloc), else FALSE + ERROR_INVALID_PARAMETER"),
        "InitializeCriticalSection": _w("done", "Zeroes the 24-byte CRITICAL_SECTION — correct init for a single-threaded emulator"),
        "InitializeCriticalSectionEx": _w("done", "Zeroes the 24-byte CRITICAL_SECTION (spin count ignored)"),
        "InterlockedDecrement": _w("done", "Real atomic decrement in guest memory"),
        "InterlockedExchange": _w("done", "Real atomic exchange in guest memory"),
        "InterlockedIncrement": _w("done", "Real atomic increment in guest memory"),
        "IsBadCodePtr": _w("done", "Returns 1 when the pointer is not mapped (is_mapped)"),
        "IsBadReadPtr": _w("done", "Checks whether the range is mapped"),
        "IsBadWritePtr": _w("done", "Checks whether the range is mapped"),
        "IsProcessorFeaturePresent": _w("done", "Reports the features the emulator actually has (FPU yes; SSE/MMX/SSE2/SSE3 no)"),
        "LCMapStringA": _w("done", "Real upper/lower mapping (ASCII only)"),
        "LCMapStringW": _w("done", "Real upper/lower mapping (ASCII only)"),
        "LeaveCriticalSection": _w("done", "No-op — correct: single-threaded, no contention is possible"),
        "LoadLibraryA": _w("done", "Loads a guest PE as a real module, or returns a synthetic handle"),
        "lstrcmpA": _w("done", "Real byte-wise lexicographic compare (unsigned char order); returns <0 / 0 / >0"),
        "lstrcmpW": _w("done", "Real UTF-16 code-unit compare; returns <0 / 0 / >0"),
        "lstrcmpiA": _w("done", "Case-insensitive compare (ASCII fold) of byte strings; returns <0 / 0 / >0"),
        "lstrcmpiW": _w("done", "Case-insensitive compare (ASCII fold) of UTF-16 strings; returns <0 / 0 / >0"),
        "MapViewOfFile": _w("done", "Maps the file-mapping view into guest memory"),
        "MultiByteToWideChar": _w("done", "Real ASCII/latin1 to UTF-16 conversion"),
        "OpenEventA": _w("done", "Looks up the named event created by CreateEventA/CreateMutexA/CreateSemaphoreA; 0 + ERROR_FILE_NOT_FOUND when missing"),
        "OutputDebugStringA": _w("done", "Logs the string to the emulator's stderr"),
        "QueryPerformanceCounter": _w("done", "Real counter (microseconds x 10, 10 MHz frequency)"),
        "QueryPerformanceFrequency": _w("done", "Writes 10,000,000 Hz"),
        "RaiseException": _w("done", "Dispatches the real SEH chain (the game uses __try/__except)"),
        "ReadFile": _w("done", "Real read, including the OVERLAPPED offset the RenderWare engine uses for .stream files"),
        "ReadFileEx": _w("done", "Real read + OVERLAPPED update + completion routine (APC)"),
        "ReleaseMutex": _w("done", "Releases the sync object"),
        "ReleaseSemaphore": _w("done", "Releases the semaphore and writes the previous count"),
        "ResetEvent": _w("done", "Resets the event (count=0 via HleContext::reset_sync); 0 + ERROR_INVALID_HANDLE for non-events"),
        "ResumeThread": _w("done", "Real suspend-count: decrements the thread's suspend_count and returns the previous count (0 if it was already 0); 0xFFFFFFFF + ERROR_INVALID_HANDLE for an unknown handle or a terminated thread; -2 (GetCurrentThread()) is the current thread"),
        "RtlUnwind": _w("done", "Real SEH unwind (restores fs:[0] to the target frame, sets eip/eax)"),
        "SetCurrentDirectoryA": _w("done", "Validates the directory against the VFS (the exe dir maps to the VFS root; drive roots always exist); ERROR_PATH_NOT_FOUND (3) when missing"),
        "SetEndOfFile": _w("done", "Truncates the file at the current position"),
        "SetEnvironmentVariableA": _w("done", "Sets/deletes the variable in the CRT env block (NULL value deletes); returns 1"),
        "SetErrorMode": _w("done", "Stores the error mode in a static and returns the previous mode"),
        "SetEvent": _w("done", "Signals the event (release_sync)"),
        "SetFileAttributesA": _w("done", "Stores an override (FileTable::attr_overrides, keyed by the resolved host path) read back by GetFileAttributesA/GetFileAttributesExA; nonexistent path is FALSE + ERROR_FILE_NOT_FOUND"),
        "SetFilePointer": _w("done", "Real seek (file_seek); 0xFFFFFFFF on error"),
        "SetHandleCount": _w("done", "No-op by design on Win32 (16-bit leftover); returns the requested count"),
        "SetLastError": _w("done", "Stores the last-error value"),
        "SetPriorityClass": _w("done", "Stores the priority class (validated: IDLE/BELOW_NORMAL/NORMAL/ABOVE_NORMAL/HIGH/REALTIME); ERROR_INVALID_PARAMETER otherwise"),
        "GetPriorityClass": _w("done", "Returns the stored process priority class (default NORMAL 0x20)"),
        "SetThreadLocale": _w("done", "Stores the new locale and returns the previous one"),
        "SetThreadPriority": _w("done", "Stores the per-thread priority (-15..15); ERROR_INVALID_PARAMETER / ERROR_INVALID_HANDLE otherwise"),
        "GetThreadPriority": _w("done", "Returns the stored per-thread priority (default NORMAL 0); ERROR_INVALID_HANDLE otherwise"),
        "SetUnhandledExceptionFilter": _w("done", "Stores the filter and returns the previous one"),
        "Sleep": _w("done", "Advances the virtual clock by ms and yields the thread"),
        "SuspendThread": _w("done", "Real suspend-count: increments the thread's suspend_count and returns the previous count; 0xFFFFFFFF + ERROR_INVALID_HANDLE for an unknown handle or a terminated thread; -2 (GetCurrentThread()) is the current thread; suspending itself yields; the scheduler skips threads with suspend_count > 0"),
        "TerminateProcess": _w("done", "Requests the emulator exit (same handler as ExitProcess)"),
        "TlsAlloc": _w("done", "Allocates a real TLS slot"),
        "TlsFree": _w("done", "Frees the TLS slot"),
        "TlsGetValue": _w("done", "Reads the TLS slot"),
        "TlsSetValue": _w("done", "Writes the TLS slot"),
        "UnhandledExceptionFilter": _w("done", "Calls the installed filter via call_guest and returns its result; without a filter returns EXCEPTION_CONTINUE_SEARCH (1)"),
        "UnmapViewOfFile": _w("done", "Unmaps the view"),
        "VirtualAlloc": _w("done", "Real allocation / commit of a reserved region (guest_alloc, with free-list reuse of blocks freed by VirtualFree MEM_RELEASE)"),
        "VirtualFree": _w("done", "MEM_RELEASE frees the whole region (dwSize must be 0, base must be a known allocation) to the free-list; MEM_DECOMMIT is a no-op (pages stay mapped, documented); unknown address / dwSize != 0 / other flags are FALSE + ERROR_INVALID_PARAMETER"),
        "VirtualProtect": _w("done", "Per-page protection bookkeeping (default PAGE_READWRITE); writes the old protection; ERROR_INVALID_ADDRESS when unmapped (guest memory stays RW)"),
        "VirtualQuery": _w("done", "Writes the 28-byte MEMORY_BASIC_INFORMATION (BaseAddress/AllocationBase/AllocationProtect/RegionSize/MEM_COMMIT/Protect/MEM_PRIVATE); 0 when unmapped or dwLength < 28"),
        "WaitForSingleObject": _w("done", "Real wait: timeout-0 poll, blocking on threads/sync objects, WAIT_TIMEOUT/WAIT_OBJECT_0"),
        "WideCharToMultiByte": _w("done", "Real UTF-16 to ASCII/latin1 conversion (non-latin1 becomes '?')"),
        "WriteFile": _w("done", "Real write (console goes to stdout/stderr, files to the VFS); reports bytes written"),
        "WriteFileEx": _w("done", "Real write + OVERLAPPED update + completion routine (APC)"),
        "WritePrivateProfileStringA": _w("done", "Real INI write via the VFS (inserts/updates key=value in the [section]; NULL value deletes the key, NULL key deletes the section); returns != 0 on success"),
        "lstrcatA": _w("done", "Real in-place concatenation"),
        "lstrcatW": _w("done", "Real in-place concatenation (UTF-16)"),
        "lstrcpyA": _w("done", "Real copy with NUL terminator"),
        "lstrcpyW": _w("done", "Real copy with NUL terminator (UTF-16)"),
        "lstrlenA": _w("done", "Real length without the NUL — the Antz cutscene needs it to convert the video filename before RenderFile"),
        "lstrlenW": _w("done", "Real length in UTF-16 units, without the NUL"),
    },
    "user32": {
        "ActivateKeyboardLayout": _w("done", "Returns the en-US layout id 0x04090409; the layout itself is virtual (single layout)"),
        "AnsiNextA": _w("done", "Same handler as CharNextA (ANSI next-char pointer, simple DBCS lead-byte handling)"),
        "AnsiPrevA": _w("done", "Same handler as CharPrevA (previous-char pointer, never before the string start)"),
        "AppendMenuA": _w("partial", "Menu handles are synthetic counters; AppendMenu/Insert/Remove all return TRUE without building a real item tree"),
        "CharLowerA": _w("done", "Real in-place ANSI lower-casing of the buffer (char_case_buff false)"),
        "CharLowerBuffA": _w("done", "Same handler as CharLowerA — identical semantics over (lpStr, cch)"),
        "CharNextA": _w("done", "Next-char pointer with simple DBCS lead-byte pairs (0x81-0x9F/0xE0-0xFC consume 2 unless the 2nd byte is NUL)"),
        "CharPrevA": _w("done", "Previous-char pointer (plain ANSI -1), never crossing the string start"),
        "CharUpperBuffA": _w("done", "Real in-place ANSI upper-casing of the buffer"),
        "CheckMenuItem": _w("partial", "Synthetic menu model: returns 0 (previous state 'unchecked') without tracking items"),
        "ClipCursor": _w("done", "Stores the clip rectangle in CLIP_RECT (NULL releases); TRUE always — SpongeBob ignores the return; no real cursor to confine headless"),
        "CloseClipboard": _w("partial", "Clipboard is a fake handle model: returns TRUE without real open/close tracking"),
        "CopyIcon": _w("partial", "Returns the source icon handle unchanged (icons are fake handles)"),
        "CountClipboardFormats": _w("partial", "No real clipboard contents: returns 0 formats"),
        "CreateDialogIndirectParamA": _w("done", "Returns the main window handle and calls the dialog proc with WM_INITDIALOG (0x110) synchronously (same handler as CreateDialogParamA)"),
        "CreateDialogParamA": _w("done", "Returns MAIN_HWND and calls the guest dialog proc (WM_INITDIALOG, wParam 0, lParam=init_param) when proc != 0"),
        "CreateIcon": _w("partial", "Returns the fake clipboard/icon handle 0x30000010 — no real icon bits"),
        "CreateMenu": _w("done", "Allocates a synthetic menu handle (monotonic from 0x40000000, step 4)"),
        "CreatePopupMenu": _w("done", "Same synthetic handle allocator as CreateMenu"),
        "DefFrameProcA": _w("done", "Same default-window-proc semantics as DefWindowProcA (WM_CLOSE chain, WM_QUIT posting) applied to the MDI frame"),
        "DefMDIChildProcA": _w("done", "Same default-window-proc semantics as DefWindowProcA applied to the MDI child"),
        "DeleteMenu": _w("partial", "Synthetic menu model: TRUE without a real item tree"),
        "DestroyCursor": _w("partial", "TRUE for any cursor handle (handles are synthetic, no refcount model)"),
        "DestroyIcon": _w("partial", "TRUE for any icon handle"),
        "DestroyMenu": _w("partial", "TRUE for any menu handle"),
        "DrawEdge": _w("partial", "TRUE without any raster effect (no GDI edge drawing in the subset)"),
        "DrawIcon": _w("partial", "TRUE without drawing (icons are not rasterized)"),
        "DrawIconEx": _w("partial", "TRUE without drawing"),
        "DrawMenuBar": _w("partial", "TRUE — the menu bar is synthetic and never repainted"),
        "DrawTextA": _w("done", "DT_CALCRECT measures with the virtual text metrics (8 px/char, 16 px height) and adjusts lpRect; without CALCRECT draws nothing and returns the height (the VCL uses CALCRECT for button layout)"),
        "EmptyClipboard": _w("partial", "Clipboard is a fake handle model: TRUE without real contents to clear"),
        "EnableMenuItem": _w("partial", "Synthetic menu model: returns 0 without tracking states"),
        "EnumThreadWindows": _w("partial", "Callback is never invoked (no per-thread window enumeration): returns TRUE"),
        "EnumWindows": _w("partial", "Callback is never invoked (single synthetic window is not enumerated): returns TRUE"),
        "EqualRect": _w("done", "Real 4-field RECT comparison returning TRUE/FALSE"),
        "ExitWindowsEx": _w("done", "Nothing to shut down headless: TRUE so the caller continues"),
        "FrameRect": _w("partial", "TRUE without any raster effect"),
        "GetAncestor": _w("done", "Returns the hwnd argument itself (single-window model: the window is its own root/owner)"),
        "GetCapture": _w("partial", "Returns 0 — SetCapture state is tracked separately (CAPTURE_HWND) and this getter was not wired to it"),
        "GetClassInfoA": _w("done", "Fills the 32-byte WNDCLASSA from the registered class table (name->atom lookup, class style/wndproc included); 0 for unknown classes or NULL out"),
        "GetClassInfoExA": _w("done", "Same as GetClassInfoA with the 48-byte WNDCLASSEX (cbSize respected)"),
        "GetClassNameA": _w("partial", "Returns 0 without writing the class name (the class table lookup is not wired here)"),
        "GetClipboardData": _w("partial", "No real clipboard contents: returns NULL"),
        "GetClipboardFormatNameA": _w("partial", "Returns 0 without writing a name (no registered format table)"),
        "GetCursor": _w("done", "Returns the synthetic cursor handle 0x30000004"),
        "GetDCEx": _w("done", "Same synthetic DC as GetDC (0x30000000); drawing through it is a no-op"),
        "GetDlgCtrlID": _w("partial", "No real dialog controls: returns 0"),
        "GetDlgItemTextA": _w("partial", "No real dialog controls: empty string (NUL) and returns 0"),
        "GetDoubleClickTime": _w("done", "Returns the standard 500 ms"),
        "GetIconInfo": _w("done", "Fills the 16-byte ICONINFO with synthetic bitmap handles (0x30000008 color, 0 mask); NULL out returns 0"),
        "GetKeyNameTextA": _w("partial", "No key-name table: empty string and 0"),
        "GetKeyboardLayout": _w("done", "Returns en-US 0x04090409"),
        "GetKeyboardLayoutList": _w("done", "Writes the single en-US layout (0x04090409) to the buffer and returns 1 layout"),
        "GetKeyboardType": _w("done", "type 0 -> 1 (AT keyboard), 1 -> 0 (OEM subtype), 2 -> 12 function keys"),
        "GetMenuItemCount": _w("done", "The synthetic menu is always empty: 0 items"),
        "GetMenuState": _w("partial", "Synthetic menu model: returns (UINT)-1 like a missing item"),
        "GetMenuStringA": _w("partial", "Synthetic menu model: empty string and 0"),
        "GetPropA": _w("done", "Real per-(hwnd, name) property table lookup (WINDOW_PROPS), 0 when unset"),
        "GetScrollInfo": _w("partial", "No real scrollbars: returns 0 without filling the struct"),
        "GetScrollPos": _w("partial", "No real scrollbars: returns 0"),
        "GetSubMenu": _w("partial", "Returns the fixed synthetic submenu handle 0x40000004"),
        "GetSysColorBrush": _w("done", "Per-index synthetic brush handle 0x30002000 + nIndex"),
        "GetSystemMenu": _w("partial", "Returns the fixed synthetic system-menu handle 0x40000008"),
        "GetWindowDC": _w("done", "Same synthetic DC as GetDC/GetDCEx (0x30000000)"),
        "GetWindowPlacement": _w("done", "Fills the 44-byte WINDOWPLACEMENT (normal, showCmd=1, 1024x768 at (0,0)); NULL out returns 0"),
        "GetWindowRgn": _w("partial", "No window regions: NULLREGION (1)"),
        "GetWindowTextLengthA": _w("done", "Length of the real stored window title"),
        "GetWindowThreadProcessId": _w("done", "Single-process model: writes 1 to lpdwProcessId and returns 1 as the thread id"),
        "InflateRect": _w("done", "Real RECT inflation in place (l-dx/t-dy/r+dx/b+dy), TRUE"),
        "InsertMenuA": _w("partial", "Synthetic menu model: TRUE without a real item tree"),
        "InsertMenuItemA": _w("partial", "Synthetic menu model: TRUE"),
        "IntersectRect": _w("done", "Real intersection rectangle written to lprcDst; TRUE only when non-empty"),
        "IsClipboardFormatAvailable": _w("partial", "No real clipboard contents: returns 0"),
        "IsDialogMessageA": _w("partial", "No dialog navigation: returns 0 (message not consumed)"),
        "IsRectEmpty": _w("done", "Real emptiness test (r <= l || b <= t)"),
        "IsWindowEnabled": _w("done", "Reads the per-window enabled state from the window table"),
        "IsWindowVisible": _w("done", "Reads the per-window visible state from the window table"),
        "IsZoomed": _w("partial", "Minimize/maximize states are not modeled: returns 0"),
        "KillTimer": _w("partial", "Returns TRUE without removing a real timer entry (SetTimer ids are synthetic)"),
        "LoadStringA": _w("partial", "No string tables: empty buffer and 0"),
        "LoadStringW": _w("partial", "Same as the A variant (shared handler)"),
        "MsgWaitForMultipleObjects": _w("partial", "Always WAIT_OBJECT_0 (object + message ready) — real wake semantics is ACHADO-031/034 work"),
        "OemToCharA": _w("done", "OEM == ANSI in this emulator: copies the string through"),
        "OffsetRect": _w("done", "Real RECT offset in place, TRUE"),
        "OpenClipboard": _w("partial", "Clipboard is a fake handle model: TRUE without ownership tracking"),
        "RegisterClipboardFormatA": _w("partial", "Returns the fixed synthetic atom 0xC000 without a format table"),
        "RemoveMenu": _w("partial", "Synthetic menu model: TRUE"),
        "RemovePropA": _w("done", "Removes from the real property table and returns the previous value"),
        "ScrollWindow": _w("partial", "TRUE without any scroll raster effect"),
        "SetClipboardData": _w("partial", "Returns the fixed clipboard handle 0x30000010; contents are not stored"),
        "SetMenu": _w("partial", "TRUE without attaching a real menu"),
        "SetPropA": _w("done", "Stores the value in the real per-(hwnd, name) property table; TRUE"),
        "SetScrollInfo": _w("partial", "No real scrollbars: TRUE without storing"),
        "SetScrollPos": _w("partial", "No real scrollbars: returns 0"),
        "SetTimer": _w("done", "Allocates a synthetic timer id and logs under EMU_EV_TRACE — the periodic WM_TIMER delivery itself is ACHADO-034 work"),
        "SetWindowPlacement": _w("partial", "TRUE without storing the placement (GetWindowPlacement returns the fixed normal state)"),
        "SetWindowRgn": _w("partial", "TRUE without a region model (GetWindowRgn answers NULLREGION)"),
        "ShowOwnedPopups": _w("partial", "TRUE — no owned windows to show/hide"),
        "SubtractRect": _w("partial", "Approximation: dst = src1 copied verbatim (no real region algebra)"),
        "ToAscii": _w("partial", "No scancode->char translation here: returns 0"),
        "TrackPopupMenu": _w("partial", "TRUE without menu interaction (no popup tracking loop)"),
        "TranslateMDISysAccel": _w("partial", "Returns 0 (message not translated)"),
        "UnionRect": _w("done", "Real bounding rectangle of both rects written to dst, TRUE"),
        "UnregisterClassA": _w("done", "Real removal from the class table by name or atom"),
        "WaitForInputIdle": _w("partial", "No child process exists: returns WAIT_OBJECT_0 (0) immediately"),
        "WaitMessage": _w("partial", "Returns TRUE without blocking (the message queue itself is ACHADO-034 work)"),
        "WinHelpA": _w("partial", "Returns 0 — no WinHelp engine"),
        "WindowFromPoint": _w("partial", "Returns 0 — the single-window hit test is not modeled"),
        "AdjustWindowRect": _w("done", "Real math: expands the client rect by the frame (thick 4 / dlg 3 / border 3), caption 24, scrollbars 16, menu 19 — same metrics as GetSystemMetrics"),
        "AdjustWindowRectEx": _w("done", "Same as AdjustWindowRect + WS_EX_CLIENTEDGE (2) / WS_EX_DLGMODALFRAME (3)"),
        "BringWindowToTop": _w("done", "Returns 1 — with a single window it is already on top of the Z-order"),
        "CallNextHookEx": _w("done", "Returns 0 — there is no next hook in the chain (the game's hook proc is never invoked; no Windows hook loop)"),
        "ChangeDisplaySettingsA": _w("done", "Reads the DEVMODE (dmFields-gated width/height/bpp/frequency), validates it (DISP_CHANGE_BADMODE for an invalid mode), records the current mode (CDS_TEST does not apply); NULL restores the default; EnumDisplaySettingsA(ENUM_CURRENT_SETTINGS) returns the recorded mode"),
        "CharUpperA": _w("done", "Uppercases the string (or the single char) in place"),
        "ClientToScreen": _w("done", "No-op — correct: the window is fullscreen at (0,0), so client == screen coordinates"),
        "CreateWindowExA": _w("done", "Creates the main window (MAIN_HWND) and schedules WM_ACTIVATE/WM_SETFOCUS/WM_PAINT"),
        "DefWindowProcA": _w("done", "Handles WM_CLOSE (destroys the window via WM_DESTROY), WM_PAINT (validates the invalid region), WM_ERASEBKGND/WM_SETCURSOR/WM_QUERYENDSESSION (1), WM_NCHITTEST (HTCLIENT); WM_DESTROY returns 0 — the app must PostQuitMessage (real behaviour); rest 0"),
        "DestroyWindow": _w("done", "Clears the main window handle"),
        "DialogBoxParamA": _w("done", "Calls the dialog proc with WM_INITDIALOG then WM_COMMAND/IDOK; returns the dialog result"),
        "DispatchMessageA": _w("done", "Reads the MSG struct and calls the WndProc with it"),
        "EnableWindow": _w("done", "Stores the enabled flag per window; returns TRUE if the window was previously enabled"),
        "EndDialog": _w("done", "Stores the dialog result"),
        "EndPaint": _w("done", "Ends the paint cycle (BeginPaint already validated the region) and frees the DC allocated by BeginPaint; returns 1"),
        "EnumDisplaySettingsA": _w("done", "Writes a real DEVMODE from a list of 7 common modes (640x480..1920x1080); ENUM_CURRENT_SETTINGS returns the mode set by ChangeDisplaySettingsA (default 1280x720)"),
        "FillRect": _w("done", "Validates the DC (must be a live GetDC/BeginPaint handle) and the RECT/brush, resolves the brush colour (stock brushes), records the fill (rect + colour) in the DC draw log; returns 1 (0 for an invalid DC/rect/brush). Headless: no framebuffer to draw on, the DC log is the observable effect"),
        "FindWindowA": _w("done", "Returns MAIN_HWND when the class (string or atom 0xC001) and/or title match the main window (recorded by CreateWindowExA); NULL otherwise"),
        "GetActiveWindow": _w("done", "Returns the HWND stored by SetActiveWindow (the main window after CreateWindowExA)"),
        "GetAsyncKeyState": _w("done", "Returns the auto-key state (EMU_AUTOENTER pulses); 0 otherwise"),
        "GetClientRect": _w("done", "Writes the client rect (0,0,display_w,display_h)"),
        "GetCursorPos": _w("done", "Returns the position stored by SetCursorPos; never moved, returns the centre of the display"),
        "GetDC": _w("done", "Allocates a real DC (handle from 0x0002_0000, per-DC state with a draw log) for the hwnd (0 = screen DC); freed by ReleaseDC"),
        "GetDesktopWindow": _w("done", "Returns 0x0000_0001 — the conventional desktop-window handle"),
        "GetDlgItem": _w("done", "Always 0 — no dialog controls exist (correct)"),
        "GetFocus": _w("done", "Returns the HWND stored by SetFocus (the main window after CreateWindowExA; 0 before any window)"),
        "GetForegroundWindow": _w("done", "Returns the main window handle"),
        "GetKeyState": _w("done", "Returns the auto-key state (EMU_AUTOENTER pulses); 0 otherwise"),
        "GetLastActivePopup": _w("done", "Returns the main window — there are no popups, so it is the active window"),
        "GetMenu": _w("done", "Always 0 — the emulator creates no menus (correct)"),
        "GetMessageA": _w("done", "Reads the REAL queue (pop_msg): returns the message, or WM_NULL + yield when empty; WM_QUIT returns 0 (ends the loop)"),
        "GetMessageW": _w("done", "Same handler as GetMessageA — reads the real queue"),
        "BeginPaint": _w("done", "Allocates a real DC from the DC registry, fills the 64-byte PAINTSTRUCT (hdc, fErase=1 when the region was invalid, rcPaint = full client rect) and validates the invalid region; returns the HDC (freed by EndPaint)"),
        "CallWindowProcA": _w("done", "Calls the guest WndProc at lpPrevWndFunc (subclassing chain) via call_guest and returns its LRESULT; 0 with a NULL proc"),
        "GetParent": _w("done", "Returns the parent hwnd stored by CreateWindowExA (0 = top-level window)"),
        "GetStockObject": _w("done", "Returns a distinct handle per stock object id (0x0003_0000 + id, 0..=19); 0 outside the range"),
        "GetSysColor": _w("done", "Real system-colour table (classic Windows scheme: COLOR_WINDOW white, COLOR_WINDOWTEXT black, COLOR_BTNFACE 0xD4D0C8, COLOR_BACKGROUND teal, ...)"),
        "GetSystemMetrics": _w("done", "Real screen size (SM_CXSCREEN/SM_CYSCREEN) + caption 24 / border 3 / scrollbars 16 / menu 19 / size frame 4 / edge 2 / icons 32 / mouse buttons 2 / double-click 4"),
        "GetWindowLongA": _w("done", "Returns the per-(hwnd, index) value stored by SetWindowLongA; defaults GWL_STYLE=WS_OVERLAPPEDWINDOW|WS_VISIBLE, GWL_HINSTANCE=0x00400000, else 0"),
        "GetWindowRect": _w("done", "Writes the stored rect (CreateWindowExA/SetWindowPos/MoveWindow) as (x, y, x+w, y+h); without a stored rect, the display size"),
        "GetWindowTextA": _w("done", "Copies the stored title (SetWindowTextA/CreateWindowExA), up to nMaxCount-1 chars + NUL; returns the chars copied"),
        "InvalidateRect": _w("done", "Marks the invalid region and posts WM_PAINT (once until painted); the region itself is not tracked (whole client area)"),
        "IsIconic": _w("done", "Returns 1 when the window is minimized (ShowWindow SW_MINIMIZE/SW_SHOWMINIMIZED)"),
        "IsWindow": _w("done", "Returns 1 for the desktop window (0x1) or a created window (in the store); 0 otherwise"),
        "LoadBitmapA": _w("done", "Resource cache by (hInstance, name): the same resource always returns the same handle (0x0001_3000+), different resources get distinct handles; NULL name returns 0. The bitmap bits are not loaded (headless — no surface to draw on)"),
        "LoadCursorA": _w("done", "Resource cache by (hInstance, name): the same resource always returns the same handle (0x0001_2000+), different resources get distinct handles; the handle is accepted by SetCursor. The cursor bits are not loaded (headless)"),
        "LoadIconA": _w("done", "Resource cache by (hInstance, name): the same resource always returns the same handle (0x0001_1000+), different resources get distinct handles. The icon bits are not loaded (headless)"),
        "MapVirtualKeyA": _w("done", "Real table: VK_TO_VSC/VSC_TO_VK (PS/2 Set 1 scan codes for arrows/Enter/Esc/Space/letters/digits/F1-F12/numpad) and VK_TO_CHAR (unshifted char)"),
        "MessageBoxA": _w("done", "Parses uType (button set + MB_DEFBUTTON2/3) and returns the default button ID (MB_OK->IDOK, MB_OKCANCEL->IDOK, MB_YESNO->IDYES, MB_RETRYCANCEL->IDRETRY, ...); records text/caption/type/result (no dialog is shown, headless)"),
        "MoveWindow": _w("done", "Stores the window rect (GetWindowRect returns it); returns 1"),
        "PeekMessageA": _w("done", "Respects wRemoveMsg: PM_REMOVE pops the queue, PM_NOREMOVE peeks (peek_msg) without consuming; EMU_AUTOENTER posts WM_KEYDOWN VK_RETURN to the queue instead of writing the struct directly"),
        "PeekMessageW": _w("done", "Same handler as PeekMessageA — respects wRemoveMsg"),
        "PostMessageA": _w("done", "Enqueues the message for PeekMessageA/DispatchMessageA"),
        "PostQuitMessage": _w("done", "Posts WM_QUIT to the queue; GetMessage returns 0 when it pops it"),
        "PtInRect": _w("done", "Real test: left <= x < right and top <= y < bottom (POINT passed by value = 2 dwords; registration fixed to 3 stack args)"),
        "RegisterClassA": _w("done", "Reads the WNDCLASS, stores the class (atom, style, WndProc, hInstance, icon/cursor/brush, menu, name) in the class registry and installs the WndProc; a duplicate class name returns 0 (ERROR_CLASS_ALREADY_EXISTS)"),
        "RegisterClassExA": _w("done", "Reads the WNDCLASSEX, stores the class (atom, style, WndProc, hInstance, icon/cursor/brush, menu, name) in the class registry and installs the WndProc; a duplicate class name returns 0"),
        "RegisterWindowMessageA": _w("done", "Returns a deterministic unique message id in 0xC000..=0xFFFF (FNV-1a hash of the string — same string, same id; the Batman init uses it for a private message)"),
        "ReleaseCapture": _w("done", "Clears the mouse capture stored by SetCapture; returns 1"),
        "ReleaseDC": _w("done", "Frees the DC allocated by GetDC/BeginPaint and returns 1; an unknown or already-freed handle returns 0"),
        "ScreenToClient": _w("done", "No-op — correct: the window is fullscreen at (0,0), so screen == client coordinates"),
        "SendDlgItemMessageA": _w("done", "Real dialog-control state per (hDlg, id): combo (CB_ADDSTRING/CB_GETCOUNT/CB_GETCURSEL/CB_SETCURSEL/CB_GETLBTEXT/CB_GETLBTEXTLEN/CB_RESETCONTENT), button (BM_GETCHECK/BM_SETCHECK), edit/combo text (WM_GETTEXT/WM_SETTEXT)"),
        "SendMessageA": _w("done", "Delivers the message synchronously to the WndProc (HWND_BROADCAST included)"),
        "SetActiveWindow": _w("done", "Stores the active window, posts WM_ACTIVATE (WA_ACTIVE to the new one, WA_INACTIVE to the previous), returns the previous active window; an invalid hwnd returns 0"),
        "SetCapture": _w("done", "Stores the capture hwnd; returns the previous capture hwnd (0 = none)"),
        "SetCursor": _w("done", "Stores the cursor handle; returns the previous one (starts as the default arrow 0x0001_0002)"),
        "SetCursorPos": _w("done", "Stores the position; GetCursorPos returns it"),
        "SetFocus": _w("done", "Stores the keyboard focus, posts WM_SETFOCUS/WM_KILLFOCUS, returns the previous focus window; an invalid hwnd returns 0"),
        "SetForegroundWindow": _w("done", "Returns 1 — the main window is the only window, so it is already the foreground window"),
        "SetRect": _w("done", "Writes left/top/right/bottom into the RECT"),
        "SetWindowLongA": _w("done", "Stores the per-(hwnd, index) value and returns the previous one; GWL_WNDPROC also swaps the Machine WndProc (subclassing)"),
        "SetWindowPos": _w("done", "Stores the rect (honours SWP_NOMOVE/SWP_NOSIZE); returns 1"),
        "SetWindowTextA": _w("done", "Stores the window title (NULL clears it); returns 1"),
        "SetWindowsHookExA": _w("done", "Installs the hook (records idHook/proc/thread) and returns a unique handle (0xC001+); the game's hook proc is never invoked (no Windows hook loop)"),
        "ShowCursor": _w("done", "Adjusts the display counter and returns the NEW count (visible when >= 0; starts at 0)"),
        "ShowWindow": _w("done", "Tracks visibility per window and returns TRUE if it was visible before (SW_HIDE hides, any other command shows)"),
        "SystemParametersInfoA": _w("done", "Real table: SPI_GETBEEP/GETBORDER/GETKEYBOARDSPEED/GETSCREENSAVETIMEOUT/GETSCREENSAVEACTIVE/GETKEYBOARDDELAY/GETICONTITLEWRAP/GETMENUDROPALIGNMENT/GETSHOWSOUNDS/GETFONTSMOOTHING/GETWHEELSCROLLLINES/GETMOUSESPEED (scalar), GETMOUSE (int[3]), GETWORKAREA (full-screen RECT); SETs are stored and read back; unknown action returns 0"),
        "TranslateMessage": _w("done", "Translates WM_KEYDOWN/WM_SYSKEYDOWN to WM_CHAR/WM_SYSCHAR (unshifted char via the key table) and posts it to the message queue; returns TRUE when translated"),
        "UnhookWindowsHookEx": _w("done", "Removes the hook; TRUE when the handle was installed, FALSE for an unknown handle"),
        "UpdateWindow": _w("done", "Sends WM_PAINT directly to the WndProc (synchronous, real behaviour) when the region is invalid and validates it; nothing when the region is valid"),
        "ValidateRect": _w("done", "Clears the invalid region (a WM_PAINT already queued stays in the queue, real behaviour)"),
        "wsprintfA": _w("done", "Real formatting (%s/%c/%d/%u/%x/%X, width, precision, padding) — byte-by-byte, no UTF-8 expansion"),
        "wsprintfW": _w("done", "Real wide formatting (%s wide / %S ANSI / %c / %C / %d / %i / %u / %x / %X, width, padding, %%) — mirror of wsprintfA over u16 units; returns the char count"),
    },
    "gdi32": {
        "AbortDoc": _w("partial", "Print-job model is virtual: returns 1 without any spooling"),
        "AddFontResourceA": _w("partial", "Accepts the path (non-empty returns 1 font added) without a real font table"),
        "Arc": _w("partial", "Silent success (1) — drawing through the synthetic DC is a no-op"),
        "BitBlt": _w("partial", "Silent success — no real raster; the D3D8 path renders the game, GDI blits are not composited"),
        "Chord": _w("partial", "Silent success"),
        "CombineRgn": _w("partial", "Region model is handle-only: returns SIMPLEREGION (2)"),
        "CreateBitmap": _w("done", "Allocates a synthetic GDI object handle (0x20000000+)"),
        "CreateBrushIndirect": _w("done", "Same synthetic handle allocator"),
        "CreateCompatibleBitmap": _w("done", "Same synthetic handle allocator"),
        "CreateCompatibleDC": _w("done", "Allocates a real DC slot (0x00020000+) with per-DC state (bk_color/mode/selected bitmap)"),
        "CreateDIBSection": _w("done", "Allocates the real pixel buffer from the BITMAPINFOHEADER size, writes it to *ppvBits, and records the geometry in GDI_DIBS — the text rasterization target (SpongeBob font atlas)"),
        "CreateDIBitmap": _w("done", "Same synthetic handle allocator"),
        "CreateFontA": _w("done", "Same synthetic handle allocator"),
        "CreateFontIndirectA": _w("done", "Same synthetic handle allocator"),
        "CreateHalftonePalette": _w("done", "Same synthetic handle allocator"),
        "CreatePalette": _w("done", "Stores the real PALETTEENTRY table (R,G,B,flags per entry) for GetPaletteEntries"),
        "CreatePenIndirect": _w("done", "Same synthetic handle allocator"),
        "CreateRectRgn": _w("done", "Same synthetic handle allocator"),
        "CreateRectRgnIndirect": _w("done", "Same synthetic handle allocator"),
        "CreateSolidBrush": _w("done", "Same synthetic handle allocator"),
        "DeleteDC": _w("done", "Removes the handle from the DIB-section and DC records (non-overlapping handle spaces; returns success)"),
        "DeleteObject": _w("done", "Same removal path as DeleteDC"),
        "Ellipse": _w("partial", "Silent success"),
        "EndDoc": _w("partial", "Print-job model is virtual: returns 1"),
        "EndPage": _w("partial", "Print-job model is virtual: returns 1"),
        "EnumFontFamiliesExA": _w("partial", "No fonts enumerated (0 = finished): the caller falls back to its default"),
        "EnumFontsA": _w("partial", "Same as EnumFontFamiliesExA"),
        "ExcludeClipRect": _w("partial", "Always SIMPLEREGION (2) — the clip rectangle is not tracked"),
        "ExtCreateRegion": _w("done", "Same synthetic handle allocator"),
        "FloodFill": _w("partial", "Silent success"),
        "GetBitmapBits": _w("partial", "Returns 0 — bitmap bits live only in DIB sections (CreateDIBSection)"),
        "GetClipBox": _w("done", "Writes the full display rectangle with SIMPLEREGION (2)"),
        "GetCurrentPositionEx": _w("done", "Reads the per-DC current position stored by MoveToEx (0,0 default)"),
        "GetDIBColorTable": _w("partial", "No color table entries stored: returns 0"),
        "GetDIBits": _w("partial", "Returns 0 — DIB bits are accessed via the CreateDIBSection pointer instead"),
        "GetMapMode": _w("partial", "Fixed mapping mode 1 (MM_TEXT) — SetMapMode does not store"),
        "GetObjectA": _w("partial", "Zeroed struct of cbBuffer bytes (BITMAP/LOGFONT) and returns cbBuffer — headless callers do not read the fields"),
        "GetObjectW": _w("partial", "Same as the A variant (shared handler)"),
        "GetPaletteEntries": _w("done", "Reads the real stored PALETTEENTRY table (range clamp like the API)"),
        "GetPixel": _w("partial", "Returns 0 — no raster to sample"),
        "GetRegionData": _w("partial", "Returns 0 — regions are handle-only"),
        "GetSystemPaletteEntries": _w("partial", "Fills a plausible gray ramp (the caller needs non-empty entries; the 20 static Windows colors would be the ideal)"),
        "GetTextExtentI": _w("partial", "Silent success (1) — extent metrics come from DrawTextA's virtual metrics instead"),
        "GetViewportExtEx": _w("done", "Reads the stored per-DC viewport extent (slot 3 of the GDI_ORG table)"),
        "GetViewportOrgEx": _w("done", "Reads the stored per-DC viewport origin (slot 1)"),
        "GetWindowExtEx": _w("done", "Reads the stored per-DC window extent (slot 2)"),
        "GetWindowOrgEx": _w("done", "Reads the stored per-DC window origin (slot 0)"),
        "IntersectClipRect": _w("partial", "Always SIMPLEREGION (2)"),
        "LineTo": _w("partial", "Silent success"),
        "MaskBlt": _w("partial", "Silent success"),
        "MoveToEx": _w("done", "Stores the real per-DC current position and writes the old one to lpptOld"),
        "OffsetRgn": _w("partial", "Region model is handle-only: returns SIMPLEREGION (2)"),
        "PatBlt": _w("partial", "Silent success"),
        "Pie": _w("partial", "Silent success"),
        "PolyPolygon": _w("partial", "Silent success"),
        "PolyPolyline": _w("partial", "Silent success"),
        "Polygon": _w("partial", "Silent success"),
        "Polyline": _w("partial", "Silent success"),
        "PtVisible": _w("partial", "Always TRUE (no clip model)"),
        "RealizePalette": _w("partial", "Returns 256 (palette fully realized, no real palette mapping)"),
        "RectVisible": _w("partial", "Always TRUE (no clip model)"),
        "Rectangle": _w("partial", "Silent success"),
        "RemoveFontResourceA": _w("partial", "Accepts the path (non-empty returns 1) without a real font table"),
        "RestoreDC": _w("partial", "Returns TRUE — SaveDC ids are synthetic and no DC state is stacked"),
        "RoundRect": _w("partial", "Silent success"),
        "SaveDC": _w("done", "Allocates a synthetic save id (handle & 0xFFFF | 1)"),
        "ScaleViewportExtEx": _w("done", "Multiplies the stored extent by num/den per axis and returns the old extent in lpSize (dedicated slot 3 — NOT shared with SetWindowExtEx whose lpSize is arg 3)"),
        "ScaleWindowExtEx": _w("done", "Same scaling for the window extent (slot 2; the lpSize pointer is arg 5 here — reusing SetWindowExtEx would corrupt guest memory)"),
        "SelectObject": _w("done", "Returns the previous synthetic object; selecting a DIB section into a DC wires it as the bitmap target of the text rasterization (fonts/pens/brushes touch no bitmap — one slot per type)"),
        "SelectPalette": _w("partial", "Returns a synthetic previous-palette handle"),
        "SetBitmapBits": _w("partial", "Returns 0 — DIB section buffers are written directly by the guest"),
        "SetBkColor": _w("done", "Stores the color in the real per-DC state and returns the previous one (default white; unknown DC returns the default)"),
        "SetBkMode": _w("done", "Stores TRANSPARENT(1)/OPAQUE(2) in the real per-DC state and returns the previous (default OPAQUE)"),
        "SetDIBColorTable": _w("partial", "No color table entries stored: returns 0"),
        "SetDIBits": _w("partial", "Silent success (1) without copying bits"),
        "SetDIBitsToDevice": _w("partial", "Silent success (1) — the D3D8 path is the real renderer"),
        "SetMapMode": _w("partial", "Silent success (1) without storing the mode"),
        "SetPixel": _w("partial", "Returns 0 without writing pixels"),
        "SetROP2": _w("partial", "Returns the default ROP 13 without storing"),
        "SetStretchBltMode": _w("partial", "Returns the default mode 3 without storing"),
        "SetTextAlign": _w("partial", "Returns the Windows default (TA_LEFT|TA_TOP|TA_NOUPDATECP = 0) — per-DC alignment is not stored"),
        "SetTextColor": _w("done", "Stores the color in the real per-DC state and returns the previous (default black) — this is the glyph color of the font atlas (SpongeBob wants white on black)"),
        "SetViewportExtEx": _w("done", "Stores the per-DC viewport extent and writes the old one to lpSize"),
        "SetViewportOrgEx": _w("done", "Stores the per-DC viewport origin and writes the old one to lpSize"),
        "SetWindowExtEx": _w("done", "Stores the per-DC window extent (slot 2) and writes the old one to lpSize"),
        "SetWindowOrgEx": _w("done", "Stores the per-DC window origin (slot 0) and writes the old one to lpSize"),
        "StartDocA": _w("partial", "Print-job model is virtual: returns 1"),
        "StartPage": _w("partial", "Print-job model is virtual: returns 1"),
        "StretchBlt": _w("partial", "Silent success"),
        "TranslateCharsetInfo": _w("done", "Fills the 16-byte CHARSETINFO with ANSI charset 1 / CP1252; NULL out returns 0"),
        "UnrealizeObject": _w("partial", "Returns TRUE without palette bookkeeping"),
        "ChoosePixelFormat": _w("done", "Returns 1 (the only virtual format) for a valid hdc/ppfd; 0 with a NULL hdc/ppfd"),
        "DescribePixelFormat": _w("done", "Writes a real 40-byte PIXELFORMATDESCRIPTOR (32bpp, double-buffer, OpenGL, 24-bit depth)"),
        "ExtTextOutA": _w("done", "Headless no-op returning TRUE (no font rasterisation; text is not drawn)"),
        "ExtTextOutW": _w("done", "Headless no-op returning TRUE (no font rasterisation; text is not drawn)"),
        "GetDeviceCaps": _w("done", "Real table for the virtual display (1024x768, 96 DPI, 32 bpp): HORZRES/VERTRES, HORZSIZE/VERTSIZE mm, BITSPIXEL 32, LOGPIXELS 96, TECHNOLOGY DT_RASDISPLAY, RASTERCAPS/TEXTCAPS/CAPS, VREFRESH 60; unknown index returns 0"),
        "GetStockObject": _w("done", "Returns a distinct handle per stock object id (0x0003_0000 + id, 0..=19); 0 outside the range"),
        "GetTextExtentPoint32A": _w("done", "Fixed system-font metrics: width = nchars * 8px, height 16px (saturated at i32::MAX); cbString=-1 reads to NUL; NULL is empty"),
        "GetTextExtentPoint32W": _w("done", "Fixed system-font metrics: width = nchars * 8px, height 16px (saturated at i32::MAX); cbString=-1 reads to NUL; NULL is empty"),
        "GetTextExtentPointA": _w("done", "Fixed system-font metrics: width = nchars * 8px, height 16px (saturated at i32::MAX); cbString=-1 reads to NUL; NULL is empty"),
        "GetTextExtentPointW": _w("done", "Fixed system-font metrics: width = nchars * 8px, height 16px (saturated at i32::MAX); cbString=-1 reads to NUL; NULL is empty"),
        "GetTextMetricsA": _w("done", "Fixed system-font metrics: avg width 8px, height 16px, ascent 12, descent 4, internal leading 2 (no real font is loaded)"),
        "GetTextMetricsW": _w("done", "Fixed system-font metrics: avg width 8px, height 16px, ascent 12, descent 4, internal leading 2 (no real font is loaded)"),
        "SetPixelFormat": _w("done", "Stores the chosen format per DC; only index 1 exists (other index is FALSE); changing a DC that already has a format is FALSE (re-setting the same format is idempotent)"),
        "TextOutA": _w("done", "Headless no-op returning TRUE (no font rasterisation; text is not drawn)"),
        "TextOutW": _w("done", "Headless no-op returning TRUE (no font rasterisation; text is not drawn)"),
        "SwapBuffers": _w("done", "Returns 1 — no GL context to swap (the D3D8 Present path does the real presenting); 0 with a NULL hdc"),
    },
    "advapi32": {
        "RegQueryValueA": _w("done", "Same in-memory registry read as RegQueryValueExA, without the output type (error code semantics; 0 = success)"),
        "RegDeleteValueA": _w("partial", "The virtual registry does not expose deletion yet: S_OK no-op"),
        "RegDeleteKeyA": _w("partial", "The virtual registry does not expose deletion yet: S_OK no-op"),
        "RegEnumValueA": _w("partial", "Value enumeration is not exposed by the registry trait: ERROR_NO_MORE_ITEMS (259)"),
        "OpenProcessToken": _w("partial", "Fake non-null token handle (0x70000001) written to *TokenHandle; success TRUE"),
        "OpenThreadToken": _w("partial", "Same fake token handle as OpenProcessToken"),
        "GetTokenInformation": _w("partial", "Writes the needed length (64) to *ReturnLength and zero-fills the buffer when there is room — enough for the caller's size/privilege checks"),
        "LookupPrivilegeValueA": _w("partial", "Writes a synthetic LUID (0x14 = SeShutdownPrivilege, 0 high) to *lpLuid; success TRUE"),
        "AdjustTokenPrivileges": _w("partial", "Accepts everything (no real privileges); zero-fills *PreviousState when provided"),
        "AllocateAndInitializeSid": _w("partial", "Allocates a synthetic zeroed SID (8 + 4 + 4*n bytes) on the guest heap and writes it to *pSid; success TRUE when the alloc worked"),
        "EqualSid": _w("partial", "Pointer equality only (same non-null SID = TRUE)"),
        "FreeSid": _w("done", "Returns the SID block to the guest heap (guest_free); NULL is a no-op"),
        "RegCloseKey": _w("done", "Closes the key in the in-memory registry"),
        "RegCreateKeyA": _w("done", "Creates the key in the in-memory registry; writes the handle"),
        "RegCreateKeyExA": _w("done", "Same handler as RegCreateKeyA (reg_create_key_a)"),
        "RegOpenKeyA": _w("done", "Opens the key in the in-memory registry (ERROR_FILE_NOT_FOUND if absent)"),
        "RegOpenKeyExA": _w("done", "Same handler as RegOpenKeyA (reg_open_key_a)"),
        "RegQueryValueExA": _w("done", "Reads the value from the in-memory registry (type + bytes; ERROR_MORE_DATA if the buffer is too small)"),
        "RegSetValueExA": _w("done", "Writes the value into the in-memory registry"),
    },
    "msvcrt": {
        "_splitpath": _w("done", "Real path split (drive/dir/fname/ext per Wine msvcrt semantics; NULL outputs skipped)"),
        "??2@YAPAXI@Z": _w("done", "operator new — real allocation (guest_alloc)"),
        "_XcptFilter": _w("done", "Real CRT filter (MSVC/Wine): returns EXCEPTION_EXECUTE_HANDLER (1) for the hardware fault codes (ACCESS_VIOLATION, BREAKPOINT, STACK_OVERFLOW, INT/FLT faults, ...) and EXCEPTION_CONTINUE_SEARCH (0) for everything else (C++ 0xE06D7363, user RaiseException codes)"),
        "__dllonexit": _w("done", "Registers func in the emulator DLL_EXIT_FUNCS list (never executed — DLLs are never unloaded); returns func"),
        "__getmainargs": _w("done", "Writes argc=1, argv=[module path], envp=[]"),
        "__p__commode": _w("done", "Returns a real pointer to a zeroed int (commode)"),
        "__p__fmode": _w("done", "Returns a real pointer to a zeroed int (fmode)"),
        "__set_app_type": _w("done", "Stores the CRT app type (0=unknown, 1=console, 2=GUI)"),
        "__setusermatherr": _w("done", "Installs the user math-error handler and returns the previous one"),
        "_acmdln": _w("done", "Returns the command-line pointer"),
        "_access": _w("done", "Real existence/permission check via the VFS (mode 0/2/4/6)"),
        "_adjust_fdiv": _w("done", "No-op by design: the Pentium FDIV-bug workaround does nothing on CPUs without the bug (and on the emulated f64 x87)"),
        "_chkesp": _w("done", "No-op — correct: the stack is already a mapped region managed by the interpreter, there is nothing to probe"),
        "_chkstk": _w("done", "No-op — correct: the stack is already a mapped region managed by the interpreter, there is nothing to probe"),
        "__security_check_cookie": _w("done", "No-op — correct: no buffer-security cookie is ever checked (the stack is managed by the interpreter)"),
        "_controlfp": _w("done", "Stores the control word (mask applied) and returns the previous one; precision/rounding bits do not change FP behaviour (f64 model)"),
        "_except_handler3": _w("done", "Real SEH3 handler (ReactOS except_i386.c): walks the MSVC scope table {EnclosingLevel, Filter, Handler}, evaluates constant/function filters (with ebp = frame ebp), runs __finally handlers on unwind (local_unwind2), and transfers control to the __except handler via Context.Eip/Ebp (applied by dispatch_exception); unwind phase (EXCEPTION_UNWINDING) runs all __finally and continues the search"),
        "_exit": _w("done", "Requests the emulator exit with the code"),
        "_fileno": _w("done", "Returns the real file descriptor (fd) of the FILE*"),
        "_finite": _w("done", "Real double classification: 1 if the argument is finite (not NaN and not ±inf)"),
        "_ftol": _w("done", "Real ST(0) double to i32 conversion (truncation, saturates out of range)"),
        "_CIacos": _w("done", "Real double acos — MSVC _CI* intrinsic: arg in ST(0), result in ST(0)"),
        "_CIasin": _w("done", "Real double asin — MSVC _CI* intrinsic: arg in ST(0), result in ST(0)"),
        "_CIatan": _w("done", "Real double atan — MSVC _CI* intrinsic: arg in ST(0), result in ST(0)"),
        "_CIatan2": _w("done", "Real double atan2 — MSVC _CI* intrinsic: ST(0)=2nd arg, ST(1)=1st arg, result in ST(0)"),
        "_CIcos": _w("done", "Real double cos — MSVC _CI* intrinsic: arg in ST(0), result in ST(0)"),
        "_CIcosh": _w("done", "Real double cosh — MSVC _CI* intrinsic: arg in ST(0), result in ST(0)"),
        "_CIexp": _w("done", "Real double exp — MSVC _CI* intrinsic: arg in ST(0), result in ST(0)"),
        "_CIfabs": _w("done", "Real double fabs — MSVC _CI* intrinsic: arg in ST(0), result in ST(0)"),
        "_CIfmod": _w("done", "Real double fmod — MSVC _CI* intrinsic: ST(0)=2nd arg, ST(1)=1st arg, result in ST(0)"),
        "_CIlog": _w("done", "Real double log — MSVC _CI* intrinsic: arg in ST(0), result in ST(0)"),
        "_CIlog10": _w("done", "Real double log10 — MSVC _CI* intrinsic: arg in ST(0), result in ST(0)"),
        "_CIpow": _w("done", "Real double pow — MSVC _CI* intrinsic: ST(0)=2nd arg, ST(1)=1st arg, result in ST(0)"),
        "_CIsin": _w("done", "Real double sin — MSVC _CI* intrinsic: arg in ST(0), result in ST(0)"),
        "_CIsinh": _w("done", "Real double sinh — MSVC _CI* intrinsic: arg in ST(0), result in ST(0)"),
        "_CIsqrt": _w("done", "Real double sqrt — MSVC _CI* intrinsic: arg in ST(0), result in ST(0)"),
        "_CItan": _w("done", "Real double tan — MSVC _CI* intrinsic: arg in ST(0), result in ST(0)"),
        "_CItanh": _w("done", "Real double tanh — MSVC _CI* intrinsic: arg in ST(0), result in ST(0)"),
        "_getenv": _w("done", "Returns a pointer to the value in the CRT static buffer, or NULL"),
        "_getpid": _w("done", "Returns 0x1234 (same PID as GetCurrentProcessId)"),
        "_isinf": _w("done", "Real double classification: 1 if the argument is ±inf, 0 otherwise"),
        "_isnan": _w("done", "Real double classification: 1 if the argument is NaN, 0 otherwise"),
        "_initterm": _w("done", "Calls every non-null function pointer in the [begin, end) range (C++ initialisers)"),
        "_msize": _w("done", "Returns the real size of the malloc block (8-byte header)"),
        "_putenv": _w("done", "Sets/removes the variable in the CRT environment (NAME=VALUE, NAME= erases)"),
        "_snprintf": _w("done", "Real format expansion via crt_format, truncated to n bytes"),
        "_strcmpi": _w("done", "Real case-insensitive comparison (same handler as _stricmp)"),
        "_strdup": _w("done", "Real allocation + copy of the string"),
        "_stricmp": _w("done", "Real case-insensitive comparison"),
        "_strlwr": _w("done", "Real in-place lowercasing (ASCII)"),
        "_strupr": _w("done", "Real in-place uppercasing (ASCII)"),
        "_time64": _w("done", "Returns the real time in seconds since the epoch (64-bit, low 32 bits in EAX)"),
        "_unlink": _w("done", "Real file removal via the VFS"),
        "_vsnprintf": _w("done", "Real format expansion via crt_format (va_list), truncated to n bytes"),
        "abort": _w("done", "Requests the emulator exit with code 3"),
        "atof": _w("done", "Real C-style double parse (sign, exponent, inf/nan; return via x87 ST(0))"),
        "atan": _w("done", "Real double atan via x87 ST(0)"),
        "atan2": _w("done", "Real double atan2 via x87 ST(0)"),
        "atol": _w("done", "Real string-to-long parse (0 on failure)"),
        "atoi": _w("done", "Real string-to-int parse (0 on failure)"),
        "calloc": _w("done", "Real allocation + zeroing (guest_alloc with 8-byte header)"),
        "ceil": _w("done", "Real double ceil via x87 ST(0)"),
        "clock": _w("done", "Real ms since process start (tick_count; CLOCKS_PER_SEC=1000)"),
        "cos": _w("done", "Real double cos via x87 ST(0)"),
        "exp": _w("done", "Real double exp via x87 ST(0)"),
        "exit": _w("done", "Requests the emulator exit with the code (same handler as _exit)"),
        "fabs": _w("done", "Real double fabs via x87 ST(0)"),
        "fclose": _w("done", "Real file close (FILE* table)"),
        "feof": _w("done", "Real EOF test (position >= size)"),
        "ferror": _w("done", "Real error-flag test (CRT_IOERR)"),
        "fflush": _w("done", "Real flush (file_flush)"),
        "fgetc": _w("done", "Real single-byte read (EOF on end/error)"),
        "fgets": _w("done", "Real line read into guest memory (newline kept, NUL-terminated)"),
        "floor": _w("done", "Real double floor via x87 ST(0)"),
        "fmod": _w("done", "Real double fmod via x87 ST(0)"),
        "fopen": _w("done", "Real file open via the VFS (mode string parsed; returns a FILE* handle)"),
        "fprintf": _w("done", "Real format expansion via crt_format, written to the FILE*"),
        "fputc": _w("done", "Real single-byte write"),
        "fputs": _w("done", "Real string write to the FILE*"),
        "fread": _w("done", "Real read of items into guest memory"),
        "free": _w("done", "Frees the block via crt_free_ptr (understands the malloc 8-byte header; validates it and falls back to the raw address for operator-new blocks). NULL is a no-op"),
        "fscanf": _w("done", "Real scanf parsing from the FILE* (crt_scanf_parse)"),
        "fseek": _w("done", "Real seek (file_seek); 0 on success"),
        "ftell": _w("done", "Real file position (file_tell)"),
        "fwrite": _w("done", "Real write of items from guest memory"),
        "getpid": _w("done", "Returns 0x1234 (same handler as _getpid)"),
        "gmtime": _w("done", "Real struct tm (UTC) in a static guest buffer"),
        "isalnum": _w("done", "Real ctype classification (ASCII)"),
        "isalpha": _w("done", "Real ctype classification (ASCII)"),
        "iscntrl": _w("done", "Real ctype classification (ASCII)"),
        "isdigit": _w("done", "Real ctype classification (ASCII)"),
        "isgraph": _w("done", "Real ctype classification (ASCII)"),
        "islower": _w("done", "Real ctype classification (ASCII)"),
        "isprint": _w("done", "Real ctype classification (ASCII)"),
        "ispunct": _w("done", "Real ctype classification (ASCII)"),
        "isspace": _w("done", "Real ctype classification (ASCII)"),
        "isupper": _w("done", "Real ctype classification (ASCII)"),
        "isxdigit": _w("done", "Real ctype classification (ASCII)"),
        "localtime": _w("done", "Real struct tm (local time) in a static guest buffer"),
        "log": _w("done", "Real double log via x87 ST(0)"),
        "log10": _w("done", "Real double log10 via x87 ST(0)"),
        "malloc": _w("done", "Real allocation (guest_alloc with 8-byte header)"),
        "memchr": _w("done", "Real memory search for a byte"),
        "memcmp": _w("done", "Real memory comparison"),
        "memmove": _w("done", "Real copy (handles overlap via a temp buffer)"),
        "memset": _w("done", "Real fill"),
        "pow": _w("done", "Real double pow via x87 ST(0)"),
        "rand": _w("done", "Real MSVC LCG (seed*214013+2531011, (seed>>16)&0x7FFF)"),
        "realloc": _w("done", "Real reallocation (allocates new, copies min(old, new) bytes, frees the old block; realloc(p, 0) == free(p))"),
        "remove": _w("done", "Real file removal via the VFS (same handler as _unlink)"),
        "rewind": _w("done", "Real seek to 0 + clears EOF/error flags"),
        "sin": _w("done", "Real double sin via x87 ST(0)"),
        "snprintf": _w("done", "Real format expansion via crt_format, truncated to n bytes (same handler as _snprintf)"),
        "sprintf": _w("done", "Real format expansion via crt_format (%s/%d/%x/%f/...)"),
        "sqrt": _w("done", "Real double sqrt via x87 ST(0)"),
        "srand": _w("done", "Real MSVC LCG seed set"),
        "sscanf": _w("done", "Real scanf parsing from a string (crt_scanf_parse)"),
        "strcat": _w("done", "Real concatenation"),
        "strchr": _w("done", "Real search for a byte in the string (returns a guest pointer)"),
        "strcmp": _w("done", "Real byte-wise comparison"),
        "strcmpi": _w("done", "Real case-insensitive comparison (same handler as _stricmp)"),
        "strcpy": _w("done", "Real string copy into guest memory"),
        "strdup": _w("done", "Real allocation + copy of the string"),
        "stricmp": _w("done", "Real case-insensitive comparison"),
        "strlen": _w("done", "Real length"),
        "strncpy": _w("done", "Real bounded string copy (pads with NUL)"),
        "strncmp": _w("done", "Real bounded byte-wise comparison"),
        "strrchr": _w("done", "Real search for the last occurrence of a byte"),
        "strstr": _w("done", "Real substring search (returns a guest pointer)"),
        "strtod": _w("done", "Real C-style double parse like atof; writes *endptr past the number (or the original address)"),
        "strtok": _w("done", "Real tokeniser with saved state across calls"),
        "tan": _w("done", "Real double tan via x87 ST(0)"),
        "time": _w("done", "Returns the real time in seconds since the epoch"),
        "tolower": _w("done", "Real ASCII lowercasing"),
        "toupper": _w("done", "Real ASCII uppercasing"),
        "vsnprintf": _w("done", "Real format expansion via crt_format (va_list), truncated to n bytes (same handler as _vsnprintf)"),
        "vsprintf": _w("done", "Real format expansion via crt_format (va_list)"),
        "wcstombs": _w("done", "Converts a wide string to multibyte in the \"C\" locale (ASCII only; any unit > 0x7F is (size_t)-1); returns bytes written without the NUL, count when count cuts before the NUL (unterminated), or the bytes needed (without the NUL) with mbstr NULL; src NULL is (size_t)-1"),
    },
    "winmm": {
        "timeBeginPeriod": _w("done", "Tracks the requested period (refcounted; the effective resolution is the smallest active period); TIMERR_NOCANDO (97) outside 1..1000 ms (timeGetDevCaps bounds)"),
        "timeEndPeriod": _w("done", "Removes one request for the period; TIMERR_NOCANDO (97) when no request exists for that period"),
        "timeGetDevCaps": _w("done", "Writes min period 1 ms / max period 1000 ms"),
        "timeGetTime": _w("done", "Returns the real virtual tick count (ms)"),
        "timeSetEvent": _w("done", "Real multimedia timer: stores the timer (id, delay, callback, user, flags) and fires the callback from the main loop (run → fire_due_timers) when the virtual clock passes the period; TIME_ONESHOT fires 1×, TIME_PERIODIC repeats; TIME_CALLBACK_EVENT_SET/PULSE signals/pulses the event instead of calling a function. The callback only fires after the 1st frame (frames > 0): the Batman SND schedules the timer during init and the callback faults if it fires before the game is ready (the virtual clock makes init span seconds of virtual time)"),
        "timeKillEvent": _w("done", "Removes the timer and returns TIMERR_NOERROR (0); TIMERR_NOCANDO (97) for an unknown id (already fired / never existed)"),
        "mmioOpenA": _w("done", "Real RIFF open over the VFS (file_open, returns the HMMIO handle)"),
        "mmioDescend": _w("done", "Real RIFF descend: validates RIFF/WAVE, scans subchunks, writes MMCKINFO (dwDataOffset=8, not 12 — the game seeks dwDataOffset+4)"),
        "mmioRead": _w("done", "Real read from the file into guest memory"),
        "mmioAscend": _w("done", "Real seek to the end of the chunk (even-size rounding)"),
        "mmioClose": _w("done", "Real file close"),
        "mmioSeek": _w("done", "Real file seek, returns the new position (0xFFFFFFFF on failure)"),
        "mmioGetInfo": _w("done", "Real MMIOINFO fill with a 16 KiB buffered read (pchBuffer/pchNext/pchEndRead/lDiskOffset)"),
        "mmioAdvance": _w("done", "Real buffer refill when pchNext reaches pchEndRead"),
        "mmioSetInfo": _w("done", "Validates the handle (MMSYSERR_INVALHANDLE) and the MMIOINFO pointer (MMSYSERR_INVALPARAM); no-op by design — the MMIOINFO struct is the state (mmioGetInfo/mmioAdvance read it from guest memory), the game only uses it to adjust flags"),
    },
    "dinput": {
        "DirectInputCreateA": _w("done", "Creates a real IDirectInput (v7) COM object; returns DI_OK (Batman uses it via input_vf.dll)"),
        "DirectInputCreateW": _w("done", "Same handler as DirectInputCreateA"),
    },
    "opengl32": {
        "wglChoosePixelFormat": _w("done", "Returns 1 (the only virtual format) for a valid hdc/ppfd; 0 with a NULL hdc/ppfd"),
        "wglDescribePixelFormat": _w("done", "Writes a real 40-byte PIXELFORMATDESCRIPTOR (32bpp, double-buffer, OpenGL, 24-bit depth)"),
        "wglSetPixelFormat": _w("done", "Stores the chosen format per DC; only index 1 exists (other index is FALSE); changing a DC that already has a format is FALSE (re-setting the same format is idempotent)"),
        "wglCreateContext": _w("partial", "Returns NULL by design — no OpenGL backend, so the engine falls back to the D3D8 renderer (osr_dx8_vf.dll)"),
        "wglMakeCurrent": _w("done", "TRUE iff hglrc is NULL (MSDN detach rule; hdc ignored), FALSE otherwise — no valid HGLRC can exist (CreateContext never creates one; Wine returns FALSE for an invalid handle)"),
        "wglDeleteContext": _w("done", "Returns FALSE — no handle can ever be valid (CreateContext never creates one); Wine returns FALSE for an invalid handle, including NULL"),
        "wglGetProcAddress": _w("partial", "Returns NULL — no real gl* functions exist to serve"),
        "wglSwapBuffers": _w("done", "Returns 1 — no GL context to swap (the D3D8 Present path does the real presenting); 0 with a NULL hdc"),
        "wglGetCurrentContext": _w("done", "Returns NULL — no context can ever be current (CreateContext never creates one), so NULL is the exact Windows result in every reachable state"),
        "wglGetCurrentDC": _w("done", "Returns NULL — no DC can be associated with a current context (none can ever be current), so NULL is the exact Windows result in every reachable state"),
    },
    "shell32": {
        "SHGetSpecialFolderPathA": _w("done", "Writes the exe directory (the game dir IS C:\\ for the guest; SpongeBob calls it with CSIDL_COMMON_DOCUMENTS 0x2e for the save path and checks the return) as ANSI + NUL and returns TRUE for any CSIDL; fCreate is ignored"),
        "SHBrowseForFolderA": _w("partial", "No headless folder-picker UI: returns NULL (user cancelled) without touching the struct"),
        "SHGetMalloc": _w("done", "Returns the existing task IMalloc COM object (the CoGetMalloc allocator: guest-heap Alloc/Realloc/Free); NULL ppMalloc is E_POINTER (0x80004003)"),
        "SHGetPathFromIDListA": _w("partial", "No PIDL objects: writes the drive root 'C:\\' as the path for any pidl"),
        "SHGetFolderPathA": _w("done", "Writes a real path per CSIDL (Application Data / My Documents)"),
    },
    "ole32": {
        "CoCreateGuid": _w("done", "Writes a deterministic-but-varied 16-byte GUID (atomic sequence 0x9E3779B9 * 0x85EBCA6B mixed with tick_count/rotations) to pguid; NULL pguid is E_POINTER (0x80004003)"),
        "StringFromCLSID": _w("done", "Formats the GUID as wide '{XXXXXXXX-XXXX-...}' and copies it to a CoTaskMem block stored in *lplpsz; NULL args are E_POINTER, failed guest_alloc is E_OUTOFMEMORY"),
        "GetRunningObjectTable": _w("partial", "No running-object table in this emulator: writes NULL to *pprot and returns CO_E_OBJNOTREGISTERED-ish (0x800401E3)"),
        "StgIsStorageFile": _w("done", "Reads the wide path and returns S_OK when the file exists (file_attributes != MAX) or STG_E_FILENOTFOUND (0x80030002) otherwise"),
        "StgOpenStorage": _w("partial", "No structured storage (OLE/CFB) support: writes NULL to *ppstgOpen and returns STG_E_FILENOTFOUND (0x80030002)"),
        "CreateItemMoniker": _w("partial", "No moniker objects: writes NULL to *ppmk and returns E_NOTIMPL (0x80004001)"),
        "CoCreateInstance": _w("done", "Real for CLSID_EAX (IKsPropertySet), CLSID_FilterGraph (DirectShow — the Antz cutscene works) and CLSID_DirectSound (IDirectSound8); pUnkOuter != 0 is CLASS_E_NOAGGREGATION, unknown CLSID is REGDB_E_CLASSNOTREG; riid is not validated (any interface requested from a known class returns the object)"),
        "CoGetMalloc": _w("done", "Creates an IMalloc object (9-slot vtable: QueryInterface accepts IUnknown/IMalloc, Alloc/Realloc/Free/GetSize/DidAlloc use the guest heap, HeapMinimize is a no-op); only MEMCTX_TASK (1) is valid, other context is E_INVALIDARG, NULL ppMalloc is E_POINTER"),
        "CoInitialize": _w("done", "Increments the COM init count; S_OK on the first init, S_FALSE when already initialized; E_INVALIDARG when pvReserved != NULL (the apartment itself is virtual)"),
        "CoTaskMemAlloc": _w("done", "Real allocation (guest_alloc, with free-list reuse)"),
        "CoTaskMemFree": _w("done", "Frees the block to the free-list (guest_free). NULL is a no-op"),
        "CoTaskMemRealloc": _w("done", "Real realloc on the guest heap (shares realloc_task with IMalloc::Realloc); NULL ptr behaves like Alloc, size 0 behaves like Free"),
        "CoUninitialize": _w("done", "Decrements the COM init count (saturates at 0)"),
        "StringFromGUID2": _w("done", "Formats the GUID as {XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX} (38 chars + NUL) in the caller's UTF-16 buffer; returns 39 on success, 0 when rguid/lpsz is NULL or cchMax < 39"),
    },    "comctl32": {
        "InitCommonControlsEx": _w("done", "TRUE (classes are virtual; the Antz ordinal import ord#17 lands here)"),
        "ord#17": _w("done", "Alias of InitCommonControlsEx (same handler)"),
        "InitCommonControls": _w("done", "TRUE (no-op; controls are virtual)"),
        "ImageList_Create": _w("partial", "Fake non-null handle (no image list exists)"),
        "ImageList_Destroy": _w("partial", "Closes the fake handle; TRUE for any non-null input"),
    },
    "msi": {
        "MsiGetProductInfoA": _w("partial", "No MSI engine: returns ERROR_UNKNOWN_PRODUCT (1605) — no product is ever installed"),
        "MsiGetProductInfoW": _w("partial", "Same as the A variant"),
        "MsiOpenDatabaseA": _w("partial", "No MSI engine: ERROR_INSTALL_FAILURE (1603); logs under EMU_TRACE"),
        "MsiOpenDatabaseW": _w("partial", "Same as the A variant"),
        "MsiInstallProductA": _w("partial", "No MSI engine: ERROR_INSTALL_FAILURE (1603); logs under EMU_TRACE"),
        "MsiInstallProductW": _w("partial", "Same as the A variant"),
        "MsiSetInternalUI": _w("done", "Accepts any UI level and returns 0 (INSTALLUILEVEL_NONE is fine headless)"),
        "MsiCloseHandle": _w("done", "Returns 0 (ERROR_SUCCESS) for any handle — handles are not tracked"),
        "MsiGetSummaryInformationA": _w("partial", "No MSI engine: ERROR_INSTALL_FAILURE (1603)"),
        "MsiSummaryInfoGetPropertyA": _w("partial", "No MSI engine: ERROR_INSTALL_FAILURE (1603)"),
    },
    "version": {
        "GetFileVersionInfoSizeA": _w("partial", "No version resource model: writes 0 to *pdwHandle and returns 0 (size unknown)"),
        "GetFileVersionInfoSizeW": _w("partial", "Same as the A variant (wide path ignored)"),
        "GetFileVersionInfoA": _w("partial", "Returns FALSE (0) — no version info is provided"),
        "GetFileVersionInfoW": _w("partial", "Same as the A variant"),
        "VerQueryValueA": _w("partial", "Returns FALSE (0) — nothing to query from an absent version block"),
        "VerQueryValueW": _w("partial", "Same as the A variant"),
    },
    "ddraw": {
        "DirectDrawCreate": _w("partial", "Returns DD_OK + a minimal IDirectDraw7 COM object (SetCooperativeLevel/CreateSurface real; most methods E_NOTIMPL)"),
        "DirectDrawCreateEx": _w("partial", "Same minimal IDirectDraw7 object as DirectDrawCreate (GUID ignored)"),
        "DirectDrawEnumerateExA": _w("partial", "Calls the callback once for a virtual Primary Display device (ANSI name)"),
        "DirectDrawEnumerateExW": _w("partial", "Same enumeration, UTF-16 device name"),
        "DirectDrawEnumerateA": _w("partial", "Same enumeration (non-Ex variant)"),
        "DirectDrawEnumerateW": _w("partial", "Same enumeration (non-Ex variant, UTF-16)"),
    },
    "wsock32": {
        "WSAStartup": _w("done", "Writes a real WSADATA (2.2) into guest memory; WSAVERNOTSUPPORTED for major != 1/2 (MSDN)"),
        "WSACleanup": _w("done", "Refcounted cleanup; SOCKET_ERROR + 10093 when not initialized (also ord#116)"),
        "ord#116": _w("done", "Alias of WSACleanup (same handler)"),
        "socket": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#23": _w("done", "Alias of socket (same handler)"),
        "bind": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#2": _w("done", "Alias of bind (same handler)"),
        "listen": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#13": _w("done", "Alias of listen (same handler)"),
        "connect": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#4": _w("done", "Alias of connect (same handler)"),
        "accept": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#1": _w("done", "Alias of accept (same handler)"),
        "getpeername": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#5": _w("done", "Alias of getpeername (same handler)"),
        "getsockname": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#6": _w("done", "Alias of getsockname (same handler)"),
        "getsockopt": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#7": _w("done", "Alias of getsockopt (same handler)"),
        "setsockopt": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#21": _w("done", "Alias of setsockopt (same handler)"),
        "shutdown": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#22": _w("done", "Alias of shutdown (same handler)"),
        "ioctlsocket": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#12": _w("done", "Alias of ioctlsocket (same handler)"),
        "closesocket": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#3": _w("done", "Alias of closesocket (same handler)"),
        "recv": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#16": _w("done", "Alias of recv (same handler)"),
        "recvfrom": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#17": _w("done", "Alias of recvfrom (same handler)"),
        "send": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#19": _w("done", "Alias of send (same handler)"),
        "sendto": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#20": _w("done", "Alias of sendto (same handler)"),
        "select": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#18": _w("done", "Alias of select (same handler)"),
        "gethostname": _w("done", "Writes 'localhost\0' into the guest buffer"),
        "ord#57": _w("done", "Alias of gethostname (same handler)"),
        "gethostbyname": _w("partial", "NULL + WSAHOST_NOT_FOUND (11001) — no DNS resolution"),
        "ord#52": _w("done", "Alias of gethostbyname (same handler)"),
        "inet_addr": _w("done", "Real dotted-quad parse (INADDR_NONE on failure)"),
        "ord#10": _w("done", "Alias of inet_addr (same handler)"),
        "inet_ntoa": _w("done", "Formats into a fresh guest-heap string per call (static-buffer semantics)"),
        "ord#11": _w("done", "Alias of inet_ntoa (same handler)"),
        "htons": _w("done", "Real byte swap (u16)"),
        "ord#9": _w("done", "Alias of htons (same handler)"),
        "htonl": _w("done", "Real byte swap (u32)"),
        "ord#8": _w("done", "Alias of htonl (same handler)"),
        "ntohs": _w("done", "Real byte swap (u16)"),
        "ord#15": _w("done", "Alias of ntohs (same handler)"),
        "ntohl": _w("done", "Real byte swap (u32)"),
        "ord#14": _w("done", "Alias of ntohl (same handler)"),
        "WSAGetLastError": _w("done", "Shares storage with the Machine last_error (approximation)"),
        "ord#111": _w("done", "Alias of WSAGetLastError (same handler)"),
        "WSASetLastError": _w("done", "Shares storage with the Machine last_error (approximation)"),
        "ord#112": _w("done", "Alias of WSASetLastError (same handler)"),
        "WSAIsBlocking": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#114": _w("done", "Alias of WSAIsBlocking (same handler)"),
        "WSACancelBlockingCall": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#113": _w("done", "Alias of WSACancelBlockingCall (same handler)"),
        "WSAUnhookBlockingHook": _w("partial", "Fake handle lifecycle via Machine handles; no real transport (send reports full length, recv returns 0/EOF)"),
        "ord#110": _w("done", "Alias of WSAUnhookBlockingHook (same handler)"),
        "__WSAFDIsSet": _w("done", "Real fd_set scan (count + socket array) per the WinSock ABI"),
        "ord#151": _w("done", "Alias of __WSAFDIsSet (same handler)"),
    },
    "oleaut32": {
        "SysReAllocStringLen": _w("done", "Same realloc path as SysReAllocString with explicit length (re-allocates the BSTR and updates *pbstr/len)"),
        "VariantChangeType": _w("partial", "VARIANT coercion subset — same handler as the Ex variant (common base cases; exotic vt pairs fall through)"),
        "VariantChangeTypeEx": _w("partial", "VARIANT coercion subset (same handler as VariantChangeType; lcid ignored)"),
        "ord#2": _w("done", "Ordinal 2 = SysAllocString (same handler; the Shrek 2 setup imports BSTR APIs by ordinal)"),
        "ord#3": _w("done", "Ordinal 3 = SysReAllocString (same handler)"),
        "ord#4": _w("done", "Ordinal 4 = SysAllocStringLen (same handler)"),
        "ord#5": _w("done", "Ordinal 5 = SysFreeString (same handler)"),
        "ord#6": _w("done", "Ordinal 6 = SysStringLen (same handler)"),
        "ord#7": _w("done", "Ordinal 7 = SysStringByteLen (same handler)"),
        "ord#8": _w("done", "Ordinal 8 = SysAllocStringByteLen (same handler)"),
        "SysAllocString": _w("done", "Real BSTR alloc on the guest heap (NULL -> NULL)"),
        "SysFreeString": _w("done", "Real BSTR free"),
        "SysStringLen": _w("done", "Length from the BSTR byte-length prefix"),
        "SysStringByteLen": _w("done", "Byte length from the prefix"),
        "SysReAllocString": _w("done", "Allocates the new string before freeing the old one"),
        "SysAllocStringLen": _w("done", "Allocates a BSTR of the given length (zero-filled tail)"),
        "SysAllocStringByteLen": _w("done", "Allocates a BSTR of the given byte length"),
        "VariantInit": _w("done", "Zeroes the VARIANT (VT_EMPTY)"),
        "VariantClear": _w("done", "Frees VT_BSTR payloads and clears; VT_BYREF/arrays not handled"),
        "VariantCopy": _w("done", "Copies the value; BSTR payloads get their own copy"),
        "SafeArrayCreate": _w("done", "Real SAFEARRAY descriptor + zeroed data on the guest heap (size guard 2^24 elements)"),
        "SafeArrayDestroy": _w("done", "Frees descriptor and data"),
        "SafeArrayGetDim": _w("done", "Reports the dimension count"),
        "SafeArrayGetLBound": _w("done", "Reports the lower bound of a dimension"),
        "SafeArrayGetUBound": _w("done", "Reports the upper bound of a dimension"),
        "SafeArrayAccessData": _w("done", "Returns the data pointer (with lock count)"),
        "SafeArrayUnaccessData": _w("done", "Decrements the lock count"),
        "SafeArrayPtrOfIndex": _w("done", "Element pointer for n-D index with bounds check"),
    },
}

# ---------------------------------------------------------------------------
# DirectInput / DirectSound (COM interfaces in crates/emu-core/src/lib.rs)
# ---------------------------------------------------------------------------
# These are audited exactly like the D3D8 interfaces: the vtable tables are
# parsed from the source and each method is classified from its dispatch
# function in crates/emu-core/src/d3d8.rs (idirect_input8,
# idirect_input_device8, idirect_sound8, idirect_sound_buffer8,
# idirect_sound_notify8, iks_property_set, idirect_sound_3d_buffer8,
# idirect_sound_3d_listener8). The DLL entry points (DirectInput8Create,
# DirectSoundCreate8) come from the HLE parse above.

DI_TABLES = [
    ("IDIRECTINPUT8", "IDirectInput8"),
    ("IDIRECTINPUTDEVICE8", "IDirectInputDevice8"),
]
DS_TABLES = [
    ("IDIRECTSOUND8", "IDirectSound8"),
    ("IDIRECTSOUNDBUFFER8", "IDirectSoundBuffer8"),
    ("IDIRECTSOUNDNOTIFY8", "IDirectSoundNotify8"),
    ("IKSPROPERTYSET", "IKsPropertySet"),
    ("IDIRECTSOUND3DBUFFER8", "IDirectSound3DBuffer8"),
    ("IDIRECTSOUND3DLISTENER8", "IDirectSound3DListener8"),
]
COM_TABLES_RS = ROOT / "crates/emu-core/src/lib.rs"


def parse_com_tables(tables):
    """Parse vtable tables from crates/emu-core/src/lib.rs.

    Returns {display name: [method names]} including the 3 IUnknown slots.
    """
    src = COM_TABLES_RS.read_text(encoding="utf-8")
    methods = {}
    for const, display in tables:
        m = re.search(
            r"pub const " + const + r": &\[&str\] = &\[(.*?)\];", src, re.S
        )
        if m is None:
            raise SystemExit(f"vtable table {const} not found in {COM_TABLES_RS}")
        methods[display] = re.findall(r'"([^"]+)"', m.group(1))
    return methods


# DirectInput classification. The input path of both games (Madagascar and
# Antz) goes through GetDeviceState. Host input delivery EXISTS now (M14):
# GetDeviceState returns the live emu-input state (keyboard/mouse/gamepad,
# size-keyed); the Android analog sticks reach the game through the 272-byte
# DIJOYSTATE2 read. EMU_AUTOENTER still pulses all keys as a test mode.
DI_DATA = {
    "dinput8.dll": {
        "DirectInput8Create": _w("done", "Creates the IDirectInput8 COM object; returns DI_OK"),
    },
    "IDirectInput8": {
        "ConfigureDevices": _w("done", "Validates the DICONFIGUREDEVICES struct (dwSize >= 20; lprgFormats required when dwcFormats > 0), otherwise DIERR_INVALIDPARAM; DI_OK — no device is ever configured headless"),
        "CreateDevice": _w("done", "Creates the device COM object; the kind (keyboard/mouse/gamepad) comes from the GUID"),
        "EnumDevices": _w("done", "Calls the game's callback once per device with a real DIDEVICEINSTANCEA (stops on DIENUM_STOP)"),
        "EnumDevicesBySemantics": _w("done", "Calls the game's callback once per device with a real DIDEVICEINSTANCEA (stops on DIENUM_STOP); the action-format filter is ignored — every device serves any action"),
        "FindDevice": _w("done", "Finds a device by GUID or by instance name (case-insensitive) and writes guidInstance; DIERR_NOTFOUND when absent"),
        "GetDeviceStatus": _w("done", "DI_OK for a known device GUID (keyboard/mouse/gamepad), DIERR_NOTFOUND otherwise"),
        "Initialize": _w("done", "Stores hinst (data[4]) and version (data[5]); version must be DIRECTINPUT_VERSION (0x0800), otherwise DIERR_INVALIDPARAM"),
        "RunControlPanel": _w("done", "Returns DIERR_UNSUPPORTED (E_NOTIMPL, 0x80004001) — headless: it would open the Windows joystick control panel UI, which does not exist here; dwFlags != 0 is DIERR_INVALIDPARAM (DX8: must be 0)"),
    },
    "IDirectInputDevice8": {
        "Acquire": _w("done", "Tracks the acquired flag per device (static set keyed by `this`); GetDeviceState stays lenient and delivers live state even before Acquire"),
        "BuildActionMap": _w("done", "Validates the DIACTIONFORMAT (dwSize >= 72, dwActionSize == 40, <= 1024 actions, readable rgoAction) and stores the pointer (data[5]); semantic-to-object resolution is not done (needs the game's genre tables) — SetActionMap applies the mapping"),
        "CreateEffect": _w("done", "Returns DIERR_UNSUPPORTED (E_NOTIMPL, 0x80004001) — the device has no force feedback (DIDEVCAPS lacks DIDC_FORCEFEEDBACK); fixes the old literal, which was E_FAIL (0x80004005), not E_NOTIMPL"),
        "EnumCreatedEffectObjects": _w("done", "DI_OK with the callback never called — no effect was ever created (correct for a non-FF device)"),
        "EnumEffects": _w("done", "DI_OK with the callback never called — the device has no force-feedback effects to enumerate"),
        "EnumEffectsInFile": _w("done", "Validates lpszFileName (NULL returns DIERR_INVALIDPARAM); DI_OK with the callback never called — no FF effects exist in any file"),
        "EnumObjects": _w("done", "Calls the game's callback once per real object (256 keyboard keys, mouse 3 axes + 8 buttons, gamepad 6 axes + 12 buttons) with a real DIDEVICEOBJECTINSTANCEA (316 bytes); DIDFT_* filter selects by family; stops on DIENUM_STOP"),
        "Escape": _w("done", "Validates the DIEFFESCAPE struct (dwSize >= 24 bytes), otherwise DIERR_INVALIDPARAM; DI_OK — no FF command to escape on a virtual device"),
        "GetCapabilities": _w("done", "Writes a real 44-byte DIDEVCAPS: dwSize=44, dwFlags DIDC_ATTACHED|DIDC_EMULATED, dwDevType, dwAxes/dwButtons/dwPOVs per kind (keyboard 0/0, mouse 3/8, gamepad 6/12)"),
        "GetDeviceData": _w("done", "Real buffered input (Wine device.c:2768): diffs live state against a snapshot, 20-byte DIDEVICEOBJECTDATA (dwOfs/dwData/dwTimeStamp/dwSequence, global sequence from 1), DIGDD_PEEK, rgdod==NULL counting, DI_BUFFEROVERFLOW on overflow, DIERR_NOTBUFFERED without BUFFERSIZE, DIERR_INVALIDPARAM without a data format; lenient about Acquire"),
        "GetDeviceInfo": _w("done", "Writes the real DIDEVICEINSTANCEA of this device (same struct as EnumDevices); dwSize < 580 (and != 0) returns DIERR_INVALIDPARAM"),
        "GetDeviceState": _w("done", "THE input path: returns the LIVE emu-input state keyed by SIZE (256 = keyboard 0x80 where pressed, 20 = DIMOUSESTATE2 with relative deltas consumed on read, 272 = DIJOYSTATE2 with analog sticks in [-1000,1000], POVs centered, 12 buttons); EMU_AUTOENTER pulse is OR-ed into the 256-byte read"),
        "GetEffectInfo": _w("done", "Returns DIERR_OBJECTNOTFOUND — no force-feedback effect exists on the device"),
        "GetForceFeedbackState": _w("done", "Writes DIGFFS_EMPTY|DIGFFS_STOPPED (0x3) — the state Wine initialises every device with (device.c:3968); NULL pdwOut returns DIERR_INVALIDPARAM"),
        "GetImageInfo": _w("done", "DI_OK — Wine is a stub here too (FIXME, device.c:3848); virtual devices have no image"),
        "GetObjectInfo": _w("done", "Writes the real DIDEVICEOBJECTINSTANCEA of the requested object (DIPH_BYOFFSET by data-format offset, DIPH_BYID by dwType); DIERR_OBJECTNOTFOUND when absent"),
        "GetProperty": _w("done", "Reads the DIPROPHEADER and writes the stored value (or the real default) into the DIPROPDWORD/DIPROPRANGE; unknown property returns DIERR_UNSUPPORTED; arg count fixed 3 -> 2 (real COM signature)"),
        "Initialize": _w("done", "Stores hinst (data[7]); version must be DIRECTINPUT_VERSION (0x0800), otherwise DIERR_INVALIDPARAM"),
        "Poll": _w("done", "Returns DI_OK — the state is always live, so there is nothing to poll (no-op by design)"),
        "RunControlPanel": _w("done", "Returns DIERR_UNSUPPORTED (E_NOTIMPL, 0x80004001) — headless: it would open the device control panel UI, which does not exist here"),
        "SendDeviceData": _w("done", "Validates cbObjectData (16 or 20 bytes, DIDEVICEOBJECTDATA) and rgdod/count (NULL rgdod with count > 0 is DIERR_INVALIDPARAM); DI_OK — nowhere to send on a virtual device"),
        "SendForceFeedbackCommand": _w("done", "Validates dwFlags against the DISFFC_* mask (0x3F); unknown bits return DIERR_INVALIDPARAM, otherwise DI_OK (RESET/STOPALL on an empty device are no-ops)"),
        "SetActionMap": _w("done", "Wine-style (device.c dinput_device_SetActionMap): builds a DIDATAFORMAT from the actions matched to device objects (dwObjID = dwType, DIA_APPNOMAP and foreign guidInstance skipped), applies DIPROP_RANGE (lAxisMin/lAxisMax) and DIPROP_BUFFERSIZE (dwBufferSize), stores the pointer (data[6]); DI_NOEFFECT when no action matches; buffered events use the action slots via a live-state remap"),
        "SetCooperativeLevel": _w("done", "Stores hwnd (data[1]) and flags (data[2]); exactly one of DISCL_EXCLUSIVE/NONEXCLUSIVE is required, otherwise DIERR_INVALIDPARAM"),
        "SetDataFormat": _w("done", "Stores the format pointer (data[3]); NULL returns DIERR_INVALIDPARAM (GetDeviceState stays size-keyed)"),
        "SetEventNotification": _w("done", "Stores the event handle (data[4]); NULL clears it; the event is signalled (release_sync) when the buffer receives new events, so the game wakes from WaitForSingleObject"),
        "SetProperty": _w("done", "Validates and stores properties per (device, prop, object): BUFFERSIZE/AXISMODE/DEADZONE/SATURATION/RANGE/FFGAIN/FFLOAD/GRANULARITY/APPDATA/AUTOCENTER/CALIBRATIONMODE with real defaults; out-of-range values return DIERR_INVALIDPARAM; unknown property returns DIERR_UNSUPPORTED"),
        "Unacquire": _w("done", "Clears the acquired flag for the device (static set keyed by `this`)"),
        "WriteEffectToFile": _w("done", "Creates the file via VFS (empty — there are no effects to write) and returns DI_OK; NULL name returns DIERR_INVALIDPARAM, creation failure returns DIERR_GENERIC (E_FAIL)"),
    },
}

# DirectSound classification. Audio is MUTE by design: the buffers answer
# the engine, but nothing is ever played. The state IS stored, though:
# volume/pan/frequency/format/caps/3D parameters round-trip through the
# setters/getters (real DSCAPS/DSBCAPS, DS3DBUFFER/DS3DLISTENER defaults).
# emu-audio/src/lib.rs is a 5-line skeleton (re-exports emu_api).
DS_DATA = {
    "dsound.dll": {
        "DirectSoundCreate8": _w("done", "Creates the IDirectSound8 COM object with the defaults (cooperative level DSSCL_NORMAL, speaker config DSSPEAKER_STEREO|GEOMETRY_NARROW); returns DS_OK"),
        "ord#11": _w("done", "Alias of DirectSoundCreate8 (same handler)"),
        "DirectSoundCreate": _w("done", "Same handler as DirectSoundCreate8 — the IDirectSound vtable (11 methods) is a prefix of IDirectSound8 (12 methods); the Batman SND imports it by ordinal"),
        "ord#1": _w("done", "Alias of DirectSoundCreate (same handler)"),
    },
    "IDirectSound8": {
        "Compact": _w("done", "DS_OK — nothing to compact (software buffers, no hardware memory to free)"),
        "CreateSoundBuffer": _w("done", "Creates a real IDirectSoundBuffer8 COM object; reads the DSBUFFERDESC and initialises the buffer state (size, flags, format, frequency)"),
        "DuplicateSoundBuffer": _w("done", "Creates a real IDirectSoundBuffer8 COM object that inherits the original's state (volume/pan/frequency/format/size)"),
        "GetCaps": _w("done", "Writes a real 96-byte DSCAPS (dwSize=96, flags 0xA3A = PRIMARYSTEREO|PRIMARY16BIT|CONTINUOUSRATE|EMULDRIVER|SECONDARYSTEREO|SECONDARY16BIT, rates 8000..48000, 1 primary buffer, no HW mixing); dwSize<96 is DSERR_INVALIDPARAM"),
        "GetSpeakerConfig": _w("done", "Returns the stored speaker config (default DSSPEAKER_STEREO|GEOMETRY_NARROW = 0x12)"),
        "Initialize": _w("done", "DS_OK — the object is already initialised; any GUID (NULL = default device) is accepted (single virtual device)"),
        "SetCooperativeLevel": _w("done", "Stores the hwnd and level (validates DSSCL_NORMAL..WRITEPRIMARY = 1..4, else DSERR_INVALIDPARAM)"),
        "SetSpeakerConfig": _w("done", "Stores the speaker config"),
        "VerifyCertification": _w("done", "Writes 0 (FALSE — the emulated driver is not WHQL-certified) and returns DS_OK"),
    },
    "IDirectSoundBuffer8": {
        "GetCaps": _w("done", "Writes a real 20-byte DSBCAPS (dwSize=20, desc flags + LOCCOFTWARE, dwBufferBytes from the DSBUFFERDESC, dwUnlockTransferRate = nAvgBytesPerSec); dwSize<20 is DSERR_INVALIDPARAM"),
        "GetCurrentPosition": _w("done", "Returns the stored play cursor (SetCurrentPosition; 0 if never set) in both *pPlay and *pWrite — the cursor never advances on its own (mute; advancing faults the game's audio decoder)"),
        "GetFormat": _w("done", "Returns the stored WAVEFORMATEX (default PCM 22050 Hz stereo 16-bit when no format was given); writes 18 to pdwSizeWritten; dwSize<18 is DSERR_INVALIDPARAM"),
        "GetFrequency": _w("done", "Returns the stored frequency (default = the format's nSamplesPerSec)"),
        "GetPan": _w("done", "Returns the stored pan (default 0 = centre)"),
        "GetStatus": _w("done", "Writes DSBSTATUS_PLAYING (0x1) | DSBSTATUS_LOOPING (0x2) from the Play/Stop state; NULL returns DSERR_INVALIDPARAM; never BUFFERLOST"),
        "GetVolume": _w("done", "Returns the stored volume (default 0 = DSBVOLUME_MAX)"),
        "Initialize": _w("done", "Re-initialises the buffer from the DSBUFFERDESC (bytes/flags/format, like CreateSoundBuffer); NULL desc returns DSERR_INVALIDPARAM; fixes the arg count 3 -> 2 (real COM signature)"),
        "Lock": _w("done", "Returns a real, reusable guest buffer (one buffer, grown as needed — the old per-Lock 4 KiB allocation exhausted the heap)"),
        "Play": _w("done", "Marks the buffer playing (DSBSTATUS_PLAYING; DSBPLAY_LOOPING sets LOOPING); flags outside DSBPLAY_* (0x3F) return DSERR_INVALIDPARAM; audio stays mute"),
        "Restore": _w("done", "DS_OK — the buffer is never lost, so there is nothing to restore"),
        "SetCurrentPosition": _w("done", "Stores the play cursor; >= dwBufferBytes returns DSERR_INVALIDPARAM; GetCurrentPosition returns the stored value"),
        "SetFormat": _w("done", "Stores the WAVEFORMATEX; the frequency follows the new format's nSamplesPerSec; NULL is DSERR_INVALIDPARAM"),
        "SetFrequency": _w("done", "Stores the frequency (validates DSBFREQUENCY_MIN..MAX = 100..100000, else DSERR_INVALIDPARAM)"),
        "SetPan": _w("done", "Stores the pan (validates -10000..10000, else DSERR_INVALIDPARAM)"),
        "SetVolume": _w("done", "Stores the volume (validates DSBVOLUME_MIN..MAX = -10000..0, else DSERR_INVALIDPARAM)"),
        "Stop": _w("done", "Clears the playing/looping state (the cursor stays where it is)"),
        "Unlock": _w("done", "Validates the pointers against the Lock block (shared audio buffer) and clears the locked flag; DSERR_INVALIDPARAM on mismatch; the bytes stay mute (no upload)"),
    },
    "IDirectSoundNotify8": {
        "SetNotificationPositions": _w("done", "Validates (NULL array with count>0, offset >= dwBufferBytes, NULL event -> DSERR_INVALIDPARAM; playing buffer -> DSERR_INVALIDCALL 0x88780032; count==0 clears) and stores the positions (count + a guest copy of the DSBPOSITIONNOTIFY array); the loop-main poll (dsound_poll_notifications, 1 ms virtual) fires each event when the virtual play cursor crosses its offset — looping re-fires every lap, offset 0 fires on wrap/start, DSBPN_OFFSETSTOP fires on Stop and at the end of a non-looping buffer (which then stops by itself); QueryInterface reuses the Notify object per buffer (AddRef), so a 2nd SetNotificationPositions replaces the 1st array. The visible GetCurrentPosition cursor stays frozen by design (advancing it faults the game audio decoder); only the virtual cursor advances"),
    },
    "IKsPropertySet": {
        "Get": _w("done", "Returns E_NOTIMPL (0x80004001) — no property is supported (fixes the old literal 0x80004004, which was E_ABORT, not E_NOTIMPL)"),
        "QuerySupport": _w("done", "Writes *pulSupport=0 and returns S_OK — no property is supported"),
        "Set": _w("done", "Returns E_NOTIMPL (0x80004001) — no property is supported (fixes the old literal 0x80004004, which was E_ABORT, not E_NOTIMPL)"),
    },
    "IDirectSound3DBuffer8": {
        "GetAllParameters": _w("done", "Returns the stored DS3DBUFFER (64 bytes, defaults: cone angles 360/360, orientation (0,0,1), cone outside volume 0 dB, min/max distance 1.0/1e9, mode normal)"),
        "GetConeAngles": _w("done", "Returns the stored inside/outside cone angles (two pointers — the old code wrote 12 bytes to the first pointer, corrupting guest memory past it)"),
        "GetConeOrientation": _w("done", "Returns the stored cone orientation vector"),
        "GetConeOutsideVolume": _w("done", "Returns the stored cone outside volume"),
        "GetMaxDistance": _w("done", "Returns the stored max distance (4 bytes — the old code wrote 12, corrupting guest memory past it)"),
        "GetMinDistance": _w("done", "Returns the stored min distance (4 bytes — the old code wrote 12, corrupting guest memory past it)"),
        "GetMode": _w("done", "Returns the stored mode (4 bytes — the old code wrote 12, corrupting guest memory past it)"),
        "GetPosition": _w("done", "Returns the stored position vector"),
        "GetVelocity": _w("done", "Returns the stored velocity vector"),
        "SetAllParameters": _w("done", "Stores the DS3DBUFFER (64 bytes) from the guest struct"),
        "SetConeAngles": _w("done", "Stores the inside/outside cone angles"),
        "SetConeOrientation": _w("done", "Stores the cone orientation vector"),
        "SetConeOutsideVolume": _w("done", "Stores the cone outside volume"),
        "SetMaxDistance": _w("done", "Stores the max distance"),
        "SetMinDistance": _w("done", "Stores the min distance"),
        "SetMode": _w("done", "Stores the mode"),
        "SetPosition": _w("done", "Stores the position vector"),
        "SetVelocity": _w("done", "Stores the velocity vector"),
    },
    "IDirectSound3DListener8": {
        "CommitDeferredSettings": _w("done", "Returns success — deferred settings are applied immediately in our store, so there is nothing to commit"),
        "GetAllParameters": _w("done", "Returns the stored DS3DLISTENER (64 bytes, defaults: front (0,0,1), top (0,1,0), distance/rolloff/doppler factors 1.0)"),
        "GetDistanceFactor": _w("done", "Returns the stored distance factor (4 bytes — the old code wrote 12, corrupting guest memory past it)"),
        "GetDopplerFactor": _w("done", "Returns the stored doppler factor (4 bytes — the old code wrote 12, corrupting guest memory past it)"),
        "GetOrientation": _w("done", "Returns the stored front and top vectors (two pointers — the old code only wrote the front vector)"),
        "GetPosition": _w("done", "Returns the stored position vector"),
        "GetRolloffFactor": _w("done", "Returns the stored rolloff factor (4 bytes — the old code wrote 12, corrupting guest memory past it)"),
        "GetVelocity": _w("done", "Returns the stored velocity vector"),
        "SetAllParameters": _w("done", "Stores the DS3DLISTENER (64 bytes) from the guest struct"),
        "SetDistanceFactor": _w("done", "Stores the distance factor"),
        "SetDopplerFactor": _w("done", "Stores the doppler factor"),
        "SetOrientation": _w("done", "Stores the front and top vectors"),
        "SetPosition": _w("done", "Stores the position vector"),
        "SetRolloffFactor": _w("done", "Stores the rolloff factor"),
        "SetVelocity": _w("done", "Stores the velocity vector"),
    },
}

# ---------------------------------------------------------------------------
# DirectShow — minimal stub (10/10 interfaces) / D3DX8 — audited 12/12, full surface ~311
# ---------------------------------------------------------------------------
# DirectShow is implemented in crates/emu-core/src/directshow.rs: a stub
# graph that pretends the cutscene file loaded and finished instantly
# (RenderFile -> S_OK, Run -> S_OK, WaitForCompletion -> S_OK + EC_COMPLETE),
# so the Antz PlayCutscene passes without dereferencing the null
# IMediaControl. IMediaPosition is implemented (state round-trip). The CoCreateInstance routing
# (CLSID_FilterGraph) lives in crates/emu-core/src/lib.rs and the dispatch
# routing in crates/emu-core/src/d3d8.rs — see
# out/validate-render/directshow-findings.md §6.
# D3DX8: the 12 audited exports are implemented as `d3dx8_module()` in
# crates/emu-core/src/d3d8.rs and registered in `Machine::new` (the
# registration waited for the Madagascar TEMP-DIAG to leave lib.rs); the
# ortho matrix is still computed inline in d3d8.rs for the draw fallback.
# The 5 texture/buffer/surface exports use the device COM dispatch via
# two bridge methods on `HleContext` (`d3d_create_texture` /
# `d3d_upload_texture`, implemented by `Machine` — see d3d8.rs).
# The FULL D3DX8 surface is ~311 (153 flat WINAPI + 158 COM methods) — the
# 12 audited exports are a small subset; see FULL_SURFACE_D3DX8 below.

DSHOW_INTERFACES = [
    ("IGraphBuilder", "IMPLEMENTED (stub): RenderFile pretends the file loaded (S_OK)"),
    ("IFilterGraph2", "IMPLEMENTED (stub): IGraphBuilder + AddSourceFilterForMoniker/ReconnectEx/RenderEx"),
    ("IMediaControl", "IMPLEMENTED (stub): Run/Pause/Stop/GetState/StopWhenReady"),
    ("IMediaEvent", "IMPLEMENTED (stub): WaitForCompletion returns EC_COMPLETE at once; GetEvent is a 1-event FIFO"),
    ("IMediaEventEx", "IMPLEMENTED (stub): IMediaEvent + SetNotifyWindow/Flags"),
    ("IVideoWindow", "IMPLEMENTED (stub): put_Owner/SetWindowPosition are no-ops (S_OK)"),
    ("IBasicVideo", "IMPLEMENTED (stub): get_VideoWidth/Height return 320x240"),
    ("IBasicAudio", "IMPLEMENTED (stub): get_Volume 0 (max), get_Balance 0 (center)"),
    ("IMediaSeeking", "IMPLEMENTED (stub): GetDuration/GetCurrentPosition return 0"),
    ("IMediaPosition", "IMPLEMENTED: get/put Duration/CurrentPosition/StopTime/PrerollTime/Rate round-trip through per-object state (REFTIME doubles); CanSeekForward/Backward return OATRUE; defaults duration 0, rate 1.0"),
]

# ---------------------------------------------------------------------------
# FULL SURFACE vs AUDITED — the honest denominators (2026-12-09 full audit)
# ---------------------------------------------------------------------------
# Sources: Wine source (~/workspace/wine-ref, dlls/<dll>/<dll>.spec named
# exports), DirectX 8 SDK headers (~/workspace/dx8-sdk, edgeforce/directx8),
# and the real MSVBVM60.DLL shipped with Antz (objdump export count).
# Wine .spec counts are NAMED exports only; ordinal-only exports are noted
# where they matter. These counts include some post-XP/legacy entries Wine
# carries, so they are an upper-bound proxy for the era surface, not an
# exact Win2k/XP count — but they are the best public, reproducible
# reference and they are all far above the audited subsets.
# Full audit findings: out/validate-render/progress-map-full-audit-findings.md

# Win32 DLLs that ARE in the audited scope: full surface vs audited.
# (Audited counts are computed by compute_win32_stats; only the full
# surface is hardcoded here.)
FULL_SURFACE_WIN32 = {
    "kernel32": 1406,
    "user32": 895,
    "gdi32": 545,
    "advapi32": 589,
    "ole32": 303,
    "msvcrt": 1415,
    "winmm": 189,
    "opengl32": 361,
    "shell32": 365,
    "comctl32": 114,
    "ddraw": 353,
    "wsock32": 66,
    "oleaut32": 418,
    "dinput": 7,  # flat entry points only; the COM interfaces are in DirectInput below
}

# DirectInput: dinput.h unique logical methods (A/W deduped) 130
# (Device8 29, Device7 26, Device2 24, Device 15, Effect 10, DI8 8,
# DI7 7, DI2 6, DI 5) + dinputd.h (JoyConfig 16, JoyConfig8 16,
# EffectDriver 11) 43 + flat entry points (dinput 7 + dinput8 5) 12.
FULL_SURFACE_DIRECTINPUT = {
    "total": 185,
    "note": "dinput.h unique logical methods 130 + dinputd.h 43 + flat entry points 12. The audited scope tracks 38 (IDirectInput8 + IDirectInputDevice8 + entry points).",
}
# DirectSound: dsound.h 24 interfaces / 147 methods (Buffer8 21, Buffer 18,
# 3DBuffer 18, 3DListener 15, CaptureBuffer8 11, DS8 9, CaptureBuffer 9, DS 8,
# FXI3DL2Reverb 6, IReferenceClock 4, Capture 3, IKsPropertySet 3, 8 FX x2,
# CaptureFXAec 2, CaptureFXNoiseSuppress 2, Notify 1, FullDuplex 1)
# + flat dsound.dll exports 14.
# KNOWN UNDERCOUNT in the audited scope: the map's IDirectSoundBuffer8
# table has 21 entries but the real vtable has 24 (3 IUnknown + 21 methods:
# base 18 + SetFX, AcquireResources, GetObjectInPath) — so the audited
# DirectSound subset should be 71, not 68. Fixing that needs a lib.rs
# table change (out of scope for the map); it is recorded here and in the
# findings, not silently patched.
FULL_SURFACE_DIRECTSOUND = {
    "total": 161,
    "note": "dsound.h 147 COM methods + 14 flat exports. The audited scope tracks 68 — but the real IDirectSoundBuffer8 vtable has 3 more methods (SetFX, AcquireResources, GetObjectInPath) than the map's table, so the true audited subset is 71.",
}
# DirectShow: MIDL-style headers, OWN methods only (inheritance not
# double-counted — a different convention from the DECLARE_INTERFACE_
# headers above, so the number is not directly comparable to the 301/147
# style counts): strmif.h 111 interfaces / 647 own methods + control.h
# 16 / 145 + amstream.h 8 / 52 + amvideo.h 5 / 64.
FULL_SURFACE_DIRECTSHOW = {
    "interfaces": 140,
    "own_methods": 908,
    "note": "strmif.h 647 + control.h 145 + amstream.h 52 + amvideo.h 64 own methods (MIDL style: inheritance not double-counted). The audited scope tracks the 10 interfaces the Antz cutscene path touches.",
}
# D3DX8: flat WINAPI functions (union across d3dx8core.h, d3dx8mesh.h,
# d3dx8tex.h, d3dx8math.h, d3dx8effect.h, d3dx8shape.h) 153 + COM methods
# (ID3DXFont/Sprite/RenderToSurface/RenderToEnvMap 25 + ID3DXMesh family
# 105 + ID3DXEffect/Technique 28) 158. The 7 inline math helpers in the
# audited 12 (D3DXMatrixIdentity, D3DXVec3Normalize, ...) are header-inline,
# not DLL exports.
FULL_SURFACE_D3DX8 = {
    "total": 311,
    "flat": 153,
    "com": 158,
    "note": "153 flat WINAPI exports + 158 COM methods. The audited scope tracks 12 exports (all implemented); ~299 are not tracked yet.",
}

# MISSING — whole DLLs/components with NO HLE module at all (0 implemented,
# except D3DX8, whose 12 audited exports are implemented).
# Each entry: (name, full-surface total, implemented, note).
# "Imported by the games" counts are the union over Madagascar (Game.exe +
# binkw32.dll), Antz (antzextremeracing.exe + launch.exe + MSVBVM60.DLL)
# and Batman (Batman.exe + all DLLs in Data/) — objdump -p, full lists.
MISSING = [
    ("DirectMusic", 395, 0, "391 COM methods (dmusicc.h 65 + dmplugin.h 38 + dmusici.h 241 + dmusics.h 47) + 4 flat exports (dmusic.dll). No game in the set imports it yet; it is DirectX Audio's music half (the other half is DirectSound)."),
    ("DirectDraw", 353, 6, "325 COM methods (ddraw.h 301 + ddrawex.h IDirectDraw3 22 + IDirectDrawFactory 2) + 28 flat exports. IMPORTED BY BATMAN: video_vf.dll (DirectDrawCreate) and graphicsetup.dll (DirectDrawCreateEx, DirectDrawEnumerateExA) — the video player and the graphics setup dialog. A game path that plays a video or opens graphics setup will call these. Minimal `ddraw.dll` module (2026-12-10): the 6 flat Create/Enumerate exports + a minimal IDirectDraw7/Surface7 COM object (real work for QI/AddRef/Release/SetCooperativeLevel/CreateSurface/Flip/Blt; E_NOTIMPL elsewhere)."),
    ("D3DX8 (full surface)", 311, 12, "153 flat WINAPI exports + 158 COM methods (see FULL_SURFACE_D3DX8). The audited scope tracks 12 exports (all implemented); ~299 are not tracked yet. No game in the set imports d3dx8.dll directly — but it is THE helper library for D3D8 games, so a 4th game very likely will."),
    ("DirectPlay", 247, 0, "229 COM methods (dplay.h v1-v4 145 + dplay8.h 84) + 18 flat exports (dplayx 11 + dplay 2 + dpnet 5). IMPORTED BY BATMAN: NetDll_vf.dll (by ordinal ord#4) — multiplayer/network."),
    ("msvbvm60", 635, 0, "VB6 runtime DLL. 635 exports measured from the real DLL shipped with Antz. IMPORTED BY ANTZ: launch.exe imports 88 functions. NOT implementable as HLE: the runtime needs forms/controls, BSTR/Variant and ~88 MSVBVM60 functions by name + 11 by ordinal, and it itself imports 688 functions (incl. 69 OLEAUT32). Decision: do not implement ThunRTMain (see out/validate-render/thunrtmain-findings.md); game_exe() hardening returns a clear error instead of picking launch.exe."),
    ("setupapi", 617, 0, "Device setup / INF / driver install API. No game in the set imports it."),
    ("rpcrt4", 532, 0, "RPC runtime (Rpc* calls, DCOM transport). No game in the set imports it directly; COM (ole32) sits on top of it."),
    ("oleaut32", 418, 18, "OLE Automation: VARIANT, BSTR, SafeArray, IDispatch, type libraries. IMPORTED BY ANTZ: MSVBVM60.DLL imports 69 functions — the VB6 runtime cannot run without it, and neither can any game that uses OLE Automation. Core module (2026-12-10): BSTR (SysAllocString/FreeString/StringLen/ByteLen/AllocStringLen/ByteLen/ReAllocString), VARIANT (Init/Clear/Copy) and SafeArray (Create/Destroy/GetDim/GetLBound/GetUBound/AccessData/UnaccessData/PtrOfIndex); IDispatch/type libraries still missing."),
    ("shlwapi", 364, 0, "Shell light-weight API (Path*, Str*, URL* helpers). No game in the set imports it; very common in Win32 programs."),
    ("netapi32", 300, 0, "Network management API (Net* — shares, users, servers). No game in the set imports it."),
    ("msi", 296, 0, "Windows Installer API. No game in the set imports it."),
    ("crypt32", 246, 0, "CryptoAPI certificate/store functions. No game in the set imports it."),
    ("wininet", 231, 0, "Internet (HTTP/FTP) client API. No game in the set imports it."),
    ("dbghelp", 223, 0, "Debug symbols / minidump / stack-walk API. No game in the set imports it."),
    ("iphlpapi", 181, 0, "IP Helper API (network adapters, routes, ARP). No game in the set imports it."),
    ("mfc42", 145, 0, "MFC 4.2 C++ runtime DLL. TOTAL = functions imported by the 3 games (full surface not counted: thousands of mangled C++ exports; Wine does not implement MFC42). IMPORTED BY BATMAN: StatDLL_vf.dll imports 145 functions (CString/CObject/...). A full MFC runtime is not implementable as HLE; games that link MFC directly will hit this."),
    ("imm32", 136, 0, "Input Method Manager (IME) API. No game in the set imports it."),
    ("ws2_32", 136, 0, "Winsock 2 (sockets, select, getaddrinfo). No game in the set imports it — Batman's networking goes through WSOCK32 (v1.1) instead. Any game with modern networking will import this."),
    ("wintrust", 127, 0, "Trust verification (WinVerifyTrust — signed code / Authenticode). No game in the set imports it."),
    ("comctl32", 114, 4, "Common Controls (listview, treeview, toolbar, status bar, InitCommonControlsEx). IMPORTED BY ANTZ: antzextremeracing.exe imports 1 function by ordinal (ord#17 = InitCommonControlsEx). A game path that opens a common-controls dialog will call it. Minimal module (2026-12-10): InitCommonControlsEx (name + ord#17), InitCommonControls, ImageList_Create/Destroy."),
    ("imagehlp", 109, 0, "Image Help (PE parsing, symbols, checksums). No game in the set imports it."),
    ("urlmon", 109, 0, "URL Moniker / async download API. No game in the set imports it."),
    ("secur32", 82, 0, "Security Support Provider Interface (SSPI). No game in the set imports it."),
    ("avifil32", 79, 0, "AVIFile API (AVIFileOpen, AVIStream*). No game in the set imports it."),
    ("uxtheme", 73, 0, "Visual Styles / theming API. No game in the set imports it."),
    ("wsock32", 66, 33, "Winsock 1.1 (sockets). IMPORTED BY BATMAN: NetDll_vf.dll imports 1 function by ordinal (ord#116 = WSACleanup per Wine spec). Minimal module (2026-12-10): WSAStartup/WSACleanup (+ord#115/#116), socket lifecycle with fake handles (no real transport), inet/htons family, gethostname, __WSAFDIsSet (ord#151) and ordinal aliases."),
    ("glu32", 53, 0, "OpenGL Utility Library. No game in the set imports it (Batman's osr_opengl_vf.dll does not import glu32; it loads OpenGL dynamically)."),
    ("msvfw32", 47, 0, "Video for Windows (capCreateCaptureWindow, DrawDib*). No game in the set imports it."),
    ("msacm32", 44, 0, "Audio Compression Manager (acm*). No game in the set imports it."),
    ("usp10", 44, 0, "Uniscribe (complex script shaping). No game in the set imports it."),
    ("comdlg32", 28, 0, "Common Dialogs (GetOpenFileName, GetSaveFileName, ChooseColor, PrintDlg). No game in the set imports it; a game path that opens a file dialog will call these."),
    ("psapi", 27, 0, "Process Status API (EnumProcesses, GetModuleFileNameEx). No game in the set imports it."),
    ("dciman32", 21, 0, "Display Control Interface Manager (DCIMAN — DirectDraw helper). No game in the set imports it."),
    ("version", 16, 0, "Version info API (GetFileVersionInfo, VerQueryValue). No game in the set imports it; installers and version checks use it."),
    ("riched20", 9, 0, "Rich Edit control (RichEdit20). No game in the set imports it."),
    ("quartz", 9, 0, "DirectShow flat exports (DllGetClassObject etc. — the COM interfaces are counted in DirectShow). No game in the set imports quartz.dll directly; DirectShow is reached via CoCreateInstance."),
    ("d3dxof", 5, 0, "DirectX File (.x file) API. No game in the set imports it."),
    ("dpnet", 5, 0, "DirectPlay 8 networking flat exports (the COM interfaces are counted in DirectPlay). No game in the set imports it."),
    ("msimg32", 5, 0, "TransparentBlt / AlphaBlend / GradientFill. No game in the set imports it."),
    ("ddrawex", 4, 0, "DirectDrawEx flat exports (the COM interfaces are counted in DirectDraw). No game in the set imports it."),
    ("devenum", 4, 0, "DirectShow device enumerator flat exports. No game in the set imports it."),
    ("dxdiagn", 4, 0, "DirectX diagnostics (DxDiag). No game in the set imports it."),
]

# CPU_INSTRUCTIONS — x86 opcode coverage (interpreter decoder), from the
# opcode-coverage audit 2026-12-09 (out/validate-render/opcode-coverage-audit-findings.md,
# fragment out/validate-render/opcode-coverage-map.json).
# Each entry: (name, researched total, implemented, partial, stub, note).
# implemented = decodes AND executes correctly (prefixes included).
# partial = decodes but with WRONG semantics (silent mis-decode — worse than
# missing: the game computes wrong instead of dying). stub = decodes to a
# no-op. Families OVERLAP by design ("0F (2-byte)" counts all 256 op2,
# including the MMX/SSE/SSE2/SSE3/3DNow! op2); the total 902 is a sum of
# families, NOT a partition of the ISA. JIT coverage is lower by design
# (0 Sse variants compiled) and lives only in the findings.
CPU_INSTRUCTIONS = [
    ("base (1 byte)", 236, 187, 0, 0, "196/256 one-byte opcodes have a decode arm (11 are prefixes); 49 without an arm are mostly segment push/pop, BCD (DAA/DAS/AAA/AAS/AAM/AAD), BOUND, ARPL, INS/OUTS, LES/LDS, RETF/CALLF/JMPF, INTO/IRET, LOOPcc, IN/OUT, INT1, CMC/CLC/STC/CLI/STI, SALC, MOV seg, POP Ev — none emitted by a normal compiler."),
    ("prefixos", 11, 11, 0, 0, "All 11 prefixes consumed in the decode loop; FS:/GS: applied (TEB access works)."),
    ("0F (2-byte)", 256, 192, 0, 0, "192/256 op2 covered (85 in decode() + 107 in decode_sse(); re-audit do merge 2026-12-09 com extract_coverage2.py na arvore mergeada: uniao real, sem sobreposicao — 85+107=192; a soma ingenua 692+609-544=757 esta errada porque as familias se sobrepoem). 64 without coverage, mostly system opcodes (0x00-0x0A, 0x19-0x1F, 0x20-0x27, 0x30-0x3F) + 0x78-0x7D (HADD/HSUB, EXTRQ/INSERTQ, VMLOAD), 0xA0/A1 (PUSH/POP FS), 0xA6-0xAA, 0xB2/B4/B5 (LSS/LFS/LGS), 0xB8/B9, 0xC3 (MOVNTI), 0xD0 (ADDSUBPS/PD), 0xF7 (MASKMOVQ), 0xFF (UD0). Added 2026-12-09: impl/sse +40 op2 em decode_sse(); impl/0f-3dnow +28 op2 em decode() (SHLD/SHRD, BT/BTS/BTR/BTC, BSF/BSR, CMPXCHG/XADD/CMPXCHG8B, BSWAP, PREFETCH/FEMMS/3DNow!)."),
    ("x87", 88, 84, 2, 2, "84/88. Holes: FLD/FSTP m80 and FBLD/FBSTP (no F80/BCD — FSTP m80 decodes as Load F64, store becomes load; FBSTP as FISTP m64); FIST/FISTP ignore the rounding mode (always truncate). decode_x87() never returns Unknown — invalid (opcode,/reg) combos execute as silent NOP."),
    ("MMX", 57, 57, 0, 0, "57/57 — COMPLETO. Correção da linha de base: a auditoria dizia 54/57, mas o número era inflado — o decoder antigo mapeava E0–E3 como saturação (PAVGB/PAVGW/PSRAW/PSRAD errados), E8/E9/EA/EC como PSUB simples (PSUBSB/PSUBSW/PMINSW/PADDSB errados), não tinha braço p/ ED/EE (PADDSW/PMAXSW) nem p/ F8–FB sem 66 (PSUBB/W/D/Q MMX), e 0F D7 retornava None (PMOVMSKB ausente apesar do código de execução existir). Linha de base verdadeira: 39 implemented + 8 partial + 10 ausentes. O trabalho impl/sse (2026-12-09) corrigiu os 8 mis-decodes e implementou os 10 ausentes (incl. PSHUFW, PINSRW, PEXTRW) — testes em crates/emu-cpu/tests/sse_int_fix.rs e mmx_ops.rs (corrigido: o teste antigo usava 0F E8/E9/EA/E0 como PSUBB/W/D e PADDSB)."),
    ("SSE", 70, 68, 0, 0, "68/70 (97%). Trabalho impl/sse (2026-12-09): os 9 partial corrigidos p/ done (ADDSS/MULSS/SUBSS/DIVSS, CVTPI2PS, CVTPS2PI, CVTTPS2PI, CVTSI2SS, CVTTSS2SI — escalares agora preservam lanes 1–3, ~520 ocorrências nos jogos calculavam errado) + 32 formas novas do ausente (MOVLPS/MOVHPS load+store, MOVLHPS, ANDPS/ORPS/ANDNPS, UNPCKLPS/UNPCKHPS, CMPPS/CMPSS, COMISS/UCOMISS, MOVMSKPS, SQRT/RSQRT/RCP PS+SS, MIN/MAX PS+SS, PEXTRW/PINSRW, PMULHUW, PSHUFW, MOVNTPS/MOVNTQ, SFENCE) + PMOVMSKB (a auditoria contava como implementado, mas 0F D7 retornava None). Trabalho impl/0f-3dnow (2026-12-09): +6 (PREFETCHT0/T1/T2/NTA, FXSAVE, FXRSTOR). Restam 2: MASKMOVQ + 1 unidade de folga (as listas da auditoria somam 69, não 70)."),
    ("SSE2", 144, 126, 0, 0, "126/144 (87%). Trabalho impl/sse (2026-12-09): os 18 partial corrigidos p/ done (MOVSD load+store, ADDPD/ADDSD/MULPD/MULSD/SUBPD/SUBSD/DIVPD/DIVSD, SHUFPD, MOVDQU load+store, CVTPI2PD, CVTTPD2PI, CVTPD2PI, CVTSD2SI, PSRLDQ) + 43 formas novas do ausente (MOVLPD/MOVHPD load+store, UNPCKLPD/HPD, ANDPD/ORPD/ANDNPD, COMISD/UCOMISD, CMPPD/CMPSD, CVT*PD/PS/SD, PSHUFD/PSHUFLW/PSHUFHW, PUNPCKLQDQ/HQDQ, MOVDQ2Q/MOVQ2DQ, LDDQU, PSLLDQ, PINSRW/PEXTRW forma 66, MOVMSKPD, LFENCE/MFENCE, SQRTPD/SQRTSD, MIN/MAX PD/SD) + PSUBQ-66 (o braço antigo era F8..=FA, sem FB) + correções do cluster E em 128 bits e do MOVD (66 0F 6E lia de xmm, 66 0F 7E escrevia em xmm0). Correção da linha de base: a auditoria contava 62 como implementado, mas 10 formas 128-bit do cluster E estavam mis-decodificadas e 4 (PMOVMSKB, PSUBQ, PADDSW, PMAXSW em 66) ausentes — linha de base verdadeira ~46–47 + ~32 partial (recontagem da revisão cruzada; a decomposição anterior '48 + 28' não fecha — a diferença inclui o EMMS, sem forma 128-bit, e a convenção de contagem load/store); o '57' de formas MMX 128-bit da auditoria conta uma a mais (EMMS não tem forma 128-bit). Correção da revisão (follow-up, 2026-12-09): MOVNTPD (66 0F 2B) e MOVNTDQ (66 0F E7) já eram implementados (Store 128-bit) mas não contados — +2; MOVQ xmm agora completo (F3 0F 7E decodifica como MovqXmm; antes só 66 0F D6 funcionava e a forma F3 caía no braço MMX de MOVD). Total 125 = 62 + 18 + 43 + 2. Trabalho impl/0f-3dnow (2026-12-09): +1 (CLFLUSH). Total 126. Restam 18: MOVNTI, MASKMOVDQU, PAUSE + 15 não enumerados na lista de ausentes da auditoria (§2.6 enumera 48 formas, a aritmética da família implica 64)."),
    ("SSE3", 13, 2, 0, 0, "2/13 — FISTTP (correto por acidente: write_x87 sempre trunca) + LDDQU (impl/sse, 2026-12-09; também listado como ausente em SSE2). Faltam: HADDPS/HADDPD/HSUBPS/HSUBPD, ADDSUBPS/ADDSUBPD, MOVDDUP/MOVSHDUP/MOVSLDUP, MONITOR, MWAIT."),
    ("3DNow!", 27, 27, 0, 0, "27/27 — all 24 suffixes (0F 0F /r ib) + FEMMS + PREFETCH + PREFETCHW implemented (impl/0f-3dnow, 2026-12-09). In BOTH 3D games (~2,744x in Game.exe, ~2,874x in osr_dx8_vf.dll) in a real 3D math routine (pfmul/pfadd/pfsub/pfacc + femms). Not executed today because CPUID does not announce 3DNow! (extended CPUID returns 0) — the bit stays OFF (decision in impl-0f-3dnow-findings.md §CPUID); the instructions exist for a 4th game that uses them."),
]

D3DX_EXPORTS = [
    ("D3DXCreateTexture", "IMPLEMENTED: creates the texture through the device (HleContext::d3d_create_texture bridge); validates device/out/dimensions/format (D3DERR_INVALIDCALL)"),
    ("D3DXCreateTextureFromFile", "IMPLEMENTED: reads the file via the VFS, decodes BMP/DDS (d3dx_image.rs), creates the FULL mip chain (box-filter 2x2 per level) and uploads every level; missing/undecodable file is D3DXERR_INVALIDDATA"),
    ("D3DXCreateTextureFromFileInMemory", "IMPLEMENTED: same as FromFile but from a guest memory buffer (full mip chain, box-filter 2x2 per level)"),
    ("D3DXMatrixOrthoOffCenterLH", "IMPLEMENTED: ortho projection (row-major, v * M) — cross-checked against the inline ortho fallback in d3d8.rs"),
    ("D3DXMatrixPerspectiveFovLH", "IMPLEMENTED: perspective projection (1/tan(fovy/2), zf/(zf-zn))"),
    ("D3DXMatrixLookAtLH", "IMPLEMENTED: view matrix (zaxis = normalize(at-eye), xaxis = normalize(up x zaxis))"),
    ("D3DXMatrixMultiply", "IMPLEMENTED: matrix multiply (row-major, pOut = pM1 * pM2)"),
    ("D3DXMatrixIdentity", "IMPLEMENTED: identity matrix"),
    ("D3DXVec3Normalize", "IMPLEMENTED: normalises a 3-vector (zero vector -> (0,0,0))"),
    ("D3DXVec3TransformCoord", "IMPLEMENTED: transforms a 3-vector by a matrix, with w divide"),
    ("D3DXCreateBuffer", "IMPLEMENTED: creates an ID3DXBuffer COM object (GetBufferPointer/GetBufferSize) over a guest buffer; 0 bytes is D3DERR_INVALIDCALL"),
    ("D3DXLoadSurfaceFromFile", "IMPLEMENTED: decodes BMP/DDS, copies the source rect (or whole image) into the destination surface with format conversion, uploads via the parent texture; no stretching — a rect that does not fit is D3DXERR_INVALIDDATA"),
]

# ---------------------------------------------------------------------------
# JIT coverage
# ---------------------------------------------------------------------------
# The JIT (crates/emu-cpu-jit) translates x86 blocks to AArch64. supported()
# in crates/emu-cpu-jit/src/block.rs lists what it translates; everything
# else falls back to the interpreter. The dynamic shares below are measured
# from the 500M-instruction Madagascar boot histogram (interpreter,
# out/validate-render/jit-speed-findings.md §8.1) — they say how much of the
# real boot each family is, not how many opcodes exist.
#
# Coverage is dynamic: ~99.7% of the boot instructions run in the JIT.
# Correctness: EMU_JIT_VERIFY over 500M instructions reports 0 divergences
# (round 3, before x87; the x87 VERIFY 500M is pending the `lib.rs` wiring
# that routes the FPU state through `try_run_fpu` — see
# out/validate-render/jit-x87-findings.md §6). The x87 differential tests
# (22, `crates/emu-cpu-jit/tests/x87.rs`) run the JIT under QEMU and match
# the interpreter bit-for-bit. SSE now compiles too (57/65 `Sse` variants,
# `impl/jit-sse`; MMX stays in the interpreter) — 21 of the 57 are partial
# (an MMX form / a kind stays in the interpreter); it is 0.00% of the
# Madagascar boot histogram (1023/499768221 insns), so the total does not
# move; the value is on the 3D path, not the boot. Speed (Madagascar 500M, round 3 block
# chaining): QEMU 151 s (3.31M inst/s); real ARM (GitHub Actions
# ubuntu-24.04-arm, game-arm run 48055356958, 2026-12-08) 13.2 s
# (37.8M inst/s) — at that speed the 1.5B boot takes ~40 s, under the 60 s
# target, but that is the server CPU, not the phone (the phone ran the same
# boot at ~6.6M inst/s, 3.3B instructions). Static blockstats (Madagascar
# .text, step 16, 2026-12-08): mean 4.91 -> 6.79 insn/block with x87,
# p90 12 -> 16, unsupported/other 30.5% -> 26.9%.

JIT_DATA = {
    "coverage_dynamic_pct": 99.7,  # sum of the translated families below (99.73%)
    "verify_500m_divergences": 0,
    "qemu_500m_seconds": 151,
    "qemu_500m_inst_per_sec": 3_310_000,
    "real_arm_500m_seconds": 13.2,
    "real_arm_500m_inst_per_sec": 37_800_000,
    "real_arm_run": "game-arm 48055356958 (2026-12-08)",
    "phone_inst_per_sec": 6_600_000,
    # (family, dynamic share of the 500M boot %, translated?)
    "families": [
        ("mov (reg/imm/mem32)", 44.41, True),
        ("jcc (block terminator, native NZCV)", 12.13, True),
        ("cmp", 7.67, True),
        ("shl $1", 7.47, True),
        ("shr $1", 4.24, True),
        ("and", 4.10, True),
        ("add", 3.17, True),
        ("jmp (block terminator)", 3.14, True),
        ("push", 2.72, True),
        ("x87 (fld/fst/fadd/fmul/...) — fcomi/transcendentals stay in the interpreter", 2.55, True),
        ("or", 2.02, True),
        ("pop", 1.07, True),
        ("imul (2/3 operands)", 1.05, True),
        ("movzx", 0.67, True),
        ("call/ret (block terminators)", 1.11, True),
        ("test", 0.52, True),
        ("lea", 0.48, True),
        ("shr/sar/shl $imm", 0.64, True),
        ("sub/xor", 0.49, True),
        ("movsx", 0.08, True),
        ("SSE (Sse moves/FP/int/conversões — 57/65 variantes, 21 parciais; MMX fica no interpretador)", 0.00, True),
        ("setcc / sbb / div / string ops / shifts by %cl / 1-operand mul", 0.30, False),
    ],
}


def parse_vtables():
    """Return {display name: [method, ...]} in vtable order, IUnknown kept.

    Totals are counted from the code: the tables in objects.rs plus ALL
    entries of RESOURCE_BUFFER8_METHODS (the real D3D8 layout, 14 entries —
    the old "first 10, entries 10-12 are D3D9 aliases" was wrong, see
    out/d3d8-original-findings.md §1.1: 10-12 are the real
    GetType/Lock/Unlock and 13 is GetDesc).
    """
    src = OBJECTS_RS.read_text(encoding="utf-8")
    methods = {}
    for const, display in TABLES:
        m = re.search(
            r"pub const " + const + r": &\[&str\] = &\[(.*?)\];", src, re.S
        )
        if m is None:
            raise SystemExit(f"vtable table {const} not found in {OBJECTS_RS}")
        methods[display] = re.findall(r'"([^"]+)"', m.group(1))
    d3d8 = D3D8_RS.read_text(encoding="utf-8")
    m = re.search(
        r"const RESOURCE_BUFFER8_METHODS: &\[&str\] = &\[(.*?)\];", d3d8, re.S
    )
    if m is None:
        raise SystemExit(f"RESOURCE_BUFFER8_METHODS not found in {D3D8_RS}")
    buffer_methods = re.findall(r'"([^"]+)"', m.group(1))
    for display in BUFFER_INTERFACES:
        methods[display] = list(buffer_methods)
    return methods


def compute_stats_for(methods, data, short, label, strip_iunknown=True):
    """Count implemented/partial/stub per group; validate the classification.

    methods: {display name: [names]} (the 3 IUnknown slots included for COM
    tables, stripped when strip_iunknown is True). data: {display name:
    {name: {"status": ..., "note": ...}}}. short: {display name: short label
    for the treemap} (defaults to the display name). label: section name for
    error messages. Returns a list of dicts sorted by total descending,
    plus the totals.
    """
    if not data:
        raise SystemExit(f"{label}: classification table is empty")
    stats = []
    for display, names in methods.items():
        if strip_iunknown:
            if tuple(names[:3]) != IUnknown:
                raise SystemExit(f"{label} {display}: first 3 vtable slots are not IUnknown: {names[:3]}")
            own = names[3:]
        else:
            own = list(names)
        classified = data.get(display)
        if classified is None:
            raise SystemExit(f"{label} {display}: no classification in the data table")
        missing = [m for m in own if m not in classified]
        extra = [m for m in classified if m not in own]
        if missing:
            raise SystemExit(f"{label} {display}: methods without classification: {missing}")
        if extra:
            raise SystemExit(f"{label} {display}: classified methods not in the source: {extra}")
        counts = {"done": 0, "partial": 0, "stub": 0}
        for m in own:
            counts[classified[m]["status"]] += 1
        total = len(own)
        stats.append({
            "name": display,
            "short": (short or {}).get(display, display),
            "methods": own,
            "total": total,
            "implemented": counts["done"],
            "partial": counts["partial"],
            "stub": counts["stub"],
            "percent": round(100 * counts["done"] / total) if total else 0,
        })
    stats.sort(key=lambda s: (-s["total"], s["name"]))
    totals = {
        "total": sum(s["total"] for s in stats),
        "implemented": sum(s["implemented"] for s in stats),
        "partial": sum(s["partial"] for s in stats),
        "stub": sum(s["stub"] for s in stats),
    }
    totals["percent"] = round(100 * totals["implemented"] / totals["total"]) if totals["total"] else 0
    return stats, totals


def compute_stats():
    """D3D8 section: count implemented/partial/stub per interface."""
    if not DATA:
        raise SystemExit("DATA table is empty — the classification was not embedded")
    return compute_stats_for(parse_vtables(), DATA, SHORT, "D3D8")


def compute_win32_stats():
    """Win32 HLE section: count implemented/partial/stub per DLL.

    dinput8/dsound belong to the DirectInput/DirectSound sections, and
    d3d8/d3d8d to the D3D8 section, so they are excluded here.
    """
    by_dll, dups = parse_hle()
    methods = {
        dll: sorted(names)
        for dll, names in by_dll.items()
        if dll not in ("dinput8", "dsound", "d3d8", "d3d8d")
    }
    return compute_stats_for(methods, WIN32_DATA, None, "Win32 HLE", strip_iunknown=False), dups


def _entry_point_stats(display, names, data):
    """Stats for a DLL entry-point group (no IUnknown to strip)."""
    counts = {"done": 0, "partial": 0, "stub": 0}
    for m in names:
        counts[data[m]["status"]] += 1
    total = len(names)
    return {
        "name": display,
        "short": display,
        "methods": list(names),
        "total": total,
        "implemented": counts["done"],
        "partial": counts["partial"],
        "stub": counts["stub"],
        "percent": round(100 * counts["done"] / total) if total else 0,
    }


def _merge_stats(stats_list):
    """Merge several stats lists into one sorted list + totals."""
    merged = sorted(stats_list, key=lambda s: (-s["total"], s["name"]))
    totals = {
        "total": sum(s["total"] for s in merged),
        "implemented": sum(s["implemented"] for s in merged),
        "partial": sum(s["partial"] for s in merged),
        "stub": sum(s["stub"] for s in merged),
    }
    totals["percent"] = round(100 * totals["implemented"] / totals["total"]) if totals["total"] else 0
    return merged, totals


def compute_dinput_stats():
    """DirectInput section: COM tables + the dinput8.dll entry point."""
    stats, _ = compute_stats_for(parse_com_tables(DI_TABLES), DI_DATA, None, "DirectInput")
    by_dll, _ = parse_hle()
    entry_names = sorted(by_dll.get("dinput8", []))
    missing = [m for m in entry_names if m not in DI_DATA["dinput8.dll"]]
    extra = [m for m in DI_DATA["dinput8.dll"] if m not in entry_names]
    if missing:
        raise SystemExit(f"DirectInput dinput8.dll: entry points without classification: {missing}")
    if extra:
        raise SystemExit(f"DirectInput dinput8.dll: classified entry points not in the HLE: {extra}")
    entry = _entry_point_stats("dinput8.dll", entry_names, DI_DATA["dinput8.dll"])
    return _merge_stats(stats + [entry])


def compute_dsound_stats():
    """DirectSound section: COM tables + the dsound.dll entry points."""
    stats, _ = compute_stats_for(parse_com_tables(DS_TABLES), DS_DATA, None, "DirectSound")
    by_dll, _ = parse_hle()
    entry_names = sorted(by_dll.get("dsound", []))
    missing = [m for m in entry_names if m not in DS_DATA["dsound.dll"]]
    extra = [m for m in DS_DATA["dsound.dll"] if m not in entry_names]
    if missing:
        raise SystemExit(f"DirectSound dsound.dll: entry points without classification: {missing}")
    if extra:
        raise SystemExit(f"DirectSound dsound.dll: classified entry points not in the HLE: {extra}")
    entry = _entry_point_stats("dsound.dll", entry_names, DS_DATA["dsound.dll"])
    return _merge_stats(stats + [entry])


def compute_d3d8_entry_points():
    """d3d8.dll / d3d8d.dll exports (Direct3DCreate8, DebugSetMute).

    These are DLL entry points, not COM methods, so they are not in the
    D3D8 treemap totals — they are listed separately in the MD/JSON.
    """
    by_dll, _ = parse_hle()
    out = {}
    for dll in ("d3d8", "d3d8d"):
        for name in sorted(by_dll.get(dll, [])):
            out[f"{dll}.dll!{name}"] = D3D8_ENTRY_POINTS[name]
    return out


# d3d8.dll / d3d8d.dll entry points (from the HLE registrations in
# crates/emu-core/src/lib.rs). Direct3DCreate8 builds the IDirect3D8 object;
# DebugSetMute is a no-op by design — the emulator has no D3D8 debug output
# to silence, so returning S_OK without effect IS the correct behaviour.
D3D8_ENTRY_POINTS = {
    "Direct3DCreate8": _w("done", "Creates the IDirect3D8 COM object (real)"),
    "DebugSetMute": _w("done", "No-op by design — the emulator produces no D3D8 debug output, so there is nothing to mute; returns S_OK"),
}


def color_for(pct):
    """Tile colour for a % implemented: red -> yellow -> green."""
    if pct <= 50:
        a, b, t = RED, YELLOW, pct / 50
    else:
        a, b, t = YELLOW, GREEN, (pct - 50) / 50
    rgb = tuple(round(a[i] + (b[i] - a[i]) * t) for i in range(3))
    return "#%02x%02x%02x" % rgb, rgb


def text_color_for(rgb):
    """Dark text on light fills (yellow), white text otherwise."""
    lum = (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]) / 255
    return "#0d1117" if lum > 0.6 else WHITE


def _worst(row, side):
    s = sum(row)
    if s <= 0:
        return float("inf")
    return max((side * side * max(row)) / (s * s), (s * s) / (side * side * min(row)))


def squarify(values, x, y, w, h):
    """Squarified treemap. values: positive numbers.
    Returns [(x, y, w, h)] in input order, areas proportional to values."""
    total = sum(values)
    scale = (w * h) / total if total else 0
    indexed = [(i, v * scale) for i, v in enumerate(values)]
    rects = [None] * len(values)
    _squarify(indexed, x, y, w, h, rects)
    return rects


def _squarify(indexed, x, y, w, h, rects):
    if not indexed:
        return
    if len(indexed) == 1:
        rects[indexed[0][0]] = (x, y, w, h)
        return
    if w >= h:
        # Vertical strip on the left; row grows while the aspect ratio improves.
        side, row, i = h, [indexed[0][1]], 1
        while i < len(indexed) and _worst(row + [indexed[i][1]], side) <= _worst(row, side):
            row.append(indexed[i][1])
            i += 1
        col_w = sum(row) / h
        yy = y
        for idx, area in indexed[: len(row)]:
            hh = area / col_w
            rects[idx] = (x, yy, col_w, hh)
            yy += hh
        _squarify(indexed[len(row):], x + col_w, y, w - col_w, h, rects)
    else:
        # Horizontal strip on top.
        side, row, i = w, [indexed[0][1]], 1
        while i < len(indexed) and _worst(row + [indexed[i][1]], side) <= _worst(row, side):
            row.append(indexed[i][1])
            i += 1
        row_h = sum(row) / w
        xx = x
        for idx, area in indexed[: len(row)]:
            ww = area / row_h
            rects[idx] = (xx, y, ww, row_h)
            xx += ww
        _squarify(indexed[len(row):], x, y + row_h, w, h - row_h, rects)


def _text_width(s, size):
    """Rough width of s in a sans-serif font (average glyph ~0.6 * size)."""
    return len(s) * 0.60 * size


def _label_lines(short, s, w, h):
    """Pick the longest label that fits inside a w x h tile.

    Candidates, longest first: the one-line "Short: impl/total (pct%)",
    then the name on one line and the counts on the next (falling back to
    the tiny name for narrow tiles), then just the counts, then just
    "impl/total". The "N partial · M stub" line is appended when it fits.
    A tile too small for even "impl/total" gets no text — its <title>
    tooltip and docs/progress.md still carry the numbers.
    """
    pct = s["percent"]
    tiny = SHORT_TINY.get(short, short)
    full = f"{short}: {s['implemented']}/{s['total']} ({pct}%)"
    counts = f"{s['implemented']}/{s['total']} ({pct}%)"
    sub = f"{s['partial']} partial · {s['stub']} stub"
    candidates = [
        [full],
        [short, counts],
        [tiny, counts],
        [counts],
        [f"{s['implemented']}/{s['total']}"],
    ]
    avail_w = w - 10
    for lines in candidates:
        height_needed = 16 + 15 * (len(lines) - 1) + 8
        if height_needed > h:
            continue
        if all(_text_width(t, 12) <= avail_w for t in lines):
            out = [(t, 12) for t in lines]
            if _text_width(sub, 11) <= avail_w and height_needed + 15 <= h:
                out.append((sub, 11))
            return out
    return []


def render_svg(panels):
    """Render the treemap SVG with one panel per section.

    panels: [(title, stats, totals, map_height)]. The D3D8 panel keeps the
    original layout; the Win32, DirectInput/DirectSound, Missing-APIs and
    CPU-instructions panels are stacked below it. DirectShow and the JIT do not fit a treemap
    (a stub / a different metric) and are documented in progress.md; the
    D3DX8 full surface appears as a tile in the Missing-APIs panel.
    """
    width = 1000
    title_h, legend_h = 30, 68
    height = sum(title_h + mh for _, _, _, mh in panels) + legend_h
    aria = "; ".join(
        f"{title}: {totals['implemented']}/{totals['total']} ({totals['percent']}%)"
        for title, _, totals, _ in panels
    )
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" '
        f'width="{width}" height="{height}" role="img" '
        f'aria-label="Progress map: {aria}">',
        f'<rect x="0" y="0" width="{width}" height="{height}" fill="{BG}"/>',
        "<defs>",
        '<linearGradient id="scale" x1="0" y1="0" x2="1" y2="0">',
        '<stop offset="0%" stop-color="#d73a49"/>',
        '<stop offset="50%" stop-color="#e3b341"/>',
        '<stop offset="100%" stop-color="#2ea043"/>',
        "</linearGradient>",
        "</defs>",
    ]
    y = 0
    for title, stats, totals, map_h in panels:
        parts.append(
            f'<text x="4" y="{y + 21}" font-family="sans-serif" font-size="16" fill="{WHITE}">'
            f'{escape(title)}: {totals["percent"]}% ({totals["implemented"]}/{totals["total"]})</text>'
        )
        rects = squarify([s["total"] for s in stats], 0, y + title_h, width, map_h)
        for s, (x, ry, w, h) in zip(stats, rects):
            fill, rgb = color_for(s["percent"])
            fg = text_color_for(rgb)
            t = (
                f"{s['name']}: {s['implemented']}/{s['total']} ({s['percent']}%) — "
                f"{s['partial']} partial, {s['stub']} stub"
            )
            parts.append(f'<g><title>{escape(t)}</title>')
            parts.append(
                f'<rect x="{x:.2f}" y="{ry:.2f}" width="{w:.2f}" height="{h:.2f}" '
                f'fill="{fill}" stroke="{BG}" stroke-width="2"/>'
            )
            lines = _label_lines(s["short"], s, w - 4, h - 4)
            ty = ry + 16
            for text, size in lines:
                parts.append(
                    f'<text x="{x + 5:.2f}" y="{ty:.2f}" font-family="sans-serif" '
                    f'font-size="{size}" fill="{fg}">{escape(text)}</text>'
                )
                ty += size + 4
            parts.append("</g>")
        y += title_h + map_h
    # Legend: colour scale + what size and colour mean.
    ly = y + 14
    parts.append(
        f'<rect x="4" y="{ly}" width="180" height="14" fill="url(#scale)"/>'
    )
    parts.append(
        f'<text x="4" y="{ly + 26}" font-family="sans-serif" font-size="11" fill="{WHITE}">0%</text>'
    )
    parts.append(
        f'<text x="89" y="{ly + 26}" font-family="sans-serif" font-size="11" fill="{WHITE}" text-anchor="middle">50%</text>'
    )
    parts.append(
        f'<text x="184" y="{ly + 26}" font-family="sans-serif" font-size="11" fill="{WHITE}" text-anchor="end">100% implemented</text>'
    )
    parts.append(
        f'<text x="200" y="{ly + 11}" font-family="sans-serif" font-size="11" fill="{WHITE}">'
        f'Rectangle size = methods in the interface (or functions in the DLL) · '
        f'Colour = % implemented · Partial methods are not counted in the %</text>'
    )
    parts.append("</svg>")
    return "\n".join(parts) + "\n"


def _section_json(stats, totals):
    return {
        "interfaces": [
            {
                "name": s["name"],
                "total": s["total"],
                "implemented": s["implemented"],
                "partial": s["partial"],
                "stub": s["stub"],
                "percent": s["percent"],
            }
            for s in stats
        ],
        "total": totals,
    }


def render_json(sections):
    d3d8 = sections["d3d8"]
    # Stale-proof counts: the DirectShow/D3DX8 "implemented" numbers, the
    # Win32 note and the "missing" totals are computed from the data tables,
    # never hardcoded (hardcoded 9/7/267 went stale when new functions landed).
    dshow_impl = len(DSHOW_INTERFACES)
    d3dx8_impl = sum(
        1 for _name, note in D3DX_EXPORTS if note.startswith("IMPLEMENTED")
    )
    by_dll, _ = parse_hle()
    win32_unique = len(
        set().union(*[by_dll[d] for d in WIN32_DATA if d in by_dll])
    )
    win32_ndlls = len(WIN32_DATA)
    missing_total = sum(total for _name, total, _impl, _note in MISSING)
    missing_impl = sum(impl for _name, _total, impl, _note in MISSING)
    doc = {
        "generated_by": "tools/progress.py",
        "generated_from": [
            "crates/emu-d3d8/src/objects.rs",
            "crates/emu-core/src/d3d8.rs (RESOURCE_BUFFER8_METHODS, all entries)",
            "crates/emu-core/src/lib.rs, crates/emu-win32-core/src/lib.rs, crates/emu-win32-ui/src/lib.rs (HLE modules + DirectInput/DirectSound vtable tables)",
            "out/validate-render/jit-speed-findings.md (JIT dynamic histogram, 500M boot)",
        ],
        "color_scale": {
            "0%": "#d73a49",
            "50%": "#e3b341",
            "100%": "#2ea043",
            "meaning": "tile colour = % of methods implemented (done/total); "
            "partial methods are not counted in the %",
        },
        # Kept for backward compatibility: the top-level "interfaces"/"total"
        # are the D3D8 section.
        "interfaces": _section_json(d3d8["stats"], d3d8["totals"])["interfaces"],
        "total": d3d8["totals"],
        "win32": _section_json(sections["win32"]["stats"], sections["win32"]["totals"]),
        "directinput": _section_json(
            sections["directinput"]["stats"], sections["directinput"]["totals"]
        ),
        "directsound": _section_json(
            sections["directsound"]["stats"], sections["directsound"]["totals"]
        ),
        "d3d8_entry_points": {
            name: {"status": e["status"], "note": e["note"]}
            for name, e in sections["d3d8_entry_points"].items()
        },
        "directshow": {
            "implemented": dshow_impl,
            "interfaces": [
                {"name": name, "note": note} for name, note in DSHOW_INTERFACES
            ],
            "note": "Minimal stub (10/10 interfaces) in "
            "crates/emu-core/src/directshow.rs: the graph pretends the "
            "cutscene file loaded and finished instantly (RenderFile -> S_OK, "
            "Run -> S_OK, WaitForCompletion -> S_OK + EC_COMPLETE), so the "
            "Antz PlayCutscene passes without dereferencing the null "
            "IMediaControl. IMediaPosition is implemented (state round-trip). "
            "Full surface: 140 interfaces / 908 own methods (see full_surface.directshow).",
        },
        "d3dx8": {
            "implemented": d3dx8_impl,
            "exports": [
                {"name": name, "note": note} for name, note in D3DX_EXPORTS
            ],
            "note": "Module `d3dx8.dll` registered in `Machine::new` "
            f"(`d3dx8_module()` in crates/emu-core/src/d3d8.rs, {d3dx8_impl}/{len(D3DX_EXPORTS)} audited "
            "exports implemented). The 5 texture/buffer/surface exports "
            "need the device COM dispatch, unavailable from an HLE handler. "
            "Full surface ~311 (see full_surface.d3dx8).",
        },
        "missing": {
            "total": missing_total,
            "implemented": missing_impl,
            "interfaces": [
                {
                    "name": name,
                    "total": total,
                    "implemented": impl,
                    "partial": 0,
                    "stub": 0,
                    "percent": (impl * 100 // total) if total else 0,
                    "note": note,
                }
                for name, total, impl, note in MISSING
            ],
            "note": "Whole DLLs/components with no HLE module at all. Total = full official surface (Wine .spec named exports / DirectX 8 SDK headers), except mfc42 (total = functions imported by the 3 games) — see MISSING in tools/progress.py.",
        },
        "cpu_instructions": {
            "total": {
                "total": sum(total for _n, total, _i, _p, _s, _note in CPU_INSTRUCTIONS),
                "implemented": sum(impl for _n, _t, impl, _p, _s, _note in CPU_INSTRUCTIONS),
                "partial": sum(p for _n, _t, _i, p, _s, _note in CPU_INSTRUCTIONS),
                "stub": sum(s for _n, _t, _i, _p, s, _note in CPU_INSTRUCTIONS),
                "percent": sum(impl for _n, _t, impl, _p, _s, _note in CPU_INSTRUCTIONS)
                * 100
                // sum(total for _n, total, _i, _p, _s, _note in CPU_INSTRUCTIONS),
            },
            "families": [
                {
                    "name": name,
                    "total": total,
                    "implemented": impl,
                    "partial": partial,
                    "stub": stub,
                    "percent": (impl * 100 // total) if total else 0,
                    "note": note,
                }
                for name, total, impl, partial, stub, note in CPU_INSTRUCTIONS
            ],
            "method": "Total = complete researched x86 ISA map (Intel SDM / Linux kernel x86-opcode-map.txt / Wikipedia SIMD list / AMD 3DNow! manual). Implemented = what the INTERPRETER decodes AND executes correctly (prefixes included). Partial = decodes but with wrong semantics (silent mis-decodes, e.g. ADDSS as ADDPS). Stub = decodes to a no-op (x87 m80/BCD). Percent = implemented/total (partials do not count, same as the rest of the map). Families OVERLAP by design: '0F (2-byte)' counts all 256 op2 (including the MMX/SSE/SSE2/SSE3/3DNow! op2); the total 902 is a sum of families, NOT a partition of the ISA. JIT coverage is lower by design (57/65 Sse variants compiled, 21 partial, MMX stays in the interpreter) and lives only in the findings.",
            "generated_from": [
                "out/validate-render/opcode-coverage-audit-findings.md (opcode-coverage audit 2026-12-09, agent 3fe2487e, HEAD 24035d0)",
                "crates/emu-cpu/src/decode.rs (decode/decode_sse/decode_x87, mechanical extraction)",
                "crates/emu-cpu/src/interp.rs, sse.rs, x87.rs; crates/emu-cpu-jit/src/block.rs (JIT coverage, findings only)",
            ],
        },
        "full_surface": {
            "win32": dict(FULL_SURFACE_WIN32),
            "directinput": dict(FULL_SURFACE_DIRECTINPUT),
            "directsound": dict(FULL_SURFACE_DIRECTSOUND),
            "directshow": dict(FULL_SURFACE_DIRECTSHOW),
            "d3dx8": dict(FULL_SURFACE_D3DX8),
            "note": "Full official API surface vs the audited scope. Audited percentages are over the audited subset only — they are NOT 'percent of Windows'. Wine .spec counts are named exports; see tools/progress.py for the counting conventions.",
        },
        "jit": {
            "coverage_dynamic_pct": JIT_DATA["coverage_dynamic_pct"],
            "verify_500m_divergences": JIT_DATA["verify_500m_divergences"],
            "qemu_500m_seconds": JIT_DATA["qemu_500m_seconds"],
            "qemu_500m_inst_per_sec": JIT_DATA["qemu_500m_inst_per_sec"],
            "real_arm_500m_seconds": JIT_DATA["real_arm_500m_seconds"],
            "real_arm_500m_inst_per_sec": JIT_DATA["real_arm_500m_inst_per_sec"],
            "real_arm_run": JIT_DATA["real_arm_run"],
            "phone_inst_per_sec": JIT_DATA["phone_inst_per_sec"],
            "families": [
                {
                    "family": fam,
                    "dynamic_share_pct": share,
                    "translated": translated,
                }
                for fam, share, translated in JIT_DATA["families"]
            ],
        },
        "notes": [
            "Totals count non-IUnknown methods (QueryInterface/AddRef/Release excluded).",
            f"Win32 HLE: {win32_unique} unique functions across {win32_ndlls} DLLs. "
            "dinput8/dsound are in the DirectInput/DirectSound sections; d3d8/d3d8d in the D3D8 entry points.",
            "DirectInput/DirectSound totals include the DLL entry points "
            "(DirectInput8Create, DirectSoundCreate8, ord#11).",
            f"The 'missing' section counts whole DLLs/components with no HLE module; its total ({missing_total}) is the full official surface. The audited percentages elsewhere are over the audited subset only.",
            "The 'cpu_instructions' families OVERLAP by design ('0F (2-byte)' counts all 256 op2, including the MMX/SSE/SSE2/SSE3/3DNow! op2); its total (902) is a sum of families, not a partition of the ISA. Partial there means decodes with WRONG semantics (silent mis-decode), not 'does part of the work'.",
        ],
    }
    return json.dumps(doc, indent=2) + "\n"


def _md_summary(lines, stats, totals, group_label, unit):
    lines.append(f"| {group_label} | {unit} | ✅ Implemented | 🟡 Partial | ❌ Stub | % implemented |")
    lines.append("|---|---:|---:|---:|---:|---:|")
    for s in stats:
        lines.append(
            f"| `{s['name']}` | {s['total']} | {s['implemented']} | "
            f"{s['partial']} | {s['stub']} | {s['percent']}% |"
        )
    lines.append(
        f"| **Total** | **{totals['total']}** | **{totals['implemented']}** | "
        f"**{totals['partial']}** | **{totals['stub']}** | **{totals['percent']}%** |"
    )
    lines.append("")


def _md_methods(lines, stats, data, unit):
    for s in stats:
        unit_word = unit if s["total"] == 1 else unit + "s"
        stub_word = "stub" if s["stub"] == 1 else "stubs"
        lines.append(
            f"### `{s['name']}` ({s['total']} {unit_word} — {s['implemented']} "
            f"implemented, {s['partial']} partial, {s['stub']} {stub_word})"
        )
        lines.append("")
        lines.append(f"| {unit.capitalize()} | Status | Note |")
        lines.append("|---|---|---|")
        for m in s["methods"]:
            entry = data[s["name"]][m]
            lines.append(
                f"| `{m}` | {STATUS_LABEL[entry['status']]} | {entry['note']} |"
            )
        lines.append("")


def _win32_total(win32_section, dll):
    """Audited total for one Win32 DLL (0 if the DLL is not in the section)."""
    for s in win32_section["stats"]:
        if s["name"] == dll:
            return s["total"]
    return 0


def render_md(sections):
    d3d8 = sections["d3d8"]
    win32 = sections["win32"]
    di = sections["directinput"]
    ds = sections["directsound"]
    lines = [
        "# Progress map",
        "",
        "![progress map](progress.svg)",
        "",
        "Generated by [`tools/progress.py`](../tools/progress.py) from the COM "
        "vtable tables in [`crates/emu-d3d8/src/objects.rs`](../crates/emu-d3d8/src/objects.rs) "
        "(plus `RESOURCE_BUFFER8_METHODS` in `crates/emu-core/src/d3d8.rs` for "
        "the vertex/index buffers), the HLE module registrations and the "
        "DirectInput/DirectSound vtable tables in `crates/emu-core/src/lib.rs`, "
        "`crates/emu-win32-core/src/lib.rs` and `crates/emu-win32-ui/src/lib.rs`, "
        "and the JIT dynamic histogram in "
        "`out/validate-render/jit-speed-findings.md`. Run `python3 tools/progress.py` "
        "from the repo root to regenerate this file, `progress.svg` and `progress.json`.",
        "",
        "> How to read the map: each rectangle is one D3D8 interface, one "
        "Win32 DLL, one DirectInput/DirectSound interface, one whole "
        "DLL/component with no HLE module, or one x86 instruction family. Rectangle size "
        "= number of methods (or functions) in it; colour = % implemented — "
        "red (0%) → yellow (50%) → green (100%). Partial methods are not "
        "counted in the %. ✅ Implemented means the method does its real work; "
        "🟡 Partial means it does part of it (or an approximation); ❌ Stub "
        "means it returns `S_OK` without effect. Having a handler is NOT the "
        "same as doing the real work — a handler that returns a fixed value "
        "is partial, and one that returns success without effect is a stub.",
        "",
        f"> ⚠️ Two scopes: **audited** vs **full surface**. The percentages "
        f"above are over the *audited* set — the functions/interfaces the 3 "
        f"test games touch or the audits covered. They are NOT 'percent of "
        f"Windows'. The *full surface* of each DLL/component (counted from "
        f"the Wine `.spec` export lists and the DirectX 8 SDK headers) is "
        f"far larger: kernel32 {FULL_SURFACE_WIN32['kernel32']}, user32 "
        f"{FULL_SURFACE_WIN32['user32']}, gdi32 {FULL_SURFACE_WIN32['gdi32']}, "
        f"msvcrt {FULL_SURFACE_WIN32['msvcrt']}, ole32 {FULL_SURFACE_WIN32['ole32']}, "
        f"winmm {FULL_SURFACE_WIN32['winmm']}, opengl32 {FULL_SURFACE_WIN32['opengl32']}, "
        f"shell32 {FULL_SURFACE_WIN32['shell32']}, advapi32 {FULL_SURFACE_WIN32['advapi32']} — "
        f"against {_win32_total(win32, 'kernel32')}/{_win32_total(win32, 'user32')}/"
        f"{_win32_total(win32, 'gdi32')}/{_win32_total(win32, 'msvcrt')}/"
        f"{_win32_total(win32, 'ole32')}/{_win32_total(win32, 'winmm')}/"
        f"{_win32_total(win32, 'opengl32')}/{_win32_total(win32, 'shell32')}/"
        f"{_win32_total(win32, 'advapi32')} audited. The fourth SVG panel, "
        f"**Missing APIs**, lists whole DLLs/components with no HLE module "
        f"at all (DirectDraw, DirectPlay, DirectMusic, OLEAUT32, COMCTL32, "
        f"WSOCK32, ...) with their full-surface totals — "
        f"{sum(total for _n, total, _i, _note in MISSING)} functions, "
        f"{sum(impl for _n, _t, impl, _note in MISSING)} implemented. The "
        f"fifth SVG panel, **CPU instructions**, tracks the x86 opcode map "
        f"(interpreter decoder): "
        f"{sum(total for _n, total, _i, _p, _s, _note in CPU_INSTRUCTIONS)} "
        f"encodings across 9 families, "
        f"{sum(impl for _n, _t, impl, _p, _s, _note in CPU_INSTRUCTIONS)} "
        f"implemented — see the `cpu_instructions` key in `progress.json` "
        f"and `out/validate-render/opcode-coverage-audit-findings.md`.",
        "",
        "## D3D8",
        "",
    ]
    _md_summary(lines, d3d8["stats"], d3d8["totals"], "Interface", "methods")
    _md_methods(lines, d3d8["stats"], DATA, "method")
    lines.append("### d3d8.dll / d3d8d.dll entry points")
    lines.append("")
    lines.append("| Export | Status | Note |")
    lines.append("|---|---|---|")
    for name, e in sections["d3d8_entry_points"].items():
        lines.append(f"| `{name}` | {STATUS_LABEL[e['status']]} | {e['note']} |")
    lines.append("")
    lines.append("## Win32 HLE")
    lines.append("")
    lines.append(
        "Every registered Win32 entry point, classified by reading its "
        "handler — not just by whether a handler exists. `kernel32` has 3 "
        "functions registered twice (`GetCurrentDirectoryA`, `CreateMutexA`, "
        "`CreateSemaphoreA`, in both `module()` and `kernel32_extra_module()`); "
        "they are counted once. `dinput8`/`dsound` are in the DirectInput / "
        "DirectSound sections below; `d3d8`/`d3d8d` are in the D3D8 entry "
        "points above. **Full surface (Wine `.spec` named exports) vs "
        "audited:** "
        + ", ".join(
            f"`{dll}` {FULL_SURFACE_WIN32[dll]} vs {_win32_total(win32, dll)}"
            for dll in FULL_SURFACE_WIN32
            if dll != "dinput"
        )
        + " — the percentages above are over the audited subset only."
    )
    lines.append("")
    _md_summary(lines, win32["stats"], win32["totals"], "DLL", "functions")
    _md_methods(lines, win32["stats"], WIN32_DATA, "function")
    lines.append("## DirectInput")
    lines.append("")
    lines.append(
        "The input path of both games (Madagascar and Antz) goes through "
        "`GetDeviceState`. Host input delivery EXISTS now (M14): the "
        "device state is the live `emu-input` state (keyboard/mouse/gamepad, "
        "size-keyed), and the Android analog sticks reach the game through "
        "the 272-byte `DIJOYSTATE2` read. **Full surface: "
        f"{FULL_SURFACE_DIRECTINPUT['total']}** (dinput.h unique logical "
        "methods 130 + dinputd.h JoyConfig/EffectDriver 43 + flat entry "
        "points 12) — the audited scope tracks 38 (IDirectInput8 + "
        "IDirectInputDevice8 + entry points)."
    )
    lines.append("")
    _md_summary(lines, di["stats"], di["totals"], "Interface", "methods")
    _md_methods(lines, di["stats"], DI_DATA, "method")
    lines.append("## DirectSound")
    lines.append("")
    lines.append(
        "Audio is MUTE by design: the buffers answer the engine, but nothing "
        "is ever played. `crates/emu-audio/src/lib.rs` is a 5-line skeleton "
        "(re-exports `emu_api`). **Full surface: "
        f"{FULL_SURFACE_DIRECTSOUND['total']}** (dsound.h 147 COM methods + "
        "14 flat exports) — the audited scope tracks 68. Known undercount: "
        "the real `IDirectSoundBuffer8` vtable has 3 more methods "
        "(`SetFX`, `AcquireResources`, `GetObjectInPath`) than the map's "
        "table, so the true audited subset is 71 — fixing that needs a "
        "`lib.rs` table change, not a map edit."
    )
    lines.append("")
    _md_summary(lines, ds["stats"], ds["totals"], "Interface", "methods")
    _md_methods(lines, ds["stats"], DS_DATA, "method")
    lines.append("## DirectShow")
    lines.append("")
    lines.append(
        "**Minimal stub — 10/10 interfaces implemented** "
        "(`crates/emu-core/src/directshow.rs`). The graph pretends the "
        "cutscene file loaded and finished instantly: `RenderFile` → S_OK, "
        "`Run` → S_OK, `WaitForCompletion` → S_OK with `EC_COMPLETE`. The "
        "Antz cutscene then passes without dereferencing the null "
        "`IMediaControl` (the old `CoCreateInstance` returned "
        "`E_NOINTERFACE`, the game showed \"PlayCutscene Error\" and faulted "
        "at `0x4acb02`). All 10 listed interfaces are implemented. "
        "**Full surface: "
        f"{FULL_SURFACE_DIRECTSHOW['interfaces']} interfaces / "
        f"{FULL_SURFACE_DIRECTSHOW['own_methods']} own methods** (strmif.h "
        "647 + control.h 145 + amstream.h 52 + amvideo.h 64, MIDL style — "
        "inheritance not double-counted) — the audited scope tracks the 10 "
        "interfaces the Antz cutscene path touches:"
    )
    lines.append("")
    lines.append("| Interface | What the cutscene needs it for |")
    lines.append("|---|---|")
    for name, note in DSHOW_INTERFACES:
        lines.append(f"| `{name}` | {note} |")
    lines.append("")
    lines.append("## D3DX8")
    lines.append("")
    d3dx8_impl = sum(
        1 for _name, note in D3DX_EXPORTS if note.startswith("IMPLEMENTED")
    )
    lines.append(
        f"**{d3dx8_impl}/{len(D3DX_EXPORTS)} audited exports implemented.** "
        "The `d3dx8.dll` module is registered in "
        "`Machine::new` (`d3dx8_module()` in "
        "`crates/emu-core/src/d3d8.rs`). The "
        "ortho matrix is still computed inline in `d3d8.rs` for the draw "
        "fallback. The 5 texture/buffer/surface exports need the device "
        "COM dispatch, unavailable from an HLE handler. **Full surface: "
        f"{FULL_SURFACE_D3DX8['total']}** (153 flat WINAPI exports + 158 "
        "COM methods) — the audited 12 are a small subset; ~299 are not "
        "tracked yet. These are the exports a game would normally call:"
    )
    lines.append("")
    lines.append("| Export | What it does |")
    lines.append("|---|---|")
    for name, note in D3DX_EXPORTS:
        lines.append(f"| `{name}` | {note} |")
    lines.append("")
    lines.append("## Missing APIs (no HLE module at all)")
    lines.append("")
    missing_total = sum(total for _n, total, _i, _note in MISSING)
    missing_impl = sum(impl for _n, _t, impl, _note in MISSING)
    lines.append(
        "Whole DLLs/components with **no HLE module at all**. Total = full "
        "official surface (Wine `.spec` named exports / DirectX 8 SDK "
        "headers), except `mfc42` (total = functions imported by the 3 "
        "games — the full MFC surface is thousands of mangled C++ exports "
        "and Wine does not implement it). These are invisible to the audited "
        "percentages above: a DLL with no HLE module does not appear in the "
        "Win32/DirectX sections, so '99% Win32' never meant '99% of "
        "Windows'. The loader creates a thunk for any import and only fails "
        "when the game actually CALLS the missing function — so these are "
        "landmines, not dead code. 'Imported by the games' counts are the "
        "union over Madagascar (Game.exe + binkw32.dll), Antz "
        "(antzextremeracing.exe + launch.exe + MSVBVM60.DLL) and Batman "
        "(Batman.exe + all DLLs in Data/), from `objdump -p`."
    )
    lines.append("")
    lines.append("| DLL / component | Surface | Implemented | % | What it is / who imports it |")
    lines.append("|---|---:|---:|---:|---|")
    for name, total, impl, note in sorted(MISSING, key=lambda m: -m[1]):
        pct = (impl * 100 // total) if total else 0
        lines.append(f"| `{name}` | {total} | {impl} | {pct}% | {note} |")
    lines.append(
        f"| **Total** | **{missing_total}** | **{missing_impl}** | "
        f"**{missing_impl * 100 // missing_total}%** | |"
    )
    lines.append("")
    lines.append("## CPU instructions (x86 opcode coverage — interpreter)")
    lines.append("")
    cpu_total = sum(total for _n, total, _i, _p, _s, _note in CPU_INSTRUCTIONS)
    cpu_impl = sum(impl for _n, _t, impl, _p, _s, _note in CPU_INSTRUCTIONS)
    cpu_partial = sum(p for _n, _t, _i, p, _s, _note in CPU_INSTRUCTIONS)
    cpu_stub = sum(s for _n, _t, _i, _p, s, _note in CPU_INSTRUCTIONS)
    lines.append(
        f"**{cpu_impl}/{cpu_total} ({cpu_impl * 100 // cpu_total}%)** of the "
        "researched x86 opcode map is decoded AND executed correctly by the "
        "interpreter. Total = complete ISA map (Intel SDM / Linux kernel "
        "`x86-opcode-map.txt` / Wikipedia SIMD list / AMD 3DNow! manual); "
        "implemented = decodes and executes correctly (prefixes included). "
        "**Partial here means something worse than 'does part of the work': "
        "it decodes but with WRONG semantics** — the game computes wrong "
        "instead of dying. The audit found a silent mis-decode of that "
        "class: `decode_sse()` only checks the F3 prefix for `MOVSS` and "
        "ignores F2/F3/66 everywhere else, so `ADDSS`/`MULSS`/`SUBSS`/`DIVSS` "
        "execute as packed (`ADDPS`…), `ADDSD`/`MULSD`/`SUBSD`/`DIVSD` "
        "execute as float instead of double, and `MOVSD` moves 128 bits "
        "instead of 64 — ~520 occurrences in the games. Same class as the "
        "`fild` bug (decoded `fild m64` as `fld m64`): the interpreter and "
        "the JIT share the decoder, so `EMU_JIT_VERIFY` cannot catch it. "
        "Stub = decodes to a no-op (x87 m80/BCD). **The families OVERLAP by "
        "design:** '0F (2-byte)' counts all 256 op2 (including the "
        "MMX/SSE/SSE2/SSE3/3DNow! op2), so the total 902 is a sum of "
        "families, not a partition of the ISA. The JIT compiles fewer "
        "instructions than the interpreter by design (57/65 `Sse` variants "
        "compile — 21 partial, MMX stays in the interpreter), so JIT "
        "coverage lives only in the findings. Why nothing killed the games "
        "so far: the tested trajectories never reach real 3D (Madagascar "
        "stays in the menu with draws=0, Batman on the language screen; "
        "Antz is clean). The gaps below are landmines on the 3D path."
    )
    lines.append("")
    lines.append("| Family | Total | Implemented | Partial | Stub | % | What is missing / what is wrong |")
    lines.append("|---|---:|---:|---:|---:|---:|---|")
    for name, total, impl, partial, stub, note in CPU_INSTRUCTIONS:
        pct = (impl * 100 // total) if total else 0
        lines.append(f"| `{name}` | {total} | {impl} | {partial} | {stub} | {pct}% | {note} |")
    lines.append(
        f"| **Total (sum of families, overlapping)** | **{cpu_total}** | "
        f"**{cpu_impl}** | **{cpu_partial}** | **{cpu_stub}** | "
        f"**{cpu_impl * 100 // cpu_total}%** | |"
    )
    lines.append("")
    lines.append(
        "Suggested implementation order (audit §7): (1) F2/F3/66 prefixes in "
        "`decode_sse()` — fixes ~520 occurrences without a new instruction; "
        "(2) missing SSE1 (~20 opcodes); (3) 0F integer (SHLD/SHRD, BT, "
        "BSF/BSR, CMPXCHG, BSWAP); (4) 3DNow! (PFMUL/PFADD/PFSUB/PFACC/FEMMS "
        "first); (5) semantic stubs (fences, prefetch); (6) SSE2 double; "
        "(7) compile `Sse` in the JIT. Source: "
        "`out/validate-render/opcode-coverage-audit-findings.md`."
    )
    lines.append("")
    lines.append("## JIT coverage")
    lines.append("")
    lines.append(
        f"The JIT (`crates/emu-cpu-jit`) translates x86 blocks to AArch64. "
        f"`supported()` in `crates/emu-cpu-jit/src/block.rs` lists what it "
        f"translates; everything else falls back to the interpreter. "
        f"**Dynamic coverage: ~{JIT_DATA['coverage_dynamic_pct']}% of the boot "
        f"instructions run in the JIT.** Correctness: `EMU_JIT_VERIFY` over "
        f"500M instructions reports **{JIT_DATA['verify_500m_divergences']} divergences**. "
        f"Speed (Madagascar 500M, round 3 block chaining): QEMU "
        f"{JIT_DATA['qemu_500m_seconds']} s "
        f"({JIT_DATA['qemu_500m_inst_per_sec'] // 1_000_000}.31M inst/s); real ARM "
        f"(GitHub Actions ubuntu-24.04-arm, {JIT_DATA['real_arm_run']}) "
        f"{JIT_DATA['real_arm_500m_seconds']} s "
        f"({JIT_DATA['real_arm_500m_inst_per_sec'] // 1_000_000}.8M inst/s) — at that "
        f"speed the 1.5B boot takes ~40 s, under the 60 s target, but that is "
        f"the server CPU, not the phone (the phone ran the same boot at "
        f"~{JIT_DATA['phone_inst_per_sec'] // 1_000_000}.6M inst/s, 3.3B instructions)."
    )
    lines.append("")
    lines.append(
        "Dynamic shares are measured from the 500M-instruction Madagascar boot "
        "histogram (interpreter, `out/validate-render/jit-speed-findings.md` §8.1) — "
        "they say how much of the real boot each family is, not how many opcodes exist."
    )
    lines.append("")
    lines.append("| Instruction family | Share of the 500M boot | Translated by the JIT? |")
    lines.append("|---|---:|:---:|")
    for fam, share, translated in JIT_DATA["families"]:
        lines.append(
            f"| `{fam}` | {share}% | {'✅ yes' if translated else '❌ no (interpreter)'} |"
        )
    lines.append("")
    lines.append(
        "Remaining gaps: x87 (2.55% of the boot — the biggest single item, "
        "but large work: FPU stack, 80-bit floats) and ~0.3% of miscellaneous "
        "opcodes (setcc, sbb, div, string ops, shifts by `%cl`, 1-operand mul, SSE)."
    )
    lines.append("")
    return "\n".join(lines)


def main(argv):
    check = "--check" in argv
    d3d8_stats, d3d8_totals = compute_stats()
    (win32_stats, win32_totals), win32_dups = compute_win32_stats()
    di_stats, di_totals = compute_dinput_stats()
    ds_stats, ds_totals = compute_dsound_stats()
    sections = {
        "d3d8": {"stats": d3d8_stats, "totals": d3d8_totals},
        "win32": {"stats": win32_stats, "totals": win32_totals},
        "directinput": {"stats": di_stats, "totals": di_totals},
        "directsound": {"stats": ds_stats, "totals": ds_totals},
        "d3d8_entry_points": compute_d3d8_entry_points(),
    }
    # The SVG treemap has five panels: D3D8, Win32 HLE, the two COM
    # audio/input APIs together, the Missing APIs (full surface), and the
    # CPU instructions (x86 opcode coverage — interpreter decoder).
    com_stats = sorted(di_stats + ds_stats, key=lambda s: (-s["total"], s["name"]))
    com_totals = {
        "total": sum(s["total"] for s in com_stats),
        "implemented": sum(s["implemented"] for s in com_stats),
        "partial": sum(s["partial"] for s in com_stats),
        "stub": sum(s["stub"] for s in com_stats),
    }
    com_totals["percent"] = round(100 * com_totals["implemented"] / com_totals["total"])
    # Fourth panel: whole DLLs/components with no HLE module at all.
    # Total = full official surface; implemented = what the HLE has today.
    missing_stats = [
        {
            "name": name,
            "short": name,
            "total": total,
            "implemented": impl,
            "partial": 0,
            "stub": 0,
            "percent": (impl * 100 // total) if total else 0,
        }
        for name, total, impl, _note in sorted(MISSING, key=lambda m: -m[1])
    ]
    missing_totals = {
        "total": sum(s["total"] for s in missing_stats),
        "implemented": sum(s["implemented"] for s in missing_stats),
        "partial": 0,
        "stub": 0,
    }
    missing_totals["percent"] = round(
        100 * missing_totals["implemented"] / missing_totals["total"]
    )
    # Fifth panel: x86 opcode coverage (interpreter). Total = complete
    # researched ISA map; implemented = decodes AND executes correctly.
    # Families overlap by design (see CPU_INSTRUCTIONS).
    cpu_stats = [
        {
            "name": name,
            "short": name,
            "total": total,
            "implemented": impl,
            "partial": partial,
            "stub": stub,
            "percent": (impl * 100 // total) if total else 0,
        }
        for name, total, impl, partial, stub, _note in sorted(
            CPU_INSTRUCTIONS, key=lambda c: -c[1]
        )
    ]
    cpu_totals = {
        "total": sum(s["total"] for s in cpu_stats),
        "implemented": sum(s["implemented"] for s in cpu_stats),
        "partial": sum(s["partial"] for s in cpu_stats),
        "stub": sum(s["stub"] for s in cpu_stats),
    }
    cpu_totals["percent"] = round(
        100 * cpu_totals["implemented"] / cpu_totals["total"]
    )
    panels = [
        ("D3D8 interfaces", d3d8_stats, d3d8_totals, 300),
        ("Win32 HLE (by DLL)", win32_stats, win32_totals, 220),
        ("DirectInput / DirectSound", com_stats, com_totals, 180),
        ("Missing APIs (no HLE module — full surface)", missing_stats, missing_totals, 340),
        ("CPU instructions (x86 opcode coverage — interpreter)", cpu_stats, cpu_totals, 200),
    ]
    outputs = {
        OUT_DIR / "progress.svg": render_svg(panels),
        OUT_DIR / "progress.json": render_json(sections),
        OUT_DIR / "progress.md": render_md(sections),
    }
    if check:
        bad = [p for p, text in outputs.items() if not p.exists() or p.read_text(encoding="utf-8") != text]
        if bad:
            print("out of date: " + ", ".join(str(p) for p in bad), file=sys.stderr)
            print("run: python3 tools/progress.py", file=sys.stderr)
            return 1
        print("progress map is up to date")
        return 0
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    for path, text in outputs.items():
        path.write_text(text, encoding="utf-8")
    for label, totals in (
        ("D3D8", d3d8_totals),
        ("Win32 HLE", win32_totals),
        ("DirectInput", di_totals),
        ("DirectSound", ds_totals),
    ):
        print(
            f"{label}: {totals['implemented']}/{totals['total']} implemented "
            f"({totals['percent']}%), {totals['partial']} partial, {totals['stub']} stubs"
        )
    print(f"DirectShow: 10/10 interfaces implemented (minimal stub)")
    d3dx_impl = sum(
        1 for _name, note in D3DX_EXPORTS if note.startswith("IMPLEMENTED")
    )
    print(f"D3DX8: {d3dx_impl}/{len(D3DX_EXPORTS)} implemented")
    print(
        f"Missing APIs (no HLE module): {missing_totals['implemented']}/{missing_totals['total']} implemented "
        f"({missing_totals['percent']}%) — full official surface"
    )
    print(
        f"CPU instructions (interpreter): {cpu_totals['implemented']}/{cpu_totals['total']} implemented "
        f"({cpu_totals['percent']}%), {cpu_totals['partial']} partial (wrong semantics), "
        f"{cpu_totals['stub']} stubs — families overlap, total is a sum"
    )
    print(
        f"JIT: ~{JIT_DATA['coverage_dynamic_pct']}% of boot instructions translated, "
        f"{JIT_DATA['verify_500m_divergences']} divergences in VERIFY 500M"
    )
    if win32_dups:
        print(f"Win32 HLE duplicates (deduped): {win32_dups}")
    for path in outputs:
        print(f"  wrote {path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
