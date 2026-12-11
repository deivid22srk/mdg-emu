// Build script raiz. Declara os plugins usados pelos módulos, sem aplicá-los
// aqui (cada módulo aplica o que precisa).
//
// Matriz (ver docs/redesign/referencias.md):
//   - AGP 9.5.3  -> Gradle 9.6+, JDK 17, API máxima 37, Kotlin embutido.
//   - Kotlin 2.2.21 + plugin do Compose (o AGP 9 alinha o KGP).
//   - compileSdk 37 (exigência do Compose 1.12.1 / material3 1.5.0),
//     targetSdk 36, minSdk 24 (mantido).
//
// React Native 0.89: o plugin do RN vem do build composto em node_modules
// (classpath sem versão, resolvido por substituição do build composto).
// O `rootproject` alinha a New Architecture nos subprojetos e a ordem de
// avaliação (:app antes das bibliotecas).
buildscript {
    // Props globais lidas pelas bibliotecas autolinkadas (react-native-svg usa
    // rootProject.ext.compileSdkVersion com fallback < 30, que falha no AGP).
    val buildToolsVersion by extra("37.0.0")
    val minSdkVersion by extra(24)
    val compileSdkVersion by extra(37)
    val targetSdkVersion by extra(36)
    // NDK alinhado ao pin oficial do React Native 0.89
    // (node_modules/react-native/gradle/libs.versions.toml -> ndkVersion).
    // NÃO baixar para 27.x: bibliotecas autolinkadas que compilam C++ próprio
    // (react-native-svg) produzem a libc++_shared.so do NDK informado aqui, e
    // ela vence o merge do AGP. A libc++ do r27 não exporta
    // __cxa_init_primary_exception, exigida pelas pré-compiladas do RN
    // (libfbjni.so) — o app crasha na abertura.
    val ndkVersion by extra("28.2.13676358")
    val kotlinVersion by extra("2.2.21")
    dependencies {
        classpath("com.facebook.react:react-native-gradle-plugin")
    }
}

plugins {
    id("com.android.application") version "9.5.3" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.2.21" apply false
    id("com.facebook.react.rootproject")
}
