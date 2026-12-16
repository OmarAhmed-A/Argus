//! Process enumeration and per-process rates from `/proc/[pid]` (`ProcessSource`
//! for Linux).
//!
//! Each tick reads `stat` and `statm` of every process, and `io` where the
//! kernel allows it; names, paths, command lines and owners are read once when
//! an instance first appears. Rates come from deltas against the previous tick.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
use std::time::Instant;

use super::procfs::{self, clock_ticks, page_size};
use crate::app_windows::TaskbarWindow;
use crate::collector::ProcessSource;
use crate::identity::ProcessBirthMs;
use crate::process::{ExtraCounters, Facts, ProcessCounters, ProcessExtra, ProcessRow};
use crate::system::CycleUsage;

/// Rates over a longer gap than this are not trustworthy (the machine slept).
const MAX_INTERVAL_SECS: f64 = 35.0;
/// `PF_KTHREAD` in `/proc/[pid]/stat`'s flags.
pub(crate) const PF_KTHREAD: u32 = 0x0020_0000;
/// Ticks after which an unchanged process's `statm` is read again.
const STATM_REFRESH_TICKS: u8 = 5;
/// Longest command line kept, in bytes.
const MAX_COMMAND_LINE: usize = 16 * 1024;

/// The fields of `/proc/[pid]/stat` Argus uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stat {
    /// The kernel's process name, at most 15 bytes (`TASK_COMM_LEN`).
    comm: [u8; 16],
    comm_len: u8,
    pub state: u8,
    pub ppid: u32,
    pub flags: u32,
    pub minflt: u64,
    pub majflt: u64,
    pub utime: u64,
    pub stime: u64,
    pub priority: i64,
    pub nice: i64,
    pub threads: u32,
    pub start_ticks: u64,
    pub vsize: u64,
    pub rss_pages: u64,
}

impl Stat {
    pub(crate) fn comm(&self) -> &[u8] {
        &self.comm[..self.comm_len as usize]
    }
}

/// The process name can hold spaces and parentheses, so the fixed fields are
/// counted from the last closing parenthesis.
pub(crate) fn parse_stat(text: &[u8]) -> Option<Stat> {
    let open = text.iter().position(|&b| b == b'(')?;
    let close = text.iter().rposition(|&b| b == b')')?;
    if close < open {
        return None;
    }
    // Fields 3 to 24 of proc(5), the last one used.
    let mut f: [&[u8]; 22] = [b""; 22];
    let mut n = 0;
    let parts = text[close + 1..]
        .split(|&b| b == b' ' || b == b'\n')
        .filter(|p| !p.is_empty());
    for part in parts.take(f.len()) {
        f[n] = part;
        n += 1;
    }
    if n < f.len() {
        return None;
    }
    let num = |i: usize| -> Option<i64> { std::str::from_utf8(f[i]).ok()?.parse().ok() };
    let name = &text[open + 1..close];
    let mut comm = [0; 16];
    let comm_len = name.len().min(comm.len());
    comm[..comm_len].copy_from_slice(&name[..comm_len]);
    Some(Stat {
        comm,
        comm_len: comm_len as u8,
        state: f[0][0],
        ppid: num(1)? as u32,
        flags: num(6)? as u32,
        minflt: num(7)? as u64,
        majflt: num(9)? as u64,
        utime: num(11)? as u64,
        stime: num(12)? as u64,
        priority: num(15)?,
        nice: num(16)?,
        threads: num(17)? as u32,
        start_ticks: num(19)? as u64,
        vsize: num(20)? as u64,
        rss_pages: num(21)?.max(0) as u64,
    })
}

/// `/proc/[pid]/statm`, in pages.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Statm {
    pub resident: u64,
    /// Resident pages backed by a file or shared memory.
    pub shared: u64,
    /// Data and stack: the private memory the process asked for.
    pub data: u64,
}

pub(crate) fn parse_statm(text: &str) -> Option<Statm> {
    let mut it = text.split_ascii_whitespace().map(|v| v.parse::<u64>().ok());
    let _size = it.next()??;
    let resident = it.next()??;
    let shared = it.next()??;
    let (_text, _lib) = (it.next()?, it.next()?);
    let data = it.next()??;
    Some(Statm {
        resident,
        shared,
        data,
    })
}

