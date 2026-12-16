//! System-wide counters from `/proc` (`SystemSource` for Linux).

use super::cpu_stat::{self, CpuTimes};
use super::meminfo::{self, MemInfo};
use super::procfs::{self, Reread};
use super::sessions::SessionLister;
use crate::collector::SystemSource;
use crate::sessions::LogonSession;
use crate::system::{CompressionStore, MemoryLists, SystemStats};

pub struct LinuxSystemSource {
    stat: Reread,
    meminfo: Reread,
    file_nr: Reread,
    total: CpuTimes,
    cores: Vec<CpuTimes>,
    prev_total: Option<CpuTimes>,
    prev_cores: Vec<CpuTimes>,
    logical: u32,
    zram: Vec<Reread>,
    compression: Option<CompressionStore>,
    sessions: SessionLister,
}

impl LinuxSystemSource {
    pub fn new() -> Self {
        let mut source = Self {
            stat: Reread::new("/proc/stat"),
            meminfo: Reread::new("/proc/meminfo"),
            file_nr: Reread::new("/proc/sys/fs/file-nr"),
            total: CpuTimes::default(),
            cores: Vec::new(),
            prev_total: None,
            prev_cores: Vec::new(),
            logical: 0,
            zram: zram_devices(),
            compression: None,
            sessions: SessionLister::new(),
        };
        // The first reading is the baseline of the first interval.
        source.read_cpu();
        source
    }

    fn read_cpu(&mut self) {
        if let Some(text) = self.stat.read() {
            cpu_stat::parse(text, &mut self.total, &mut self.cores);
            self.logical = self.cores.len().max(1) as u32;
        }
    }
}

impl Default for LinuxSystemSource {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemSource for LinuxSystemSource {
    fn sample(&mut self) -> SystemStats {
        self.read_cpu();
        let mut stats = SystemStats {
            logical_cpus: self.logical,
            uptime_ms: procfs::uptime_ms(),
            ..SystemStats::default()
        };
        // Per-processor figures stay unknown while the processor set changed.
        let comparable = self.prev_cores.len() == self.cores.len();
        if let Some((busy, kernel)) = self
            .prev_total
            .and_then(|before| self.total.usage_since(&before))
        {
            stats.cpu = busy;
            stats.cpu_kernel = kernel;
        }
        for (i, now) in self.cores.iter().enumerate() {
            let usage = comparable
                .then(|| now.usage_since(&self.prev_cores[i]))
                .flatten();
            stats.cores.push(usage.map(|u| u.0));
            stats.core_kernel.push(usage.map(|u| u.1));
        }
        self.prev_total = Some(self.total);
        self.prev_cores.clone_from(&self.cores);

        if let Some(text) = self.meminfo.read() {
            fill_memory(&mut stats, &meminfo::parse(text));
        }
        // Allocated file handles, system-wide: the first of three numbers.
        stats.handle_count = self
            .file_nr
            .read()
            .and_then(|t| procfs::leading_u64(t.trim_start()))
            .unwrap_or(0)
            .min(u32::MAX as u64) as u32;
        self.compression =
            self.zram
                .iter_mut()
                .filter_map(zram_store)
                .reduce(|a, b| CompressionStore {
                    data: a.data + b.data,
                    compressed: a.compressed + b.compressed,
                    working_set: a.working_set + b.working_set,
                    pid: 0,
                });
        stats
    }

    fn logical_cpus(&self) -> u32 {
        self.logical
    }

    fn precise_idle_fraction(&self) -> Option<f64> {
        None
    }

    fn compression_store(&self) -> Option<CompressionStore> {
        self.compression
    }

    fn sessions(&mut self) -> Vec<LogonSession> {
        self.sessions.list()
    }
}

/// Memory as the performance page shows it. Where Windows has a commit
/// charge against RAM plus page file, Linux gets the equivalent from RAM plus
/// swap in use: the kernel's own `Committed_AS` has no meaningful limit under
/// the default heuristic overcommit.
fn fill_memory(stats: &mut SystemStats, m: &MemInfo) {
    stats.mem_total = m.total;
    stats.mem_available = m.available.min(m.total);
    stats.mem_used = m.total - stats.mem_available;
    stats.cached = m.cached + m.buffers;
    stats.commit_limit = m.total + m.swap_total;
    stats.commit_used = stats.mem_used + (m.swap_total - m.swap_free.min(m.swap_total));
    let modified = m.dirty + m.writeback;
    let standby = (m.cached + m.buffers).saturating_sub(modified);
    stats.memory_lists = (modified + standby + m.free <= m.total).then_some(MemoryLists {
        modified,
        standby,
        free: m.free,
    });
    // Slab the kernel can give back counts as paged, the rest as non-paged.
    stats.kernel_paged = m.slab_reclaimable;
    stats.kernel_nonpaged = m.slab_unreclaimable + m.kernel_stack + m.page_tables;
}

fn zram_devices() -> Vec<Reread> {
    let Ok(dir) = std::fs::read_dir("/sys/block") else {
        return Vec::new();
    };
    dir.flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("zram"))
        .map(|e| Reread::new(format!("{}/mm_stat", e.path().display())))
        .collect()
}

/// `mm_stat`: original size, compressed size, memory used, then limits.
fn zram_store(file: &mut Reread) -> Option<CompressionStore> {
    let mut it = file.read()?.split_ascii_whitespace();
    let data: u64 = it.next()?.parse().ok()?;
    let _compressed: u64 = it.next()?.parse().ok()?;
    let used: u64 = it.next()?.parse().ok()?;
    (data > 0).then_some(CompressionStore {
        pid: 0,
        working_set: used,
        data,
        // Equal to the resident size, so the stored size reads as the original data.
        compressed: used.max(1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_in_use_is_what_is_not_available() {
        let m = meminfo::parse(
            "MemTotal: 1000 kB\nMemFree: 100 kB\nMemAvailable: 600 kB\nBuffers: 50 kB\n\
             Cached: 400 kB\nDirty: 10 kB\nSwapTotal: 200 kB\nSwapFree: 150 kB\n",
        );
        let mut s = SystemStats::default();
        fill_memory(&mut s, &m);
        assert_eq!(s.mem_used, 400 * 1024);
        assert_eq!(s.commit_used, 450 * 1024);
        assert_eq!(s.commit_limit, 1200 * 1024);
        let lists = s.memory_lists.unwrap();
        assert_eq!((lists.modified, lists.free), (10 * 1024, 100 * 1024));
    }

    #[test]
    fn two_samples_give_a_valid_cpu_interval_and_a_core_per_processor() {
        let mut source = LinuxSystemSource::new();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let s = source.sample();
        assert!(s.logical_cpus >= 1);
        assert_eq!(s.cores.len(), s.logical_cpus as usize);
        assert!((0.0..=100.0).contains(&s.cpu));
        assert!(s.mem_total > 0 && s.mem_used <= s.mem_total);
    }
}
