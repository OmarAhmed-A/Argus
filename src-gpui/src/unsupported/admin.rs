use crate::help::Guided;
use crate::native_runtime::Host;
use argus_service::admin::Status;

/// An administrator start is a Windows feature.
pub fn route(_id: &str, _args: &[String]) -> bool {
    false
}

pub fn painted() {}

pub fn status(_app: &Host) -> Status {
    Status::default()
}

fn unavailable() -> Guided {
    argus_core::tr!("host.unsupportedPlatform").into()
}

pub fn set_mode(
    _app: &Host,
    _enabled: bool,
    _defer: bool,
    _repair: Option<bool>,
) -> Result<Status, Guided> {
    Err(unavailable())
}

pub fn apply_mode(_app: &Host) -> Result<(), Guided> {
    Ok(())
}
