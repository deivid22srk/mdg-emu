//! Carregamento de um driver Vulkan personalizado (pacote AdrenoTools /
//! Turnip) no Android, pela interface HAL do Vulkan.
//!
//! Um driver Turnip distribuído como pacote AdrenoTools é um HAL Vulkan puro
//! do Android: o `.so` exporta exatamente UM símbolo dinâmico, `HMI`
//! (`HAL_MODULE_INFO_SYM`). Ele NÃO exporta `vkGetInstanceProcAddr` (só
//! existe como símbolo local/oculto `tu_GetInstanceProcAddr`), então
//! `ash::Entry::load_from()` NÃO consegue carregá-lo — nem um `dlsym` de
//! `vk_icdGetInstanceProcAddr` funcionaria (símbolo oculto).
//!
//! O único caminho é o HAL, igual ao que o loader do sistema faz:
//! `dlopen` → `dlsym("HMI")` → `methods->open(module, "vk0", &device)` → o
//! `hwvulkan_device_t` devolvido traz `GetInstanceProcAddr`, que alimenta
//! `ash::Entry::from_static_fn`. O resto do `VulkanGpu` não muda: o `Entry`
//! carrega o resto dos pontos de entrada por instância, como no caminho do
//! sistema.
//!
//! Layouts verificados contra o binário real Turnip v26.0.0 R8
//! (`vulkan.ad07xx.so`, aarch64, pacote K11MCH1) e contra o cabeçalho AOSP
//! `hardware/hwvulkan.h`:
//! - `hw_module_t`: tag@0 (`TMWH`), module_api_version@4, hal_api_version@6,
//!   id@8 (ptr → `"vulkan"`), name@16 (ptr → `"Mesa 3D Vulkan HAL"`),
//!   author@24 (ptr → `"Mesa 3D"`), methods@32, dso@40.
//! - `hw_device_t` (LP64): tag@0, version@4, module@8, reserved@16 (96
//!   bytes), close@112 — total 120 bytes.
//! - `hwvulkan_device_t`: common (120) + Enumerate@120 + CreateInstance@128
//!   + GetInstanceProcAddr@136 — total 144 bytes (o `malloc(144)` do
//!   `vk_android_hal_open` confirma).
//! Atenção: NÃO usar a ordem de campos de cópias não oficiais — um commit
//! conhecido (PocketLLM) lista GetInstanceProcAddr primeiro, o que está
//! errado para este driver; o binário prova a ordem
//! Enumerate/CreateInstance/GetInstanceProcAddr.
//!
//! O handle do `dlopen` e o device são vazados de propósito: o driver tem
//! que ficar carregado enquanto o `Entry` existir (o processo inteiro, na
//! prática) — o mesmo que o libadrenotools faz com o driver que ele carrega.
//! Falha em qualquer passo devolve `None` e o chamador cai para o driver do
//! sistema.

#[cfg(target_os = "android")]
use std::ffi::{c_char, c_int, c_void, CStr, CString};

/// Nome do device Vulkan HAL — único driver suportado (AOSP).
#[cfg(target_os = "android")]
const HWVULKAN_DEVICE_0: &[u8] = b"vk0\0";

/// Métodos do módulo HAL (`hw_module_methods_t`): só `open`.
#[cfg(target_os = "android")]
#[repr(C)]
struct HwModuleMethods {
    open: Option<
        unsafe extern "C" fn(
            module: *const HwModule,
            id: *const c_char,
            device: *mut *mut HwVulkanDevice,
        ) -> c_int,
    >,
}

/// `hw_module_t` (AOSP `hardware/hardware.h`, LP64). Só o prefixo até
/// `methods` é lido; `reserved` pode ser maior no binário real (o HMI do
/// Turnip R8 tem 248 bytes) — o tamanho exato não importa aqui.
#[cfg(target_os = "android")]
#[repr(C)]
struct HwModule {
    tag: u32,
    module_api_version: u16,
    hal_api_version: u16,
    id: *const c_char,
    name: *const c_char,
    author: *const c_char,
    methods: *const HwModuleMethods,
    dso: *mut c_void,
    #[allow(dead_code)]
    reserved: [u32; 25],
}

/// `hw_device_t` (AOSP `hardware/hardware.h`, LP64): `reserved` tem 96
/// bytes, então `close` cai no offset 112 e o struct tem 120 bytes.
#[cfg(target_os = "android")]
#[repr(C)]
struct HwDevice {
    tag: u32,
    version: u32,
    module: *const HwModule,
    #[allow(dead_code)]
    reserved: [u32; 24],
    close: Option<unsafe extern "C" fn(device: *mut HwDevice) -> c_int>,
}

