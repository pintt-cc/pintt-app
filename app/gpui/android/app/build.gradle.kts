// 建置：
//   1. cargo ndk -t arm64-v8a -t x86_64 -P 26 -o android/app/src/main/jniLibs build --release --lib   （在 app/gpui 執行）
//   2. gradlew assembleDebug -PgpuiMobileSrc=<gpui-mobile 原始碼的 src 資料夾>                         （在 app/gpui/android 執行）
//      gpui-mobile 的 Java 輔助類別（GpuiInputActivity、GpuiPlatformView、剪貼簿等）直接從它的原始碼編譯，
//      不複製進來；路徑用 cargo metadata 找（見 scripts 或建置腳本）。
// 試作期間的 applicationId 加上 .gpui，可以和 Tauri 版並存。
plugins {
    id("com.android.application")
}

android {
    namespace = "cc.pintt.app.gpui"
    compileSdk = 34

    defaultConfig {
        applicationId = "cc.pintt.app.gpui"
        minSdk = 26 // Vulkan 1.0 從 API 26 起是必備
        targetSdk = 34
        versionCode = 1
        versionName = "0.1.0"
        ndk {
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
        manifestPlaceholders["nativeLibraryName"] = "pintt_ui"
    }

    buildTypes {
        debug {
            isDebuggable = true
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }

    sourceSets {
        getByName("main") {
            jniLibs.srcDirs("src/main/jniLibs")
            // gpui-mobile 的 Java 類別（複製到 build/gpui-java，排除我們有修正版的檔）＋ 修正版
            java.srcDir(layout.buildDirectory.dir("gpui-java").get().asFile)
            java.srcDir("src/main/java-patched")
        }
    }

    packaging {
        jniLibs {
            keepDebugSymbols += listOf("*/arm64-v8a/libpintt_ui.so", "*/x86_64/libpintt_ui.so")
        }
    }

    lint {
        abortOnError = false
        checkReleaseBuilds = false
    }
}

// gpui-mobile 原始碼裡的 Java 類別：複製出來，排除 src/main/java-patched 裡已有修正版的檔
val gpuiMobileSrc = providers.gradleProperty("gpuiMobileSrc").orNull ?: error("需要 -PgpuiMobileSrc=<gpui-mobile/src>")
val syncGpuiJava by tasks.registering(Sync::class) {
    val crateSrc = file(gpuiMobileSrc)
    from(File(crateSrc, "android/java"))
    File(crateSrc, "packages")
        .listFiles { dir -> File(dir, "java").isDirectory }
        ?.sortedBy { it.name }
        ?.forEach { from(File(it, "java")) }
    exclude("dev/gpui/mobile/GpuiInputActivity.java")
    into(layout.buildDirectory.dir("gpui-java"))
}
tasks.named("preBuild") { dependsOn(syncGpuiJava) }

dependencies {
    // gpui-mobile 的 Java 輔助類別用到的 AndroidX（通知、啟動畫面、生物辨識、媒體控制）
    implementation("androidx.core:core:1.12.0")
    implementation("androidx.core:core-splashscreen:1.0.1")
    implementation("androidx.biometric:biometric:1.1.0")
    implementation("androidx.media:media:1.7.1")
}
