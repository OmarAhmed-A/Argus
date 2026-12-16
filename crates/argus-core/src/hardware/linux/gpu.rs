//! Display adapters from `/sys/class/drm`: identity for every driver, and
//! utilization, memory, clocks, temperature and power where the kernel driver
//! exposes them (amdgpu fully, i915 clocks, hwmon sensors of any driver).

use std::sync::Arc;

use super::super::{GpuInfo, GpuStats};
use crate::gpu_process::{GpuAdapters, GpuMemoryLayout};
use crate::linux::procfs::{self, Reread};

const DRM: &str = "/sys/class/drm";
const PCI_IDS: &[&str] = &["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids"];

struct Card {
    id: u64,
    info: Arc<GpuInfo>,
    discrete: bool,
    busy: Option<Reread>,
    vram_used: Option<Reread>,
    gtt_used: Option<Reread>,
    temperature: Option<Reread>,
    fan: Option<Reread>,
    power: Option<Reread>,
    power_cap: Option<Reread>,
    clock_hz: Option<Reread>,
    voltage_mv: Option<Reread>,
    /// i915 clocks, MHz.
    gt_cur: Option<Reread>,
}

pub(super) struct GpuTracker {
    cards: Vec<Card>,
}

impl GpuTracker {
    pub(super) fn new() -> Self {
        Self { cards: enumerate() }
    }

    pub(super) fn refresh(&mut self) {
        self.cards = enumerate();
    }

    pub(super) fn adapters(&self) -> GpuAdapters {
        GpuAdapters {
            listed: self
                .cards
                .iter()
                .map(|c| {
                    let layout = if c.discrete {
                        GpuMemoryLayout::Discrete
                    } else {
                        GpuMemoryLayout::Unified
                    };
                    (c.id, layout)
                })
                .collect(),
            ignored: Default::default(),
        }
    }

    pub(super) fn sample(&mut self) -> Vec<GpuStats> {
        self.cards.iter_mut().map(Card::sample).collect()
    }
}

fn number(file: &mut Option<Reread>) -> Option<u64> {
    file.as_mut()?.read()?.trim().parse().ok()
}

impl Card {
    fn sample(&mut self) -> GpuStats {
        let util = number(&mut self.busy).map_or(0.0, |p| p.min(100) as f32);
        let milli = |v: Option<u64>| v.map(|v| v as f32 / 1000.0);
        let clock = number(&mut self.clock_hz)
            .map(|hz| hz as f32 / 1e6)
            .or_else(|| number(&mut self.gt_cur).map(|mhz| mhz as f32));
        GpuStats {
            info: self.info.clone(),
            util,
            engines: vec![util],
            dedicated_used: number(&mut self.vram_used).unwrap_or(0),
            shared_used: number(&mut self.gtt_used).unwrap_or(0),
            temperature: milli(number(&mut self.temperature)),
            fan_rpm: number(&mut self.fan).map(|v| v as u32),
            board_power: number(&mut self.power).map(|uw| uw as f32 / 1e6),
            board_power_limit: number(&mut self.power_cap).map(|uw| uw as f32 / 1e6),
            clock_mhz: clock,
            voltage_mv: number(&mut self.voltage_mv).map(|v| v as u32),
            ..GpuStats::default()
        }
    }
}

/// `card<N>` entries only; connectors (`card0-DP-1`) and render nodes are not adapters.
fn card_index(name: &str) -> Option<u64> {
    name.strip_prefix("card")?.parse().ok()
}

fn enumerate() -> Vec<Card> {
    let ids = pci_ids();
    super::entries_with_prefix(DRM, "card")
        .iter()
        .filter_map(|n| card_index(n))
        .filter_map(|index| open_card(index, ids.as_deref()))
        .collect()
}

fn pci_ids() -> Option<String> {
    PCI_IDS.iter().find_map(|p| std::fs::read_to_string(p).ok())
}

fn hex(path: &str) -> Option<u32> {
    u32::from_str_radix(procfs::read_trimmed(path)?.trim_start_matches("0x"), 16).ok()
}

