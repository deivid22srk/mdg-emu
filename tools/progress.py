#!/usr/bin/env python3
"""Generate the mdg-emu D3D8 progress map.

Reads the D3D8 COM vtable tables from the code, combines them with the
per-method implementation status in DATA below, and writes:

  docs/progress.svg   treemap image (embedded in README.md)
  docs/progress.json  raw numbers behind the map
  docs/progress.md    full per-method table (like AnyPS5's progress.html)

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

The per-method status (``done`` / ``partial`` / ``stub``) lives in DATA
below. It was transcribed from the per-method tables that used to live in
README.md and re-verified against the dispatch in
``crates/emu-core/src/d3d8.rs`` (``device8()``, ``texture8()``,
``cube_texture8()``/``volume_texture8()`` which delegate slots 0-14 to
``texture8()``, and ``resource_buffer8()``). The script refuses to run if
any method in the parsed tables has no entry in DATA, or if DATA names a
method that is not in the tables — so the map cannot silently go stale
when a vtable table gains a method.

To update the map when a method is implemented: move that method's entry
in DATA to ``"done"`` (or ``"partial"``), adjust its ``note`` if the
behaviour changed, and run ``python3 tools/progress.py`` again. Do not edit
the generated files by hand.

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
DATA = {'IDirect3D8': {'CheckDepthStencilMatch': {'note': 'Always succeeds', 'status': 'stub'},
                'CheckDeviceFormat': {'note': 'Always succeeds', 'status': 'stub'},
                'CheckDeviceMultiSampleType': {'note': 'Always succeeds', 'status': 'stub'},
                'CheckDeviceType': {'note': 'Always succeeds', 'status': 'stub'},
                'CreateDevice': {'note': 'Creates the device and its implicit swap chain',
                                 'status': 'done'},
                'EnumAdapterModes': {'note': 'Writes the display mode (1024×768, 60 Hz, '
                                             '`X8R8G8B8`)',
                                     'status': 'done'},
                'GetAdapterCount': {'note': 'Returns 1 (single adapter)', 'status': 'done'},
                'GetAdapterDisplayMode': {'note': 'Writes the display mode', 'status': 'done'},
                'GetAdapterIdentifier': {'note': 'Writes only the `Description` string (`"mdg-emu '
                                                 'Display"`); rest is zero',
                                         'status': 'partial'},
                'GetAdapterModeCount': {'note': 'Returns 1 (single mode)', 'status': 'done'},
                'GetAdapterMonitor': {'note': 'Returns a constant handle', 'status': 'stub'},
                'GetDeviceCaps': {'note': 'Mostly-zero caps with the fields the engine checks '
                                          '(`HAL`, `CANRENDERWINDOWED`, max texture 4096)',
                                  'status': 'partial'},
                'RegisterSoftwareDevice': {'note': 'Returns `S_OK`, no software device is '
                                                   'registered',
                                           'status': 'stub'}},
 'IDirect3DCubeTexture8': {'AddDirtyRect': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                    'everywhere, so COM objects only accumulate)',
                                            'status': 'stub'},
                           'FreePrivateData': {'note': 'Stubs (no refcounting: `Release` is a '
                                                       'no-op everywhere, so COM objects only '
                                                       'accumulate)',
                                               'status': 'stub'},
                           'GetCubeMapSurface': {'note': 'Returns a per-face surface; faces are 2D '
                                                         'slices, not a real cubemap',
                                                 'status': 'partial'},
                           'GetDevice': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                 'everywhere, so COM objects only accumulate)',
                                         'status': 'stub'},
                           'GetLOD': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                              'everywhere, so COM objects only accumulate)',
                                      'status': 'stub'},
                           'GetLevelCount': {'note': 'Real; mip dimensions are computed per level',
                                             'status': 'done'},
                           'GetLevelDesc': {'note': 'Real; mip dimensions are computed per level',
                                            'status': 'done'},
                           'GetPriority': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                   'everywhere, so COM objects only accumulate)',
                                           'status': 'stub'},
                           'GetPrivateData': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                      'everywhere, so COM objects only accumulate)',
                                              'status': 'stub'},
                           'GetType': {'note': 'Real; mip dimensions are computed per level',
                                       'status': 'done'},
                           'LockRect': {'note': 'Real, per face', 'status': 'done'},
                           'PreLoad': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                               'everywhere, so COM objects only accumulate)',
                                       'status': 'stub'},
                           'SetLOD': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                              'everywhere, so COM objects only accumulate)',
                                      'status': 'stub'},
                           'SetPriority': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                   'everywhere, so COM objects only accumulate)',
                                           'status': 'stub'},
                           'SetPrivateData': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                      'everywhere, so COM objects only accumulate)',
                                              'status': 'stub'},
                           'UnlockRect': {'note': 'Real, per face', 'status': 'done'}},
 'IDirect3DDevice8': {'ApplyStateBlock': {'note': 'State blocks are not recorded',
                                          'status': 'stub'},
                      'BeginScene': {'note': 'Scene markers (no GPU work needed)',
                                     'status': 'done'},
                      'BeginStateBlock': {'note': 'State blocks are not recorded',
                                          'status': 'stub'},
                      'CaptureStateBlock': {'note': 'State blocks are not recorded',
                                            'status': 'stub'},
                      'Clear': {'note': 'Target clear is real (GPU); depth/stencil clear is '
                                        'ignored',
                                'status': 'partial'},
                      'CopyRects': {'note': 'No-op', 'status': 'stub'},
                      'CreateAdditionalSwapChain': {'note': 'Real COM object; back-buffer size '
                                                            'stored for `GetBackBuffer`',
                                                    'status': 'done'},
                      'CreateCubeTexture': {'note': 'Cube faces are stored as 2D slices',
                                            'status': 'partial'},
                      'CreateDepthStencilSurface': {'note': 'Returns a surface object with no '
                                                            'dimensions stored',
                                                    'status': 'partial'},
                      'CreateImageSurface': {'note': 'Returns a surface object with no dimensions '
                                                     'stored',
                                             'status': 'partial'},
                      'CreateIndexBuffer': {'note': 'Real guest buffer + GPU resource',
                                            'status': 'done'},
                      'CreatePixelShader': {'note': 'Returns a fixed handle (1); pixel shaders are '
                                                    'never executed (fixed-function pipeline)',
                                            'status': 'partial'},
                      'CreateQuery': {'note': 'No-op', 'status': 'stub'},
                      'CreateRenderTarget': {'note': 'Returns a surface object with no dimensions '
                                                     'stored',
                                             'status': 'partial'},
                      'CreateStateBlock': {'note': 'State blocks are not recorded',
                                           'status': 'stub'},
                      'CreateTexture': {'note': 'Real GPU resource + pixel buffer; mip chain '
                                                'computed',
                                        'status': 'done'},
                      'CreateVertexBuffer': {'note': 'Real guest buffer + GPU resource',
                                             'status': 'done'},
                      'CreateVertexShader': {'note': 'Returns a fixed handle (1); the '
                                                     'declaration/function are not parsed yet',
                                             'status': 'partial'},
                      'CreateVolumeTexture': {'note': 'Volume is stored and uploaded as 2D slices',
                                              'status': 'partial'},
                      'DeletePatch': {'note': 'High-order primitives are not implemented',
                                      'status': 'stub'},
                      'DeletePixelShader': {'note': 'No-op', 'status': 'stub'},
                      'DeleteStateBlock': {'note': 'State blocks are not recorded',
                                           'status': 'stub'},
                      'DeleteVertexShader': {'note': 'No-op', 'status': 'stub'},
                      'DrawIndexedPrimitive': {'note': 'Real draws, submitted to the GPU backend',
                                               'status': 'done'},
                      'DrawIndexedPrimitiveUP': {'note': 'Real draws, submitted to the GPU backend',
                                                 'status': 'done'},
                      'DrawPrimitive': {'note': 'Real draws, submitted to the GPU backend',
                                        'status': 'done'},
                      'DrawPrimitiveUP': {'note': 'Real draws, submitted to the GPU backend',
                                          'status': 'done'},
                      'DrawRectPatch': {'note': 'High-order primitives are not implemented',
                                        'status': 'stub'},
                      'DrawTriPatch': {'note': 'High-order primitives are not implemented',
                                       'status': 'stub'},
                      'EndScene': {'note': 'Scene markers (no GPU work needed)', 'status': 'done'},
                      'EndStateBlock': {'note': 'State blocks are not recorded', 'status': 'stub'},
                      'GetAvailableTextureMem': {'note': 'Constant 64 MB', 'status': 'stub'},
                      'GetBackBuffer': {'note': "Real surface with the swap chain's real "
                                                'dimensions',
                                        'status': 'done'},
                      'GetClipPlane': {'note': 'User clip planes are ignored', 'status': 'stub'},
                      'GetClipStatus': {'note': 'No-op', 'status': 'stub'},
                      'GetCreationParameters': {'note': 'Writes nothing', 'status': 'stub'},
                      'GetCurrentTexturePalette': {'note': 'P8 palettes are not implemented',
                                                   'status': 'stub'},
                      'GetDepthStencilSurface': {'note': 'Returns a fresh surface',
                                                 'status': 'partial'},
                      'GetDeviceCaps': {'note': 'Mostly-zero caps; `HAL`, `CANRENDERWINDOWED`, max '
                                                'texture 4096',
                                        'status': 'partial'},
                      'GetDirect3D': {'note': 'Returns the `IDirect3D8` object', 'status': 'done'},
                      'GetDisplayMode': {'note': 'Real display size, 60 Hz', 'status': 'done'},
                      'GetFrontBuffer': {'note': 'Returns a fresh empty surface; the front buffer '
                                                 'is not copied into it',
                                         'status': 'partial'},
                      'GetGammaRamp': {'note': 'No gamma handling', 'status': 'stub'},
                      'GetIndices': {'note': 'Index buffer and base vertex index are stored and '
                                             'returned',
                                     'status': 'done'},
                      'GetInfo': {'note': 'No-op', 'status': 'stub'},
                      'GetLight': {'note': 'Lighting is ignored', 'status': 'stub'},
                      'GetLightEnable': {'note': 'Lighting is ignored', 'status': 'stub'},
                      'GetMaterial': {'note': 'Materials are ignored (fixed-function pipeline)',
                                      'status': 'stub'},
                      'GetPaletteEntries': {'note': 'P8 palettes are not implemented',
                                            'status': 'stub'},
                      'GetPixelShader': {'note': 'No-op', 'status': 'stub'},
                      'GetPixelShaderConstant': {'note': 'No-op', 'status': 'stub'},
                      'GetPixelShaderFunction': {'note': 'No-op', 'status': 'stub'},
                      'GetRasterStatus': {'note': 'No-op', 'status': 'stub'},
                      'GetRenderState': {'note': 'Writes nothing', 'status': 'stub'},
                      'GetRenderTarget': {'note': 'Returns a fresh surface, not the current target',
                                          'status': 'partial'},
                      'GetStreamSource': {'note': 'Stream source and stride are stored and '
                                                  'returned',
                                          'status': 'done'},
                      'GetTexture': {'note': 'Always returns `NULL`', 'status': 'stub'},
                      'GetTextureStageState': {'note': 'No-op', 'status': 'stub'},
                      'GetTransform': {'note': 'World/view/projection matrices are stored and '
                                               'returned',
                                       'status': 'done'},
                      'GetVertexShader': {'note': 'No-op', 'status': 'stub'},
                      'GetVertexShaderConstant': {'note': 'No-op', 'status': 'stub'},
                      'GetVertexShaderDeclaration': {'note': 'No-op', 'status': 'stub'},
                      'GetVertexShaderFunction': {'note': 'No-op', 'status': 'stub'},
                      'GetViewport': {'note': 'Viewport is stored and returned (the game sets '
                                              '1024×768; it never calls `GetViewport`)',
                                      'status': 'done'},
                      'LightEnable': {'note': 'Lighting is ignored', 'status': 'stub'},
                      'MultiplyTransform': {'note': 'World/view/projection matrices are stored and '
                                                    'returned',
                                            'status': 'done'},
                      'Present': {'note': 'Presents the current frame', 'status': 'done'},
                      'ProcessVertices': {'note': 'No-op', 'status': 'stub'},
                      'Reset': {'note': 'No-op (device is never reset)', 'status': 'stub'},
                      'ResourceManagerDiscardBytes': {'note': 'No-op', 'status': 'stub'},
                      'SetClipPlane': {'note': 'User clip planes are ignored', 'status': 'stub'},
                      'SetClipStatus': {'note': 'No-op', 'status': 'stub'},
                      'SetCurrentTexturePalette': {'note': 'P8 palettes are not implemented',
                                                   'status': 'stub'},
                      'SetCursorPosition': {'note': 'No cursor is rendered', 'status': 'stub'},
                      'SetCursorProperties': {'note': 'No cursor is rendered', 'status': 'stub'},
                      'SetGammaRamp': {'note': 'No gamma handling', 'status': 'stub'},
                      'SetIndices': {'note': 'Index buffer and base vertex index are stored and '
                                             'returned',
                                     'status': 'done'},
                      'SetLight': {'note': 'Lighting is ignored', 'status': 'stub'},
                      'SetMaterial': {'note': 'Materials are ignored (fixed-function pipeline)',
                                      'status': 'stub'},
                      'SetPaletteEntries': {'note': 'P8 palettes are not implemented',
                                            'status': 'stub'},
                      'SetPixelShader': {'note': 'No-op', 'status': 'stub'},
                      'SetPixelShaderConstant': {'note': 'No-op', 'status': 'stub'},
                      'SetRenderState': {'note': 'Only the blend trio is tracked '
                                                 '(`ALPHABLENDENABLE`, `SRCBLEND`, `DESTBLEND`) '
                                                 'and submitted to the GPU per draw; all other '
                                                 'render states are ignored',
                                         'status': 'partial'},
                      'SetRenderTarget': {'note': 'Real set is a no-op; a non-COM argument is '
                                                  'treated as an out-param quirk of the engine and '
                                                  'returns a fresh surface',
                                          'status': 'partial'},
                      'SetStreamSource': {'note': 'Stream source and stride are stored and '
                                                  'returned',
                                          'status': 'done'},
                      'SetTexture': {'note': 'Binds `bound_textures[stage]`', 'status': 'done'},
                      'SetTextureStageState': {'note': 'Counted and logged, but the value is not '
                                                       'stored or applied (the backend always does '
                                                       'MODULATE in two passes)',
                                               'status': 'partial'},
                      'SetTransform': {'note': 'World/view/projection matrices are stored and '
                                               'returned',
                                       'status': 'done'},
                      'SetVertexShader': {'note': 'Records the current FVF (drives UP draws, which '
                                                  'have no vertex buffer of their own)',
                                          'status': 'done'},
                      'SetVertexShaderConstant': {'note': 'No-op', 'status': 'stub'},
                      'SetViewport': {'note': 'Viewport is stored and returned (the game sets '
                                              '1024×768; it never calls `GetViewport`)',
                                      'status': 'done'},
                      'ShowCursor': {'note': 'No cursor is rendered', 'status': 'stub'},
                      'TestCooperativeLevel': {'note': 'Always succeeds (device is never lost)',
                                               'status': 'stub'},
                      'UpdateTexture': {'note': 'Copies level 0 (HLE + GPU upload); the game '
                                                'itself never calls it — it uses `LockRect`',
                                        'status': 'done'},
                      'ValidateDevice': {'note': 'Always succeeds', 'status': 'stub'}},
 'IDirect3DIndexBuffer8': {'FreePrivateData': {'note': 'Returns a fixed value; no work is done',
                                               'status': 'stub'},
                           'GetDevice': {'note': 'Returns a fixed value; no work is done',
                                         'status': 'stub'},
                           'GetPrivateData': {'note': 'Returns a fixed value; no work is done',
                                              'status': 'stub'},
                           'GetType': {'note': 'Returns `VERTEXBUFFER` (6) / `INDEXBUFFER` (7)',
                                       'status': 'done'},
                           'Lock': {'note': '`Lock` returns a pointer into the real guest buffer; '
                                            '`Unlock` syncs it to the GPU (`UpdateBuffer`)',
                                    'status': 'done'},
                           'SetPrivateData': {'note': 'Returns a fixed value; no work is done',
                                              'status': 'stub'},
                           'Unlock': {'note': '`Lock` returns a pointer into the real guest '
                                              'buffer; `Unlock` syncs it to the GPU '
                                              '(`UpdateBuffer`)',
                                      'status': 'done'}},
 'IDirect3DSurface8': {'FreePrivateData': {'note': 'Stubs', 'status': 'stub'},
                       'GetContainer': {'note': 'Stubs', 'status': 'stub'},
                       'GetDesc': {'note': 'Real dimensions (back-buffer size is carried from the '
                                           'present parameters)',
                                   'status': 'done'},
                       'GetDevice': {'note': 'Stubs', 'status': 'stub'},
                       'GetPrivateData': {'note': 'Stubs', 'status': 'stub'},
                       'LockRect': {'note': 'Real upload path: the game writes pixels through '
                                            '`LockRect` and `UnlockRect` uploads them to the GPU '
                                            '(the RenderWare path; the game never uses device '
                                            '`UpdateTexture`)',
                                    'status': 'done'},
                       'SetPrivateData': {'note': 'Stubs', 'status': 'stub'},
                       'UnlockRect': {'note': 'Real upload path: the game writes pixels through '
                                              '`LockRect` and `UnlockRect` uploads them to the GPU '
                                              '(the RenderWare path; the game never uses device '
                                              '`UpdateTexture`)',
                                      'status': 'done'}},
 'IDirect3DSwapChain8': {'GetBackBuffer': {'note': 'Real', 'status': 'done'},
                         'Present': {'note': 'Real', 'status': 'done'}},
 'IDirect3DTexture8': {'AddDirtyRect': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                'everywhere, so COM objects only accumulate)',
                                        'status': 'stub'},
                       'FreePrivateData': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                   'everywhere, so COM objects only accumulate)',
                                           'status': 'stub'},
                       'GetDevice': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                             'everywhere, so COM objects only accumulate)',
                                     'status': 'stub'},
                       'GetLOD': {'note': 'Stubs (no refcounting: `Release` is a no-op everywhere, '
                                          'so COM objects only accumulate)',
                                  'status': 'stub'},
                       'GetLevelCount': {'note': 'Real; mip dimensions are computed per level',
                                         'status': 'done'},
                       'GetLevelDesc': {'note': 'Real; mip dimensions are computed per level',
                                        'status': 'done'},
                       'GetPriority': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                               'everywhere, so COM objects only accumulate)',
                                       'status': 'stub'},
                       'GetPrivateData': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                  'everywhere, so COM objects only accumulate)',
                                          'status': 'stub'},
                       'GetSurfaceLevel': {'note': 'Real; mip dimensions are computed per level',
                                           'status': 'done'},
                       'GetType': {'note': 'Real; mip dimensions are computed per level',
                                   'status': 'done'},
                       'LockRect': {'note': 'Real; mip dimensions are computed per level',
                                    'status': 'done'},
                       'PreLoad': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                           'everywhere, so COM objects only accumulate)',
                                   'status': 'stub'},
                       'SetLOD': {'note': 'Stubs (no refcounting: `Release` is a no-op everywhere, '
                                          'so COM objects only accumulate)',
                                  'status': 'stub'},
                       'SetPriority': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                               'everywhere, so COM objects only accumulate)',
                                       'status': 'stub'},
                       'SetPrivateData': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                  'everywhere, so COM objects only accumulate)',
                                          'status': 'stub'},
                       'UnlockRect': {'note': 'Real; mip dimensions are computed per level',
                                      'status': 'done'}},
 'IDirect3DVertexBuffer8': {'FreePrivateData': {'note': 'Returns a fixed value; no work is done',
                                                'status': 'stub'},
                            'GetDevice': {'note': 'Returns a fixed value; no work is done',
                                          'status': 'stub'},
                            'GetPrivateData': {'note': 'Returns a fixed value; no work is done',
                                               'status': 'stub'},
                            'GetType': {'note': 'Returns `VERTEXBUFFER` (6) / `INDEXBUFFER` (7)',
                                        'status': 'done'},
                            'Lock': {'note': '`Lock` returns a pointer into the real guest buffer; '
                                             '`Unlock` syncs it to the GPU (`UpdateBuffer`)',
                                     'status': 'done'},
                            'SetPrivateData': {'note': 'Returns a fixed value; no work is done',
                                               'status': 'stub'},
                            'Unlock': {'note': '`Lock` returns a pointer into the real guest '
                                               'buffer; `Unlock` syncs it to the GPU '
                                               '(`UpdateBuffer`)',
                                       'status': 'done'}},
 'IDirect3DVolumeTexture8': {'AddDirtyBox': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                     'everywhere, so COM objects only accumulate)',
                                             'status': 'stub'},
                             'FreePrivateData': {'note': 'Stubs (no refcounting: `Release` is a '
                                                         'no-op everywhere, so COM objects only '
                                                         'accumulate)',
                                                 'status': 'stub'},
                             'GetDevice': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                   'everywhere, so COM objects only accumulate)',
                                           'status': 'stub'},
                             'GetLOD': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                'everywhere, so COM objects only accumulate)',
                                        'status': 'stub'},
                             'GetLevelCount': {'note': 'Real; mip dimensions are computed per '
                                                       'level',
                                               'status': 'done'},
                             'GetLevelDesc': {'note': 'Real; mip dimensions are computed per level',
                                              'status': 'done'},
                             'GetPriority': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                     'everywhere, so COM objects only accumulate)',
                                             'status': 'stub'},
                             'GetPrivateData': {'note': 'Stubs (no refcounting: `Release` is a '
                                                        'no-op everywhere, so COM objects only '
                                                        'accumulate)',
                                                'status': 'stub'},
                             'GetType': {'note': 'Real; mip dimensions are computed per level',
                                         'status': 'done'},
                             'GetVolumeLevel': {'note': 'Returns a surface; the volume is '
                                                        'approximated as 2D',
                                                'status': 'partial'},
                             'LockBox': {'note': 'Writes `RowPitch`/`SlicePitch`/`pBits` for a 2D '
                                                 'slice',
                                         'status': 'partial'},
                             'PreLoad': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                 'everywhere, so COM objects only accumulate)',
                                         'status': 'stub'},
                             'SetLOD': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                'everywhere, so COM objects only accumulate)',
                                        'status': 'stub'},
                             'SetPriority': {'note': 'Stubs (no refcounting: `Release` is a no-op '
                                                     'everywhere, so COM objects only accumulate)',
                                             'status': 'stub'},
                             'SetPrivateData': {'note': 'Stubs (no refcounting: `Release` is a '
                                                        'no-op everywhere, so COM objects only '
                                                        'accumulate)',
                                                'status': 'stub'},
                             'UnlockBox': {'note': 'Uploads', 'status': 'done'}}}


def parse_vtables():
    """Return {display name: [method, ...]} in vtable order, IUnknown kept.

    Totals are counted from the code: the tables in objects.rs plus the
    first 10 entries of RESOURCE_BUFFER8_METHODS (the D3D8 layout; entries
    10-12 are D3D9 aliases and are not counted).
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
    buffer_methods = re.findall(r'"([^"]+)"', m.group(1))[:10]
    for display in BUFFER_INTERFACES:
        methods[display] = list(buffer_methods)
    return methods


