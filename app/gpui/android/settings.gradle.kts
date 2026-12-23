// PinTT 的 Android 打包專案：只把 Rust 編好的 libpintt_ui.so（cargo-ndk）包成 APK，畫面都在 Rust（GPUI）。
pluginManagement {
    repositories {
        google()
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

rootProject.name = "PinTT"
include(":app")
