// Módulo do app (host Flutter). Empacota a interface Flutter e a biblioteca
// nativa Rust (libemu.so) que o JNI carrega.
//
// A .so NÃO é compilada por aqui: quem a produz é o cargo-ndk no CI/PC, e o
// workflow a copia para src/main/jniLibs/<abi>/. Se nenhuma .so existir, o
// build ainda funciona (o app avisa "núcleo nativo ausente" em vez de travar).
//
// Assinatura: keystore.properties (local, não versionado) ou env no CI
// (MDG_STORE_FILE/MDG_STORE_PASSWORD/MDG_KEY_ALIAS/MDG_KEY_PASSWORD).
// Sem chave, o release sai assinado com a chave de debug.

import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    // O plugin do Flutter vem por último (exigência do plugin).
    id("dev.flutter.flutter-gradle-plugin")
}

/**
 * ABIs que possuem libemu.so em jniLibs/<abi>/ neste momento. O APK lista
 * exatamente o que foi compilado: nada de ABI vazia.
 */
val nativeAbis: List<String> = file("src/main/jniLibs")
    .listFiles()
    ?.filter { abi ->
        abi.isDirectory && abi.listFiles()?.any { it.name == "libemu.so" } == true
    }
    ?.map { it.name }
    ?.sorted()
    ?: emptyList()

/** Carrega a assinatura de keystore.properties (local) ou de env (CI). */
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

    // Fixa o NDK (mesmo do workflow): o plugin do Flutter injetaria o padrão
    // dele (28.x), que não é o que o CI instala. A .so continua opcional.
    ndkVersion = "27.0.12077973"

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        // Mesmo applicationId do app Compose: quem já tinha o app instalado
        // recebe a interface Flutter como atualização.
        applicationId = "com.mdgemu"
        minSdk = 24
        targetSdk = 36
        versionCode = flutter.versionCode
        versionName = flutter.versionName

        if (nativeAbis.isNotEmpty()) {
            ndk {
                abiFilters.addAll(nativeAbis)
            }
        }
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

    loadSigningConfig()?.let { creds ->
        signingConfigs {
            create("release") {
                storeFile = rootProject.file(creds.getProperty("storeFile"))
                storePassword = creds.getProperty("storePassword")
                keyAlias = creds.getProperty("keyAlias")
                keyPassword = creds.getProperty("keyPassword")
            }
        }
        buildTypes.getByName("release").signingConfig = signingConfigs.getByName("release")
    }

    sourceSets {
        getByName("main") {
            jniLibs.srcDirs("src/main/jniLibs")
        }
    }

    // Mantém a .so legível por dlopen: sem extração e sem compressão.
    packaging {
        jniLibs {
            useLegacyPackaging = false
        }
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }
}

flutter {
    source = "../.."
}

// jvmTarget do Kotlin: fora do bloco android (extensão de projeto).
kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

dependencies {
    // Domínio Kotlin (herdado do app Compose): coroutines, DataStore e SAF.
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")
    implementation("androidx.datastore:datastore-preferences:1.1.1")
    implementation("androidx.documentfile:documentfile:1.0.1")

    // Testes JVM do domínio Kotlin (herdados do app Compose).
    testImplementation("junit:junit:4.13.2")
    // org.json real nos testes: o android.jar só tem stubs que lançam "Stub!".
    testImplementation("org.json:json:20240303")
    testImplementation("org.jetbrains.kotlin:kotlin-test")
}
