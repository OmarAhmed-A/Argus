//! Device telemetry for Linux from sysfs and procfs (`HardwareSource`).

mod battery;
mod cpu;
mod disk;
mod gpu;
mod net;
mod sensors;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{CpuInfo, Hardware, MemoryInfo};
use crate::collector::HardwareSource;
use crate::gpu_process::GpuAdapters;
use crate::linux::procfs;

/// Seconds between two samples, if the gap is short enough for a rate.
pub(super) struct Interval(Option<Instant>);

impl Interval {
    pub(super) fn new() -> Self {
        Self(None)
    }

    pub(super) fn tick(&mut self) -> Option<f64> {
        const MAX_SECS: f64 = 35.0;
        let now = Instant::now();
        let secs = self
            .0
            .replace(now)
            .map(|at| now.saturating_duration_since(at).as_secs_f64());
        secs.filter(|s| *s > 0.0 && *s <= MAX_SECS)
    }
}

/// Bytes or ticks per second between two counter readings.
pub(super) fn per_second(now: u64, before: u64, secs: f64) -> u64 {
    (now.saturating_sub(before) as f64 / secs).round() as u64
}

/// Everything under a sysfs directory with the given name prefix.
pub(super) fn entries_with_prefix(dir: &str, prefix: &str) -> Vec<String> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = read
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with(prefix))
        .collect();
    names.sort_by_cached_key(|n| (n.len(), n.clone()));
    names
}

/// The `hwmon` directory whose chip is called `name`.
pub(super) fn hwmon_named(name: &str) -> Option<String> {
    entries_with_prefix("/sys/class/hwmon", "hwmon")
        .into_iter()
        .map(|d| format!("/sys/class/hwmon/{d}"))
        .find(|d| procfs::read_trimmed(&format!("{d}/name")).as_deref() == Some(name))
}

/// The hwmon directory of a device, if the driver registers one.
pub(super) fn device_hwmon(device: &str) -> Option<String> {
    for name in entries_with_prefix(device, "hwmon") {
        let path = format!("{device}/{name}");
        // Some drivers put it one level down, as `hwmon/hwmonN`.
        if std::path::Path::new(&format!("{path}/temp1_input")).exists() {
            return Some(path);
        }
        if let Some(inner) = entries_with_prefix(&path, "hwmon").first() {
            return Some(format!("{path}/{inner}"));
        }
    }
    None
}

pub struct LinuxHardwareTracker {
    cpu: Arc<CpuInfo>,
    sensors: sensors::Sensors,
    memory: Arc<MemoryInfo>,
    disks: disk::DiskTracker,
    nics: net::NicTracker,
    gpus: gpu::GpuTracker,
    batteries: battery::BatteryTracker,
}

impl LinuxHardwareTracker {
    pub fn new() -> Self {
        let cpu = Arc::new(cpu::cpu_info());
        let mut tracker = Self {
            sensors: sensors::Sensors::new(&cpu),
            cpu,
            memory: Arc::new(memory_info()),
            disks: disk::DiskTracker::new(),
            nics: net::NicTracker::new(),
            gpus: gpu::GpuTracker::new(),
            batteries: battery::BatteryTracker::new(),
        };
        // Baselines for the rates.
        tracker.read();
        tracker
    }

    fn read(&mut self) -> Hardware {
        let sensed = self.sensors.sample();
        Hardware {
            cpu: self.cpu.clone(),
            cpu_mhz: sensed.cpu_mhz,
            core_mhz: sensed.core_mhz,
            cpu_idle: Vec::new(),
            power: sensed.power,
            meter_power_origin: Default::default(),
            cpu_sensors: sensed.cpu_sensors,
            memory: self.memory.clone(),
            disks: self.disks.sample(),
            nics: self.nics.sample(),
            gpus: self.gpus.sample(),
            npus: Vec::new(),
            batteries: self.batteries.sample(),
        }
    }
}

impl Default for LinuxHardwareTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl HardwareSource for LinuxHardwareTracker {
    fn sample(&mut self, _busy_gpus: &[u64]) -> Hardware {
        self.read()
    }

    fn gpu_node_engine(&self, _luid: u64, _node: u32) -> Option<usize> {
        None
    }

    fn refresh_gpus(&mut self, _unknown: &HashSet<u64>) {
        self.gpus.refresh();
    }

    fn gpu_adapters(&self) -> GpuAdapters {
        self.gpus.adapters()
    }
}

/// Memory as the kernel knows it. The installed size and module details come
/// from the SMBIOS tables, which only root can read, so the installed size is
/// the total the kernel manages.
fn memory_info() -> MemoryInfo {
    let total = procfs::read_trimmed("/proc/meminfo")
        .and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("MemTotal:"))
                .and_then(|v| procfs::leading_u64(v.trim_start()))
        })
        .unwrap_or(0);
    MemoryInfo {
        installed: total * 1024,
        ..MemoryInfo::default()
    }
}

/// How long a slowly changing reading is reused.
pub(super) const SLOW: Duration = Duration::from_secs(2);
