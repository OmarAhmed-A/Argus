//! The integration of a system without the Windows shell: the window is
//! GPUI's own, with no tray, taskbar monitor, hotkey or window picker.
use crate::{Options, native_runtime::Host};
use gpui_kit::{App, Window};

/// Marks the host's window as present: its handle is only an identity here.
pub(crate) fn attach_window(host: &Host, _options: &Options, _window: &mut Window, _cx: &mut App) {
    host.bind_window(crate::unsupported::Hwnd(std::ptr::dangling_mut()));
}

pub(crate) fn promote_probe(_host: &Host, _test: bool) {}

pub(crate) fn keep_on_top(_host: &Host, _on: bool) {}

pub(crate) fn supports_backdrop() -> bool {
    crate::shell::supports_mica()
}

pub(crate) fn is_dark(theme: crate::settings::Theme) -> bool {
    crate::shell::dark(theme)
}

pub(crate) fn system_motion() -> bool {
    crate::shell::animations_enabled()
}

/// Windows of other processes are not listed.
pub(crate) fn process_window(_pid: u32) -> Option<argus_core::app_windows::ProcessWindow> {
    None
}

pub(crate) fn window_state(_handle: isize) -> Option<argus_core::app_windows::WindowState> {
    None
}

pub(crate) fn start_window_picker(_host: &Host) {}

pub(crate) fn cancel_window_picker(_host: &Host) {}

pub(crate) fn double_click_time() -> std::time::Duration {
    std::time::Duration::from_millis(500)
}

pub(crate) const KERNEL_SENSORS_SUPPORTED: bool = false;

pub(crate) const INSTALLER_ARCH: &str = if cfg!(target_arch = "aarch64") {
    "arm64"
} else {
    "x64"
};

pub(crate) fn update_targets() -> [String; 2] {
    let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    [platform.clone(), format!("{platform}-nsis")]
}

/// A graphical session is not checked for: a missing display fails when GPUI
/// opens its window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NonInteractiveSession;

impl NonInteractiveSession {
    pub(crate) fn session_label(&self) -> String {
        "unknown".into()
    }

    pub(crate) fn station_flags_label(&self) -> String {
        "unavailable".into()
    }
}

impl std::fmt::Display for NonInteractiveSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no interactive session")
    }
}

pub(crate) fn require_interactive_desktop() -> Result<(), NonInteractiveSession> {
    Ok(())
}
