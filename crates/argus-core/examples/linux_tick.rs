//! Linux backend check: prints the top rows of a snapshot and the cost of a
//! collection tick. `cargo run --release -p argus-core --example linux_tick -- [ticks]`
#[cfg(target_os = "linux")]
fn main() {
    use std::time::{Duration, Instant};

    let ticks: usize = std::env::args()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .unwrap_or(30);
    let mut c = argus_core::Collector::new(argus_core::MetaStore::inactive());
    c.set_extra_counters(argus_core::ExtraCounters::Off);
    // CPU time of this process, which is the cost the tick puts on the machine.
    let cpu_time = || {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts) };
        Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
    };
    let (mut spent, mut cpu) = (Vec::new(), Vec::new());
    let mut last = None;
    for _ in 0..ticks {
        std::thread::sleep(Duration::from_millis(500));
        let (at, cpu_at) = (Instant::now(), cpu_time());
        let snapshot = c.sample();
        spent.push(at.elapsed());
        cpu.push(cpu_time() - cpu_at);
        last = Some(snapshot);
    }
    for (what, mut v) in [("wall", spent), ("cpu", cpu)] {
        v.sort();
        println!(
            "tick {what} time over {} ticks: median {:?}, min {:?}, max {:?}",
            v.len(),
            v[v.len() / 2],
            v[0],
            v[v.len() - 1]
        );
    }
    let Some(s) = last else { return };
    println!(
        "cpu {:.1}% ({} logical), mem {}/{} MiB, {} processes, {} threads",
        s.system.cpu,
        s.system.logical_cpus,
        s.system.mem_used >> 20,
        s.system.mem_total >> 20,
        s.processes.len(),
        s.system.thread_count
    );
    let mut rows = s.processes.clone();
    rows.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    for p in rows.iter().take(8) {
        println!(
            "{:>7} {:<24} cpu {:5.1}% ws {:>6} MiB private {:>6} MiB io r/w {}/{} B/s",
            p.pid,
            p.name,
            p.cpu,
            p.working_set >> 20,
            p.private_ws >> 20,
            p.io_read,
            p.io_write
        );
    }
    let h = &s.hardware;
    println!(
        "{} {} MHz {:?} W package",
        h.cpu.name,
        h.cpu_mhz.unwrap_or(0),
        h.power.package
    );
    println!(
        "disks {:?}",
        h.disks
            .iter()
            .map(|d| (
                &d.info.model,
                d.info.bus,
                d.read,
                d.write,
                d.temperature,
                &d.info.volumes
            ))
            .collect::<Vec<_>>()
    );
    println!(
        "nics {:?}",
        h.nics
            .iter()
            .map(|n| (&n.info.name, n.info.kind, n.rx, n.tx, &n.info.ipv4))
            .collect::<Vec<_>>()
    );
    println!(
        "gpus {:?}",
        h.gpus
            .iter()
            .map(|g| (&g.info.name, g.util, g.temperature, g.clock_mhz))
            .collect::<Vec<_>>()
    );
    println!("sessions {:?}", s.sessions);
    println!(
        "sensors {:?}",
        h.cpu_sensors
            .as_ref()
            .map(|s| (s.package_celsius, s.core_temperatures.len()))
    );
}

#[cfg(not(target_os = "linux"))]
fn main() {}
