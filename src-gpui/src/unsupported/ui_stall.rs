//! The UI stall monitor reads Windows' message pump counters.
pub(crate) fn install() {}

pub(crate) fn checking<T>(check: impl FnOnce() -> T) -> T {
    check()
}