def compute_stats():
    """Count implemented/partial/stub per interface; validate DATA.

    Returns a list of dicts sorted by total descending, plus the totals.
    """
    if not DATA:
        raise SystemExit("DATA table is empty — the classification was not embedded")
    methods = parse_vtables()
    stats = []
    for display, names in methods.items():
        if tuple(names[:3]) != IUnknown:
            raise SystemExit(f"{display}: first 3 vtable slots are not IUnknown: {names[:3]}")
        own = names[3:]
        classified = DATA.get(display)
        if classified is None:
            raise SystemExit(f"{display}: no classification in DATA")
        missing = [m for m in own if m not in classified]
        extra = [m for m in classified if m not in own]
        if missing:
            raise SystemExit(f"{display}: methods without classification: {missing}")
        if extra:
            raise SystemExit(f"{display}: classified methods not in the vtable: {extra}")
        counts = {"done": 0, "partial": 0, "stub": 0}
        for m in own:
            counts[classified[m]["status"]] += 1
        total = len(own)
        stats.append({
            "name": display,
            "short": SHORT[display],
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
    totals["percent"] = round(100 * totals["implemented"] / totals["total"])
    return stats, totals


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


def render_svg(stats, totals):
    width = 1000
    title_h, map_h, legend_h = 30, 300, 68
    height = title_h + map_h + legend_h
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" '
        f'width="{width}" height="{height}" role="img" '
        f'aria-label="D3D8 progress map: {totals["implemented"]} of {totals["total"]} methods implemented ({totals["percent"]}%)">',
        f'<rect x="0" y="0" width="{width}" height="{height}" fill="{BG}"/>',
        f'<text x="4" y="21" font-family="sans-serif" font-size="16" fill="{WHITE}">'
        f'D3D8 interfaces: {totals["percent"]}% ({totals["implemented"]}/{totals["total"]})</text>',
        "<defs>",
        '<linearGradient id="scale" x1="0" y1="0" x2="1" y2="0">',
        '<stop offset="0%" stop-color="#d73a49"/>',
        '<stop offset="50%" stop-color="#e3b341"/>',
        '<stop offset="100%" stop-color="#2ea043"/>',
        "</linearGradient>",
        "</defs>",
    ]
    rects = squarify([s["total"] for s in stats], 0, title_h, width, map_h)
    for s, (x, y, w, h) in zip(stats, rects):
        fill, rgb = color_for(s["percent"])
        fg = text_color_for(rgb)
        title = (
            f"{s['name']}: {s['implemented']}/{s['total']} ({s['percent']}%) — "
            f"{s['partial']} partial, {s['stub']} stub"
        )
        parts.append(f'<g><title>{escape(title)}</title>')
        parts.append(
            f'<rect x="{x:.2f}" y="{y:.2f}" width="{w:.2f}" height="{h:.2f}" '
            f'fill="{fill}" stroke="{BG}" stroke-width="2"/>'
        )
        lines = _label_lines(s["short"], s, w - 4, h - 4)
        ty = y + 16
        for text, size in lines:
            parts.append(
                f'<text x="{x + 5:.2f}" y="{ty:.2f}" font-family="sans-serif" '
                f'font-size="{size}" fill="{fg}">{escape(text)}</text>'
            )
            ty += size + 4
        parts.append("</g>")
    # Legend: colour scale + what size and colour mean.
    ly = title_h + map_h + 14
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
        f'Rectangle size = methods in the interface · Colour = % implemented · '
        f'Partial methods are not counted in the %</text>'
    )
    parts.append("</svg>")
    return "\n".join(parts) + "\n"


