//! Small helpers for reading procfs and sysfs.

use std::fs::File;
use std::io::Read;
use std::os::unix::fs::FileExt;
use std::sync::OnceLock;

/// Clock ticks per second (`USER_HZ`), the unit of `/proc/[pid]/stat` times.
pub(crate) fn clock_ticks() -> u64 {
    static TICKS: OnceLock<u64> = OnceLock::new();
    *TICKS.get_or_init(|| {
        let n = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        if n > 0 { n as u64 } else { 100 }
    })
}

pub(crate) fn page_size() -> u64 {
    static PAGE: OnceLock<u64> = OnceLock::new();
    *PAGE.get_or_init(|| {
        let n = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if n > 0 { n as u64 } else { 4096 }
    })
}

// The casts matter on 32-bit targets, where `time_t` is narrower.
#[allow(clippy::unnecessary_cast)]
fn clock_ms(clock: libc::clockid_t) -> i64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    if unsafe { libc::clock_gettime(clock, &mut ts) } != 0 {
        return 0;
    }
    ts.tv_sec as i64 * 1000 + ts.tv_nsec as i64 / 1_000_000
}

/// Milliseconds since the system started, suspend included.
pub(crate) fn uptime_ms() -> u64 {
    clock_ms(libc::CLOCK_BOOTTIME).max(0) as u64
}

/// Unix milliseconds at which the system started. Taken from the clocks
/// rather than `btime`, which moves with every wall-clock adjustment: callers
/// read it once and keep it, so a process start time derived from it stays
/// the same for the life of the instance (the value is fixed process-wide, so
/// the actions that check a start time agree with the process list).
pub(crate) fn boot_time_ms() -> i64 {
    static BOOT: OnceLock<i64> = OnceLock::new();
    *BOOT.get_or_init(|| clock_ms(libc::CLOCK_REALTIME) - clock_ms(libc::CLOCK_BOOTTIME))
}

/// Reads a small procfs file into `buf` (cleared first). The kernel hands out
/// such a file's whole content in one read, so a short read ends it without a
/// second call to see the end of the file.
pub(crate) fn read_small(path: &str, buf: &mut Vec<u8>) -> bool {
    const FIRST: usize = 2048;
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    buf.clear();
    buf.resize(FIRST, 0);
    let Ok(n) = file.read(buf) else {
        return false;
    };
    buf.truncate(n);
    if n == FIRST {
        return file.read_to_end(buf).is_ok();
    }
    true
}

/// Lists the process IDs in `/proc` into `out` (cleared first), without
/// allocating a name per entry.
pub(crate) fn list_pids(out: &mut Vec<u32>) {
    out.clear();
    let dir = unsafe { libc::opendir(c"/proc".as_ptr()) };
    if dir.is_null() {
        return;
    }
    loop {
        let entry = unsafe { libc::readdir(dir) };
        if entry.is_null() {
            break;
        }
        let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
        if let Some(pid) = parse_pid(name) {
            out.push(pid);
        }
    }
    unsafe { libc::closedir(dir) };
}

/// A directory name made of digits only, as a process ID.
pub(crate) fn parse_pid(name: &[u8]) -> Option<u32> {
    if name.is_empty() || name.len() > 10 {
        return None;
    }
    name.iter().try_fold(0u32, |acc, b| {
        b.is_ascii_digit()
            .then(|| acc.checked_mul(10)?.checked_add((b - b'0') as u32))
            .flatten()
    })
}

/// A kernel file kept open and re-read from offset zero on every call, which
/// saves the open and close of the files read each tick. procfs and sysfs
/// regenerate their content on each read at offset zero.
pub(crate) struct Reread {
    path: String,
    file: Option<File>,
    /// Zero-filled once and only grown, so a read never clears it again.
    buf: Vec<u8>,
}

impl Reread {
    pub(crate) fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            file: None,
            buf: vec![0; 8192],
        }
    }

    /// The current content; `None` when the file cannot be read or is not UTF-8.
    pub(crate) fn read(&mut self) -> Option<&str> {
        if self.file.is_none() {
            self.file = File::open(&self.path).ok();
        }
        let file = self.file.as_ref()?;
        let mut used = 0;
        loop {
            if used == self.buf.len() {
                self.buf.resize(used * 2, 0);
            }
            match file.read_at(&mut self.buf[used..], used as u64) {
                Ok(0) => break,
                Ok(n) => used += n,
                Err(_) => {
                    // The file is gone (device removed); open it again next time.
                    self.file = None;
                    return None;
                }
            }
        }
        std::str::from_utf8(&self.buf[..used]).ok()
    }
}

/// Reads a whole small file into `buf` (cleared first) as text.
pub(crate) fn read_into<'a>(path: &str, buf: &'a mut Vec<u8>) -> Option<&'a str> {
    buf.clear();
    File::open(path).ok()?.read_to_end(buf).ok()?;
    std::str::from_utf8(buf).ok()
}

/// A small text file, trimmed; for values read rarely.
pub(crate) fn read_trimmed(path: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

pub(crate) fn read_u64(path: &str) -> Option<u64> {
    read_trimmed(path)?.parse().ok()
}

pub(crate) fn read_i64(path: &str) -> Option<i64> {
    read_trimmed(path)?.parse().ok()
}

/// Parses the leading decimal digits of `text`.
pub(crate) fn leading_u64(text: &str) -> Option<u64> {
    let end = text
        .bytes()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(text.len());
    text[..end].parse().ok()
}

/// A kernel CPU list such as `0-3,8,10-11`.
pub(crate) fn parse_cpu_list(text: &str) -> Vec<u32> {
    let mut out = Vec::new();
    for part in text.trim().split(',').filter(|p| !p.is_empty()) {
        match part.split_once('-') {
            Some((a, b)) => {
                if let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) {
                    out.extend(a..=b.min(a.saturating_add(4096)));
                }
            }
            None => out.extend(part.parse::<u32>()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_lists_expand_ranges_and_singles() {
        assert_eq!(parse_cpu_list("0-2,5,7-8\n"), [0, 1, 2, 5, 7, 8]);
        assert!(parse_cpu_list("").is_empty());
        assert!(parse_cpu_list("x-y").is_empty());
    }

    #[test]
    fn pids_are_digit_only_names() {
        assert_eq!(parse_pid(b"1234"), Some(1234));
        assert_eq!(parse_pid(b"self"), None);
        assert_eq!(parse_pid(b"12a"), None);
        assert_eq!(parse_pid(b""), None);
        let mut pids = Vec::new();
        list_pids(&mut pids);
        assert!(pids.contains(&std::process::id()));
    }

    #[test]
    fn leading_digits_stop_at_the_first_other_character() {
        assert_eq!(leading_u64("123 kB"), Some(123));
        assert_eq!(leading_u64("kB"), None);
    }

    #[test]
    fn rereading_a_file_returns_the_current_content() {
        let mut stat = Reread::new("/proc/self/stat");
        assert!(stat.read().is_some_and(|t| !t.is_empty()));
        assert!(stat.read().is_some_and(|t| !t.is_empty()));
        assert!(Reread::new("/proc/no-such-file").read().is_none());
    }
}
