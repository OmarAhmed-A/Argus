//! Processor clocks, power and temperature from cpufreq, powercap and hwmon.

use std::time::Instant;

use super::super::{CoreTemperature, CpuInfo, CpuPower, CpuSensors, SensorState};
use super::{Interval, SLOW, hwmon_named};
use crate::linux::procfs::{self, Reread};

/// What one tick of sensors gives.
#[derive(Default)]
pub(super) struct Sensed {
    pub cpu_mhz: Option<u32>,
    pub core_mhz: Vec<u32>,
    pub power: CpuPower,
    pub cpu_sensors: Option<CpuSensors>,
}

/// One RAPL energy counter (microjoules, wrapping at `range`).
struct Energy {
    file: Reread,
    range: u64,
    prev: Option<u64>,
}

impl Energy {
    fn open(dir: &str) -> Option<Self> {
        let mut file = Reread::new(format!("{dir}/energy_uj"));
        // Root-only on kernels that closed the side channel.
        file.read()?.trim().parse::<u64>().ok()?;
        Some(Self {
            file,
            range: procfs::read_u64(&format!("{dir}/max_energy_range_uj")).unwrap_or(u64::MAX),
            prev: None,
        })
    }

    /// Watts over the last `secs`.
    fn watts(&mut self, secs: Option<f64>) -> Option<f32> {
        let now: u64 = self.file.read()?.trim().parse().ok()?;
        let before = self.prev.replace(now)?;
        Some((counter_delta(now, before, self.range) as f64 / 1e6 / secs?) as f32)
    }
}

/// Microjoules between two readings of a counter that wraps at `range`.
fn counter_delta(now: u64, before: u64, range: u64) -> u64 {
    if now >= before {
        now - before
    } else {
        range.saturating_sub(before).saturating_add(now)
    }
}

struct Temperature {
    /// Label of the input: `Package id 0`, `Core 4`, `Tctl`, ...
    label: String,
    file: Reread,
}

pub(super) struct Sensors {
    clocks: Vec<Reread>,
    package: Vec<Energy>,
    cores: Option<Energy>,
    graphics: Option<Energy>,
    memory: Option<Energy>,
    interval: Interval,
    temperatures: Vec<Temperature>,
    /// The `core_id` of each logical processor, to match `Core N` labels.
    core_ids: Vec<Option<u32>>,
    thread_core: Vec<(u16, u8)>,
    cached: Option<(Instant, Option<CpuSensors>)>,
}

impl Sensors {
    pub(super) fn new(cpu: &CpuInfo) -> Self {
        let clocks = (0..cpu.logical as usize)
            .map(|i| {
                Reread::new(format!(
                    "/sys/devices/system/cpu/cpu{i}/cpufreq/scaling_cur_freq"
                ))
            })
            .collect();
        let packages: Vec<String> =
            super::entries_with_prefix("/sys/class/powercap", "intel-rapl:")
                .into_iter()
                .filter(|n| n.matches(':').count() == 1)
                .map(|n| format!("/sys/class/powercap/{n}"))
                .collect();
        let domain = |wanted: &str| {
            let first = packages.first()?;
            super::entries_with_prefix(
                "/sys/class/powercap",
                &format!("{}:", &first[first.rfind('/')? + 1..]),
            )
            .into_iter()
            .map(|n| format!("/sys/class/powercap/{n}"))
            .find(|d| procfs::read_trimmed(&format!("{d}/name")).as_deref() == Some(wanted))
            .and_then(|d| Energy::open(&d))
        };
        let temperatures = ["coretemp", "k10temp", "zenpower"]
            .iter()
            .find_map(|chip| hwmon_named(chip))
            .map(|dir| open_temperatures(&dir))
            .unwrap_or_default();
        let core_ids: Vec<Option<u32>> = (0..cpu.logical)
            .map(|i| {
                procfs::read_u64(&format!("/sys/devices/system/cpu/cpu{i}/topology/core_id"))
                    .map(|v| v as u32)
            })
            .collect();
        Self {
            clocks,
            package: packages.iter().filter_map(|d| Energy::open(d)).collect(),
            cores: domain("core"),
            graphics: domain("uncore"),
            memory: domain("dram"),
            interval: Interval::new(),
            temperatures,
            core_ids,
            thread_core: cpu.threads.iter().map(|t| (t.group, t.processor)).collect(),
            cached: None,
        }
    }