/// `/proc/[pid]/io`, which the kernel shows only for the user's own processes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct IoCounters {
    /// Bytes passed to read and write calls, files, pipes and sockets alike.
    pub rchar: u64,
    pub wchar: u64,
    pub syscr: u64,
    pub syscw: u64,
    /// Bytes that went to or came from the storage layer.
    pub read_bytes: u64,
    pub write_bytes: u64,
}

pub(crate) fn parse_io(text: &str) -> IoCounters {
    let mut io = IoCounters::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(": ") else {
            continue;
        };
        let slot = match key {
            "rchar" => &mut io.rchar,
            "wchar" => &mut io.wchar,
            "syscr" => &mut io.syscr,
            "syscw" => &mut io.syscw,
            "read_bytes" => &mut io.read_bytes,
            "write_bytes" => &mut io.write_bytes,
            _ => continue,
        };
        *slot = value.trim().parse().unwrap_or(0);
    }
    io
}

/// What only `/proc/[pid]/status` tells, for the rows an extra column needs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct StatusExtras {
    pub peak_virtual: u64,
    pub peak_resident: u64,
    pub context_switches: u64,
}

pub(crate) fn parse_status_extras(text: &str) -> StatusExtras {
    let mut s = StatusExtras::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = procfs::leading_u64(value.trim_start()).unwrap_or(0);
        match key {
            "VmPeak" => s.peak_virtual = value * 1024,
            "VmHWM" => s.peak_resident = value * 1024,
            "voluntary_ctxt_switches" | "nonvoluntary_ctxt_switches" => {
                s.context_switches += value;
            }
            _ => {}
        }
    }
    s
}

/// A Windows-style base priority from the scheduler's view, which is what the
/// priority columns and menus speak: nice 0 is Normal (8).
pub(crate) fn base_priority(nice: i64, priority: i64) -> i32 {
    if priority < 0 {
        // Real-time and deadline policies report a negative priority.
        return 24;
    }
    match nice {
        i64::MIN..=-10 => 13,
        -9..=-1 => 10,
        0 => 8,
        1..=14 => 6,
        _ => 4,
    }
}

/// Everything that is a running total for the rates.
#[derive(Debug, Clone, Copy, Default)]
struct Totals {
    cpu_ticks: u64,
    stime: u64,
    minflt: u64,
    majflt: u64,
    io: IoCounters,
    context_switches: u64,
}

/// What stays fixed for a process instance; each tick only reads the counters.
struct Entry {
    seen: u64,
    start_ticks: u64,
    create_time: ProcessBirthMs,
    key: Arc<str>,
    name: Arc<str>,
    /// The name is the kernel's process name, which can change at any time.
    name_is_comm: bool,
    path: Option<Arc<str>>,
    command_line: Option<Arc<str>>,
    elevated: Option<bool>,
    session_id: u32,
    kernel: bool,
    /// `/proc/[pid]/io` is closed to us for this process.
    io_denied: bool,
    prev: Option<Totals>,
    peak_working_set: u64,
    peak_virtual: u64,
    peak_threads: u32,
    statm: Statm,
    /// `(rss, vsize)` when `statm` was read, and the ticks since.
    statm_key: Option<(u64, u64)>,
    statm_age: u8,
}

#[derive(Default)]
struct Scratch {
    path: String,
    buf: Vec<u8>,
    pids: Vec<u32>,
    children: HashMap<u32, u32>,
}

pub struct LinuxProcessTracker {
    entries: HashMap<u32, Entry>,
    scratch: Scratch,
    boot_ms: i64,
    ticks: u64,
    page: u64,
    generation: u64,
    started: Option<Instant>,
    last_at: Option<Instant>,
    extra: ExtraCounters,
}