fn open_card(index: u64, ids: Option<&str>) -> Option<Card> {
    let dir = format!("{DRM}/card{index}/device");
    let vendor = hex(&format!("{dir}/vendor"))?;
    let device = hex(&format!("{dir}/device")).unwrap_or(0);
    let slot = std::fs::canonicalize(&dir)
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
    let file = |name: &str| {
        let path = format!("{dir}/{name}");
        std::path::Path::new(&path)
            .exists()
            .then(|| Reread::new(path))
    };
    let vram_total = procfs::read_u64(&format!("{dir}/mem_info_vram_total")).unwrap_or(0);
    let gtt_total = procfs::read_u64(&format!("{dir}/mem_info_gtt_total")).unwrap_or(0);
    let hwmon = super::device_hwmon(&dir);
    let sensor = |name: &str| {
        hwmon.as_ref().and_then(|h| {
            let path = format!("{h}/{name}");
            std::path::Path::new(&path)
                .exists()
                .then(|| Reread::new(path))
        })
    };
    let integrated_slot = slot.as_deref() == Some("0000:00:02.0");
    let busy = file("gpu_busy_percent");
    let info = GpuInfo {
        id: index.to_string(),
        history_id: slot.clone(),
        name: device_name(vendor, device, ids),
        dedicated_total: vram_total,
        shared_total: gtt_total,
        engines: vec!["3D".to_owned()],
        intel_integrated: vendor == 0x8086 && integrated_slot,
        ..GpuInfo::default()
    };
    Some(Card {
        id: index,
        discrete: vram_total > 0,
        info: Arc::new(info),
        busy,
        vram_used: file("mem_info_vram_used"),
        gtt_used: file("mem_info_gtt_used"),
        temperature: sensor("temp1_input"),
        fan: sensor("fan1_input"),
        power: sensor("power1_average").or_else(|| sensor("power1_input")),
        power_cap: sensor("power1_cap"),
        clock_hz: sensor("freq1_input"),
        voltage_mv: sensor("in0_input"),
        gt_cur: {
            let path = format!("{DRM}/card{index}/gt_cur_freq_mhz");
            std::path::Path::new(&path)
                .exists()
                .then(|| Reread::new(path))
        },
    })
}

/// The adapter's marketing name from `pci.ids` where the system has it, else
/// the vendor and device number.
fn device_name(vendor: u32, device: u32, ids: Option<&str>) -> String {
    let short = match vendor {
        0x10de => "NVIDIA",
        0x1002 => "AMD",
        0x8086 => "Intel",
        0x1af4 => "Virtio",
        0x15ad => "VMware",
        _ => "",
    };
    match ids.and_then(|t| lookup_pci(t, vendor, device)) {
        Some((vendor_name, name)) => {
            // Names like `AD107M [GeForce RTX 4060 Max-Q]` carry the product in brackets.
            let product = match (name.find('['), name.rfind(']')) {
                (Some(a), Some(b)) if a < b => name[a + 1..b].to_owned(),
                _ => name,
            };
            let maker = if short.is_empty() {
                vendor_name
                    .split([' ', ','])
                    .next()
                    .unwrap_or("")
                    .to_owned()
            } else {
                short.to_owned()
            };
            if product.starts_with(&maker) {
                product
            } else {
                format!("{maker} {product}")
            }
        }
        None if short.is_empty() => format!("GPU {vendor:04x}:{device:04x}"),
        None => format!("{short} GPU {device:04x}"),
    }
}

/// Vendor and device names from the text of `pci.ids`.
pub(super) fn lookup_pci(text: &str, vendor: u32, device: u32) -> Option<(String, String)> {
    let vendor_key = format!("{vendor:04x}  ");
    let device_key = format!("\t{device:04x}  ");
    let mut lines = text.lines();
    let vendor_name = lines
        .by_ref()
        .find_map(|l| l.strip_prefix(&vendor_key))?
        .to_owned();
    for line in lines {
        if !line.starts_with('\t') && !line.starts_with('#') && !line.is_empty() {
            break;
        }
        if let Some(name) = line.strip_prefix(&device_key) {
            return Some((vendor_name, name.to_owned()));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDS: &str = "# comment\n1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t73bf  Navi 21 [Radeon RX 6800/6800 XT / 6900 XT]\n\
        10de  NVIDIA Corporation\n\t2882  AD107M [GeForce RTX 4060 Max-Q]\n\t2883  Other\n\
        8086  Intel Corporation\n\ta7a1  Raptor Lake-S UHD Graphics\n";

    #[test]
    fn pci_names_are_looked_up_by_vendor_then_device() {
        assert_eq!(
            lookup_pci(IDS, 0x10de, 0x2882).unwrap().1,
            "AD107M [GeForce RTX 4060 Max-Q]"
        );
        assert!(lookup_pci(IDS, 0x10de, 0xa7a1).is_none());
        assert!(lookup_pci(IDS, 0x1234, 0).is_none());
    }

    #[test]
    fn display_names_prefer_the_bracketed_product() {
        assert_eq!(
            device_name(0x10de, 0x2882, Some(IDS)),
            "NVIDIA GeForce RTX 4060 Max-Q"
        );
        assert_eq!(
            device_name(0x8086, 0xa7a1, Some(IDS)),
            "Intel Raptor Lake-S UHD Graphics"
        );
        assert_eq!(device_name(0x1002, 0xffff, None), "AMD GPU ffff");
    }

    #[test]
    fn connectors_are_not_cards() {
        assert_eq!(card_index("card1"), Some(1));
        assert_eq!(card_index("card1-DP-1"), None);
        assert_eq!(card_index("renderD128"), None);
    }

    #[test]
    fn this_machine_lists_and_samples_its_gpus() {
        let mut t = GpuTracker::new();
        let stats = t.sample();
        assert_eq!(stats.len(), t.adapters().listed.len());
        for g in stats {
            assert!((0.0..=100.0).contains(&g.util));
        }
    }
}
