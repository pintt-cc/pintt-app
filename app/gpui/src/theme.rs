//! 顏色與字型。顏色只在這裡定義，畫面一律用這裡的名稱（同 Tauri 版 theme.css 的做法），
//! 換主題、深色模式才換得乾淨。

use gpui::{Rgba, WindowAppearance, rgb};

#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: Rgba,
    pub surface: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub line: Rgba,
    pub chip: Rgba,
    pub accent: Rgba,
    pub up: Rgba,
    pub down: Rgba,
    /// 連結、文章代碼
    pub link: Rgba,
}

impl Theme {
    /// 依設定的主題與強調色（跟系統時看系統的深淺色）
    pub fn for_appearance(a: WindowAppearance) -> Theme {
        use crate::settings::ThemeMode;
        let system_dark = matches!(a, WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let s = crate::settings::get();
        let mut t = match s.theme {
            ThemeMode::Light => Theme::light(),
            ThemeMode::Dark => Theme::dark(),
            ThemeMode::Black => Theme::black(),
            ThemeMode::System if system_dark => Theme::dark(),
            ThemeMode::System => Theme::light(),
        };
        t.accent = rgb(s.accent.hex(t.is_dark()));
        t
    }

    /// 依名稱穩定的柔和色盤（供看板圓形頭像、作者頭像、分類標籤使用）
    pub fn avatar_color(&self, seed: &str) -> Rgba {
        const DARK: [u32; 8] = [0x3b82f6, 0x10b981, 0xf59e0b, 0xec4899, 0x8b5cf6, 0x14b8a6, 0xf97316, 0x6366f1];
        const LIGHT: [u32; 8] = [0x2563eb, 0x059669, 0xd97706, 0xdb2777, 0x7c3aed, 0x0d9488, 0xea580c, 0x4f46e5];
        let mut h: u32 = 2166136261;
        for b in seed.bytes() {
            h ^= b.to_ascii_lowercase() as u32;
            h = h.wrapping_mul(16777619);
        }
        let palette = if self.is_dark() { &DARK } else { &LIGHT };
        rgb(palette[(h as usize) % palette.len()])
    }

    /// 深色主題目前是不是深色（圖片、狀態列要跟著）
    pub fn is_dark(&self) -> bool {
        self.bg.r < 0.5
    }

    /// 純黑（OLED 省電，保留卡片與區塊的細微層次）
    pub fn black() -> Theme {
        Theme {
            bg: rgb(0x000000),
            surface: rgb(0x0a0b0d),
            text: rgb(0xe6e8eb),
            muted: rgb(0x8a9099),
            line: rgb(0x1f2228),
            chip: rgb(0x181b20),
            accent: rgb(0xff6457),
            up: rgb(0xfacc15),
            down: rgb(0x4ade80),
            link: rgb(0x60a5fa),
        }
    }

    pub fn dark() -> Theme {
        Self::pick(true)
    }

    pub fn light() -> Theme {
        Self::pick(false)
    }

    fn pick(dark: bool) -> Theme {
        match dark {
            true => Theme {
                bg: rgb(0x121417),
                surface: rgb(0x1b1e23),
                text: rgb(0xe8eaed),
                muted: rgb(0x9aa0a6),
                line: rgb(0x2a2e35),
                chip: rgb(0x262a31),
                accent: rgb(0xff6b5a),
                up: rgb(0x5cc98a),
                down: rgb(0x8f97a3),
                link: rgb(0x6ea8ff),
            },
            false => Theme {
                bg: rgb(0xf6f7f9),
                surface: rgb(0xffffff),
                text: rgb(0x1d2025),
                muted: rgb(0x6b7280),
                line: rgb(0xe5e7eb),
                chip: rgb(0xeef0f3),
                accent: rgb(0xe0412e),
                up: rgb(0x1f9d55),
                down: rgb(0x6b7280),
                link: rgb(0x1a62d6),
            },
        }
    }
}

/// 中文介面用的字型：各平台系統內建的繁體中文字型
pub fn ui_font() -> &'static str {
    if cfg!(windows) {
        "Microsoft JhengHei UI"
    } else if cfg!(target_os = "macos") {
        "PingFang TC"
    } else {
        "Noto Sans CJK TC"
    }
}

/// 等寬字型（終端機）：各平台實際存在的字型名稱。GPUI 找不到字型會直接當掉，不能用「monospace」這種泛稱
pub fn mono_font() -> &'static str {
    if cfg!(windows) {
        "Consolas"
    } else if cfg!(target_os = "macos") || cfg!(target_os = "ios") {
        "Menlo"
    } else if cfg!(target_os = "android") {
        "Droid Sans Mono"
    } else {
        "DejaVu Sans Mono"
    }
}
