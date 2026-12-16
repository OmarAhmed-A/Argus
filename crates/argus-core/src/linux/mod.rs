//! The Linux collection backend: procfs and sysfs readers behind the same
//! source traits as the NT backend, so the collector, history and UI code
//! consume one data model.

pub(crate) mod actions;
mod cpu_stat;
mod meminfo;
mod process;
pub(crate) mod procfs;
mod sessions;
mod system;

use std::collections::{HashMap, HashSet};

use crate::collector::GpuSource;
use crate::gpu_process::{GpuAdapters, ProcessGpu};

pub use process::LinuxProcessTracker;
pub use system::LinuxSystemSource;

/// Per-process GPU usage has no unprivileged source on Linux (DRM `fdinfo`
/// is per open file and covers some drivers only), so the collector runs
/// without a GPU source; this type only names the slot.
pub struct NoGpuSource;

impl GpuSource for NoGpuSource {
    fn sample(&mut self) -> HashMap<u32, ProcessGpu> {
        HashMap::new()
    }

    fn memory_available(&self) -> [bool; 2] {
        [false, false]
    }

    fn unknown_adapters(&self) -> &HashSet<u64> {
        static NONE: std::sync::OnceLock<HashSet<u64>> = std::sync::OnceLock::new();
        NONE.get_or_init(HashSet::new)
    }

    fn set_adapters(&mut self, _adapters: GpuAdapters) {}
}
