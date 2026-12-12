# Linux 版 App 的建置環境：Rust + Tauri 需要的 GTK／WebKit 函式庫，加上虛擬螢幕（啟動測試與截圖用）
FROM rust:1.100.1-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends \
      libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libayatana-appindicator3-dev libsoup-3.0-dev patchelf \
      xvfb xauth imagemagick dbus-x11 xdotool fonts-noto-cjk \
    && rm -rf /var/lib/apt/lists/*
