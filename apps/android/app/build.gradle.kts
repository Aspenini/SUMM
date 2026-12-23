import java.util.Properties
import org.gradle.api.tasks.Exec

plugins {
    id("com.android.application")
}

val repoRoot = rootProject.projectDir.resolve("../..").canonicalFile
val generatedKotlin = layout.buildDirectory.dir("generated/uniffi/kotlin")
val jniLibsDir = projectDir.resolve("src/main/jniLibs")
val skipRust = (findProperty("summ.skipRust") as String?)?.toBoolean() ?: false
val rustProfile = "release"
// ABIs to build, e.g. -Psumm.abis=arm64-v8a,x86_64 (each needs `rustup target add`).
val abis = ((findProperty("summ.abis") as String?) ?: "arm64-v8a").split(",").map { it.trim() }.filter { it.isNotEmpty() }

// One version for every app: the workspace version in the root Cargo.toml.
val summVersion = Regex("(?m)^version = \"(\\d+)\\.(\\d+)\\.(\\d+)\"")
    .find(repoRoot.resolve("Cargo.toml").readText())
    ?.destructured
    ?: error("No x.y.z version found in Cargo.toml")

// Release signing. keystore.properties is never committed; without it release APKs are unsigned.
val keystoreFile = file((findProperty("summ.keystoreProperties") as String?) ?: rootProject.file("keystore.properties"))
val keystore = Properties().apply { if (keystoreFile.exists()) keystoreFile.inputStream().use { load(it) } }
fun keystoreValue(key: String): String = keystore.getProperty(key)?.takeIf { it.isNotBlank() } ?: error("$keystoreFile has no $key")

android {
    namespace = "dev.summ.android"
    compileSdk = 36

    defaultConfig {
        applicationId = "dev.summ.app"
        minSdk = 26
        targetSdk = 36
        versionCode = summVersion.let { (major, minor, patch) -> major.toInt() * 10000 + minor.toInt() * 100 + patch.toInt() }
        versionName = summVersion.toList().joinToString(".")
        ndk { abiFilters += abis }
    }

    signingConfigs {
        if (keystoreFile.exists()) {
            create("release") {
                storeFile = keystoreFile.parentFile.resolve(keystoreValue("storeFile"))
                storePassword = keystoreValue("storePassword")
                keyAlias = keystoreValue("keyAlias")
                keyPassword = keystore.getProperty("keyPassword") ?: storePassword
            }
        }
    }

    buildTypes {
        release {
            signingConfig = signingConfigs.findByName("release")
            isMinifyEnabled = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        viewBinding = true
        buildConfig = true
    }

    sourceSets {
        getByName("main") {
            kotlin.srcDir(generatedKotlin.get().asFile)
        }
    }

    packaging {
        jniLibs { useLegacyPackaging = false }
    }
}

// Builds libsumm_ffi.so for each ABI with cargo-ndk, then generates the Kotlin bindings
// from the built library (UniFFI library mode).
val buildRust by tasks.registering(Exec::class) {
    group = "summ"
    description = "Builds the SUMM engine for Android"
    workingDir = repoRoot
    commandLine(
        listOf("cargo", "ndk") + abis.flatMap { listOf("-t", it) } +
            listOf("--platform", "26", "-o", jniLibsDir.absolutePath, "build", "-p", "summ-ffi", "--$rustProfile"),
    )
    onlyIf { !skipRust }
    // cargo-ndk copies every cdylib in the build graph; only the engine is needed.
    doLast { fileTree(jniLibsDir).matching { exclude("**/libsumm_ffi.so") }.forEach { it.delete() } }
}

val generateBindings by tasks.registering(Exec::class) {
    group = "summ"
    description = "Generates Kotlin bindings for the SUMM engine"
    dependsOn(buildRust)
    workingDir = repoRoot
    val out = generatedKotlin.get().asFile
    outputs.dir(out)
    commandLine(
        "cargo", "run", "-q", "-p", "summ-ffi", "--features", "bindgen", "--bin", "uniffi-bindgen", "--",
        "generate", "--library", jniLibsDir.resolve("${abis.first()}/libsumm_ffi.so").absolutePath,
        "--language", "kotlin", "--no-format", "--out-dir", out.absolutePath,
    )
}

tasks.named("preBuild") { dependsOn(generateBindings) }

dependencies {
    implementation("androidx.core:core-ktx:1.17.0")
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.activity:activity-ktx:1.11.0")
    implementation("androidx.fragment:fragment-ktx:1.8.9")
    implementation("androidx.recyclerview:recyclerview:1.4.0")
    implementation("androidx.swiperefreshlayout:swiperefreshlayout:1.1.0")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.9.4")
    implementation("com.google.android.material:material:1.13.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation("net.java.dev.jna:jna:5.17.0@aar")
}
