//! The Windows shell integration (tray icon, taskbar and desktop monitors,
//! flyouts, global hotkey) has no counterpart here. Everything answers as if
//! the shell offered nothing: no tray, no taskbar room, no displays to place
//! a monitor on.
use super::Hwnd;
use crate::native_runtime::Host;
use crate::sampler::WindowState;
use crate::settings::{Settings, TaskbarMonitor, Theme, Thresholds, ValueFormat};
use std::time::Duration;

pub(crate) use crate::tray_anchor::Anchor;
pub(crate) use argus_view_logic::taskbar_layout::{
    Group as TaskbarGroup, Look as TaskbarLook, Target as TaskbarTarget,
};

/// Opaque native window handle, as `shell::WindowHandle` on Windows.
#[derive(Clone, Copy)]
pub(crate) struct WindowHandle(pub(crate) Hwnd);

impl WindowHandle {
    pub(crate) fn raw(self) -> isize {
        self.0.0 as isize
    }
}

/// Where the taskbar monitor lies, as the settings page offers its offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reach {
    pub side: crate::settings::TaskbarPlace,
    pub vertical: bool,
    pub offset: u16,
    pub whole: Option<u16>,
    pub most: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TaskbarAdjust {
    Start,
    To(u16),
    By(i32),
    TestDrag(i32),
    End { keep: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TaskbarAdjusted {
    pub reach: Reach,
    pub cut: usize,
    pub moved: bool,
    pub held: bool,
    pub taskbar: isize,
}

pub(crate) fn window_title(_: &gpui_kit::gpui::Window) -> String {
    String::new()
}

pub(crate) fn test_tray_delay() -> Option<Duration> {
    None
}

pub(crate) fn taskbar_light() -> bool {
    false
}

pub(crate) fn taskbar_default_family() -> &'static str {
    ""
}

pub fn animations_enabled() -> bool {
    true
}

/// There is no system backdrop to show through: windows are opaque.
pub fn supports_mica() -> bool {
    false
}

/// The system's colour scheme, asked of the desktop settings once; light
/// where it does not say.
pub fn dark(theme: Theme) -> bool {
    static SYSTEM_DARK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    match theme {
        Theme::Dark => true,
        Theme::Light => false,
        Theme::System => *SYSTEM_DARK.get_or_init(|| {
            std::process::Command::new("gsettings")
                .args(["get", "org.gnome.desktop.interface", "color-scheme"])
                .output()
                .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).contains("prefer-dark"))
        }),
    }
}

pub fn apply_theme(_app: &Host, _theme: Theme) {}

pub fn apply_language(_app: &Host) {}

pub fn shutdown(_app: &Host) {}

pub fn apply_taskbar_monitor(_app: &Host, _monitor: &TaskbarMonitor) {}

pub fn set_test_taskbar_edge(_edge: &str) -> bool {
    false
}

pub fn set_test_taskbar_length(_length: Option<i32>) {}

pub fn taskbar_cut() -> Vec<String> {
    Vec::new()
}

pub fn taskbar_reach() -> Option<Reach> {
    None
}

pub fn taskbar_adjust(_ask: TaskbarAdjust) {}

pub fn taskbar_adjusted() -> Option<TaskbarAdjusted> {
    None
}

pub fn set_taskbar_readings(_groups: Vec<TaskbarGroup>, _format: ValueFormat) {}

pub fn taskbar_monitor_anchor() -> Option<Anchor> {
    None
}

pub fn taskbar_monitor_rect() -> Option<[i32; 4]> {
    None
}

pub fn taskbar_hovered() -> Option<(TaskbarTarget, Anchor)> {
    None
}

pub fn rest_on_test_taskbar(_target: TaskbarTarget) -> Option<(TaskbarTarget, Anchor)> {
    None
}

pub fn test_taskbar_panel_anchor() -> Option<Anchor> {
    None
}

pub fn set_test_taskbar_work(_height: Option<i32>) {}

pub fn set_test_taskbar_hover(_target: Option<TaskbarTarget>) {}

pub fn taskbar_lit() -> Option<(TaskbarTarget, [i32; 4], Vec<[i32; 4]>)> {
    None
}

pub fn desk_hovered() -> Option<(String, Anchor)> {
    None
}

pub fn desk_spot(_reading: &str) -> Option<Anchor> {
    None
}

pub fn desk_monitor_rect() -> Option<[i32; 4]> {
    None
}

pub fn cursor() -> [i32; 2] {
    [0, 0]
}

pub fn taskbar_monitor_on() -> Option<(String, bool)> {
    None
}

pub fn set_flyout_open(_open: bool) {}

pub(crate) fn flyout_open() -> bool {
    false
}

pub(crate) fn set_card_open(_open: bool) {}

pub fn set_desktop_monitor_shown(_shown: bool) {}

pub fn sampling_state(_hwnd: Hwnd) -> WindowState {
    WindowState::Shown
}

pub fn apply_thresholds(_thresholds: &Thresholds) {}

pub fn set_tray_reading(_cpu: f64, _memory: f64) {}

pub fn apply_tray(_settings: &Settings) {}

pub fn notify_update(_title: &str, _text: &str) {}

pub fn set_tray_update(_app: &Host, _version: Option<&str>) {}

pub fn clear_preview_painter() {}

pub fn taskbar_color(_light: bool) -> u32 {
    0
}

pub fn taskbar_preview(
    _groups: &[TaskbarGroup],
    _look: TaskbarLook,
    _family: &str,
    _light: bool,
    _scale: f32,
) -> Option<(u32, u32, Vec<u8>)> {
    None
}

