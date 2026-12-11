// Módulo do app. Empacota a UI (Jetpack Compose + Material 3 Expressive) e a
// biblioteca nativa Rust (libemu.so) que o JNI carrega.
//
// A .so NÃO é compilada por aqui: quem a produz é o cargo-ndk no CI/PC, e o
// workflow a copia para app/src/main/jniLibs/<abi>/. Se nenhuma .so existir,
// o build ainda funciona: o app mostra um aviso em vez de crashar.
//
// Assinatura: o workflow define MDG_STORE_FILE/MDG_STORE_PASSWORD/MDG_KEY_ALIAS/
// MDG_KEY_PASSWORD (via secrets) para assinar o release. Sem essas variáveis o
// build de release continua (só não fica assinado para distribuição).

import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
    id("com.facebook.react")
}

/**
 * ABI que possuem libemu.so em jniLibs/<abi>/ neste momento.
 * Assim o APK lista exatamente o que foi compilado: nada de ABI vazio nem erro
 * de configuração quando uma .so está ausente.
 */
val nativeAbis: List<String> = file("src/main/jniLibs")
    .listFiles()
    ?.filter { abi ->
        abi.isDirectory && abi.listFiles()?.any { it.name == "libemu.so" } == true
    }
    ?.map { it.name }
    ?.sorted()
    ?: emptyList()

/**
 * Carrega credenciais de assinatura do arquivo keystore.properties (local) ou
 * de variáveis de ambiente (CI). Devolve null se não houver keystore.
 */
fun loadSigningConfig(): Properties? {
    val props = Properties()
    val local = rootProject.file("keystore.properties")
    if (local.exists()) {
        local.inputStream().use(props::load)
        return props
    }
    val storeFile = System.getenv("MDG_STORE_FILE") ?: return null
    props["storeFile"] = storeFile
    props["storePassword"] = System.getenv("MDG_STORE_PASSWORD") ?: ""
    props["keyAlias"] = System.getenv("MDG_KEY_ALIAS") ?: ""
    props["keyPassword"] = System.getenv("MDG_KEY_PASSWORD") ?: ""
    return props
}

android {
    namespace = "com.mdgemu"
    compileSdk = 37
    buildToolsVersion = "37.0.0"
    // O NDK é usado pelo glue CMake do RN (New Architecture) e, quando
    // presente, pela empacotação da .so do Rust. Fixado para casar com o CI
    // e com o pin do RN 0.89 (28.2.13676358): ver comentário no build raiz.
    ndkVersion = "28.2.13676358"

    defaultConfig {
        applicationId = "com.mdgemu"
        minSdk = 24
        targetSdk = 36
        versionCode = 2
        versionName = "0.2.0"

        // Só inclui ABI que realmente têm libemu.so. Sem .so, não filtra nada
        // (o build de UI puro continua válido).
        if (nativeAbis.isNotEmpty()) {
            ndk {
                abiFilters.addAll(nativeAbis)
            }
        }

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
        debug {
            applicationIdSuffix = ".debug"
            isMinifyEnabled = false
        }
    }

    // Assinatura opcional, vinda de keystore.properties (local) ou env (CI).
    loadSigningConfig()?.let { creds ->
        signingConfigs {
            create("release") {
                // O caminho é relativo à raiz do projeto Gradle (`android/`).
                storeFile = rootProject.file(creds.getProperty("storeFile"))
                storePassword = creds.getProperty("storePassword")
                keyAlias = creds.getProperty("keyAlias")
                keyPassword = creds.getProperty("keyPassword")
            }
        }
        buildTypes.getByName("release").signingConfig = signingConfigs.getByName("release")
    }

    // Onde o workflow deposita a .so do Rust.
    sourceSets {
        getByName("main") {
            jniLibs.srcDirs("src/main/jniLibs")
        }
    }

    // Mantém a .so legível por dlopen: sem extração e sem compressão
    // (android:extractNativeLibs="false", alinhada a páginas).
    //
    // pickFirsts para libc++_shared.so: react-android e hermes-android
    // empacotam cada uma a própria libc++; o AGP resolve duplicatas entre
    // dependências por ordem de merge (não determinística entre variantes).
    // Com a libc++ do NDK pinado em src/main/jniLibs (copiada pelo CI, que
    // tem precedência sobre dependências), o empacotado é sempre o do NDK
    // 28.2 — que exporta __cxa_init_primary_exception exigida por libfbjni.
    packaging {
        jniLibs {
            useLegacyPackaging = false
            pickFirsts += "lib/arm64-v8a/libc++_shared.so"
        }
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
    }

    testOptions {
        unitTests.isIncludeAndroidResources = true
    }

    lint {
        // Qualidade não é negociável: lint quebra o CI. O workflow também roda
        // `testDebugUnitTest` e `assembleDebug`.
        abortOnError = true
        checkReleaseBuilds = true
        warningsAsErrors = false
        disable += setOf("ExpiredTargetSdkVersion", "GradleDependency")
    }
}

// --- React Native --------------------------------------------------------------
// O pacote npm está na raiz do repositório (package.json ao lado de Cargo.toml).
// O shell RN é empacotado (Hermes) em TODAS as variantes por padrão: os APKs do
// CI ficam standalone (sem Metro). Para desenvolver com Metro recarregável:
//   ./gradlew assembleDebug -Pmdg.devMetro=true  (e `npm start`)
react {
    root = file("../../")
    reactNativeDir = file("../../node_modules/react-native")
    codegenDir = file("../../node_modules/@react-native/codegen")
    cliFile = file("../../node_modules/react-native/cli.js")
    if (project.hasProperty("mdg.devMetro")) {
        debuggableVariants = listOf("debug")
    } else {
        debuggableVariants = listOf()
    }
    autolinkLibrariesWithApp()
}

dependencies {
    val composeBom = platform("androidx.compose:compose-bom:2026.09.00")
    implementation(composeBom)
    androidTestImplementation(composeBom)

    // React Native 0.89 (New Architecture, bridgeless, Hermes). As versões
    // vêm do plugin `com.facebook.react` (lidas do package.json).
    implementation("com.facebook.react:react-android")
    implementation("com.facebook.react:hermes-android")

    // Compose + Material 3 Expressive (1.5.0 é a versão estável com os
    // componentes Expressive; o BOM 2026.09.00 fixa Compose UI 1.12.1).
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-graphics")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3:1.5.0")
    implementation("androidx.compose.material:material-icons-extended")

    implementation("androidx.core:core-ktx:1.13.1")
    implementation("androidx.activity:activity-compose:1.12.4")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.1")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.1")
    implementation("androidx.navigation:navigation-compose:2.10.2")
    implementation("androidx.datastore:datastore-preferences:1.3.0")
    implementation("androidx.documentfile:documentfile:1.0.1")

    debugImplementation("androidx.compose.ui:ui-tooling")
    debugImplementation("androidx.compose.ui:ui-test-manifest")

    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
    androidTestImplementation("androidx.test.espresso:espresso-core:3.6.1")
    androidTestImplementation("androidx.compose.ui:ui-test-junit4")
}
