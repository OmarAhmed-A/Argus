//! `/proc/meminfo`.

/// The counters Argus reads, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct MemInfo {
    pub total: u64,
    pub free: u64,
    pub available: u64,
    pub buffers: u64,
    pub cached: u64,
    pub swap_total: u64,
    pub swap_free: u64,
    pub dirty: u64,
    pub writeback: u64,
    pub slab_reclaimable: u64,
    pub slab_unreclaimable: u64,
    pub kernel_stack: u64,
    pub page_tables: u64,
}

pub(crate) fn parse(text: &str) -> MemInfo {
    let mut m = MemInfo::default();
    let mut have_available = false;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let slot = match key {
            "MemTotal" => &mut m.total,
            "MemFree" => &mut m.free,
            "MemAvailable" => {
                have_available = true;
                &mut m.available
            }
            "Buffers" => &mut m.buffers,
            "Cached" => &mut m.cached,
            "SwapTotal" => &mut m.swap_total,
            "SwapFree" => &mut m.swap_free,
            "Dirty" => &mut m.dirty,
            "Writeback" => &mut m.writeback,
            "SReclaimable" => &mut m.slab_reclaimable,
            "SUnreclaim" => &mut m.slab_unreclaimable,
            "KernelStack" => &mut m.kernel_stack,
            "PageTables" => &mut m.page_tables,
            _ => continue,
        };
        // Values are in kB.
        *slot = super::procfs::leading_u64(value.trim_start()).unwrap_or(0) * 1024;
    }
    if !have_available {
        // Kernels before 3.14 have no estimate: free plus the page cache.
        m.available = m.free + m.buffers + m.cached;
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = "MemTotal:       16384000 kB\n\
        MemFree:         2000000 kB\n\
        MemAvailable:    9000000 kB\n\
        Buffers:          100000 kB\n\
        Cached:          5000000 kB\n\
        SwapCached:            0 kB\n\
        Dirty:               400 kB\n\
        Writeback:           100 kB\n\
        SwapTotal:       8000000 kB\n\
        SwapFree:        7000000 kB\n\
        SReclaimable:     300000 kB\n\
        SUnreclaim:       200000 kB\n\
        KernelStack:       20000 kB\n\
        PageTables:        50000 kB\n\
        HugePages_Total:       0\n";

    #[test]
    fn reads_kilobyte_counters_as_bytes() {
        let m = parse(FIXTURE);
        assert_eq!(m.total, 16_384_000 * 1024);
        assert_eq!(m.available, 9_000_000 * 1024);
        assert_eq!(m.swap_total - m.swap_free, 1_000_000 * 1024);
        assert_eq!(m.page_tables, 50_000 * 1024);
    }

    #[test]
    fn estimates_availability_when_the_kernel_gives_none() {
        let m = parse("MemTotal: 100 kB\nMemFree: 10 kB\nBuffers: 5 kB\nCached: 20 kB\n");
        assert_eq!(m.available, 35 * 1024);
    }
}
