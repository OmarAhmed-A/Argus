//! Batteries from `/sys/class/power_supply`.

use std::sync::Arc;

use super::super::{BatteryInfo, BatteryStats};
use super::entries_with_prefix;
use crate::linux::procfs::{read_i64, read_trimmed};

const DIR: &str = "/sys/class/power_supply";

pub(super) struct BatteryTracker {
    infos: Vec<(String, Arc<BatteryInfo>)>,
    scanned: Option<std::time::Instant>,
}

impl BatteryTracker {
    pub(super) fn new() -> Self {
        Self {
            infos: Vec::new(),
            scanned: None,
        }
    }

    pub(super) fn sample(&mut self) -> Vec<BatteryStats> {
        // Batteries come and go only on docks; capacity wear drifts slowly.
        if self
            .scanned
            .is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(30))
        {
            self.scanned = Some(std::time::Instant::now());
            self.infos = entries_with_prefix(DIR, "")
                .into_iter()
                .filter(|n| read_trimmed(&format!("{DIR}/{n}/type")).as_deref() == Some("Battery"))
                .filter(|n| read_trimmed(&format!("{DIR}/{n}/scope")).as_deref() != Some("Device"))
                .map(|n| {
                    let info = Arc::new(info_of(&n));
                    (n, info)
                })
                .collect();
        }
        let plugged = mains_online();
        self.infos
            .iter()
            .filter_map(|(name, info)| stats_of(name, info.clone(), plugged))
            .collect()
    }
}

fn mains_online() -> bool {
    entries_with_prefix(DIR, "").iter().any(|n| {
        read_trimmed(&format!("{DIR}/{n}/type")).is_some_and(|t| t == "Mains" || t == "USB")
            && read_i64(&format!("{DIR}/{n}/online")) == Some(1)
    })
}

/// The kernel's chemistry name as the four-letter code Windows reports.
fn chemistry(technology: &str) -> &'static str {
    match technology {
        "Li-ion" => "LION",
        "Li-poly" => "LiP",
        "LiFe" => "LiFe",
        "NiMH" => "NiMH",
        "NiCd" => "NiCd",
        "NiZn" => "NiZn",
        "LiMn" => "LiMn",
        _ => "",
    }
}

/// µWh from an energy file, or from charge (µAh) at the design voltage.
fn microwatt_hours(dir: &str, energy: &str, charge: &str) -> Option<u64> {
    if let Some(e) = read_i64(&format!("{dir}/{energy}")) {
        return u64::try_from(e).ok();
    }
    let c = read_i64(&format!("{dir}/{charge}"))?;
    let v = read_i64(&format!("{dir}/voltage_min_design"))
        .or_else(|| read_i64(&format!("{dir}/voltage_now")))?;
    u64::try_from(c.checked_mul(v)? / 1_000_000).ok()
}

fn info_of(name: &str) -> BatteryInfo {
    let dir = format!("{DIR}/{name}");
    let text = |f: &str| read_trimmed(&format!("{dir}/{f}")).unwrap_or_default();
    BatteryInfo {
        id: name.to_owned(),
        name: text("model_name"),
        manufacturer: text("manufacturer"),
        serial: text("serial_number"),
        chemistry: chemistry(&text("technology")).to_owned(),
        designed_capacity: microwatt_hours(&dir, "energy_full_design", "charge_full_design")
            .map(|v| (v / 1000) as u32),
        full_capacity: microwatt_hours(&dir, "energy_full", "charge_full")
            .map(|v| (v / 1000) as u32),
        cycle_count: read_i64(&format!("{dir}/cycle_count"))
            .and_then(|c| u32::try_from(c).ok())
            .filter(|c| *c > 0),
        manufactured: None,
    }
}

fn stats_of(name: &str, info: Arc<BatteryInfo>, mains: bool) -> Option<BatteryStats> {
    let dir = format!("{DIR}/{name}");
    let status = read_trimmed(&format!("{dir}/status"))?;
    // A battery bay with no battery in it.
    if read_i64(&format!("{dir}/present")) == Some(0) {
        return None;
    }
    let capacity = microwatt_hours(&dir, "energy_now", "charge_now").map(|v| (v / 1000) as u32);
    let percent = read_i64(&format!("{dir}/capacity"))
        .map(|p| p as f32)
        .or_else(|| {
            let full = info.full_capacity.filter(|f| *f > 0)?;
            Some(capacity? as f32 / full as f32 * 100.0)
        })?
        .clamp(0.0, 100.0);
    let voltage = read_i64(&format!("{dir}/voltage_now")).map(|v| (v / 1000).max(0) as u32);
    // Power in µW, or current (µA) times voltage.
    let power_uw = read_i64(&format!("{dir}/power_now")).or_else(|| {
        Some(
            read_i64(&format!("{dir}/current_now"))?
                .checked_mul(read_i64(&format!("{dir}/voltage_now"))?)?
                / 1_000_000,
        )
    });
    let state = match status.as_str() {
        "Charging" => "charging",
        "Discharging" => "discharging",
        "Full" => "full",
        _ => "idle",
    };
    let rate_mw = power_uw.map(|p| (p.abs() / 1000) as i32);
    let rate = rate_mw.map(|r| if state == "discharging" { -r } else { r });
    let remaining = (state == "discharging")
        .then(|| {
            let (cap, mw) = (capacity? as u64, rate_mw? as u64);
            (mw > 0).then(|| (cap * 3600 / mw) as u32)
        })
        .flatten();
    Some(BatteryStats {
        info,
        percent,
        capacity,
        rate,
        voltage,
        state,
        plugged_in: mains || state != "discharging",
        critical: read_trimmed(&format!("{dir}/capacity_level")).as_deref() == Some("Critical"),
        remaining,
        temperature: read_i64(&format!("{dir}/temp")).map(|t| t as f32 / 10.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chemistry_names_become_four_letter_codes() {
        assert_eq!(chemistry("Li-ion"), "LION");
        assert_eq!(chemistry("Li-poly"), "LiP");
        assert_eq!(chemistry("unknown"), "");
    }

    #[test]
    fn sampling_does_not_fail_without_a_battery() {
        let mut t = BatteryTracker::new();
        for b in t.sample() {
            assert!((0.0..=100.0).contains(&b.percent));
        }
    }
}
