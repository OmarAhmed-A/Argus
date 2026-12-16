//! Physical disks from `/proc/diskstats` and `/sys/block`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::{DiskInfo, DiskStats};
use super::{Interval, entries_with_prefix, per_second};
use crate::linux::procfs::{self, Reread};

/// Devices that are not disks the performance page lists.
const SKIPPED: &[&str] = &["loop", "ram", "zram", "dm-", "sr", "fd", "nbd"];
/// New disks (a USB stick) and mounts are looked for this often.
const RESCAN: Duration = Duration::from_secs(5);
/// A drive's temperature is asked for this often: on an NVMe it is a command.
const TEMPERATURE_EVERY: Duration = Duration::from_secs(10);

/// Cumulative counters of one `diskstats` line. Sectors are 512 bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Counters {
    pub reads: u64,
    pub read_sectors: u64,
    pub read_ms: u64,
    pub writes: u64,
    pub write_sectors: u64,
    pub write_ms: u64,
    pub busy_ms: u64,
}

pub(super) fn parse_line(line: &str) -> Option<(&str, Counters)> {
    let mut it = line.split_ascii_whitespace();
    let name = it.nth(2)?;
    let mut field = || it.next()?.parse::<u64>().ok();
    let reads = field()?;
    let _merged = field()?;
    let read_sectors = field()?;
    let read_ms = field()?;
    let writes = field()?;
    let _merged = field()?;
    let write_sectors = field()?;
    let write_ms = field()?;
    let _in_flight = field()?;
    let busy_ms = field()?;
    Some((
        name,
        Counters {
            reads,
            read_sectors,
            read_ms,
            writes,
            write_sectors,
            write_ms,
            busy_ms,
        },
    ))
}

struct Disk {
    name: String,
    info: Arc<DiskInfo>,
    prev: Option<Counters>,
    temperature: Option<Reread>,
    warning: Option<f32>,
    last_temperature: Option<(Instant, Option<f32>)>,
}

pub(super) struct DiskTracker {
    stats: Reread,
    disks: Vec<Disk>,
    interval: Interval,
    scanned: Option<Instant>,
    mounts: Reread,
}

impl DiskTracker {
    pub(super) fn new() -> Self {
        Self {
            stats: Reread::new("/proc/diskstats"),
            disks: Vec::new(),
            interval: Interval::new(),
            scanned: None,
            mounts: Reread::new("/proc/self/mountinfo"),
        }
    }

    pub(super) fn sample(&mut self) -> Vec<DiskStats> {
        let secs = self.interval.tick();
        if self.scanned.is_none_or(|at| at.elapsed() >= RESCAN) {
            self.scanned = Some(Instant::now());
            self.rescan();
        }
        let mut counters: HashMap<&str, Counters> = HashMap::new();
        if let Some(text) = self.stats.read() {
            counters.extend(text.lines().filter_map(parse_line));
        }
        self.disks
            .iter_mut()
            .map(|disk| {
                let now = counters.get(disk.name.as_str()).copied();
                let before = std::mem::replace(&mut disk.prev, now);
                let mut stats = DiskStats {
                    info: disk.info.clone(),
                    ..DiskStats::default()
                };
                if let (Some(now), Some(before), Some(secs)) = (now, before, secs) {
                    stats.read =
                        Some(per_second(now.read_sectors, before.read_sectors, secs) * 512);
                    stats.write =
                        Some(per_second(now.write_sectors, before.write_sectors, secs) * 512);
                    let busy = now.busy_ms.saturating_sub(before.busy_ms) as f64;
                    stats.active = Some((busy / (secs * 1000.0) * 100.0).min(100.0) as f32);
                    let ios = (now.reads + now.writes).saturating_sub(before.reads + before.writes);
                    let wait = (now.read_ms + now.write_ms)
                        .saturating_sub(before.read_ms + before.write_ms);
                    stats.response_ms = Some(if ios == 0 {
                        0.0
                    } else {
                        wait as f32 / ios as f32
                    });
                }
                disk.read_temperature(&mut stats);
                stats
            })
            .collect()
    }

