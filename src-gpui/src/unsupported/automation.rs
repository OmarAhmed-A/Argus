//! AI client access runs over a Windows named pipe; there is none here.
use crate::native_runtime::Host;
use argus_app::automation::AccessStatus;

pub fn apply(_host: &Host, _on: bool) {}

pub fn shutdown() {}

pub fn status(_host: &Host) -> AccessStatus {
    AccessStatus::default()
}

pub fn run_mode(_identifier: &str) -> Option<i32> {
    None
}
