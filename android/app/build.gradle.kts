import java.security.MessageDigest
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

val repository = rootDir.parentFile
// One version for every Kubecord: the workspace's.
val version = Regex("""(?m)^version = "([^"]+)"""").find(repository.resolve("Cargo.toml").readText())!!.groupValues[1]
val TESSERACT = "com.github.adaptech-cz.Tesseract4Android:tesseract4android:4.8.0"
val rustTarget = "aarch64-linux-android"
val rustOut = layout.buildDirectory.dir("rust")

// The Rust library, built by cargo inside `nix develop .#android`, and the
// NDK's C++ library BoringSSL needs. Always optimised: a debug build of it is
// hundreds of megabytes.
val buildRust by tasks.registering {
    val cargoTarget = System.getenv("CARGO_TARGET_DIR")?.let(::file) ?: repository.resolve("target")
    val home = System.getProperty("user.home")
    val cargoHome = System.getenv("CARGO_HOME")?.let(::file) ?: file("$home/.cargo")
    val ndk = System.getenv("ANDROID_NDK_HOME")
    val exec = serviceOf<ExecOperations>()
    outputs.dir(rustOut)
    outputs.upToDateWhen { false }
    doLast {
        requireNotNull(ndk) { "Build inside `nix develop .#android`" }
        exec.exec {
            workingDir = repository
            environment("CARGO_PROFILE_RELEASE_STRIP", "symbols")
            // Panic messages and BoringSSL's errors name their source files:
            // not by where they lie on the PC that built the app.
            val hidden = mapOf(cargoHome to "/cargo", cargoTarget to "/target", repository to "/kubecord")
            environment("RUSTFLAGS", hidden.entries.joinToString(" ") { (from, to) -> "--remap-path-prefix=$from=$to" })
            val inC = hidden.entries.joinToString(" ") { (from, to) -> "-ffile-prefix-map=$from=$to" }
            for (flags in listOf("CFLAGS", "CXXFLAGS")) {
                val name = "${flags}_${rustTarget.replace('-', '_')}"
                environment(name, "${System.getenv(name).orEmpty()} $inC")
            }
            commandLine("cargo", "build", "-j", "8", "--release", "--locked", "-p", "kc-android", "--target", rustTarget)
        }
        val libraries = rustOut.get().dir("arm64-v8a").asFile.apply { mkdirs() }
        val sysroot = "$ndk/toolchains/llvm/prebuilt/linux-x86_64/sysroot/usr/lib/$rustTarget"
        for (library in listOf(cargoTarget.resolve("$rustTarget/release/libkubecord.so"), file("$sysroot/libc++_shared.so"))) {
            check(!library.readBytes().toString(Charsets.ISO_8859_1).contains("$home/")) { "${library.name} names folders of this PC" }
            library.copyTo(libraries.resolve(library.name), overwrite = true).setWritable(true)
            // The NDK's comes with what a debugger needs: 8 MB.
            exec.exec { commandLine("$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-strip", "--strip-unneeded", libraries.resolve(library.name)) }
        }
    }
}

fun sha256(file: File) = MessageDigest.getInstance("SHA-256").digest(file.readBytes()).joinToString("") { byte -> "%02x".format(byte) }

// What Tesseract knows of English letters (the small "fast" set), and that
// Tesseract itself is the one that was looked at.
val ocrData = layout.buildDirectory.dir("ocr")
val tesseract by configurations.creating { isTransitive = false }
val fetchOcrData by tasks.registering {
    outputs.dir(ocrData)
    val library: FileCollection = tesseract
    inputs.files(library)
    doLast {
        check(sha256(library.singleFile) == "5bcff63c12baf46bfad9776292c93df62421cec3fe52eb62f03202f49bda8c34") { "Another Tesseract than expected" }
        val file = ocrData.get().file("eng.traineddata").asFile
        val expected = "7d4322bd2a7749724879683fc3912cb542f19906c83bcc1a52132556427170b2"
        if (file.exists() && sha256(file) == expected) return@doLast
        file.parentFile.mkdirs()
        uri("https://github.com/tesseract-ocr/tessdata_fast/raw/4.1.0/eng.traineddata").toURL().openStream().use { from -> file.outputStream().use { from.copyTo(it) } }
        check(sha256(file) == expected) { "The letters' data is not what it was" }
    }
}

inline fun <reified T : Any> serviceOf(): T =
    (project as org.gradle.api.internal.project.ProjectInternal).services.get(T::class.java)

android {
    namespace = "io.github.kyleraykbs.kubecord"
    compileSdk = 36
    buildToolsVersion = "36.0.0"

    defaultConfig {
        applicationId = "io.github.kyleraykbs.kubecord"
        minSdk = 29
        targetSdk = 36
        versionName = version
        versionCode = version.split(".").fold(0) { code, part -> code * 1000 + part.toInt() }
        ndk { abiFilters += "arm64-v8a" }
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
    // The app people get. Android updates an app only with one signed by the
    // same key, so this one is never to be lost, nor put in the repository.
    val key = file(System.getenv("KUBECORD_ANDROID_KEY") ?: "${System.getProperty("user.home")}/.local/share/kubecord-signing/android.keystore")
    if (key.exists()) signingConfigs.create("people") {
        storeFile = key
        storePassword = System.getenv("KUBECORD_ANDROID_KEY_PASSWORD") ?: "android"
        keyAlias = System.getenv("KUBECORD_ANDROID_KEY_ALIAS") ?: "androiddebugkey"
        keyPassword = storePassword
    }
    buildTypes {
        release {
            // Compose is a good deal slower without it.
            isMinifyEnabled = true
            isShrinkResources = false
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "keep.pro")
            signingConfig = signingConfigs.findByName("people")
        }
        // The tests that need a phone (src/androidTest): an app of its own,
        // beside the real one and its login, that asks Discord for nothing.
        create("calltest") {
            initWith(getByName("debug"))
            applicationIdSuffix = ".calltest"
            matchingFallbacks += "debug"
        }
        // Beside the real app on a phone, with a made-up core (src/probe):
        // tries the service and its alarms without an account.
        create("probe") {
            initWith(getByName("debug"))
            applicationIdSuffix = ".probe"
            matchingFallbacks += "debug"
        }
    }
    testBuildType = "calltest"
    sourceSets["main"].jniLibs.srcDir(rustOut)
    sourceSets["main"].assets.srcDir(ocrData)
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures { compose = true }
    testOptions { unitTests.isIncludeAndroidResources = true }
    // Already stripped, above.
    packaging { jniLibs.keepDebugSymbols += "**/*.so" }
}

kotlin { compilerOptions { jvmTarget = JvmTarget.JVM_17 } }

tasks.named("preBuild") { dependsOn(buildRust, fetchOcrData) }

dependencies {
    implementation(platform("androidx.compose:compose-bom:2025.12.00"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.core:core-ktx:1.17.0")
    implementation("androidx.activity:activity-compose:1.12.1")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.10.0")
    // Discord's own stickers are Lottie drawings.
    implementation("com.airbnb.android:lottie-compose:6.6.7")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.9.0")
    // Reads the captions of favourite GIFs, on the phone alone.
    implementation(TESSERACT)
    tesseract("$TESSERACT@aar")

    // The screens, drawn on the PC (src/test).
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.robolectric:robolectric:4.16")
    testImplementation(platform("androidx.compose:compose-bom:2025.12.00"))
    testImplementation("androidx.compose.ui:ui-test-junit4")
    debugImplementation("androidx.compose.ui:ui-test-manifest")

    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
}
