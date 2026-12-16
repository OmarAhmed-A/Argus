//! `/proc/stat`: cumulative CPU time per logical processor.

/// Cumulative time in clock ticks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CpuTimes {
    pub user: u64,
    pub nice: u64,
    pub system: u64,
    pub idle: u64,
    pub iowait: u64,
    pub irq: u64,
    pub softirq: u64,
    pub steal: u64,
}

impl CpuTimes {
    fn busy(&self) -> u64 {
        self.user + self.nice + self.system + self.irq + self.softirq + self.steal
    }

    fn total(&self) -> u64 {
        self.busy() + self.idle + self.iowait
    }

    fn kernel(&self) -> u64 {
        self.system + self.irq + self.softirq
    }

    /// Usage and kernel share over the interval since `before`, percent; `None`
    /// when no time passed or a counter went backwards (a processor came back
    /// online).
    pub(crate) fn usage_since(&self, before: &Self) -> Option<(f32, f32)> {
        let total = self.total().checked_sub(before.total())?;
        let busy = self.busy().checked_sub(before.busy())?;
        let kernel = self.kernel().checked_sub(before.kernel())?;
        if total == 0 {
            return None;
        }
        let busy = (busy as f64 / total as f64 * 100.0).min(100.0) as f32;
        let kernel = (kernel as f64 / total as f64 * 100.0).min(100.0) as f32;
        Some((busy, kernel.min(busy)))
    }

    /// Parses the fields after the `cpu` label. Kernels older than 2.6.11
    /// lack the last ones, which stay zero.
    fn parse(fields: &str) -> Self {
        let mut it = fields
            .split_ascii_whitespace()
            .map(|v| v.parse().unwrap_or(0));
        let mut next = || it.next().unwrap_or(0);
        Self {
            user: next(),
            nice: next(),
            system: next(),
            idle: next(),
            iowait: next(),
            irq: next(),
            softirq: next(),
            steal: next(),
        }
    }
}

/// Fills `total` and `cores` (online processors in order) from `/proc/stat`.
pub(crate) fn parse(text: &str, total: &mut CpuTimes, cores: &mut Vec<CpuTimes>) {
    cores.clear();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("cpu") else {
            // The cpu lines come first.
            if !cores.is_empty() {
                break;
            }
            continue;
        };
        match rest.as_bytes().first() {
            Some(b' ') => *total = CpuTimes::parse(rest),
            Some(b'0'..=b'9') => {
                if let Some((_, fields)) = rest.split_once(' ') {
                    cores.push(CpuTimes::parse(fields));
                }
            }
            _ => {}
        }
    }
}

/// Seconds since the Unix epoch at which the system started (`btime`).
#[cfg(test)]
pub(crate) fn boot_time(text: &str) -> Option<u64> {
    text.lines()
        .find_map(|l| l.strip_prefix("btime "))
        .and_then(|v| v.trim().parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = "cpu  100 5 50 800 20 3 2 1 0 0\n\
        cpu0 60 5 20 400 10 2 1 0 0 0\n\
        cpu1 40 0 30 400 10 1 1 1 0 0\n\
        intr 12345 1 2 3\n\
        ctxt 999\n\
        btime 1700000000\n";

    #[test]
    fn parses_total_and_per_core_lines() {
        let (mut total, mut cores) = (CpuTimes::default(), Vec::new());
        parse(FIXTURE, &mut total, &mut cores);
        assert_eq!(total.user, 100);
        assert_eq!(total.steal, 1);
        assert_eq!(cores.len(), 2);
        assert_eq!(cores[1].system, 30);
        assert_eq!(cores[1].steal, 1);
        assert_eq!(boot_time(FIXTURE), Some(1_700_000_000));
    }

    #[test]
    fn usage_is_busy_share_of_the_interval_without_idle_or_iowait() {
        let before = CpuTimes {
            user: 100,
            idle: 900,
            ..CpuTimes::default()
        };
        let after = CpuTimes {
            user: 130,
            system: 20,
            idle: 940,
            iowait: 10,
            ..before
        };
        // 50 busy of 100 elapsed ticks, 20 of them in the kernel.
        let (busy, kernel) = after.usage_since(&before).unwrap();
        assert_eq!((busy, kernel), (50.0, 20.0));
        assert!(before.usage_since(&before).is_none());
        assert!(before.usage_since(&after).is_none());
    }
}
