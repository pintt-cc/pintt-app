//! 全螢幕看圖的兩指縮放與雙指平移：
//! 在 Android 上包裝 `gpui::Platform`／`PlatformWindow::on_input`，當看圖模式開啟時攔截多點
//! `PlatformInput::Touch` 事件，計算兩指距離變化（縮放倍率）與兩指中心位移（平移），
//! 再送出一個觸發重繪的 `ScrollEvent` 交由 `Root` 內的 `Viewer` 套用。
//!
//! 不修改 `gpui` 或 `gpui-mobile`，也不依賴任何第三方 fork。

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug)]
pub struct PinchUpdate {
    pub scale_factor: f32,
    pub focus: (f32, f32),
    pub delta: (f32, f32),
}

static VIEWER_ACTIVE: AtomicBool = AtomicBool::new(false);
static RESUMED: AtomicBool = AtomicBool::new(false);
static QUEUE: Mutex<Vec<PinchUpdate>> = Mutex::new(Vec::new());

/// App 從背景回到前景時會設成 true，由 Root 取走並於背景靜默檢查連線
pub fn take_resumed() -> bool {
    RESUMED.swap(false, Ordering::AcqRel)
}

/// 告知多指攔截器目前是否正在全螢幕看圖
pub fn set_viewer_active(active: bool) {
    VIEWER_ACTIVE.store(active, Ordering::Release);
    if !active && let Ok(mut q) = QUEUE.lock() {
        q.clear();
    }
}

#[cfg(target_os = "android")]
pub fn viewer_active() -> bool {
    VIEWER_ACTIVE.load(Ordering::Acquire)
}

#[cfg(target_os = "android")]
pub fn push(u: PinchUpdate) {
    if let Ok(mut q) = QUEUE.lock() {
        q.push(u);
    }
}

pub fn drain() -> Vec<PinchUpdate> {
    match QUEUE.lock() {
        Ok(mut q) => std::mem::take(&mut *q),
        Err(_) => Vec::new(),
    }
}

#[allow(dead_code)]
#[derive(Debug)]
enum Action {
    Forward,
    Swallow,
    CancelPrimary(u64, f32, f32),
    Pinch(PinchUpdate),
}

#[allow(dead_code)]
#[derive(Default)]
struct PinchTracker {
    fingers: Vec<(u64, f32, f32)>,
    pinching: bool,
    suppress_until_empty: bool,
    prev_dist: f32,
    prev_mid: (f32, f32),
}

#[allow(dead_code)]
impl PinchTracker {
    fn reset(&mut self) {
        self.fingers.clear();
        self.pinching = false;
        self.suppress_until_empty = false;
        self.prev_dist = 0.0;
        self.prev_mid = (0.0, 0.0);
    }

    fn pair_metrics(&self) -> (f32, (f32, f32)) {
        let (_, x1, y1) = self.fingers[0];
        let (_, x2, y2) = self.fingers[1];
        let dx = x2 - x1;
        let dy = y2 - y1;
        ((dx * dx + dy * dy).sqrt(), ((x1 + x2) * 0.5, (y1 + y2) * 0.5))
    }

