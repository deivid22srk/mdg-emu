// Projeto Gradle do app Android do MDG Emu.
//
// Este projeto é intencionalmente independente do workspace Cargo: o wrapper,
// a versão do AGP e as dependências são fixados aqui. O APK é construído
// somente fora do Termux (PC/CI), porque o Termux não tem SDK/NDK.
//
// Ver docs/ANDROID.md.

pluginManagement {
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

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "mdg-emu"
include(":app")
