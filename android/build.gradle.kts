// Build script raiz. Declara os plugins usados pelos módulos, sem aplicá-los
// aqui (cada módulo aplica o que precisa).
//
// Versões fixadas para compatibilidade (ver docs/ANDROID.md):
//   - AGP 8.7.3  -> requer Gradle 8.9+, JDK 17, build-tools 34.0.0,
//                   NDK padrão 27.0.12077973.
//   - Kotlin 2.0.21 -> compatível com AGP 8.7.x e Gradle 8.9.
//   - compileSdk/targetSdk 34 (exigência do projeto), minSdk 24.
plugins {
    id("com.android.application") version "8.7.3" apply false
    id("org.jetbrains.kotlin.android") version "2.0.21" apply false
}