    fn on_touch(&mut self, id: u64, x: f32, y: f32, phase: gpui::TouchPhase) -> Action {
        match phase {
            gpui::TouchPhase::Started => {
                if let Some(f) = self.fingers.iter_mut().find(|f| f.0 == id) {
                    f.1 = x;
                    f.2 = y;
                } else {
                    self.fingers.push((id, x, y));
                }
                if self.fingers.len() >= 2 && !self.pinching {
                    self.pinching = true;
                    self.suppress_until_empty = true;
                    let (dist, mid) = self.pair_metrics();
                    self.prev_dist = dist;
                    self.prev_mid = mid;
                    let (p0, x0, y0) = self.fingers[0];
                    return Action::CancelPrimary(p0, x0, y0);
                }
                if self.suppress_until_empty { Action::Swallow } else { Action::Forward }
            }
            gpui::TouchPhase::Moved => {
                if let Some(f) = self.fingers.iter_mut().find(|f| f.0 == id) {
                    f.1 = x;
                    f.2 = y;
                }
                if self.pinching && self.fingers.len() >= 2 {
                    let (dist, mid) = self.pair_metrics();
                    let out = if self.prev_dist > 10.0 && dist > 10.0 {
                        let scale_factor = (dist / self.prev_dist).clamp(0.5, 2.0);
                        let delta = (mid.0 - self.prev_mid.0, mid.1 - self.prev_mid.1);
                        Action::Pinch(PinchUpdate { scale_factor, focus: mid, delta })
                    } else {
                        Action::Swallow
                    };
                    self.prev_dist = dist;
                    self.prev_mid = mid;
                    return out;
                }
                if self.suppress_until_empty { Action::Swallow } else { Action::Forward }
            }
            gpui::TouchPhase::Ended | gpui::TouchPhase::Cancelled => {
                self.fingers.retain(|f| f.0 != id);
                if self.fingers.len() < 2 {
                    self.pinching = false;
                }
                if self.suppress_until_empty {
                    if self.fingers.is_empty() {
                        self.suppress_until_empty = false;
                    }
                    Action::Swallow
                } else {
                    Action::Forward
                }
            }
        }
    }
}

#[cfg(target_os = "android")]
mod platform_wrap {
    use super::*;
    use anyhow::Result;
    use futures::channel::oneshot;
    use gpui::{
        Action as GpuiAction, ActivityGuard, AnyWindowHandle, BackgroundExecutor, Bounds, Capslock, ClipboardItem, CursorStyle, DispatchEventResult,
        ForegroundExecutor, GpuSpecs, Keymap, Menu, MenuItem, Modifiers, PathPromptOptions, Pixels, Platform, PlatformAtlas, PlatformDisplay,
        PlatformGestures, PlatformInput, PlatformInputHandler, PlatformKeyboardLayout, PlatformKeyboardMapper, PlatformTextSystem, PlatformWindow,
        Point, PromptButton, PromptLevel, RequestFrameOptions, Scene, ScrollDelta, ScrollEvent, ScrollSource, Size, Task, ThermalState, TouchEvent,
        TouchId, TouchPhase, WindowAppearance, WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowInsets, WindowParams,
        WindowVisibility, point, px,
    };
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::Arc;

    pub fn wrap(inner: Rc<dyn Platform>) -> Rc<dyn Platform> {
        Rc::new(PinchPlatform(inner))
    }

    struct PinchPlatform(Rc<dyn Platform>);

