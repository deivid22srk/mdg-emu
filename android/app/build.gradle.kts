// Módulo do app. Empacota a UI (Kotlin + XML) e a biblioteca nativa Rust
// (libemu.so) que o JNI carrega.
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
    id("org.jetbrains.kotlin.android")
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
    compileSdk = 34

    // O NDK só é exigido quando há uma .so para empacotar. Sem ele, o AGP nem
    // procura o NDK (evita falha em máquinas sem o pacote instalado).
    if (nativeAbis.isNotEmpty()) {
        ndkVersion = "27.0.12077973"
    }

    defaultConfig {
        applicationId = "com.mdgemu"
        minSdk = 24
        targetSdk = 34
        versionCode = 1
        versionName = "0.1.0"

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
    packaging {
        jniLibs {
            useLegacyPackaging = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    buildFeatures {
        viewBinding = true
    }

    lint {
        abortOnError = false
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("androidx.constraintlayout:constraintlayout:2.1.4")
    implementation("androidx.documentfile:documentfile:1.0.1")
    implementation("androidx.recyclerview:recyclerview:1.3.2")
    implementation("com.google.android.material:material:1.12.0")

    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
    androidTestImplementation("androidx.test.espresso:espresso-core:3.6.1")
}
