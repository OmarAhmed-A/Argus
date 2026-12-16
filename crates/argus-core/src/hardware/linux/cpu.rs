//! Processor identity and topology from `/proc/cpuinfo` and sysfs.

use std::collections::{BTreeSet, HashMap};

use super::super::{CpuInfo, CpuThread};
use crate::linux::procfs;

/// Kernel feature flag to the instruction-set name the performance page lists.
const FLAGS: &[(&str, &str)] = &[
    ("sse", "SSE"),
    ("sse2", "SSE2"),
    ("pni", "SSE3"),
    ("ssse3", "SSSE3"),
    ("sse4_1", "SSE4.1"),
    ("sse4_2", "SSE4.2"),
    ("avx", "AVX"),
    ("fma", "FMA"),
    ("aes", "AES"),
    ("f16c", "F16C"),
    ("popcnt", "POPCNT"),
    ("pclmulqdq", "PCLMULQDQ"),
    ("avx2", "AVX2"),
    ("bmi1", "BMI1"),
    ("bmi2", "BMI2"),
    ("adx", "ADX"),
    ("sha_ni", "SHA"),
    ("avx512f", "AVX-512F"),
    ("avx512dq", "AVX-512DQ"),
    ("avx512cd", "AVX-512CD"),
    ("avx512bw", "AVX-512BW"),
    ("avx512vl", "AVX-512VL"),
    ("avx512_vnni", "AVX-512VNNI"),
    ("vaes", "VAES"),
    ("vpclmulqdq", "VPCLMULQDQ"),
    ("avx512_fp16", "AVX-512FP16"),
    ("amx_tile", "AMX-TILE"),
    ("amx_bf16", "AMX-BF16"),
    ("amx_int8", "AMX-INT8"),
    ("avx_vnni", "AVX-VNNI"),
    ("avx512_bf16", "AVX-512BF16"),
    ("abm", "LZCNT"),
    ("sse4a", "SSE4a"),
    // Arm reports `Features` instead of `flags`.
    ("asimd", "NEON"),
    ("crc32", "CRC32"),
    ("atomics", "LSE"),
    ("asimddp", "DotProd"),
    ("jscvt", "JSCVT"),
    ("lrcpc", "LRCPC"),
    ("sve", "SVE"),
    ("sve2", "SVE2"),
    ("sha3", "SHA3"),
    ("sha512", "SHA512"),
    ("fphp", "FP16"),
    ("bf16", "BF16"),
    ("i8mm", "I8MM"),
];

/// One logical processor's block of `/proc/cpuinfo`.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Block {
    pub processor: u32,
    pub physical_id: Option<u32>,
    pub core_id: Option<u32>,
}

/// What `/proc/cpuinfo` says about the package; the first block is the one read.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Parsed {
    pub name: String,
    pub vendor: String,
    pub family: u32,
    pub model: u32,
    pub stepping: u32,
    pub microcode: Option<u32>,
    pub flags: String,
    pub blocks: Vec<Block>,
}

pub(super) fn parse_cpuinfo(text: &str) -> Parsed {
    let mut p = Parsed::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim_end(), value.trim());
        let first = p.blocks.len() <= 1;
        match key {
            "processor" => p.blocks.push(Block {
                processor: value.parse().unwrap_or(0),
                ..Block::default()
            }),
            "physical id" => {
                if let Some(b) = p.blocks.last_mut() {
                    b.physical_id = value.parse().ok();
                }
            }
            "core id" => {
                if let Some(b) = p.blocks.last_mut() {
                    b.core_id = value.parse().ok();
                }
            }
            "model name" if first => p.name = value.to_owned(),
            "vendor_id" if first => p.vendor = value.to_owned(),
            "cpu family" if first => p.family = value.parse().unwrap_or(0),
            "model" if first => p.model = value.parse().unwrap_or(0),
            "stepping" if first => p.stepping = value.parse().unwrap_or(0),
            "microcode" if first => {
                p.microcode = u32::from_str_radix(value.trim_start_matches("0x"), 16).ok();
            }
            "flags" | "Features" if first => p.flags = value.to_owned(),
            _ => {}
        }
    }
    p
}

/// A cache size such as `48K` or `30M`, in bytes.
pub(super) fn parse_cache_size(text: &str) -> u64 {
    let text = text.trim();
    let digits = text.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let n: u64 = digits.parse().unwrap_or(0);
    match &text[digits.len()..] {
        "K" => n << 10,
        "M" => n << 20,
        "G" => n << 30,
        _ => n,
    }
}

/// Total size per cache level over all distinct caches: a cache shared by
/// several processors counts once.
fn cache_totals(cpus: usize) -> [u64; 3] {
    let mut seen = BTreeSet::new();
    let mut totals = [0; 3];
    for cpu in 0..cpus {
        let base = format!("/sys/devices/system/cpu/cpu{cpu}/cache");
        for index in super::entries_with_prefix(&base, "index") {
            let read = |f: &str| procfs::read_trimmed(&format!("{base}/{index}/{f}"));
            let (Some(level), Some(kind), Some(size)) = (read("level"), read("type"), read("size"))
            else {
                continue;
            };
            let shared = read("shared_cpu_list").unwrap_or_else(|| cpu.to_string());
            let Ok(level) = level.parse::<usize>() else {
                continue;
            };
            if (1..=3).contains(&level) && seen.insert((level, kind, shared)) {
                totals[level - 1] += parse_cache_size(&size);
            }
        }
    }
    totals
}

