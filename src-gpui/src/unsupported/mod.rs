//! Stand-ins for the Windows-only host features, for systems that have none:
//! the same paths and signatures as the real modules, doing nothing. Only
//! what the portable modules call is here.
pub(crate) mod activation;
pub(crate) mod admin;
pub(crate) mod automation;
pub(crate) mod autostart;
pub(crate) mod instance;
pub(crate) mod memory_pressure;
pub(crate) mod packaging;
pub(crate) mod shell;
pub(crate) mod system_fonts;
pub(crate) mod ui_stall;
pub(crate) mod window_motion;
pub(crate) mod window_state;

/// Stands in for a native window handle (`HWND`): the host binds one
/// sentinel value for its main window, and nothing reads through it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hwnd(pub(crate) *mut std::ffi::c_void);

impl Default for Hwnd {
    fn default() -> Self {
        Self(std::ptr::null_mut())
    }
}

// SAFETY: the pointer is never dereferenced; it is only an identity.
unsafe impl Send for Hwnd {}
unsafe impl Sync for Hwnd {}
