//! Runs the Linux backend against this machine's `/proc` and `/sys`.
#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};

use argus_core::{Collector, MetaStore};

#[test]
fn two_ticks_give_processes_and_sane_cpu_figures() {
    let mut collector = Collector::new(MetaStore::inactive());
    // Give the counters an interval to measure; burn some CPU meanwhile.
    let until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < until {
        std::hint::black_box((0..10_000u64).sum::<u64>());
    }
    let first = collector.sample();
    std::thread::sleep(Duration::from_millis(200));
    let snapshot = collector.sample();

    assert_eq!(snapshot.seq, first.seq + 1);
    assert!(!snapshot.processes.is_empty());
    let me = std::process::id();
    let own = snapshot
        .processes
        .iter()
        .find(|p| p.pid == me)
        .expect("the test's own process is listed");
    assert!(own.working_set > 0 && own.threads >= 1);
    assert!(own.create_time.raw() > 0);
    assert_eq!(
        snapshot.system.process_count as usize,
        snapshot.processes.len()
    );

    let cores = snapshot.system.logical_cpus;
    assert!(cores >= 1);
    assert_eq!(snapshot.system.cores.len(), cores as usize);
    assert!((0.0..=100.0).contains(&snapshot.system.cpu));
    let machine_capacity = 100.0 * cores as f32;
    let total: f32 = snapshot.processes.iter().map(|p| p.cpu).sum();
    for p in &snapshot.processes {
        assert!((0.0..=100.0).contains(&p.cpu), "{} {}", p.pid, p.cpu);
    }
    // Per-process figures are shares of the whole machine, so they add up to at
    // most the machine (a little slack for the two clocks' skew).
    assert!(total <= machine_capacity + 1.0, "{total}");
    assert!(snapshot.system.mem_total > 0);
    assert!(snapshot.system.mem_used <= snapshot.system.mem_total);
    assert!(snapshot.hardware.cpu.logical == cores);
}