impl LinuxProcessTracker {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
            scratch: Scratch::default(),
            boot_ms: procfs::boot_time_ms(),
            ticks: clock_ticks(),
            page: page_size(),
            generation: 0,
            started: None,
            last_at: None,
            extra: ExtraCounters::Off,
        }
    }

    fn describe(&self, pid: u32, stat: &Stat, scratch: &mut Scratch) -> Entry {
        let kernel = stat.flags & PF_KTHREAD != 0;
        let comm = String::from_utf8_lossy(stat.comm());
        scratch.path.clear();
        let _ = write!(scratch.path, "/proc/{pid}/exe");
        let exe = (!kernel)
            .then(|| std::fs::read_link(&scratch.path).ok())
            .flatten()
            .and_then(|p| p.into_os_string().into_string().ok())
            .map(|p| match p.strip_suffix(" (deleted)") {
                Some(live) => live.to_owned(),
                None => p,
            });
        scratch.path.clear();
        let _ = write!(scratch.path, "/proc/{pid}/cmdline");
        let command_line = (!kernel && procfs::read_small(&scratch.path, &mut scratch.buf))
            .then(|| command_line(&scratch.buf))
            .flatten();
        // The kernel's name stops at 15 bytes; where the image path is closed
        // to us, the first argument usually has the whole name.
        let from_argv = command_line
            .as_deref()
            .filter(|_| comm.len() >= 15)
            .and_then(|c| c.split(' ').next())
            .map(|a| a.rsplit('/').next().unwrap_or(a))
            .filter(|a| a.starts_with(&*comm));
        let (name, name_is_comm) = match (&exe, from_argv) {
            (Some(path), _) => (path.rsplit('/').next().unwrap_or(path), false),
            (None, Some(arg)) => (arg, false),
            (None, None) => (&*comm, true),
        };
        scratch.path.clear();
        let _ = write!(scratch.path, "/proc/{pid}");
        let uid = std::fs::metadata(&scratch.path).map(|m| m.uid()).ok();
        scratch.path.clear();
        let _ = write!(scratch.path, "/proc/{pid}/sessionid");
        let session_id = procfs::read_u64(&scratch.path)
            .filter(|id| *id != u32::MAX as u64)
            .unwrap_or(0) as u32;
        let create = self.boot_ms + create_offset_ms(stat.start_ticks, self.ticks);
        Entry {
            seen: 0,
            start_ticks: stat.start_ticks,
            create_time: ProcessBirthMs::from_raw(create.max(1)),
            key: format!("{pid}:{}", stat.start_ticks).into(),
            name: name.into(),
            name_is_comm,
            path: exe.map(Into::into),
            command_line,
            elevated: uid.map(|uid| uid == 0),
            session_id,
            kernel,
            io_denied: false,
            prev: None,
            peak_working_set: 0,
            peak_virtual: 0,
            peak_threads: 0,
            statm: Statm::default(),
            statm_key: None,
            statm_age: 0,
        }
    }
}

impl Default for LinuxProcessTracker {
    fn default() -> Self {
        Self::new()
    }
}

/// The arguments as one line.
fn command_line(raw: &[u8]) -> Option<Arc<str>> {
    let raw = &raw[..raw.len().min(MAX_COMMAND_LINE)];
    let raw = raw.strip_suffix(&[0]).unwrap_or(raw);
    if raw.is_empty() {
        return None;
    }
    let mut line = String::from_utf8_lossy(raw).into_owned();
    // Arguments are NUL-separated; NUL is one byte, so this stays valid UTF-8.
    unsafe { line.as_bytes_mut() }
        .iter_mut()
        .for_each(|b| *b = if *b == 0 { b' ' } else { *b });
    Some(line.into())
}

/// Milliseconds from system start to the process's start.
pub(crate) fn create_offset_ms(start_ticks: u64, ticks: u64) -> i64 {
    (start_ticks * 1000 / ticks) as i64
}

fn rate(now: u64, before: u64, secs: f64) -> u64 {
    (now.saturating_sub(before) as f64 / secs).round() as u64
}

impl ProcessSource for LinuxProcessTracker {
    fn sample_started(&self) -> Option<Instant> {
        self.started
    }

