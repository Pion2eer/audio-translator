import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

val root = rootDir.parentFile
// one version for both apps: the one in tauri.conf.json's Cargo.toml
val appVersion = Regex("(?m)^version = \"(.+?)\"").find(root.resolve("desktop/src-tauri/Cargo.toml").readText())!!.groupValues[1]
val (major, minor, patch) = appVersion.split(".").map { it.toInt() }

// The release key lives outside the project: storeFile, storePassword, keyAlias and keyPassword.
val keyFile = File(System.getenv("AUDIO_TRANSLATOR_KEYS") ?: "${System.getProperty("user.home")}/.tauri/audio-translator-android.properties")
val keys = Properties().apply { if (keyFile.exists()) keyFile.inputStream().use(::load) }

android {
    namespace = "ltd.pion.audiotranslator"
    compileSdk = 35
    ndkVersion = "27.3.13750724"
    defaultConfig {
        applicationId = "ltd.pion.audiotranslator"
        minSdk = 29
        targetSdk = 35
        versionName = appVersion
        versionCode = major * 10000 + minor * 100 + patch
        ndk { abiFilters += "arm64-v8a" }
    }
    // the pages are the same as on Windows
    sourceSets["main"].assets.srcDirs(root.resolve("ui"))
    sourceSets["main"].jniLibs.srcDirs(layout.buildDirectory.dir("native"))
    signingConfigs {
        if (keyFile.exists()) create("release") {
            storeFile = File(keys.getProperty("storeFile"))
            storePassword = keys.getProperty("storePassword")
            keyAlias = keys.getProperty("keyAlias")
            keyPassword = keys.getProperty("keyPassword")
        }
    }
    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.findByName("release")
        }
    }
    buildFeatures { buildConfig = true }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    lint { checkReleaseBuilds = true; abortOnError = true; warningsAsErrors = false }
}

/** Builds the Rust core for the phone and puts it where the APK takes libraries from. */
val native = tasks.register<Exec>("buildNative") {
    val bin = android.sdkDirectory.resolve("ndk/${android.ndkVersion}/toolchains/llvm/prebuilt")
    val windows = System.getProperty("os.name").startsWith("Windows")
    val out = layout.buildDirectory.dir("native/arm64-v8a").get().asFile
    workingDir = root
    commandLine("cargo", "build", "--release", "--locked", "-p", "translator-android", "--target", "aarch64-linux-android")
    doFirst {
        val tools = bin.listFiles()!!.first().resolve("bin")
        val clang = tools.resolve("aarch64-linux-android29-clang" + if (windows) ".cmd" else "").path
        environment("CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER", clang)
        environment("CC_aarch64_linux_android", clang)
        environment("AR_aarch64_linux_android", tools.resolve("llvm-ar" + if (windows) ".exe" else "").path)
        // phones with 16 KB memory pages
        environment("CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS", "-Clink-arg=-Wl,-z,max-page-size=16384")
    }
    doLast {
        out.mkdirs()
        root.resolve("target/aarch64-linux-android/release/libtranslator.so").copyTo(out.resolve("libtranslator.so"), overwrite = true)
    }
}
tasks.named("preBuild") { dependsOn(native) }
