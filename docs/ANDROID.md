# Android — build do APK

Este documento descreve como compilar o APK do **MDG Emu** (emulador de jogos
Direct3D 8 para Android, escrito em Rust).

> **Regra de ouro:** o APK **não** é compilado no Termux. O Termux não tem
> Android SDK/NDK. Todo o build acontece num PC/CI (Linux, macOS, Windows) ou
> no workflow do GitHub Actions (`.github/workflows/android.yml`).

---

## 1. Visão geral da fronteira

O emulador é dividido em duas fases:

| Fase | O quê | Estado |
|---|---|---|
| **Fase 1** (marcos M0–M12) | Núcleo do emulador: CPU x86, PE, HLE de kernel32/user32, D3D8, Vulkan, áudio, entrada. Roda no Termux (X11/headless). | Em andamento |
| **Fase 2** (marco **M14**) | **Backend Android**: janela via `ANativeWindow`, swapchain Vulkan de Android, entrada por toque/gamepad, empacotamento do APK. | ⏳ Não iniciado |

**Consequência prática:** nesta fase o app Android é a **casca de UI** mais a
**ponte JNI**. O lado Rust (`emu-platform-android` / um novo crate
`emu-android-jni`) começa como **esqueleto**: ele existe, é uma `cdylib`,
carrega, cria a janela (`ANativeWindow`) e devolve o controle — mas ainda não
emula nada. O `MainActivity` já chama a ponte com as assinaturas definitivas.

Enquanto a `libemu.so` não existir, o workflow ainda gera um APK de UI válido
(o app avisa "biblioteca nativa ausente" em vez de travar). Isso permite iterar
na interface sem esperar a Fase 2.

---

## 2. Pré-requisitos (PC/CI)

- **JDK 17** (AGP 8.7 exige Java 17 para rodar).
- **Android SDK** com:
  - `platforms;android-34`
  - `build-tools;34.0.0`
  - `ndk;27.0.12077973` (mesma versão de `ndkVersion` no `app/build.gradle.kts`)
- **Rust** estável + alvo `aarch64-linux-android`.
- **cargo-ndk** (`cargo install cargo-ndk --locked`).

Defina o SDK em `android/local.properties` (não versionado):

```properties
sdk.dir=/caminho/para/Android/Sdk
```

### Versões fixadas (matriz de compatibilidade)

| Componente | Versão | Observação |
|---|---|---|
| Gradle | 9.8.2 | `gradle/wrapper/gradle-wrapper.properties` |
| Android Gradle Plugin | 9.5.3 | `android/build.gradle.kts` |
| Kotlin | 2.2.21 | `android/build.gradle.kts` |
| compileSdk / targetSdk | 37 / 36 | `android/app/build.gradle.kts` |
| minSdk | 24 | Android 7.0+ |
| NDK | 27.0.12077973 | fixado no `app/build.gradle.kts` e no CI |
| Build Tools | 37.0.0 | `android/app/build.gradle.kts` |
| JDK | 17 | usado pelo CI (`android.yml`) |

---

## 3. Estrutura do projeto

```
android/
├── settings.gradle.kts          raiz Gradle (inclui :app)
├── build.gradle.kts             plugins (AGP + Kotlin), sem aplicá-los
├── gradle.properties            flags do Gradle/Android
├── gradlew, gradlew.bat         wrapper (versionado)
├── gradle/wrapper/
│   ├── gradle-wrapper.jar
│   └── gradle-wrapper.properties
├── keystore.properties.example  modelo de assinatura (não versionar a real)
└── app/
    ├── build.gradle.kts         módulo: ABI, NDK, jniLibs, assinatura
    ├── proguard-rules.pro       regras R8 (preserva JNI)
    └── src/main/
        ├── AndroidManifest.xml
        ├── jniLibs/<abi>/       ← libemu.so é copiada para cá pelo CI
        ├── java/com/mdgemu/
        │   ├── MdgApplication.kt
        │   ├── MainActivity.kt      UI + ciclo de vida + entrada
        │   ├── NativeBridge.kt      `external fun` (contrato JNI)
        │   ├── EmuInput.kt          IDs dos controles (sincronizar com Rust)
        │   ├── GameFolder.kt        SAF (pasta do jogo)
        │   └── GamePreferences.kt   FPS + resolução + URI da pasta
        └── res/
            ├── layout/activity_main.xml
            ├── drawable/            ícones vetoriais + fundos
            ├── mipmap-anydpi-v26/   ícone adaptativo
            ├── mipmap-*/            PNG de fallback (API 24–25)
            ├── values/ (+ values-night/)  cores, tema, dimens, strings
            └── xml/                 backup_rules, data_extraction_rules, locales
```