def render_json(stats, totals):
    doc = {
        "generated_by": "tools/progress.py",
        "generated_from": [
            "crates/emu-d3d8/src/objects.rs",
            "crates/emu-core/src/d3d8.rs (RESOURCE_BUFFER8_METHODS, first 10 entries)",
        ],
        "color_scale": {
            "0%": "#d73a49",
            "50%": "#e3b341",
            "100%": "#2ea043",
            "meaning": "tile colour = % of methods implemented (done/total); "
            "partial methods are not counted in the %",
        },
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
        "notes": [
            "Totals count non-IUnknown methods (QueryInterface/AddRef/Release excluded).",
            "Win32 HLE entry points are not in this map: only registered totals exist, "
            "per-function implemented/stub classification is not audited yet. "
            "See the README's Win32 HLE table.",
        ],
    }
    return json.dumps(doc, indent=2) + "\n"


def render_md(stats, totals):
    lines = [
        "# D3D8 progress map",
        "",
        "![progress map](progress.svg)",
        "",
        "Generated by [`tools/progress.py`](../tools/progress.py) from the COM "
        "vtable tables in [`crates/emu-d3d8/src/objects.rs`](../crates/emu-d3d8/src/objects.rs) "
        "(plus `RESOURCE_BUFFER8_METHODS` in `crates/emu-core/src/d3d8.rs` for "
        "the vertex/index buffers). Run `python3 tools/progress.py` from the "
        "repo root to regenerate this file, `progress.svg` and `progress.json`.",
        "",
        "> How to read the map: each rectangle is one D3D8 interface. "
        "Rectangle size = number of methods in the interface; colour = % "
        "implemented — red (0%) → yellow (50%) → green (100%). Partial "
        "methods are not counted in the %. ✅ Implemented means the method "
        "does its real work; 🟡 Partial means it does part of it (or an "
        "approximation); ❌ Stub means it returns `S_OK` without effect.",
        "",
        "## Summary",
        "",
        "| Interface | Methods | ✅ Implemented | 🟡 Partial | ❌ Stub | % implemented |",
        "|---|---:|---:|---:|---:|---:|",
    ]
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
    lines.append("## Methods")
    lines.append("")
    for s in stats:
        lines.append(
            f"### `{s['name']}` ({s['total']} methods — {s['implemented']} "
            f"implemented, {s['partial']} partial, {s['stub']} stubs)"
        )
        lines.append("")
        lines.append("| Method | Status | Note |")
        lines.append("|---|---|---|")
        for m in s["methods"]:
            entry = DATA[s["name"]][m]
            lines.append(
                f"| `{m}` | {STATUS_LABEL[entry['status']]} | {entry['note']} |"
            )
        lines.append("")
    lines.append("## Win32 HLE")
    lines.append("")
    lines.append(
        "Win32 entry points are not in the SVG yet: only registered totals "
        "exist (see the README's \"Progress map — Win32 HLE\" table) and "
        "per-function implemented/stub classification is not audited — "
        "having a handler is not the same as doing the real work (e.g. "
        "`GetSystemTimeAsFileTime` has a handler that returns a fixed "
        "value). Counting that is a follow-up for the map."
    )
    lines.append("")
    return "\n".join(lines)


def main(argv):
    check = "--check" in argv
    stats, totals = compute_stats()
    outputs = {
        OUT_DIR / "progress.svg": render_svg(stats, totals),
        OUT_DIR / "progress.json": render_json(stats, totals),
        OUT_DIR / "progress.md": render_md(stats, totals),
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
    print(
        f"D3D8 progress map: {totals['implemented']}/{totals['total']} implemented "
        f"({totals['percent']}%), {totals['partial']} partial, {totals['stub']} stubs"
    )
    for path in outputs:
        print(f"  wrote {path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