    /// Lists the disks again and rebuilds an entry only when what it shows changed.
    fn rescan(&mut self) {
        let mounts = self.mounts.read().map(volumes_by_disk).unwrap_or_default();
        let mut names: Vec<String> = std::fs::read_dir("/sys/block")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| !SKIPPED.iter().any(|p| n.starts_with(p)))
            .filter(|n| procfs::read_u64(&format!("/sys/block/{n}/size")).unwrap_or(0) > 0)
            .collect();
        names.sort_by_cached_key(|n| (n.len(), n.clone()));
        let mut old: HashMap<String, Disk> =
            self.disks.drain(..).map(|d| (d.name.clone(), d)).collect();
        for (index, name) in names.into_iter().enumerate() {
            let volumes = mounts.get(&name).cloned().unwrap_or_default();
            let mut disk = match old.remove(&name) {
                Some(disk) => disk,
                None => Disk::new(&name, index as u32, &volumes),
            };
            if disk.info.volumes != volumes || disk.info.index != index as u32 {
                let mut info = (*disk.info).clone();
                info.volumes = volumes;
                info.index = index as u32;
                disk.info = Arc::new(info);
            }
            self.disks.push(disk);
        }
    }
}

impl Disk {
    fn new(name: &str, index: u32, volumes: &[String]) -> Self {
        let dir = format!("/sys/block/{name}");
        let device = format!("{dir}/device");
        let read = |f: &str| procfs::read_trimmed(&format!("{dir}/{f}"));
        let model = procfs::read_trimmed(&format!("{device}/model")).unwrap_or_default();
        let serial = procfs::read_trimmed(&format!("{device}/serial"));
        let rotational = read("queue/rotational").map(|v| v == "1");
        let link = std::fs::read_link(&dir)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let hwmon = (rotational == Some(false))
            .then(|| super::device_hwmon(&device))
            .flatten();
        Self {
            name: name.to_owned(),
            info: Arc::new(DiskInfo {
                index,
                history_id: serial.map_or_else(|| name.to_owned(), |s| format!("{model}_{s}")),
                model,
                size: read("size")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0)
                    * 512,
                bus: bus_of(name, &link),
                ssd: rotational.map(|r| !r),
                removable: read("removable").is_some_and(|v| v == "1"),
                volumes: volumes.to_vec(),
            }),
            prev: None,
            warning: hwmon
                .as_deref()
                .and_then(|h| procfs::read_u64(&format!("{h}/temp1_max")))
                .map(|m| m as f32 / 1000.0),
            temperature: hwmon.map(|h| Reread::new(format!("{h}/temp1_input"))),
            last_temperature: None,
        }
    }

    fn read_temperature(&mut self, stats: &mut DiskStats) {
        let Some(file) = self.temperature.as_mut() else {
            return;
        };
        if self
            .last_temperature
            .is_none_or(|(at, _)| at.elapsed() >= TEMPERATURE_EVERY)
        {
            let value = file
                .read()
                .and_then(|t| t.trim().parse::<i64>().ok())
                .map(|m| m as f32 / 1000.0);
            self.last_temperature = Some((Instant::now(), value));
        }
        stats.temperature = self.last_temperature.and_then(|(_, v)| v);
        stats.temperature_warning = self.warning.filter(|_| stats.temperature.is_some());
    }
}

/// The bus from the device name and its sysfs path.
fn bus_of(name: &str, link: &str) -> &'static str {
    if name.starts_with("nvme") {
        "nvme"
    } else if name.starts_with("mmcblk") {
        "mmc"
    } else if name.starts_with("vd") || name.starts_with("xvd") {
        "virtual"
    } else if name.starts_with("md") {
        "raid"
    } else if link.contains("/usb") {
        "usb"
    } else if link.contains("/ata") {
        "sata"
    } else if name.starts_with("sd") || name.starts_with("hd") {
        "scsi"
    } else {
        "other"
    }
}