---

## 4. Compilar o APK — passo a passo

### 4.1 No PC (linha de comando)

```bash
# 1) Compile a biblioteca nativa para Android e copie para jniLibs.
cargo ndk \
  -t arm64-v8a \
  -o android/app/src/main/jniLibs \
  --platform 24 \
  build -p emu-android-jni --release

# 2) A .so sai com o nome do [lib] do crate. Se não for "emu", renomeie:
#    android/app/src/main/jniLibs/arm64-v8a/libemu.so

# 3) Gere o APK.
cd android
./gradlew assembleRelease        # ou assembleDebug
```

O APK fica em:

```
android/app/build/outputs/apk/release/app-release.apk   # (ou app-debug.apk)
```

### 4.2 No Android Studio

1. `File → Open` e aponte para a pasta `android/`.
2. Deixe o Studio baixar o SDK/NDK (as versões já estão fixadas no projeto).
3. `Build → Build Bundle(s) / APK(s) → Build APK(s)`.

> O Android Studio **não** compila o Rust. Rode o passo do `cargo ndk` (4.1)
> antes, ou o APK sai sem `libemu.so`.

### 4.3 No GitHub Actions

O workflow `.github/workflows/android.yml` faz tudo sozinho em `ubuntu-latest`:

1. checkout;
2. instala Rust + alvo `aarch64-linux-android`;
3. instala Android SDK + NDK (`android-actions/setup-android`);
4. instala `cargo-ndk`;
5. compila a `cdylib` (`cargo ndk -t arm64-v8a build --release`);
6. copia/normaliza a `.so` para `android/app/src/main/jniLibs/arm64-v8a/libemu.so`;
7. roda `./gradlew assembleRelease`;
8. publica o APK como artefato (`mdg-emu-apk`).

Dispara em `push`/`pull_request` que mexam em `android/`, `crates/`, `Cargo.*`
ou no próprio workflow. Também dá para rodar à mão (`workflow_dispatch`) com a
opção **"Pular a compilação do Rust"** para gerar só o APK de UI.

### 4.4 ABI

Por padrão o build usa **`arm64-v8a`** (todo aparelho Android moderno). Para
adicionar outras arquiteturas, compile a `.so` para cada uma e deposite em
`app/src/main/jniLibs/<abi>/`. O `app/build.gradle.kts` detecta sozinho quais
ABIs têm `libemu.so` e lista só elas no APK — nada de ABI vazia.

| ABI | Rust target | `cargo ndk -t` |
|---|---|---|
| arm64-v8a | `aarch64-linux-android` | `arm64-v8a` |
| armeabi-v7a | `armv7-linux-androideabi` | `armeabi-v7a` |
| x86_64 | `x86_64-linux-android` | `x86_64` (só emulador) |

### 4.5 Assinatura (opcional)

Sem chave, o `assembleRelease` produz um APK **não assinado**. Para assinar:

- **Local:** copie `android/keystore.properties.example` para
  `android/keystore.properties` e preencha.
- **CI:** configure os secrets:
  - `MDG_STORE_BASE64` — o `.jks` codificado em base64;
  - `MDG_STORE_PASSWORD`, `MDG_KEY_ALIAS`, `MDG_KEY_PASSWORD`.

> **Estado atual (2026-12-17):** `android/keystore.properties` e
> `android/keystore/mdg-release.jks` estão **versionados de propósito**
> (assinatura fixa do projeto; o `android/.gitignore` os re-inclui) e é
> com eles que o CI assina hoje — removê-los sem os secrets acima
> configurados deixaria o APK de release sem assinatura. O
> `loadSigningConfig()` dá precedência às variáveis de ambiente: com os
> secrets configurados, o CI passa a assinar com eles e o keystore pode
> sair do git (idealmente com rotação de chave, já que a atual está no
> histórico).

O `app/build.gradle.kts` lê essas variáveis e cria o `signingConfig` de release.

---

## 5. A ponte JNI

O contrato é declarado em `app/src/main/java/com/mdgemu/NativeBridge.kt`. São
funções `external`, resolvidas pelo símbolo JNI `Java_com_mdgemu_NativeBridge_<nome>`.

