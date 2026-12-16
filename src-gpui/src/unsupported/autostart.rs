use crate::native_runtime::Host;
use std::path::{Path, PathBuf};

fn unavailable() -> String {
    argus_core::tr!("host.unsupportedPlatform")
}

pub(crate) fn installed(_product: &str) -> Option<PathBuf> {
    None
}

pub fn running_as_copy() -> bool {
    false
}

pub fn enable_installed(_product: &str) -> Result<(), String> {
    Err(unavailable())
}

pub fn enable_admin(_app: &Host, _path: &Path) -> Result<(), String> {
    Err(unavailable())
}

pub fn enable_current(_product: &str) -> Result<(), String> {
    Err(unavailable())
}

pub fn enabled(_product: &str) -> bool {
    false
}

pub fn disable(_product: &str) -> Result<(), String> {
    Ok(())
}
