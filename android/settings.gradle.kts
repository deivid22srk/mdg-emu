// Projeto Gradle do app Android do MDG Emu.
//
// Este projeto é intencionalmente independente do workspace Cargo: o wrapper,
// a versão do AGP e as dependências são fixados aqui. O APK é construído
// somente fora do Termux (PC/CI), porque o Termux não tem SDK/NDK.
//
// React Native 0.89: o plugin do RN vive em node_modules
// (@react-native/gradle-plugin) e entra como build composto. O autolinking
// roda `react-native config` na raiz do repositório (onde está o
// package.json) — exige Node no ambiente de build (o CI instala).
//
// Ver docs/ANDROID.md.

pluginManagement {
    includeBuild("../node_modules/@react-native/gradle-plugin")
    repositories {
        google {
            content {
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google.*")
                includeGroupByRegex("androidx.*")
            }
        }
        mavenCentral()
        gradlePluginPortal()
    }
}

plugins {
    id("com.facebook.react.settings")
}

dependencyResolutionManagement {
    // PREFER_PROJECT: o plugin `com.facebook.react` adiciona repositórios
    // Maven nos projetos (mirror reactnative.dev + Central/Google) — o modo
    // estrito FAIL_ON_PROJECT_REPOS rejeitaria o build do RN.
    repositoriesMode.set(RepositoriesMode.PREFER_PROJECT)
    repositories {
        google()
        mavenCentral()
    }
}

// Autolinking: bibliotecas nativas JS com código Android (react-native-svg)
// entram como projetos Gradle via `react-native config`.
extensions.configure<com.facebook.react.ReactSettingsExtension> {
    autolinkLibrariesFromCommand()
}

rootProject.name = "mdg-emu"
include(":app")