| Método Kotlin | Símbolo JNI | Papel |
|---|---|---|
| `nativeStart(Surface, String, Int, Int, Int): Boolean` | `Java_com_mdgemu_NativeBridge_nativeStart` | Inicia o jogo. **Bloqueia** (loop principal) — chamado numa thread própria. |
| `nativeStop()` | `..._nativeStop` | Encerra e libera o `ANativeWindow`. |
| `nativePause()` / `nativeResume()` | `..._nativePause` / `..._nativeResume` | Pausa/retoma o loop. |
| `nativeSurfaceChanged(Surface, Int, Int)` | `..._nativeSurfaceChanged` | Superfície recriada/redimensionada → recria a swapchain. |
| `nativeSurfaceDestroyed()` | `..._nativeSurfaceDestroyed` | Solta a swapchain **antes** do `Surface` sumir. |
| `nativeSetFpsLimit(Int)` | `..._nativeSetFpsLimit` | Limite de FPS (0 = ilimitado). |
| `nativeResize(Int, Int)` | `..._nativeResize` | Resolução interna (0,0 = nativa). |
| `nativeInput(Int, Boolean)` | `..._nativeInput` | Estado de um controle (ver `EmuInput.kt`). |
| `nativeVersion(): String` | `..._nativeVersion` | Versão do núcleo. |

### Lado Rust (o que criar na Fase 2)

Crie um crate novo no workspace, `crates/emu-android-jni`, com:

```toml
[package]
name = "emu-android-jni"
version.workspace = true
edition.workspace = true
license.workspace = true

[lib]
# OBRIGATÓRIO: sem isto o Cargo gera uma rlib e o APK não acha a .so.
crate-type = ["cdylib"]
name = "emu"          # -> gera libemu.so (bate com System.loadLibrary("emu"))

[dependencies]
emu-api.workspace = true
emu-platform-android = { path = "../emu-platform-android" }
jni = "0.21"
android-activity = { version = "0.6", features = ["native-activity"] }  # opcional
```

O símbolo mínimo para o esqueleto (só cria a janela e devolve `true`):

```rust
use jni::objects::{JObject, JString};
use jni::sys::{jboolean, jint, JNI_TRUE};
use jni::JNIEnv;

#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeStart(
    mut env: JNIEnv,
    _this: JObject,
    surface: JObject,
    _game_path: JString,
    _fps: jint,
    _width: jint,
    _height: jint,
) -> jboolean {
    // SAFETY: `surface` é um android.view.Surface válido vindo da UI.
    // ANativeWindow_fromSurface devolve um ponteiro que deve ser liberado com
    // ANativeWindow_release.
    // let window = unsafe { ndk_sys::ANativeWindow_fromSurface(env.get_native_interface(), surface.as_raw()) };
    let _ = &mut env;
    JNI_TRUE
}
```

> **Faça os símbolos existirem como no-ops agora.** Assim o app deixa de mostrar
> "biblioteca nativa ausente" e o contrato fica travado. A emulação em si entra
> em M14, reusando o `Platform`/`GpuBackend` que já existem (ver
> `docs/ARCHITECTURE.md`).

---

## 6. Como plugar Vulkan / `ANativeWindow` (Fase 2)

O desenho já está preparado para isto:

1. **Obter a janela nativa.** No `nativeStart`, converta o `Surface` recebido:
   ```c
   ANativeWindow* win = ANativeWindow_fromSurface(env, surface);
   ```
   Guarde o ponteiro no backend Android.

2. **Criar a `VkSurfaceKHR`.** O `emu-gpu` (Vulkan, via `ash`) hoje cria
   superfícies X11 (`VK_KHR_xlib_surface`). Adicione o caso Android:
   ```
   VkAndroidSurfaceCreateInfoKHR { window = win };
   vkCreateAndroidSurfaceKHR(...);
   ```
   O `SurfaceDesc` de `emu-api` já é um enum; acrescente a variante
   `Android { window: usize }` (fronteira planejada em `emu-api::platform`).

3. **Redimensionar.** `nativeSurfaceChanged` → `ANativeWindow_setBuffersGeometry`
   e/ou recriação da swapchain (`emu-gpu` já tem `resize()`).

4. **Ciclo de vida.** `nativeSurfaceDestroyed` deve esperar a GPU ociosa e
   destruir a swapchain + a superfície Vulkan antes de o `Surface` ser destruído.
   Depois, `ANativeWindow_release`.

5. **Entrada.** `nativeInput` alimenta `emu-input` (DirectInput 8). Os IDs estão
   em `EmuInput.kt`; mantenha-os sincronizados.

6. **Extensão de instância.** Confirme `VK_KHR_android_surface` na lista de
   extensões de instância (o `emu-gpu` já faz uma checagem semelhante para X11).

Enquanto isso, `emu-platform-android` é o lugar natural para o `Platform`
Android (janela, tempo, eventos), seguindo o mesmo trait usado por X11/headless.

---

## 7. Interface (filosofia "zero-fuss")

A UI segue uma regra simples: **o usuário só escolhe a pasta do jogo e, se
quiser, mexe em duas opções.**