    impl Platform for PinchPlatform {
        fn platform_info(&self) -> gpui::PlatformInfo { self.0.platform_info() }
        fn on_displays_changed(&self, cb: Box<dyn FnMut() + 'static>) { self.0.on_displays_changed(cb) }
        fn gestures(&self) -> Option<Rc<dyn PlatformGestures>> { self.0.gestures() }
        fn background_executor(&self) -> BackgroundExecutor { self.0.background_executor() }
        fn foreground_executor(&self) -> ForegroundExecutor { self.0.foreground_executor() }
        fn text_system(&self) -> Arc<dyn PlatformTextSystem> { self.0.text_system() }
        fn run(&self, on_finish_launching: Box<dyn 'static + FnOnce()>) { self.0.run(on_finish_launching) }
        fn quit(&self) { self.0.quit() }
        fn restart(&self, binary_path: Option<PathBuf>, arguments: Vec<std::ffi::OsString>) { self.0.restart(binary_path, arguments) }
        fn activate(&self, ignoring_other_apps: bool) { self.0.activate(ignoring_other_apps) }
        fn hide(&self) { self.0.hide() }
        fn hide_other_apps(&self) { self.0.hide_other_apps() }
        fn unhide_other_apps(&self) { self.0.unhide_other_apps() }
        fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> { self.0.displays() }
        fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> { self.0.primary_display() }
        fn active_window(&self) -> Option<AnyWindowHandle> { self.0.active_window() }
        fn open_window(&self, handle: AnyWindowHandle, options: WindowParams) -> Result<Box<dyn PlatformWindow>> {
            let w = self.0.open_window(handle, options)?;
            Ok(Box::new(PinchWindow(w)))
        }
        fn window_appearance(&self) -> WindowAppearance { self.0.window_appearance() }
        fn open_url(&self, url: &str) { self.0.open_url(url) }
        fn on_open_urls(&self, callback: Box<dyn FnMut(Vec<String>)>) { self.0.on_open_urls(callback) }
        fn register_url_scheme(&self, url: &str) -> Task<Result<()>> { self.0.register_url_scheme(url) }
        fn prompt_for_paths(&self, options: PathPromptOptions) -> oneshot::Receiver<Result<Option<Vec<PathBuf>>>> { self.0.prompt_for_paths(options) }
        fn prompt_for_new_path(&self, directory: &Path, suggested_name: Option<&str>) -> oneshot::Receiver<Result<Option<PathBuf>>> {
            self.0.prompt_for_new_path(directory, suggested_name)
        }
        fn can_select_mixed_files_and_dirs(&self) -> bool { self.0.can_select_mixed_files_and_dirs() }
        fn reveal_path(&self, path: &Path) { self.0.reveal_path(path) }
        fn open_with_system(&self, path: &Path) { self.0.open_with_system(path) }
        fn on_quit(&self, callback: Box<dyn FnMut() -> bool>) { self.0.on_quit(callback) }
        fn on_system_wake(&self, callback: Box<dyn FnMut()>) { self.0.on_system_wake(callback) }
        fn on_system_sleep(&self, callback: Box<dyn FnMut()>) { self.0.on_system_sleep(callback) }
        fn hide_cursor_until_mouse_moves(&self) { self.0.hide_cursor_until_mouse_moves() }
        fn is_cursor_visible(&self) -> bool { self.0.is_cursor_visible() }
        fn on_reopen(&self, callback: Box<dyn FnMut()>) { self.0.on_reopen(callback) }
        fn set_menus(&self, menus: Vec<Menu>, keymap: &Keymap) { self.0.set_menus(menus, keymap) }
        fn set_dock_menu(&self, menu: Vec<MenuItem>, keymap: &Keymap) { self.0.set_dock_menu(menu, keymap) }
        fn on_app_menu_action(&self, callback: Box<dyn FnMut(&dyn GpuiAction)>) { self.0.on_app_menu_action(callback) }
        fn on_will_open_app_menu(&self, callback: Box<dyn FnMut()>) { self.0.on_will_open_app_menu(callback) }
        fn on_validate_app_menu_command(&self, callback: Box<dyn FnMut(&dyn GpuiAction) -> bool>) {
            self.0.on_validate_app_menu_command(callback)
        }
        fn thermal_state(&self) -> ThermalState { self.0.thermal_state() }
        fn on_thermal_state_change(&self, callback: Box<dyn FnMut()>) { self.0.on_thermal_state_change(callback) }
        fn prevent_idle_sleep(&self, reason: &str) -> Task<Result<ActivityGuard>> { self.0.prevent_idle_sleep(reason) }
        fn app_path(&self) -> Result<PathBuf> { self.0.app_path() }
        fn path_for_auxiliary_executable(&self, name: &str) -> Result<PathBuf> { self.0.path_for_auxiliary_executable(name) }
        fn set_cursor_style(&self, style: CursorStyle) { self.0.set_cursor_style(style) }
        fn should_auto_hide_scrollbars(&self) -> bool { self.0.should_auto_hide_scrollbars() }
        fn write_to_clipboard(&self, item: ClipboardItem) { self.0.write_to_clipboard(item) }
        fn read_from_clipboard(&self) -> Option<ClipboardItem> { self.0.read_from_clipboard() }
        fn write_credentials(&self, url: &str, username: &str, password: &[u8]) -> Task<Result<()>> {
            self.0.write_credentials(url, username, password)
        }
        fn read_credentials(&self, url: &str) -> Task<Result<Option<(String, Vec<u8>)>>> { self.0.read_credentials(url) }
        fn delete_credentials(&self, url: &str) -> Task<Result<()>> { self.0.delete_credentials(url) }
        fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> { self.0.keyboard_layout() }
        fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper> { self.0.keyboard_mapper() }
        fn on_keyboard_layout_change(&self, callback: Box<dyn FnMut()>) { self.0.on_keyboard_layout_change(callback) }
    }

    struct PinchWindow(Box<dyn PlatformWindow>);

    impl raw_window_handle::HasWindowHandle for PinchWindow {
        fn window_handle(&self) -> std::result::Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
            self.0.window_handle()
        }
    }

