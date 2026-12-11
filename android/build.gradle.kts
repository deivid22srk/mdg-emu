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
    dependencies {
        classpath("com.facebook.react:react-native-gradle-plugin")
    }
}

plugins {
    id("com.android.application") version "9.5.3" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.2.21" apply false
    id("com.facebook.react.rootproject")
}