- **Overlay de pasta** — mostrado quando não há jogo iniciado; botão que abre
  o `ACTION_OPEN_DOCUMENT_TREE` (SAF). A URI é persistida com
  `takePersistableUriPermission`, então sobrevive a reinícios.
- **Controles touch** — `SurfaceView` cobrindo a tela + d-pad (canto inferior
  esquerdo), A/B/X/Y (canto inferior direito), start/select e gatilhos L/R.
  Botões redondos, translúcidos, sobre o jogo.
- **Configurações** — painel inferior (estilo bottom sheet) com **apenas**:
  - **Limite de FPS**: 30 / 60 / 90 / 120;
  - **Resolução**: Nativa / 720p / 540p / 480p.
  - Botão "Trocar pasta do jogo" e um "Sobre".
- **Gamepad físico** — mapeado em `MainActivity` (`onKeyDown`/`onKeyUp` e
  `onGenericMotionEvent` para direcional/analógicos/gatilhos).

Tema escuro por padrão (para não ofuscar durante o jogo), com variante clara em
`values-night/`. Todos os textos de UI estão em `res/values/strings.xml`
(português do Brasil); identificadores de código em inglês.

---

## 8. Meta de tamanho: APK final < 15 MB

O núcleo Rust já é enxuto (o binário de CLI fica em ~385 KB com `lto="fat"` e
`strip=true`, ver `STATUS.md`). O APK soma:

| Componente | Tamanho típico |
|---|---|
| `classes.dex` (Kotlin + AndroidX mínimo, R8) | ~0,4–0,8 MB |
| recursos (layouts, vetores, ícones) | ~0,1 MB |
| `libemu.so` (arm64, release, `strip`) | ~1–4 MB |
| **Total estimado** | **~2–5 MB por ABI** |

Fica **bem abaixo de 15 MB**. As alavancas para manter assim:

- **R8 completo**: `isMinifyEnabled = true` + `isShrinkResources = true` no
  release (já ativo). Mantenha `proguard-rules.pro` enxuto.
- **Uma ABI por APK** (arm64-v8a). Cada ABI extra soma o tamanho inteiro da
  `.so`.
- **Perfil `release` do Cargo**: `lto="fat"`, `codegen-units=1`, `panic="abort"`,
  `strip=true` (já definido em `Cargo.toml`). Sem isso a `.so` incha.
- **Sem dependências gordas**: nada de Compose, nada de bibliotecas de terceiros
  fora do AndroidX Material essencial.
- Se preciso, gere **APK splits por ABI** ou um bundle AAB (a Play Store entrega
  só a variante da ABI do aparelho).

Para medir localmente:

```bash
unzip -l app/build/outputs/apk/release/app-release.apk | sort -k1 -n | tail
# ou
apkanalyzer apk summary app/build/outputs/apk/release/app-release.apk
```

---

## 9. Problemas comuns

| Sintoma | Causa / solução |
|---|---|
| `SDK location not found` | Crie `android/local.properties` com `sdk.dir=...`. |
| `NDK not configured` | Instale `ndk;27.0.12077973` (mesmo NDK do Gradle). Sem `.so`, o build nem exige NDK. |
| App diz "biblioteca nativa ausente" | `libemu.so` não foi copiada para `jniLibs/`. Rode o `cargo ndk` (4.1). |
| `UnsatisfiedLinkError: dlopen failed ... libemu.so` | ABI errada ou `.so` corrompida; confira `unzip -l` do APK em `lib/<abi>/libemu.so`. |
| Crash ao girar a tela | `nativeSurfaceDestroyed` deve soltar a swapchain antes do `Surface` sumir. |
| APK grande | Habilite `strip`/`lto` no Cargo, R8 no Gradle e use uma ABI só. |

---

## 10. Pendências para o lado Rust (Fase 2 / M14)

1. **Criar `crates/emu-android-jni`** com `crate-type = ["cdylib"]`,
   `[lib] name = "emu"`, e os 9 símbolos JNI da seção 5 como esqueleto.
2. **Adicionar em `emu-api`** a variante `SurfaceDesc::Android { window: usize }`.
3. **`emu-platform-android`**: implementar `Platform` para Android
   (janela via `ANativeWindow`, tempo, eventos, `present`).
4. **`emu-gpu`**: superficie Vulkan de Android (`VK_KHR_android_surface`) e WSI.
5. **`emu-input`**: consumir `nativeInput` (IDs de `EmuInput.kt`).
6. **VFS**: a pasta do jogo chega como tree URI do SAF; definir como o
   `ContentResolver`/`DocumentFile` será acessado do Rust (via JNI ou copiando
   para um diretório privado).
7. **Manter `EmuInput.kt` e os IDs sincronizados** com o lado Rust (é o único
   ponto de acoplamento numérico entre as duas metades).
