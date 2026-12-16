//! Platform adapters own native window, activation and shell integration.
#[cfg(target_os = "windows")]
mod collation;
#[cfg(not(target_os = "windows"))]
mod other;
#[cfg(target_os = "windows")]
mod regional;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(not(target_os = "windows"))]
pub(crate) use other::*;
#[cfg(target_os = "windows")]
pub(crate) use windows::*;

/// Registers platform-specific collation and regional format providers with
/// `argus_view_logic`.
pub(crate) fn register_view_providers() {
    #[cfg(target_os = "windows")]
    {
        argus_view_logic::collation::set_provider(collation::Win32CollationProvider::default());
        argus_view_logic::regional::set_provider(regional::Win32RegionalProvider);
    }
}

/// Lowers the scheduling priority of the calling thread, for background work.
pub(crate) fn lower_current_thread_priority() {
    #[cfg(windows)]
    argus_core::privilege::lower_current_thread_priority();
}