    pub(super) fn sample(&mut self) -> Sensed {
        let secs = self.interval.tick();
        let core_mhz: Vec<u32> = self
            .clocks
            .iter_mut()
            .map(|f| {
                f.read()
                    .and_then(|t| t.trim().parse::<u64>().ok())
                    .map_or(0, |khz| (khz / 1000) as u32)
            })
            .collect();
        let known: Vec<u32> = core_mhz.iter().copied().filter(|m| *m > 0).collect();
        let cpu_mhz = (!known.is_empty()).then(|| {
            (known.iter().map(|m| u64::from(*m)).sum::<u64>() / known.len() as u64) as u32
        });
        let mut package = None;
        for energy in &mut self.package {
            if let Some(w) = energy.watts(secs) {
                *package.get_or_insert(0.0) += w;
            }
        }
        let power = CpuPower {
            package,
            cores: self.cores.as_mut().and_then(|e| e.watts(secs)),
            graphics: self.graphics.as_mut().and_then(|e| e.watts(secs)),
            memory: self.memory.as_mut().and_then(|e| e.watts(secs)),
        };
        // Reading a core temperature makes the kernel query that core, so the
        // values are refreshed less often than the clocks.
        if self
            .cached
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() >= SLOW)
        {
            let sensors = self.read_temperatures(power.package);
            self.cached = Some((Instant::now(), sensors));
        }
        let mut cpu_sensors = self.cached.as_ref().and_then(|(_, s)| s.clone());
        if let Some(s) = cpu_sensors.as_mut() {
            s.package_watts = power.package;
        }
        Sensed {
            cpu_mhz,
            core_mhz,
            power,
            cpu_sensors,
        }
    }

    fn read_temperatures(&mut self, watts: Option<f32>) -> Option<CpuSensors> {
        if self.temperatures.is_empty() {
            return None;
        }
        let mut sensors = CpuSensors {
            state: SensorState::Ready,
            package_watts: watts,
            ..CpuSensors::default()
        };
        for t in &mut self.temperatures {
            let Some(celsius) = t.file.read().and_then(|v| v.trim().parse::<i64>().ok()) else {
                continue;
            };
            let celsius = celsius as f32 / 1000.0;
            match t.label.as_str() {
                l if l.starts_with("Package id") || l == "Tdie" => {
                    sensors.package_celsius.get_or_insert(celsius);
                }
                "Tctl" => sensors.control_celsius = Some(celsius),
                l => {
                    if let Some(id) = l.strip_prefix("Core ").and_then(|n| n.parse::<u32>().ok())
                        && let Some(i) = self.core_ids.iter().position(|c| *c == Some(id))
                        && let Some(&(group, processor)) = self.thread_core.get(i)
                    {
                        sensors.core_temperatures.push(CoreTemperature {
                            group,
                            processor,
                            celsius,
                        });
                    }
                }
            }
        }
        (sensors.package_celsius.is_some()
            || sensors.control_celsius.is_some()
            || !sensors.core_temperatures.is_empty())
        .then_some(sensors)
    }
}

fn open_temperatures(dir: &str) -> Vec<Temperature> {
    super::entries_with_prefix(dir, "temp")
        .into_iter()
        .filter_map(|n| n.strip_suffix("_input").map(str::to_owned))
        .filter_map(|stem| {
            let label = procfs::read_trimmed(&format!("{dir}/{stem}_label"))?;
            Some(Temperature {
                label,
                file: Reread::new(format!("{dir}/{stem}_input")),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn energy_counters_wrap_at_their_range() {
        assert_eq!(counter_delta(150, 100, 1000), 50);
        assert_eq!(counter_delta(100, 900, 1000), 200);
    }

    #[test]
    fn this_machine_gives_a_clock_per_processor_or_none() {
        let cpu = super::super::cpu::cpu_info();
        let mut s = Sensors::new(&cpu);
        let sensed = s.sample();
        assert_eq!(sensed.core_mhz.len(), cpu.logical as usize);
    }
}
