//! 全螢幕看圖（同 PinTT 網站的放大檢視）：黑底整張圖。
//!
//! - 兩指捏合／撐開縮放（依雙指中心縮放並同步平移）；雙擊切換 1x ↔ 2.5x
//! - 放大後單指即可任意拖曳移動看細節；1x 時左右滑換圖、上下滑關閉
//! - 點畫面左半／右半、兩側 ‹ › 可上一張／下一張；上方「＋／－」按鈕亦可逐步縮放
//! - 狀態放在 Root（蓋在所有畫面上面），畫面元素在 Root 的 render 裡組（見 lib.rs 的 viewer_el）

use std::rc::Rc;

/// 一張圖：（原網址, 顯示用的圖片網址）
pub type Item = (String, String);

/// 按鈕縮放的段位（同 PinTT 網站：100%..=600%）
pub const SCALES: [f32; 5] = [1.0, 1.5, 2.5, 4.0, 6.0];
pub const MIN_SCALE: f32 = 1.0;
pub const MAX_SCALE: f32 = 6.0;

pub struct Viewer {
    pub items: Rc<Vec<Item>>,
    pub index: usize,
    /// 目前縮放倍率（連續值，1.0..=6.0）
    pub scale: f32,
    /// 放大時的平移偏移（邏輯像素，相對於畫面中心）
    pub pan: (f32, f32),
    /// 這次手指拖了多遠（邏輯像素，x 與 y）：1x 時放開決定換圖或關閉
    pub drag: (f32, f32),
    /// 手指正按著拖動（放開後 GPUI 還會送一段慣性捲動，那段不算，不然一次滑動會換兩張）
    pub dragging: bool,
    /// 放大鏡模式（游標移到哪就放大檢視局部細節）
    pub loupe: bool,
    /// 目前游標在圖片區內的邏輯座標 (x, y)
    pub pointer: Option<(f32, f32)>,
    /// 滑鼠按住拖曳平移：(按下時游標, 按下時 pan, 是否已移動超過閾值)
    pub mouse_pan: Option<((f32, f32), (f32, f32), bool)>,
    /// 剛結束一次拖曳（避免放開滑鼠瞬間觸發 on_click 還原縮放）
    pub suppress_click: bool,
    /// 上一次點擊的時間與位置（判斷雙擊放大／還原）
    pub last_tap: Option<(std::time::Instant, (f32, f32))>,
    /// 打開的時間（淡入）
    pub opened: std::time::Instant,
}

/// 拖超過這麼遠才算滑動
pub const SWIPE: f32 = 60.0;

impl Viewer {
    pub fn new(items: Rc<Vec<Item>>, index: usize) -> Viewer {
        let index = index.min(items.len().saturating_sub(1));
        Viewer {
            items,
            index,
            scale: 1.0,
            pan: (0.0, 0.0),
            drag: (0.0, 0.0),
            dragging: false,
            loupe: false,
            pointer: None,
            mouse_pan: None,
            suppress_click: false,
            last_tap: None,
            opened: std::time::Instant::now(),
        }
    }

    pub fn current(&self) -> Option<&Item> {
        self.items.get(self.index)
    }

    pub fn zoomed(&self) -> bool {
        self.scale > 1.02
    }

    pub fn factor(&self) -> f32 {
        self.scale
    }

    pub fn clamp_pan(&mut self, viewport: (f32, f32)) {
        if !self.zoomed() {
            self.scale = 1.0;
            self.pan = (0.0, 0.0);
            return;
        }
        let max_x = ((viewport.0 * self.scale - viewport.0) * 0.5).max(0.0);
        let max_y = ((viewport.1 * self.scale - viewport.1) * 0.5).max(0.0);
        self.pan.0 = self.pan.0.clamp(-max_x, max_x);
        self.pan.1 = self.pan.1.clamp(-max_y, max_y);
    }

    /// 兩指縮放與平移：以 `focus`（視窗邏輯座標）為中心縮放 `factor` 倍，再疊加兩指中點位移 `delta`
    pub fn pinch(&mut self, factor: f32, focus: (f32, f32), delta: (f32, f32), viewport: (f32, f32)) {
        let old = self.scale;
        let new = (old * factor).clamp(MIN_SCALE, MAX_SCALE);
        let ratio = new / old;
        let fx = focus.0 - viewport.0 * 0.5;
        let fy = focus.1 - viewport.1 * 0.5;
        self.pan.0 = (self.pan.0 - fx) * ratio + fx + delta.0;
        self.pan.1 = (self.pan.1 - fy) * ratio + fy + delta.1;
        self.scale = new;
        self.dragging = false;
        self.drag = (0.0, 0.0);
        self.clamp_pan(viewport);
    }

    /// 放大後單指拖曳移動
    pub fn pan_by(&mut self, dx: f32, dy: f32, viewport: (f32, f32)) {
        if !self.zoomed() {
            return;
        }
        self.pan.0 += dx;
        self.pan.1 += dy;
        self.clamp_pan(viewport);
    }

    /// 雙擊：已放大就還原 1x，未放大就以點擊處為中心放大到 2.5x
    pub fn toggle_double_tap(&mut self, focus: (f32, f32), viewport: (f32, f32)) {
        if self.zoomed() {
            self.reset_zoom();
        } else {
            self.pinch(2.5, focus, (0.0, 0.0), viewport);
        }
    }

    pub fn reset_zoom(&mut self) {
        self.scale = 1.0;
        self.pan = (0.0, 0.0);
        self.mouse_pan = None;
        self.suppress_click = false;
    }

    /// 按鈕放大（+1）或縮小（-1）
    pub fn zoom(&mut self, by: i32, viewport: (f32, f32)) {
        let next = if by > 0 {
            SCALES.iter().copied().find(|&s| s > self.scale + 0.05).unwrap_or(MAX_SCALE)
        } else {
            SCALES.iter().rev().copied().find(|&s| s < self.scale - 0.05).unwrap_or(MIN_SCALE)
        };
        let ratio = next / self.scale;
        self.pan.0 *= ratio;
        self.pan.1 *= ratio;
        self.scale = next;
        self.clamp_pan(viewport);
    }

    /// 換到上一張（-1）或下一張（+1）；到底就不動。回傳有沒有換
    pub fn step(&mut self, by: i32) -> bool {
        let next = self.index as i64 + by as i64;
        if next < 0 || next >= self.items.len() as i64 {
            return false;
        }
        self.index = next as usize;
        self.reset_zoom();
        true
    }
}