/// `hwvulkan_device_t` (AOSP `hardware/hwvulkan.h`): a ordem dos campos é
/// Enumerate, CreateInstance, GetInstanceProcAddr — confirmada pelo binário
/// do Turnip R8 (`vk_android_hal_open` guarda os três resultados de
/// `vk_instance_get_proc_addr` nos offsets 120/128/136, nessa ordem).
#[cfg(target_os = "android")]
#[repr(C)]
struct HwVulkanDevice {
    common: HwDevice,
    #[allow(dead_code)]
    enumerate_instance_extension_properties: *const c_void,
    #[allow(dead_code)]
    create_instance: *const c_void,
    get_instance_proc_addr: *const c_void,
}

/// Carrega um driver Vulkan personalizado a partir do `.so` em `path`
/// (pacote AdrenoTools/Turnip já extraído para armazenamento interno do app)
/// e devolve um `ash::Entry` que usa ele. `None` = qualquer falha; o
/// chamador cai para o driver do sistema.
///
/// Só existe no Android; nas outras plataformas devolve sempre `None`.
#[cfg(target_os = "android")]
pub fn load_custom_entry(path: &str) -> Option<ash::Entry> {
    // SAFETY: `dlopen`/`dlsym`/HAL `open` são o protocolo documentado do
    // Vulkan HAL; os ponteiros são validados (não-nulos) antes de cada uso
    // e os layouts dos structs foram verificados contra o binário real do
    // Turnip (ver o cabeçalho deste módulo).
    unsafe {
        let c_path = match CString::new(path) {
            Ok(p) => p,
            Err(_) => {
                eprintln!("[emu-gpu] driver personalizado: caminho inválido: {path:?}");
                return None;
            }
        };
        let handle = libc::dlopen(c_path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if handle.is_null() {
            let err = libc::dlerror();
            let msg = if err.is_null() {
                "desconhecido".to_string()
            } else {
                CStr::from_ptr(err).to_string_lossy().into_owned()
            };
            eprintln!("[emu-gpu] driver personalizado: dlopen({path}) falhou: {msg}");
            return None;
        }
        let hmi = libc::dlsym(handle, c"HMI".as_ptr());
        if hmi.is_null() {
            eprintln!(
                "[emu-gpu] driver personalizado: {path} não exporta HMI (não é um HAL Vulkan?)"
            );
            libc::dlclose(handle);
            return None;
        }
        let module = &*hmi.cast::<HwModule>();
        let methods = module.methods;
        if methods.is_null() {
            eprintln!("[emu-gpu] driver personalizado: HMI sem methods em {path}");
            libc::dlclose(handle);
            return None;
        }
        let open = match (*methods).open {
            Some(open) => open,
            None => {
                eprintln!("[emu-gpu] driver personalizado: HMI sem methods->open em {path}");
                libc::dlclose(handle);
                return None;
            }
        };
        let mut device: *mut HwVulkanDevice = std::ptr::null_mut();
        let rc = open(
            module,
            HWVULKAN_DEVICE_0.as_ptr().cast::<c_char>(),
            &mut device,
        );
        if rc != 0 || device.is_null() {
            eprintln!("[emu-gpu] driver personalizado: HAL open falhou (rc={rc}) em {path}");
            libc::dlclose(handle);
            return None;
        }
        let get_instance_proc_addr = (*device).get_instance_proc_addr;
        if get_instance_proc_addr.is_null() {
            eprintln!("[emu-gpu] driver personalizado: HAL sem GetInstanceProcAddr em {path}");
            if let Some(close) = (*device).common.close {
                close(device.cast::<HwDevice>());
            }
            libc::dlclose(handle);
            return None;
        }
        // Sucesso: o handle e o device ficam carregados até o fim do
        // processo (não há `dlclose`); o `Entry` guarda só o ponteiro da
        // função, que vive dentro do `.so` carregado.
        let get_fn: ash::vk::PFN_vkGetInstanceProcAddr =
            std::mem::transmute(get_instance_proc_addr);
        let entry = ash::Entry::from_static_fn(ash::StaticFn {
            get_instance_proc_addr: get_fn,
        });
        eprintln!("[emu-gpu] driver Vulkan personalizado ativo: {path}");
        Some(entry)
    }
}

/// Fora do Android não há HAL para carregar: sempre `None` (o chamador usa
/// o driver do sistema, como antes).
#[cfg(not(target_os = "android"))]
pub fn load_custom_entry(_path: &str) -> Option<ash::Entry> {
    None
}