    fn set_extra_counters(&mut self, rows: ExtraCounters) {
        self.extra = rows;
    }

    fn sample(
        &mut self,
        logical_cpus: u32,
        _precise_idle_fraction: Option<f64>,
    ) -> Vec<ProcessRow> {
        let now = Instant::now();
        self.started = Some(now);
        let secs = self
            .last_at
            .map(|at| now.saturating_duration_since(at).as_secs_f64())
            .filter(|s| *s > 0.0 && *s <= MAX_INTERVAL_SECS);
        self.last_at = Some(now);
        self.generation += 1;
        let now_ms = self.boot_ms + procfs::uptime_ms() as i64;
        let cpus = f64::from(logical_cpus.max(1));
        let mut scratch = std::mem::take(&mut self.scratch);
        procfs::list_pids(&mut scratch.pids);
        let mut rows = Vec::with_capacity(scratch.pids.len());
        for i in 0..scratch.pids.len() {
            let pid = scratch.pids[i];
            scratch.path.clear();
            let _ = write!(scratch.path, "/proc/{pid}/stat");
            if !procfs::read_small(&scratch.path, &mut scratch.buf) {
                continue;
            }
            let Some(stat) = parse_stat(&scratch.buf) else {
                continue;
            };
            let stale = self
                .entries
                .get(&pid)
                .is_none_or(|e| e.start_ticks != stat.start_ticks);
            if stale {
                let entry = self.describe(pid, &stat, &mut scratch);
                self.entries.insert(pid, entry);
            }
            let covered = self.extra.covers(pid);
            let Some(entry) = self.entries.get_mut(&pid) else {
                continue;
            };
            entry.seen = self.generation;
            if entry.name_is_comm && entry.name.as_bytes() != stat.comm() {
                entry.name = String::from_utf8_lossy(stat.comm()).into();
            }

            // A process whose resident and virtual sizes did not move keeps its
            // last split between private and shared pages, re-read every few
            // ticks: most processes are idle, and statm is a third of the reads.
            let size_key = (stat.rss_pages, stat.vsize);
            entry.statm_age = entry.statm_age.saturating_add(1);
            if entry.statm_key != Some(size_key) || entry.statm_age >= STATM_REFRESH_TICKS {
                scratch.path.clear();
                let _ = write!(scratch.path, "/proc/{pid}/statm");
                entry.statm = procfs::read_small(&scratch.path, &mut scratch.buf)
                    .then(|| std::str::from_utf8(&scratch.buf).ok().and_then(parse_statm))
                    .flatten()
                    .unwrap_or_default();
                entry.statm_key = Some(size_key);
                entry.statm_age = 0;
            }
            let statm = entry.statm;
            let mut io = None;
            if !entry.io_denied {
                scratch.path.clear();
                let _ = write!(scratch.path, "/proc/{pid}/io");
                if procfs::read_small(&scratch.path, &mut scratch.buf) {
                    io = std::str::from_utf8(&scratch.buf).ok().map(parse_io);
                } else {
                    // Closed for other users' processes, and for good.
                    entry.io_denied = true;
                }
            }
            let mut status = StatusExtras::default();
            if covered {
                scratch.path.clear();
                let _ = write!(scratch.path, "/proc/{pid}/status");
                if procfs::read_small(&scratch.path, &mut scratch.buf) {
                    status = std::str::from_utf8(&scratch.buf)
                        .map(parse_status_extras)
                        .unwrap_or_default();
                }
            }

            let totals = Totals {
                cpu_ticks: stat.utime + stat.stime,
                stime: stat.stime,
                minflt: stat.minflt,
                majflt: stat.majflt,
                io: io.unwrap_or_default(),
                context_switches: status.context_switches,
            };
            let before = entry.prev.replace(totals);
            let interval = before.zip(secs);
            let cpu = interval.map_or(0.0, |(before, secs)| {
                let used = totals.cpu_ticks.saturating_sub(before.cpu_ticks) as f64;
                (used / self.ticks as f64 / secs / cpus * 100.0).clamp(0.0, 100.0)
            });
            let ms = |ticks: u64| ticks * 1000 / self.ticks;
            let working_set = statm.resident * self.page;
            entry.peak_working_set = entry
                .peak_working_set
                .max(working_set)
                .max(status.peak_resident);
            entry.peak_virtual = entry.peak_virtual.max(stat.vsize).max(status.peak_virtual);
            entry.peak_threads = entry.peak_threads.max(stat.threads);
            let rated = |f: fn(&Totals) -> u64| {
                interval.map_or(0, |(b, secs)| rate(f(&totals), f(&b), secs))
            };
            let disk = |f: fn(&Totals) -> u64| {
                interval
                    .filter(|_| io.is_some())
                    .map(|(b, secs)| rate(f(&totals), f(&b), secs))
            };
            let private = statm.resident.saturating_sub(statm.shared) * self.page;
            let mut row = ProcessRow {
                pid,
                ppid: stat.ppid,
                create_time: entry.create_time,
                instance_key: Some(entry.key.clone()),
                name: entry.name.clone(),
                path: entry.path.clone(),
                facts: Facts {
                    command_line: entry.command_line.clone(),
                    architecture: None,
                    elevated: entry.elevated,
                },
                cpu: cpu as f32,
                cpu_time: ms(totals.cpu_ticks),
                counters: ProcessCounters {
                    cpu_user_time: ms(stat.utime),
                    cpu_kernel_time: ms(stat.stime),
                    peak_working_set: entry.peak_working_set,
                    virtual_size: stat.vsize,
                    page_faults: (stat.minflt + stat.majflt).min(u32::MAX as u64) as u32,
                    io_read_total: totals.io.rchar,
                    io_write_total: totals.io.wchar,
                    io_other_total: 0,
                },
                private_ws: private,
                working_set,
                commit: statm.data * self.page,
                io_read: rated(|t| t.io.rchar),
                io_write: rated(|t| t.io.wchar),
                disk_read: disk(|t| t.io.read_bytes),
                disk_write: disk(|t| t.io.write_bytes),
                threads: stat.threads,
                session_id: entry.session_id,
                base_priority: base_priority(stat.nice, stat.priority),
                suspended: stat.state == b'T',
                windows_process: entry.kernel,
                windows_core: entry.kernel,
                ..ProcessRow::default()
            };
            if covered {
                // The kernel's share of the interval's CPU time, of the
                // lifetime's when the interval has none.
                let (kernel, all) = match before {
                    Some(b) if totals.cpu_ticks > b.cpu_ticks => (
                        totals.stime - b.stime.min(totals.stime),
                        totals.cpu_ticks - b.cpu_ticks,
                    ),
                    _ => (totals.stime, totals.cpu_ticks),
                };
                let kernel_share = if all == 0 {
                    0.0
                } else {
                    kernel as f32 / all as f32
                };
                row.extra = Some(Box::new(ProcessExtra {
                    cpu_kernel: row.cpu * kernel_share,
                    cpu_user: row.cpu * (1.0 - kernel_share),
                    shared_ws: statm.shared * self.page,
                    peak_commit: row.commit,
                    peak_virtual_size: entry.peak_virtual,
                    hard_faults: stat.majflt.min(u32::MAX as u64) as u32,
                    page_fault_rate: rated(|t| t.minflt + t.majflt),
                    hard_fault_rate: rated(|t| t.majflt),
                    context_switch_rate: rated(|t| t.context_switches),
                    context_switches: totals.context_switches,
                    io_read_ops: rated(|t| t.io.syscr),
                    io_write_ops: rated(|t| t.io.syscw),
                    io_read_ops_total: totals.io.syscr,
                    io_write_ops_total: totals.io.syscw,
                    disk_read_total: io.map(|io| io.read_bytes),
                    disk_write_total: io.map(|io| io.write_bytes),
                    peak_threads: entry.peak_threads,
                    runtime: Some((now_ms - row.create_time.raw()).max(0) as u64),
                    ..ProcessExtra::default()
                }));
            }
            rows.push(row);
        }
        self.scratch = scratch;
        let generation = self.generation;
        self.entries.retain(|_, e| e.seen == generation);
        if rows.iter().any(|r| r.extra.is_some()) {
            count_children(&mut rows, &mut self.scratch.children);
        }
        rows
    }