    impl raw_window_handle::HasDisplayHandle for PinchWindow {
        fn display_handle(&self) -> std::result::Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
            self.0.display_handle()
        }
    }

    impl PlatformWindow for PinchWindow {
        fn on_display_changed(&self, cb: Box<dyn FnMut() + 'static>) { self.0.on_display_changed(cb) }
        fn bounds(&self) -> Bounds<Pixels> { self.0.bounds() }
        fn is_maximized(&self) -> bool { self.0.is_maximized() }
        fn visibility(&self) -> WindowVisibility { self.0.visibility() }
        fn window_bounds(&self) -> WindowBounds { self.0.window_bounds() }
        fn content_size(&self) -> Size<Pixels> { self.0.content_size() }
        fn resize(&mut self, size: Size<Pixels>) { self.0.resize(size) }
        fn scale_factor(&self) -> f32 { self.0.scale_factor() }
        fn appearance(&self) -> WindowAppearance { self.0.appearance() }
        fn display(&self) -> Option<Rc<dyn PlatformDisplay>> { self.0.display() }
        fn mouse_position(&self) -> Point<Pixels> { self.0.mouse_position() }
        fn modifiers(&self) -> Modifiers { self.0.modifiers() }
        fn capslock(&self) -> Capslock { self.0.capslock() }
        fn set_input_handler(&mut self, input_handler: PlatformInputHandler) { self.0.set_input_handler(input_handler) }
        fn take_input_handler(&mut self) -> Option<PlatformInputHandler> { self.0.take_input_handler() }
        fn a11y_init(&self, callbacks: gpui::A11yCallbacks) { self.0.a11y_init(callbacks) }
        fn a11y_tree_update(&self, tree_update: gpui::accesskit::TreeUpdate) { self.0.a11y_tree_update(tree_update) }
        fn text_input_state_changed(&self, change: gpui::TextInputStateChange) { self.0.text_input_state_changed(change) }
        fn prompt(
            &self,
            level: PromptLevel,
            msg: &str,
            detail: Option<&str>,
            answers: &[PromptButton],
        ) -> Option<oneshot::Receiver<usize>> {
            self.0.prompt(level, msg, detail, answers)
        }
        fn activate(&self) { self.0.activate() }
        fn is_active(&self) -> bool { self.0.is_active() }
        fn is_hovered(&self) -> bool { self.0.is_hovered() }
        fn background_appearance(&self) -> WindowBackgroundAppearance { self.0.background_appearance() }
        fn set_title(&mut self, title: &str) { self.0.set_title(title) }
        fn set_background_appearance(&self, background: WindowBackgroundAppearance) { self.0.set_background_appearance(background) }
        fn minimize(&self) { self.0.minimize() }
        fn zoom(&self) { self.0.zoom() }
        fn toggle_fullscreen(&self) { self.0.toggle_fullscreen() }
        fn is_fullscreen(&self) -> bool { self.0.is_fullscreen() }
        fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>) { self.0.on_request_frame(callback) }
        fn on_input(&self, mut callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
            let mut tracker = PinchTracker::default();
            self.0.on_input(Box::new(move |event| {
                if !viewer_active() {
                    if !tracker.fingers.is_empty() || tracker.pinching || tracker.suppress_until_empty {
                        tracker.reset();
                    }
                    return callback(event);
                }
                if let PlatformInput::Touch(ref t) = event {
                    let action = tracker.on_touch(t.id.0, f32::from(t.position.x), f32::from(t.position.y), t.phase);
                    return match action {
                        Action::Forward => callback(event),
                        Action::Swallow => DispatchEventResult::default(),
                        Action::CancelPrimary(p0, x0, y0) => callback(PlatformInput::Touch(TouchEvent {
                            id: TouchId(p0),
                            phase: TouchPhase::Cancelled,
                            position: point(px(x0), px(y0)),
                            predicted_position: None,
                            force: None,
                        })),
                        Action::Pinch(u) => {
                            push(u);
                            // 送出一個零位移 ScrollEvent 通知 GPUI 立刻套用縮放與平移並重繪
                            callback(PlatformInput::Scroll(ScrollEvent {
                                position: point(px(u.focus.0), px(u.focus.1)),
                                delta: ScrollDelta::Pixels(point(px(0.0), px(0.0))),
                                modifiers: Modifiers::default(),
                                touch_phase: TouchPhase::Moved,
                                source: ScrollSource::Touch,
                            }))
                        }
                    };
                }
                callback(event)
            }));
        }
        fn on_active_status_change(&self, mut callback: Box<dyn FnMut(bool)>) {
            self.0.on_active_status_change(Box::new(move |active| {
                if active {
                    RESUMED.store(true, Ordering::Release);
                }
                callback(active);
            }));
        }
        fn on_visibility_change(&self, callback: Box<dyn FnMut(WindowVisibility)>) { self.0.on_visibility_change(callback) }
        fn on_hover_status_change(&self, callback: Box<dyn FnMut(bool)>) { self.0.on_hover_status_change(callback) }
        fn on_resize(&self, callback: Box<dyn FnMut(Size<Pixels>, f32)>) { self.0.on_resize(callback) }
        fn on_moved(&self, callback: Box<dyn FnMut()>) { self.0.on_moved(callback) }
        fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>) { self.0.on_should_close(callback) }
        fn on_hit_test_window_control(&self, callback: Box<dyn FnMut() -> Option<WindowControlArea>>) {
            self.0.on_hit_test_window_control(callback)
        }
        fn on_close(&self, callback: Box<dyn FnOnce()>) { self.0.on_close(callback) }
        fn on_appearance_changed(&self, callback: Box<dyn FnMut()>) { self.0.on_appearance_changed(callback) }
        fn insets(&self) -> WindowInsets { self.0.insets() }
        fn on_insets_changed(&self, callback: Box<dyn FnMut(WindowInsets)>) { self.0.on_insets_changed(callback) }
        fn frame_waker(&self) -> Option<Rc<dyn Fn()>> { self.0.frame_waker() }
        fn schedule_frame(&self) { self.0.schedule_frame() }
        fn draw(&self, scene: &Scene) { self.0.draw(scene) }
        fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> { self.0.sprite_atlas() }
        fn is_subpixel_rendering_supported(&self) -> bool { self.0.is_subpixel_rendering_supported() }
        fn gpu_specs(&self) -> Option<GpuSpecs> { self.0.gpu_specs() }
        fn update_ime_position(&self, bounds: Bounds<Pixels>) { self.0.update_ime_position(bounds) }
    }
}

#[cfg(target_os = "android")]
pub use platform_wrap::wrap;
