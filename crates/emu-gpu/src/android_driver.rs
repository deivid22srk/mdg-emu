//! Carregamento de um driver Vulkan personalizado (Turnip/AdrenoTools) no
//! Android via `libadrenotools` (bylaws).
//!
//! Por que não `dlopen` direto no `.so` do Turnip: o driver é um HAL Vulkan
//! que depende de bibliotecas privadas do sistema (`libhardware.so`, ...) que
//! o namespace do app não enxerga; o `dlopen` falha com
//! `library "libhardware.so" not found ... in namespace clns-N` e o jogo caía
//! no driver do sistema. O `libadrenotools` resolve exatamente isso: abre uma
//! cópia exclusiva da `libvulkan.so` do sistema dentro de um namespace
//! isolado (com os hooks `libmain_hook.so`/`libhook_impl.so` em
//! `nativeLibraryDir`) e desvia o carregamento do ICD `vulkan.*.so` para o
//! diretório do driver custom (Turnip). O `vkGetInstanceProcAddr` devolvido
//! continua sendo o do loader, mas toda instância criada a partir dele usa o
//! Turnip.
//!
//! Requisitos (ver `docs`/upstream):
//! - o APK precisa empacotar `libadrenotools.so`, `libmain_hook.so` e
//!   `libhook_impl.so` em `lib/arm64-v8a/` **extraídos** para
//!   `nativeLibraryDir` (`useLegacyPackaging = true` no Gradle);
//! - o caminho `hookLibDir` é o `ApplicationInfo.nativeLibraryDir` passado
//!   pelo Kotlin (`nativeSetNativeLibDir`), com fallback por `/proc/self/maps`;
//! - `customDriverDir` precisa terminar em `/` (o upstream concatena
//!   `customDriverDir + customDriverName` sem separador) e o `.so` precisa
//!   estar em armazenamento interno do app e somente-leitura (Android 14+
//!   rejeita `dlopen` de `.so` gravável).

use std::sync::Mutex;

#[cfg(target_os = "android")]
use std::ffi::{c_char, c_int, c_void, CStr, CString};

/// `ApplicationInfo.nativeLibraryDir`, preenchido pelo JNI antes do primeiro
/// `VulkanGpu::new`. Também existe no host (no-op) para o crate compilar.
static NATIVE_LIB_DIR: Mutex<Option<String>> = Mutex::new(None);

/// Define o diretório das bibliotecas nativas extraídas do APK (onde estão
/// `libadrenotools.so`/`libmain_hook.so`/`libhook_impl.so`). Chamado pelo JNI
/// (`nativeSetNativeLibDir`).
pub fn set_native_lib_dir(path: &str) {
    let trimmed = path.trim();
    let stored = if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    };
    *NATIVE_LIB_DIR.lock().unwrap_or_else(|e| e.into_inner()) = stored;
}

/// Diretório das bibliotecas nativas: o valor do Kotlin ou, como rede de
/// segurança, o diretório de onde `libemu.so` foi mapeado no processo.
fn native_lib_dir() -> Option<String> {
    if let Some(dir) = NATIVE_LIB_DIR
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return Some(dir);
    }
    let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
    for line in maps.lines() {
        let Some(start) = line.find('/') else { continue };
        let path = &line[start..];
        if path.ends_with("/libemu.so") {
            return std::path::Path::new(path)
                .parent()
                .map(|p| p.to_string_lossy().into_owned());
        }
    }
    None
}

