# Android 版 App 的建置環境：Rust（四種 Android CPU）、Android SDK／NDK、Java 17、Tauri 命令列工具，
# 加上模擬器（x86_64 系統映像，需要主機的 /dev/kvm）做安裝與啟動測試。
FROM rust:1.100.1-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends \
      openjdk-17-jdk-headless unzip cmake ninja-build clang libpulse0 libnss3 libxcomposite1 libxcursor1 \
      libxdamage1 libxi6 libxtst6 libgl1 libglu1-mesa \
    && rm -rf /var/lib/apt/lists/*
ENV ANDROID_HOME=/opt/android-sdk
ENV NDK_HOME=/opt/android-sdk/ndk/27.2.12479018
ENV ANDROID_NDK_HOME=/opt/android-sdk/ndk/27.2.12479018
ENV PATH=$PATH:/opt/android-sdk/cmdline-tools/latest/bin:/opt/android-sdk/platform-tools:/opt/android-sdk/emulator
RUN mkdir -p $ANDROID_HOME/cmdline-tools && cd /tmp \
    && curl -fsSLo tools.zip https://dl.google.com/android/repository/commandlinetools-linux-11076708_latest.zip \
    && unzip -q tools.zip -d $ANDROID_HOME/cmdline-tools && mv $ANDROID_HOME/cmdline-tools/cmdline-tools $ANDROID_HOME/cmdline-tools/latest \
    && rm tools.zip \
    && yes | sdkmanager --licenses >/dev/null \
    && sdkmanager --install "platform-tools" "platforms;android-34" "build-tools;34.0.0" "ndk;27.2.12479018" \
         "emulator" "system-images;android-34;google_apis;x86_64" >/dev/null
RUN rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android \
    && cargo install tauri-cli --version "^2" --locked