pub fn mark_right_press() {}

pub fn right_press() -> Option<std::time::Instant> {
    None
}

pub fn tray_hover(_app: &Host, _rest: bool) {}

pub fn sample_anchor() -> Anchor {
    Anchor {
        icon: [0; 4],
        work: [0; 4],
        monitor: [0; 4],
        scale: 1.,
        overflow: None,
        aside: None,
    }
}

/// Opens `url` with the desktop's handler.
pub fn open_url(url: &str) -> Result<(), String> {
    std::process::Command::new("xdg-open")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| argus_core::os_message::io_error(&error))
}

/// The window is shown by GPUI itself; there is no tray to bring it back from.
pub fn show_main(_app: &Host) {}

pub(crate) fn show_task_manager(_app: &Host) {}

pub(crate) mod displays {
    /// A display of the desktop.
    #[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
    #[serde(rename_all = "camelCase", default)]
    pub struct Display {
        pub key: String,
        pub name: String,
        pub primary: bool,
        pub rect: [i32; 4],
        #[serde(skip)]
        pub monitor: isize,
    }

    impl Display {
        pub fn width(&self) -> i32 {
            self.rect[2] - self.rect[0]
        }

        pub fn height(&self) -> i32 {
            self.rect[3] - self.rect[1]
        }
    }

    pub fn displays() -> Vec<Display> {
        Vec::new()
    }

    pub fn set_test(_displays: Option<Vec<Display>>) {}
}

pub(crate) mod flyout {
    use super::WindowHandle;

    pub(crate) fn install(_window: &gpui_kit::gpui::Window) -> WindowHandle {
        WindowHandle(super::Hwnd::default())
    }

    pub(crate) fn set_passive(_passive: bool) {}

    pub(crate) fn set_alpha(_window: WindowHandle, _alpha: Option<u8>) {}

    pub(crate) fn place(_window: WindowHandle, _x: i32, _y: i32, _width: i32, _height: i32) {}

    pub(crate) fn move_to(_window: WindowHandle, _x: i32, _y: i32) {}

    pub(crate) fn activate(_window: WindowHandle) {}

    pub(crate) fn dismiss_on_foreground(_pair: Option<(WindowHandle, isize)>) {}

    pub(crate) fn hide(_window: WindowHandle) {}

    pub(crate) fn visible(_window: WindowHandle) -> bool {
        false
    }

    pub(crate) fn rect(_window: WindowHandle) -> [i32; 4] {
        [0; 4]
    }
}

pub(crate) mod desk {
    use super::WindowHandle;
    use crate::settings::DesktopMonitor;

    #[derive(Clone, Debug, PartialEq)]
    pub(crate) struct Spot {
        pub reading: String,
        pub rect: [i32; 4],
    }

    pub(crate) fn install(
        _window: &gpui_kit::gpui::Window,
    ) -> (WindowHandle, smol::channel::Receiver<()>) {
        (
            WindowHandle(super::Hwnd::default()),
            smol::channel::unbounded().1,
        )
    }

    pub(crate) fn reposition(_window: WindowHandle, _saved: Option<[i32; 2]>) -> bool {
        false
    }

    pub(crate) fn client_size(width: f32, height: f32, scale: f32) -> (i32, i32) {
        (
            (width * scale).round() as i32,
            (height * scale).round() as i32,
        )
    }

    pub fn origin(
        _position: Option<[i32; 2]>,
        _width: i32,
        _height: i32,
        _margin: i32,
    ) -> (i32, i32) {
        (0, 0)
    }

    pub fn work_width(_at: Option<(i32, i32)>) -> i32 {
        0
    }

    pub fn resized(x: i32, y: i32, _old_width: i32, _width: i32, _height: i32) -> (i32, i32) {
        (x, y)
    }

    pub(crate) fn on_screen(_window: WindowHandle) -> bool {
        false
    }

    pub(crate) fn show(
        _window: WindowHandle,
        _monitor: &DesktopMonitor,
        _x: i32,
        _y: i32,
        _width: i32,
        _height: i32,
    ) {
    }

    pub(crate) fn position(_window: WindowHandle) -> (i32, i32) {
        (0, 0)
    }

    pub(crate) fn visible(_window: WindowHandle) -> bool {
        false
    }

    pub(crate) fn set_spots(_spots: Vec<Spot>) {}

    pub(crate) fn spot_count() -> usize {
        0
    }
}

pub(crate) mod hotkey {
    use crate::hotkey::HotkeyError;
    use crate::native_runtime::Host;
    use crate::settings::Unsaved;

    pub struct HotkeyChange {
        pub unsaved: Unsaved,
        pub finish: HotkeyFinish,
    }

    pub struct HotkeyFinish;

    impl HotkeyFinish {
        pub fn run(
            self,
            _app: &Host,
            _saved: std::io::Result<()>,
        ) -> (Result<(), HotkeyError>, Option<Unsaved>) {
            (Ok(()), None)
        }
    }

    /// A global hotkey cannot be registered here: nothing is asked of it.
    fn refused() -> HotkeyError {
        HotkeyError::SaveFailed
    }

    pub fn error(_app: &Host) -> Option<HotkeyError> {
        None
    }

    pub fn set(_app: &Host, _text: &str) -> Result<HotkeyChange, HotkeyError> {
        Err(refused())
    }

    pub fn set_enabled(_app: &Host, _enabled: bool) -> Result<HotkeyChange, HotkeyError> {
        Err(refused())
    }

    pub fn suspend(_app: &Host) {}

    pub fn resume(_app: &Host) -> bool {
        false
    }
}