/// Mount points per whole-disk name, from `/proc/self/mountinfo`.
fn volumes_by_disk(text: &str) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for line in text.lines() {
        let Some((mount, source)) = parse_mount(line) else {
            continue;
        };
        for disk in backing_disks(&source, 0) {
            let list = out.entry(disk).or_default();
            if !list.contains(&mount) {
                list.push(mount.clone());
            }
        }
    }
    out
}

/// The mount point and device of a `mountinfo` line, for block devices.
pub(super) fn parse_mount(line: &str) -> Option<(String, String)> {
    let (head, tail) = line.split_once(" - ")?;
    let mount = head.split(' ').nth(4)?;
    let source = tail.split(' ').nth(1)?;
    source
        .starts_with("/dev/")
        .then(|| (unescape(mount), source.to_owned()))
}

/// `\040` and the other octal escapes of mount paths.
fn unescape(path: &str) -> String {
    let b = path.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && let Some(digits) = path.get(i + 1..i + 4)
            && let Ok(byte) = u8::from_str_radix(digits, 8)
        {
            out.push(byte);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The whole disks under a device node: a partition belongs to its disk, a
/// device-mapper or RAID device to the disks of its slaves.
fn backing_disks(device: &str, depth: u8) -> Vec<String> {
    let Ok(real) = std::fs::canonicalize(device) else {
        return Vec::new();
    };
    let Some(name) = real.file_name().and_then(|n| n.to_str()) else {
        return Vec::new();
    };
    let sys = format!("/sys/class/block/{name}");
    let slaves = entries_with_prefix(&format!("{sys}/slaves"), "");
    if !slaves.is_empty() && depth < 3 {
        return slaves
            .iter()
            .flat_map(|s| backing_disks(&format!("/dev/{s}"), depth + 1))
            .collect();
    }
    if std::path::Path::new(&format!("{sys}/partition")).exists() {
        // `/sys/class/block/<part>` resolves to `.../<disk>/<part>`.
        return std::fs::canonicalize(&sys)
            .ok()
            .and_then(|p| {
                p.parent()
                    .and_then(|d| d.file_name())
                    .map(|d| d.to_string_lossy().into_owned())
            })
            .into_iter()
            .collect();
    }
    vec![name.to_owned()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diskstats_lines_give_cumulative_counters() {
        let line = "259 0 nvme0n1 1000 5 20000 300 2000 7 40000 900 0 1200 1300 0 0 0 0 0 0";
        let (name, c) = parse_line(line).unwrap();
        assert_eq!(name, "nvme0n1");
        assert_eq!((c.reads, c.read_sectors, c.read_ms), (1000, 20000, 300));
        assert_eq!((c.writes, c.write_sectors, c.write_ms), (2000, 40000, 900));
        assert_eq!(c.busy_ms, 1200);
        assert!(parse_line("8 0 sda 1 2").is_none());
    }

    #[test]
    fn mountinfo_gives_mount_point_and_block_device_only() {
        let line = "36 35 259:2 / /mnt/My\\040Disk rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw";
        assert_eq!(
            parse_mount(line),
            Some(("/mnt/My Disk".into(), "/dev/nvme0n1p2".into()))
        );
        assert!(parse_mount("22 1 0:20 / /proc rw - proc proc rw").is_none());
    }

    #[test]
    fn bus_follows_the_name_then_the_sysfs_path() {
        assert_eq!(bus_of("nvme0n1", ""), "nvme");
        assert_eq!(
            bus_of(
                "sda",
                "../devices/pci0000:00/usb1/1-1/host6/target6/block/sda"
            ),
            "usb"
        );
        assert_eq!(
            bus_of("sda", "../devices/pci0000:00/ata1/host0/block/sda"),
            "sata"
        );
        assert_eq!(bus_of("vda", ""), "virtual");
    }

    #[test]
    fn this_machine_samples_its_disks_twice() {
        let mut t = DiskTracker::new();
        t.sample();
        std::thread::sleep(Duration::from_millis(30));
        let disks = t.sample();
        for d in &disks {
            assert!(d.info.size > 0);
            assert!(d.active.is_none_or(|a| (0.0..=100.0).contains(&a)));
        }
    }
}