    fn cycle_usage(&self) -> Option<&CycleUsage> {
        None
    }

    fn taskbar_windows(&self) -> Vec<TaskbarWindow> {
        Vec::new()
    }
}

/// Fills `children` of the rows that carry extra counters.
fn count_children(rows: &mut [ProcessRow], counts: &mut HashMap<u32, u32>) {
    counts.clear();
    for row in rows.iter() {
        *counts.entry(row.ppid).or_default() += 1;
    }
    for row in rows.iter_mut() {
        if let Some(extra) = row.extra.as_mut() {
            extra.children = counts.get(&row.pid).copied().unwrap_or(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name with spaces and a parenthesis in it, as the kernel prints it.
    const STAT: &[u8] = b"4242 (Web Content (x)) S 1 4242 4242 0 -1 4194560 1500 200 30 4 \
        120 45 0 0 20 0 17 0 98765 4294967296 5000 18446744073709551615 0 0 0 0 0 0 0 0 0 \
        0 0 0 17 3 0 0 0 0 0 0 0 0 0 0 0 0 0\n";

    #[test]
    fn stat_fields_are_counted_from_the_last_parenthesis() {
        let s = parse_stat(STAT).unwrap();
        assert_eq!(s.comm(), b"Web Content (x)");
        assert_eq!(s.state, b'S');
        assert_eq!(s.ppid, 1);
        assert_eq!(s.flags, 4_194_560);
        assert_eq!((s.minflt, s.majflt), (1500, 30));
        assert_eq!((s.utime, s.stime), (120, 45));
        assert_eq!((s.priority, s.nice, s.threads), (20, 0, 17));
        assert_eq!(s.start_ticks, 98_765);
        assert_eq!((s.vsize, s.rss_pages), (4_294_967_296, 5000));
        assert!(parse_stat(b"1 (short) S 1").is_none());
        assert!(parse_stat(b"garbage").is_none());
    }

    #[test]
    fn statm_gives_resident_shared_and_data_pages() {
        let m = parse_statm("1000 600 150 10 0 400 0\n").unwrap();
        assert_eq!((m.resident, m.shared, m.data), (600, 150, 400));
        assert!(parse_statm("1 2").is_none());
    }

    #[test]
    fn io_counters_are_read_by_name() {
        let io = parse_io(
            "rchar: 100\nwchar: 200\nsyscr: 3\nsyscw: 4\nread_bytes: 4096\n\
             write_bytes: 8192\ncancelled_write_bytes: 0\n",
        );
        assert_eq!((io.rchar, io.wchar, io.syscr, io.syscw), (100, 200, 3, 4));
        assert_eq!((io.read_bytes, io.write_bytes), (4096, 8192));
    }

    #[test]
    fn status_extras_sum_both_kinds_of_context_switch() {
        let s = parse_status_extras(
            "VmPeak:\t  2000 kB\nVmHWM:\t   500 kB\nvoluntary_ctxt_switches:\t10\n\
             nonvoluntary_ctxt_switches:\t5\n",
        );
        assert_eq!((s.peak_virtual, s.peak_resident), (2000 * 1024, 500 * 1024));
        assert_eq!(s.context_switches, 15);
    }

    #[test]
    fn nice_maps_onto_the_priority_classes_the_ui_names() {
        assert_eq!(base_priority(0, 20), 8);
        assert_eq!(base_priority(19, 39), 4);
        assert_eq!(base_priority(10, 30), 6);
        assert_eq!(base_priority(-5, 15), 10);
        assert_eq!(base_priority(-20, 0), 13);
        assert_eq!(base_priority(0, -41), 24);
    }

    #[test]
    fn command_lines_join_the_arguments() {
        assert_eq!(
            command_line(b"/bin/sh\0-c\0true\0").as_deref(),
            Some("/bin/sh -c true")
        );
        assert!(command_line(b"").is_none());
    }
}
