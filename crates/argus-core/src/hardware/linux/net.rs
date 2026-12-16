//! Network adapters from `/proc/net/dev`, `/sys/class/net` and `getifaddrs`.

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::{NicInfo, NicStats};
use super::{Interval, per_second};
use crate::linux::procfs::{self, Reread};

/// Addresses, link speed and the adapter list are looked at this often.
const REFRESH: Duration = Duration::from_secs(10);
/// Virtual adapters worth listing: VPN tunnels.
const TUNNELS: &[&str] = &["tun", "wg", "tailscale", "ppp"];

/// Receive and transmit bytes of every interface in `/proc/net/dev`.
pub(super) fn parse_dev(text: &str) -> impl Iterator<Item = (&str, u64, u64)> {
    text.lines().skip(2).filter_map(|line| {
        let (name, rest) = line.split_once(':')?;
        let mut fields = rest.split_ascii_whitespace();
        let rx = fields.next()?.parse().ok()?;
        let tx = fields.nth(7)?.parse().ok()?;
        Some((name.trim(), rx, tx))
    })
}

pub(super) struct NicTracker {
    dev: Reread,
    prev: HashMap<String, (u64, u64)>,
    infos: HashMap<String, Arc<NicInfo>>,
    refreshed: Option<Instant>,
    interval: Interval,
}

impl NicTracker {
    pub(super) fn new() -> Self {
        Self {
            dev: Reread::new("/proc/net/dev"),
            prev: HashMap::new(),
            infos: HashMap::new(),
            refreshed: None,
            interval: Interval::new(),
        }
    }

    pub(super) fn sample(&mut self) -> Vec<NicStats> {
        let secs = self.interval.tick();
        if self.refreshed.is_none_or(|at| at.elapsed() >= REFRESH) {
            self.refreshed = Some(Instant::now());
            self.refresh_infos();
        }
        let Some(text) = self.dev.read() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (name, rx, tx) in parse_dev(text) {
            let Some(info) = self.infos.get(name) else {
                continue;
            };
            let rates =
                self.prev.get(name).zip(secs).map(|(&(prx, ptx), secs)| {
                    (per_second(rx, prx, secs), per_second(tx, ptx, secs))
                });
            match self.prev.get_mut(name) {
                Some(prev) => *prev = (rx, tx),
                None => {
                    self.prev.insert(name.to_owned(), (rx, tx));
                }
            }
            let (rx, tx) = rates.unwrap_or_default();
            out.push(NicStats {
                info: info.clone(),
                rx,
                tx,
            });
        }
        out
    }

    /// Describes the listed adapters again, keeping the `Arc` of one that did
    /// not change.
    fn refresh_infos(&mut self) {
        let mut addresses = addresses();
        let mut next = HashMap::new();
        for name in super::entries_with_prefix("/sys/class/net", "") {
            let Some(info) = describe(&name, addresses.remove(&name).unwrap_or_default()) else {
                continue;
            };
            let info = match self.infos.remove(&name) {
                Some(old) if same(&old, &info) => old,
                _ => Arc::new(info),
            };
            next.insert(name, info);
        }
        self.infos = next;
        self.prev.retain(|name, _| self.infos.contains_key(name));
    }
}

fn same(a: &NicInfo, b: &NicInfo) -> bool {
    (
        &a.id,
        &a.name,
        &a.description,
        a.kind,
        a.link_speed,
        &a.mac,
        &a.ipv4,
        &a.ipv6,
    ) == (
        &b.id,
        &b.name,
        &b.description,
        b.kind,
        b.link_speed,
        &b.mac,
        &b.ipv4,
        &b.ipv6,
    )
}

/// An adapter worth listing: hardware, or a VPN tunnel that is up.
fn describe(name: &str, (ipv4, ipv6): (Vec<String>, Vec<String>)) -> Option<NicInfo> {
    let dir = format!("/sys/class/net/{name}");
    let exists = |p: &str| std::path::Path::new(&format!("{dir}/{p}")).exists();
    let hardware = exists("device");
    let tunnel = TUNNELS.iter().any(|p| name.starts_with(p));
    if !hardware && !tunnel {
        return None;
    }
    let kind = if exists("wireless") || exists("phy80211") {
        "wifi"
    } else if hardware {
        "ethernet"
    } else {
        "virtual"
    };
    // `speed` is in Mbit/s and unreadable or -1 while the link is down.
    let speed = procfs::read_i64(&format!("{dir}/speed"))
        .filter(|s| *s > 0)
        .map_or(0, |mbit| mbit as u64 * 1_000_000);
    let driver = std::fs::read_link(format!("{dir}/device/driver"))
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    Some(NicInfo {
        id: procfs::read_trimmed(&format!("{dir}/ifindex")).unwrap_or_default(),
        history_guid: name.to_owned(),
        name: name.to_owned(),
        description: driver,
        kind,
        link_speed: speed,
        receive_link_speed: speed,
        transmit_link_speed: speed,
        mac: procfs::read_trimmed(&format!("{dir}/address")).filter(|m| m != "00:00:00:00:00:00"),
        ipv4,
        ipv6,
    })
}

/// IPv4 and IPv6 addresses per interface name.
fn addresses() -> HashMap<String, (Vec<String>, Vec<String>)> {
    let mut out: HashMap<String, (Vec<String>, Vec<String>)> = HashMap::new();
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return out;
    }
    let mut at = head;
    while !at.is_null() {
        // SAFETY: `at` walks the list `getifaddrs` returned, freed below.
        let entry = unsafe { &*at };
        at = entry.ifa_next;
        if entry.ifa_addr.is_null() {
            continue;
        }
        let name = unsafe { std::ffi::CStr::from_ptr(entry.ifa_name) }
            .to_string_lossy()
            .into_owned();
        match unsafe { (*entry.ifa_addr).sa_family } as i32 {
            libc::AF_INET => {
                let sa = unsafe { &*(entry.ifa_addr as *const libc::sockaddr_in) };
                let ip = Ipv4Addr::from(sa.sin_addr.s_addr.to_ne_bytes());
                out.entry(name).or_default().0.push(ip.to_string());
            }
            libc::AF_INET6 => {
                let sa = unsafe { &*(entry.ifa_addr as *const libc::sockaddr_in6) };
                let ip = Ipv6Addr::from(sa.sin6_addr.s6_addr);
                out.entry(name).or_default().1.push(ip.to_string());
            }
            _ => {}
        }
    }
    unsafe { libc::freeifaddrs(head) };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEV: &str = "Inter-|   Receive                                                |  Transmit\n \
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n    \
lo: 1000 10 0 0 0 0 0 0 1000 10 0 0 0 0 0 0\n  \
eth0: 123456 100 0 0 0 0 0 5 654321 90 0 0 0 0 0 0\n";

    #[test]
    fn net_dev_gives_receive_and_transmit_bytes_per_interface() {
        let all: Vec<_> = parse_dev(DEV).collect();
        assert_eq!(all, [("lo", 1000, 1000), ("eth0", 123_456, 654_321)]);
    }

    #[test]
    fn this_machine_samples_its_adapters_twice() {
        let mut t = NicTracker::new();
        t.sample();
        std::thread::sleep(Duration::from_millis(30));
        for n in t.sample() {
            assert!(!n.info.name.is_empty());
        }
    }
}
