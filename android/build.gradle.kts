buildscript {
    dependencies { classpath("org.jetbrains.kotlin:kotlin-gradle-plugin:2.5.0") }
}

plugins {
    id("com.android.application") version "9.5.3"
    id("org.jetbrains.kotlin.plugin.compose") version "2.5.0"
}

val phone = "aarch64-linux-android"
val generated = layout.buildDirectory.dir("generated/bridge")
val version = Regex("""(?m)^version = "(\d+)\.(\d+)\.(\d+)"""").find(file("../Cargo.toml").readText())!!.groupValues.drop(1)
val key = System.getenv("ANDROID_KEY_FILE") // only there for a release, else this computer's test key signs
val target = File(System.getenv("CARGO_TARGET_DIR") ?: "$rootDir/../target")

android {
    namespace = "dev.audo.audo"
    compileSdk = 37
    ndkVersion = "28.2.13676358"
    defaultConfig {
        applicationId = "dev.audo.audo"
        minSdk = 29
        targetSdk = 37
        versionCode = version.fold(0) { code, part -> code * 100 + part.toInt() }
        versionName = version.joinToString(".")
        ndk { abiFilters += "arm64-v8a" } // shortcut: 64-bit phones only, add targets when someone has another one
    }
    buildFeatures { compose = true }
    if (key != null) signingConfigs.create("release") {
        storeFile = File(key)
        storePassword = System.getenv("ANDROID_KEY_PASSWORD")
        keyAlias = "audo"
        keyPassword = storePassword
    }
    buildTypes {
        release {
            signingConfig = signingConfigs[if (key != null) "release" else "debug"]
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "keep.pro")
        }
    }
    sourceSets["main"].apply {
        kotlin.directories.add(generated.get().dir("kotlin").asFile.path)
        jniLibs.directories.add(generated.get().dir("lib").asFile.path)
        assets.directories.add("$rootDir/../linux/assets") // the typeface, which all apps share
    }
    testOptions.unitTests {
        isIncludeAndroidResources = true
        all {
            it.systemProperty("jna.library.path", "$target/debug")
            it.systemProperty("robolectric.graphicsMode", "NATIVE")
            it.systemProperty("robolectric.pixelCopyRenderMode", "hardware")
            it.systemProperty("audo.server", "$target/debug/audo-server")
            it.environment("AUDO_TEST_DB", System.getenv("AUDO_TEST_DB") ?: "")
            it.environment("AUDO_SHOTS", System.getenv("AUDO_SHOTS") ?: "")
            it.environment("AUDO_BOOKS", System.getenv("AUDO_BOOKS") ?: "")
            it.maxHeapSize = "3g"
            it.testLogging.showStandardStreams = true
        }
    }
}

/** The core for this computer, which the tests use and the Kotlin side is generated from. */
val coreHere = tasks.register<Exec>("coreHere") {
    workingDir = file("..")
    commandLine("cargo", "build", "-p", "audo-bridge", "--features", "cli")
}

/** The sync server, for the tests. */
val serverHere = tasks.register<Exec>("serverHere") {
    workingDir = file("..")
    commandLine("cargo", "build", "-p", "audo-server")
}

val bindings = tasks.register<Exec>("bindings") {
    dependsOn(coreHere)
    workingDir = file("..")
    val library = "$target/debug/libaudo_bridge.so"
    inputs.file(library)
    outputs.dir(generated.map { it.dir("kotlin") })
    commandLine(
        "$target/debug/uniffi-bindgen", "generate", "--library", library, "--language", "kotlin", "--no-format",
        "--out-dir", generated.get().dir("kotlin").asFile.path,
    )
}

val coreForPhone = tasks.register<Exec>("coreForPhone") {
    workingDir = file("..")
    val tools = "${System.getenv("ANDROID_HOME")}/ndk/${android.ndkVersion}/toolchains/llvm/prebuilt/linux-x86_64/bin"
    environment("CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER", "$tools/${phone}29-clang")
    environment("CC_aarch64_linux_android", "$tools/${phone}29-clang")
    environment("AR_aarch64_linux_android", "$tools/llvm-ar")
    commandLine("cargo", "build", "--release", "-p", "audo-bridge", "--target", phone)
}

val placeCore = tasks.register<Copy>("placeCore") {
    dependsOn(coreForPhone)
    from("$target/$phone/release/libaudo_bridge.so")
    into(generated.map { it.dir("lib/arm64-v8a") })
}

tasks.named("preBuild") { dependsOn(bindings) }
tasks.withType<Test>().configureEach { dependsOn(serverHere) }
tasks.matching { it.name.matches(Regex("merge(Debug|Release)JniLibFolders")) }.configureEach { dependsOn(placeCore) }

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.09.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.media3:media3-exoplayer:1.11.2")
    implementation("androidx.media3:media3-session:1.11.2")
    implementation("net.java.dev.jna:jna:5.19.1@aar")

    testImplementation("net.java.dev.jna:jna:5.19.1")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.robolectric:robolectric:4.18.1")
    testImplementation("androidx.compose.ui:ui-test-junit4")
    testImplementation("androidx.test:core:1.7.0")
    debugImplementation("androidx.compose.ui:ui-test-manifest")
}