/// Carrega um driver Vulkan personalizado (Turnip/AdrenoTools) pelo
/// `libadrenotools` e devolve um `ash::Entry` apontando para a instância
/// exclusiva da `libvulkan.so` com o hook que desvia para o driver custom.
///
/// `path` é o caminho absoluto do `.so` principal do driver (ex.:
/// `.../files/turnip-drivers/<id>/vulkan.purple.so`). O diretório do pacote
/// (com as libs de suporte extraídas ao lado) é passado como
/// `customDriverDir` e o nome do arquivo como `customDriverName`.
///
/// `Err(motivo)` = qualquer falha (arquivo ausente, `libadrenotools.so` não
/// empacotada, hooks ausentes, `adrenotools_open_libvulkan` nulo, sem
/// `vkGetInstanceProcAddr`), com o motivo legível para o status da GPU/log.
#[cfg(target_os = "android")]
pub fn load_custom_entry(path: &str) -> Result<ash::Entry, String> {
    const ADRENOTOOLS_DRIVER_CUSTOM: c_int = 1;

    type AdrenotoolsOpenLibvulkan = unsafe extern "C" fn(
        dlopen_mode: c_int,
        feature_flags: c_int,
        tmp_lib_dir: *const c_char,
        hook_lib_dir: *const c_char,
        custom_driver_dir: *const c_char,
        custom_driver_name: *const c_char,
        file_redirect_dir: *const c_char,
        user_mapping_handle: *mut *mut c_void,
    ) -> *mut c_void;

    let driver_path = std::path::Path::new(path);
    if !driver_path.is_file() {
        return Err(format!("arquivo do driver não existe: {path}"));
    }
    let driver_name = driver_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| format!("caminho de driver inválido: {path}"))?;
    let driver_dir = driver_path
        .parent()
        .ok_or_else(|| format!("caminho de driver sem diretório: {path}"))?;
    let mut driver_dir_str = driver_dir.to_string_lossy().into_owned();
    // libadrenotools concatena customDriverDir + customDriverName sem separador.
    if !driver_dir_str.ends_with('/') {
        driver_dir_str.push('/');
    }
    // tmpLibDir só é usado em API < 29 (sem memfd); o diretório pai do driver
    // fica sob filesDir e é gravável.
    let tmp_dir_str = driver_dir
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| driver_dir_str.clone());
    let hook_dir = native_lib_dir().ok_or_else(|| {
        "nativeLibraryDir desconhecido (nativeSetNativeLibDir não foi chamado)".to_string()
    })?;

    let c_path = CString::new(path).map_err(|_| format!("caminho inválido: {path:?}"))?;
    // SAFETY: chmod em caminho C string válido; não é fatal se falhar (o
    // Kotlin já marca somente-leitura, isto cobre instalações antigas).
    unsafe {
        let _ = libc::chmod(c_path.as_ptr(), 0o444);
    }

    // SAFETY: dlopen/dlsym do libadrenotools e chamada da API C documentada
    // no header include/adrenotools/driver.h; validamos todos os ponteiros.
    unsafe {
        let lib_full = format!(
            "{}/libadrenotools.so",
            hook_dir.trim_end_matches('/')
        );
        let c_lib_full = CString::new(lib_full.as_str())
            .map_err(|_| "caminho de libadrenotools inválido".to_string())?;
        let mut lib_handle = libc::dlopen(c_lib_full.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if lib_handle.is_null() {
            let c_lib_short = CString::new("libadrenotools.so").unwrap();
            lib_handle = libc::dlopen(c_lib_short.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        }
        if lib_handle.is_null() {
            let err = libc::dlerror();
            let msg = if err.is_null() {
                "libadrenotools.so não encontrada em nativeLibraryDir".to_string()
            } else {
                CStr::from_ptr(err).to_string_lossy().into_owned()
            };
            return Err(format!("dlopen(libadrenotools.so) falhou: {msg}"));
        }
        let open_sym = libc::dlsym(lib_handle, c"adrenotools_open_libvulkan".as_ptr());
        if open_sym.is_null() {
            return Err("libadrenotools.so sem símbolo adrenotools_open_libvulkan".to_string());
        }
        let open: AdrenotoolsOpenLibvulkan = std::mem::transmute(open_sym);

        let c_tmp = CString::new(tmp_dir_str.as_str())
            .map_err(|_| "tmpLibDir inválido".to_string())?;
        let c_hook = CString::new(hook_dir.as_str())
            .map_err(|_| "hookLibDir inválido".to_string())?;
        let c_driver_dir = CString::new(driver_dir_str.as_str())
            .map_err(|_| "customDriverDir inválido".to_string())?;
        let c_driver_name = CString::new(driver_name.as_str())
            .map_err(|_| "customDriverName inválido".to_string())?;

        let handle = open(
            libc::RTLD_NOW,
            ADRENOTOOLS_DRIVER_CUSTOM,
            c_tmp.as_ptr(),
            c_hook.as_ptr(),
            c_driver_dir.as_ptr(),
            c_driver_name.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
        );
        if handle.is_null() {
            return Err(format!(
                "adrenotools_open_libvulkan retornou nulo \
                 (driver={driver_dir_str}{driver_name}; hooks={hook_dir})"
            ));
        }
        let gipa = libc::dlsym(handle, c"vkGetInstanceProcAddr".as_ptr());
        if gipa.is_null() {
            return Err(format!(
                "libvulkan do adrenotools sem vkGetInstanceProcAddr (driver {path})"
            ));
        }
        let get_fn: ash::vk::PFN_vkGetInstanceProcAddr = std::mem::transmute(gipa);
        let entry = ash::Entry::from_static_fn(ash::StaticFn {
            get_instance_proc_addr: get_fn,
        });
        eprintln!(
            "[emu-gpu] adrenotools: driver personalizado ativo: {driver_dir_str}{driver_name} \
             (hooks em {hook_dir})"
        );
        Ok(entry)
    }
}

/// `true` se o `.so` do driver personalizado está mapeado no processo
/// (`/proc/self/maps`). É a prova direta de que o hook do libadrenotools
/// carregou o Turnip em vez de cair no ICD do sistema — o nome do device
/// não serve para isso porque forks do Turnip se anunciam como
/// "PurpleVK-public Adreno (TM) ..." / "Adreno (TM) ...".
#[cfg(target_os = "android")]
pub fn custom_driver_loaded(path: &str) -> bool {
    let Ok(maps) = std::fs::read_to_string("/proc/self/maps") else {
        return false;
    };
    let file_name = std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned());
    let marker = file_name.as_ref().map(|n| format!("/{n}"));
    maps.lines().any(|line| {
        let Some(idx) = line.find('/') else {
            return false;
        };
        let mapped = &line[idx..];
        if !mapped.contains(".so") {
            return false;
        }
        mapped.contains(path)
            || marker
                .as_deref()
                .is_some_and(|m| mapped.trim_end().ends_with(m) || mapped.contains(m))
    })
}

#[cfg(not(target_os = "android"))]
pub fn custom_driver_loaded(_path: &str) -> bool {
    false
}

/// Fora do Android não há `libadrenotools`: sempre `Err` (o chamador usa o
/// driver do sistema, com o motivo no status).
#[cfg(not(target_os = "android"))]
pub fn load_custom_entry(path: &str) -> Result<ash::Entry, String> {
    Err(format!(
        "driver personalizado só é carregado no Android: {path}"
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn fora_do_android_devolve_erro_com_o_caminho() {
        #[cfg(not(target_os = "android"))]
        {
            let erro = super::load_custom_entry("/drivers/turnip.so")
                .err()
                .expect("fora do Android deve falhar");
            assert!(erro.contains("/drivers/turnip.so"), "{erro}");
        }
    }
}