fn cpu_set(path: &str) -> BTreeSet<u32> {
    procfs::read_trimmed(path)
        .map(|t| procfs::parse_cpu_list(&t).into_iter().collect())
        .unwrap_or_default()
}

pub fn cpu_info() -> CpuInfo {
    let text = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let parsed = parse_cpuinfo(&text);
    // Intel's hybrid parts list their core types in sysfs.
    let atom = cpu_set("/sys/devices/cpu_atom/cpus");
    let low_power = cpu_set("/sys/devices/cpu_lowpower/cpus");
    let hybrid = !atom.is_empty() || !low_power.is_empty();

    let mut core_index: HashMap<(u32, u32), u32> = HashMap::new();
    let mut threads = Vec::with_capacity(parsed.blocks.len());
    let mut sockets = BTreeSet::new();
    for (i, block) in parsed.blocks.iter().enumerate() {
        let package = block.physical_id.unwrap_or(0);
        sockets.insert(package);
        // Without topology data every processor is a core of its own.
        let key = (package, block.core_id.unwrap_or(i as u32));
        let next = core_index.len() as u32;
        let core = *core_index.entry(key).or_insert(next);
        let lp = low_power.contains(&block.processor);
        threads.push(CpuThread {
            group: (i / 256) as u16,
            processor: (i % 256) as u8,
            core,
            efficient: lp || atom.contains(&block.processor),
            low_power: lp,
        });
    }
    let cores_of = |pick: &dyn Fn(&CpuThread) -> bool| {
        threads
            .iter()
            .filter(|t| pick(t))
            .map(|t| t.core)
            .collect::<BTreeSet<_>>()
            .len() as u32
    };
    let [l1, l2, l3] = cache_totals(parsed.blocks.len());
    let base_mhz = procfs::read_u64("/sys/devices/system/cpu/cpu0/cpufreq/base_frequency")
        .map_or(0, |khz| (khz / 1000) as u32);
    let instructions = FLAGS
        .iter()
        .filter(|(flag, _)| parsed.flags.split(' ').any(|f| f == *flag))
        .map(|&(_, name)| name)
        .collect();
    CpuInfo {
        name: parsed.name,
        vendor: parsed.vendor,
        family: parsed.family,
        model: parsed.model,
        stepping: parsed.stepping,
        instructions,
        microcode: parsed.microcode,
        base_mhz,
        base_source: (base_mhz > 0).then_some("cpuid"),
        hybrid,
        sockets: sockets.len().max(1) as u32,
        cores: core_index.len() as u32,
        performance_cores: if hybrid {
            cores_of(&|t| !t.efficient)
        } else {
            0
        },
        efficiency_cores: if hybrid {
            cores_of(&|t| t.efficient && !t.low_power)
        } else {
            0
        },
        low_power_cores: cores_of(&|t| t.low_power),
        logical: threads.len() as u32,
        l1,
        l2,
        l3,
        virtualization: parsed.flags.split(' ').any(|f| f == "vmx" || f == "svm"),
        threads,
        counter_threads: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = "processor\t: 0\nvendor_id\t: GenuineIntel\ncpu family\t: 6\n\
        model\t\t: 186\nmodel name\t: 13th Gen Intel(R) Core(TM) i5-13500HX\nstepping\t: 2\n\
        microcode\t: 0x4121\ncpu MHz\t\t: 800.000\nphysical id\t: 0\ncore id\t\t: 0\n\
        flags\t\t: fpu sse sse2 pni avx avx2 vmx abm\n\n\
        processor\t: 1\nvendor_id\t: GenuineIntel\nmodel\t\t: 186\nphysical id\t: 0\n\
        core id\t\t: 0\nflags\t\t: fpu\n\n\
        processor\t: 2\nphysical id\t: 0\ncore id\t\t: 4\n";

    #[test]
    fn cpuinfo_identity_comes_from_the_first_block_and_topology_from_all() {
        let p = parse_cpuinfo(FIXTURE);
        assert_eq!(p.vendor, "GenuineIntel");
        assert_eq!((p.family, p.model, p.stepping), (6, 186, 2));
        assert_eq!(p.microcode, Some(0x4121));
        assert!(p.name.contains("i5-13500HX"));
        assert!(p.flags.contains("avx2"));
        assert_eq!(p.blocks.len(), 3);
        assert_eq!(p.blocks[2].core_id, Some(4));
    }

    #[test]
    fn cache_sizes_use_binary_units() {
        assert_eq!(parse_cache_size("48K"), 48 * 1024);
        assert_eq!(parse_cache_size("24M\n"), 24 << 20);
        assert_eq!(parse_cache_size(""), 0);
    }

    #[test]
    fn this_machine_has_a_consistent_topology() {
        let info = cpu_info();
        assert!(info.logical >= 1);
        assert_eq!(info.threads.len(), info.logical as usize);
        assert!(info.cores >= 1 && info.cores <= info.logical);
        assert!(info.threads.iter().all(|t| t.core < info.cores));
    }
}
