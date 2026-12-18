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
 * Carrega credenciais de assinatura de variáveis de ambiente (CI, via
 * secrets) ou do arquivo keystore.properties (local). Devolve null se
 * não houver keystore.
 *
 * O ambiente vence o arquivo local de propósito: o keystore.properties
 * versionado hoje fazia o CI assinar com a chave do repo mesmo com os
 * secrets MDG_STORE_* configurados. Com esta ordem, basta configurar os
 * secrets para o CI passar a assinar com eles — e aí o keystore pode
 * sair do git sem quebrar a assinatura de release.
 */
fun loadSigningConfig(): Properties? {
    val props = Properties()
    val storeFile = System.getenv("MDG_STORE_FILE")
    if (storeFile != null) {
        props["storeFile"] = storeFile
        props["storePassword"] = System.getenv("MDG_STORE_PASSWORD") ?: ""
        props["keyAlias"] = System.getenv("MDG_KEY_ALIAS") ?: ""
        props["keyPassword"] = System.getenv("MDG_KEY_PASSWORD") ?: ""
        return props
    }
    val local = rootProject.file("keystore.properties")
    if (local.exists()) {
        local.inputStream().use(props::load)
        return props
    }
    return null
}

android {
    namespace = "com.mdgemu"
    compileSdk = 37
    buildToolsVersion = "37.0.0"

    // O NDK só é exigido quando há uma .so para empacotar. Sem ele, o AGP nem
    // procura o NDK (evita falha em máquinas sem o pacote instalado).
    if (nativeAbis.isNotEmpty()) {
        ndkVersion = "27.0.12077973"
    }

    defaultConfig {
        applicationId = "com.mdgemu"
        minSdk = 24
        targetSdk = 36
        versionCode = 3
        versionName = "0.0.1"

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

    // O libadrenotools exige os hooks (libmain_hook.so/libhook_impl.so) e a
    // libadrenotools.so como ARQUIVOS REAIS em ApplicationInfo.nativeLibraryDir
    // (android_create_namespace usa esse diretório como search path). Com
    // useLegacyPackaging=true o instalador extrai as .so para nativeLibraryDir
    // em vez de mapeá-las direto do APK (extractNativeLibs=true).
    packaging {
        jniLibs {
            useLegacyPackaging = true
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
        unitTests.all {
            // Diagnóstico honesto de testes: stack completo com
            // expected/actual no log do CI (SHORT só mostra arquivo:linha).
            it.testLogging {
                events("failed")
                exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL
            }
        }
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

dependencies {
    val composeBom = platform("androidx.compose:compose-bom:2026.09.00")
    implementation(composeBom)
    androidTestImplementation(composeBom)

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
    // org.json real nos testes unitários: o android.jar só tem stubs que
    // lançam "Stub!" na JVM, e os testes de ControlProfiles exercitam o
    // encode/decode JSON — sem isso o round-trip não roda nem no CI.
    testImplementation("org.json:json:20240303")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
    androidTestImplementation("androidx.test.espresso:espresso-core:3.6.1")
    androidTestImplementation("androidx.compose.ui:ui-test-junit4")
}

// ---- Verificação de design (ui-android) ------------------------------------
// O plugin detekt 1.23.x é compilado contra Gradle 8/AGP 8 e o 2.0 (Gradle 9)
// ainda é alpha — ver config/detekt/detekt.yml. Até o 2.0 estável, esta task
// aplica os regexes do detekt.yml sobre src/main/java (fora ui/theme/) e
// falha em violações fora da baseline (config/detekt/detektDesign-baseline.txt).
// A baseline agrupa por arquivo+trecho+contagem: uma ocorrência nova (ou uma
// a mais do mesmo trecho no mesmo arquivo) quebra o `check`. Para remover uma
// entrada, corrija o código e regenere a baseline com o inventário em
// out/ui-reform-settings-REPORT.md (ou tools/detekt-inventory.py, se existir).
tasks.register("detektDesign") {
    group = "verification"
    description = "Verifica as regras de design (tokens, sem literais fora do tema)."
    // Caminhos capturados em tempo de configuração: acessar `project` dentro
    // do doLast (tempo de execução) quebra o configuration cache do Gradle 9
    // (run 49034146746). File é serializável, Project não.
    // A baseline vive na raiz do repo (config/detekt/), junto com o
    // detekt.yml — NÃO em android/config/. E as chaves da baseline são
    // relativas a android/ ("app/src/..."), então o rel também é.
    val gradleRootDir = rootProject.projectDir
    val baselineFile = File(gradleRootDir.parentFile, "config/detekt/detektDesign-baseline.txt")
    doLast {
        val baseline = mutableMapOf<String, Int>()
        if (baselineFile.isFile) {
            baselineFile.readLines().forEach { line ->
                val trimmed = line.trim()
                if (trimmed.isEmpty() || trimmed.startsWith("#")) return@forEach
                val parts = trimmed.split("\t")
                if (parts.size >= 3) {
                    baseline["${parts[0]}\t${parts[1]}"] = parts[2].trim().toInt()
                }
            }
        }

        val patterns = mapOf(
            "Hardcoded dp literal outside theme" to Regex("""\b\d+\.dp\b"""),
            "Hardcoded sp literal outside Type.kt" to Regex("""\b\d+\.sp\b"""),
            "Color literal Color(0x...) outside Color.kt" to Regex("""Color\(0x[0-9A-Fa-f]+\)"""),
            "Generic gradient (purple→pink etc.)" to Regex(
                """(?i)Brush\.\w*Gradient\([^)]*(?:purple|pink|magenta|fuchsia|violet|indigo)""",
            ),
            "Filler copy" to Regex(
                """(?i)(Lorem ipsum|Lightning fast|Blazing fast|Powered by AI|Built for the modern|Get started in seconds|Beautiful and intuitive|Seamlessly integrate|Effortlessly|The future of|Reimagined|Unleash the power of)""",
            ),
            "Generic CTA" to Regex("\"(Get Started|Learn More|Click Here|Submit)\""),
            "Buzzword in code/copy" to Regex(
                "(?i)\"[^\"\\n]*\\b(clean|modern|professional|sleek|premium|beautiful|elegant)\\b[^\"\\n]*\"",
            ),
            "Inline FontFamily('Inter')" to Regex("""FontFamily\("Inter"\)"""),
            "Infinite transition decoration" to Regex("""rememberInfiniteTransition"""),
        )

        // Agrupa por arquivo+trecho para comparar com a baseline (números de
        // linha mudam; a contagem por trecho não).
        val found = mutableMapOf<String, MutableList<String>>()
        val srcDir = gradleRootDir.resolve("app/src/main/java")
        srcDir.walkTopDown().filter { it.isFile && it.extension == "kt" && !it.path.contains("/ui/theme/") }.forEach { f ->
            val text = f.readText()
            val rel = f.relativeTo(gradleRootDir).path
            patterns.forEach { (label, regex) ->
                regex.findAll(text).forEach { match ->
                    val line = text.substring(0, match.range.first).count { it == '\n' } + 1
                    val key = "$rel\t${match.value}"
                    found.getOrPut(key) { mutableListOf() } += "$rel:$line  [$label]  ${match.value}"
                }
            }
        }

        val excess = mutableListOf<String>()
        found.forEach { (key, occurrences) ->
            val allowed = baseline[key] ?: 0
            if (occurrences.size > allowed) {
                excess += occurrences.drop(allowed)
            }
        }
        if (excess.isNotEmpty()) {
            throw GradleException(
                "ui-android design rule violations (novas ou acima da baseline):\n" +
                    excess.joinToString("\n"),
            )
        }
    }
}

tasks.named("check") { dependsOn("detektDesign") }
