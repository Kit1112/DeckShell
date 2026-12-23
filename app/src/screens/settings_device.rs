//! Settings → System: the "name value" rows describe the device DeckShell runs on. The generated page has the names only;
//! every value is read here from the system, and what cannot be read without root or guessing is shown as "—".
use super::PRow;
use std::{collections::HashSet, fs, path::Path};

pub(super) fn fill(rows: &mut [PRow], steam_root: &Path) {
    let facts = Facts::read(steam_root);
    for r in rows {
        let Some(n) = r.key.strip_prefix("settings.capture.system.").and_then(|k| k.strip_suffix(".label")?.parse::<u32>().ok()) else { continue };
        if let Some(value) = facts.value(n) { r.lab = format!("{} · {value}", r.lab); }
    }
}

#[derive(Default)]
struct Facts { os: String, cpu: String, mem: String, manifest: String, host: String, kernel: String, bios: String, max_khz: String, vram: Option<u64> }

fn text(p: impl AsRef<Path>) -> String { fs::read_to_string(p).map(|s| s.trim().to_owned()).unwrap_or_default() }

impl Facts {
    fn read(steam_root: &Path) -> Facts {
        let newest = fs::read_dir(steam_root.join("package")).into_iter().flatten().flatten()
            .filter(|e| { let n = e.file_name(); let n = n.to_string_lossy(); n.starts_with("steam_client_") && n.ends_with(".manifest") })
            .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
        Facts {
            os: text("/etc/os-release"), cpu: text("/proc/cpuinfo"), mem: text("/proc/meminfo"),
            manifest: newest.map(|e| text(e.path())).unwrap_or_default(),
            host: text("/proc/sys/kernel/hostname"), kernel: text("/proc/sys/kernel/osrelease"), bios: text("/sys/class/dmi/id/bios_version"),
            max_khz: text("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq"),
            vram: fs::read_dir("/sys/class/drm").into_iter().flatten().flatten()
                .filter_map(|e| text(e.path().join("device/mem_info_vram_total")).parse().ok()).max(),
        }
    }

    /// Value of row `n` of the generated page; `None` for rows that are not a fact.
    fn value(&self, n: u32) -> Option<String> {
        let os = |k: &str| self.os.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).map(|v| v.trim_matches('"').to_owned());
        let cpu = |k: &str| self.cpu.lines().find_map(|l| { let (a, b) = l.split_once(':')?; (a.trim() == k).then(|| b.trim().to_owned()) });
        let gib = |bytes: u64| format!("{:.0} GB", bytes as f64 / f64::from(1 << 30));
        let steam = self.manifest.lines().find_map(|l| l.trim().strip_prefix("\"version\"").map(|v| v.trim().trim_matches('"').to_owned()));
        let logical = self.cpu.lines().filter(|l| l.starts_with("processor")).count();
        let v = match n {
            29 => Some(self.host.clone()),
            31 => os("NAME"),
            32 => os("VERSION_CODENAME"),
            33 => os("VARIANT_ID"),
            34 => os("VERSION_ID"),
            35 => os("BUILD_ID"),
            36 => Some(self.kernel.clone()),
            40 => Some(self.bios.clone()),
            41 => steam,
            // Steam's version is the time of its build.
            42 => steam.and_then(|v| v.parse().ok()).map(day),
            37 | 38 | 39 | 43 | 44 | 56 | 57 => None,
            49 => cpu("vendor_id"),
            50 => cpu("model name"),
            51 => self.max_khz.parse::<f64>().ok().map(|k| format!("{:.2} GHz", k / 1e6)),
            52 => {
                let mut cores = HashSet::new();
                for block in self.cpu.split("\n\n") {
                    let id = |k: &str| block.lines().find(|l| l.starts_with(k)).and_then(|l| l.split(':').nth(1)).map(str::trim);
                    if let Some(core) = id("core id") { cores.insert((id("physical id"), core)); }
                }
                (!cores.is_empty()).then(|| cores.len().to_string())
            }
            53 => (logical > 0).then(|| logical.to_string()),
            54 => std::thread::available_parallelism().ok().map(|n| n.to_string()),
            55 => self.mem.lines().find_map(|l| l.strip_prefix("MemTotal:")?.split_whitespace().next()?.parse::<u64>().ok()).map(|k| gib(k * 1024)),
            58 => self.vram.map(gib),
            _ => return None,
        };
        Some(v.filter(|v| !v.is_empty()).unwrap_or_else(|| "—".into()))
    }
}

/// `YYYY-MM-DD` (UTC) of a Unix time (Howard Hinnant's civil_from_days).
fn day(secs: i64) -> String {
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_rows_show_this_device_and_never_an_empty_value() {
        let f = Facts {
            os: "NAME=\"SteamOS\"\nVERSION_ID=3.9.10\nVARIANT_ID=steamdeck".into(),
            cpu: "processor\t: 0\nmodel name\t: Test CPU\nphysical id\t: 0\ncore id\t\t: 0\n\nprocessor\t: 1\nphysical id\t: 0\ncore id\t\t: 0".into(),
            mem: "MemTotal:       15126908 kB".into(), max_khz: "3500000".into(), manifest: "\"client\"\n{\n\t\"version\"\t\t\"1792618285\"".into(),
            vram: Some(1 << 30), ..Default::default()
        };
        let v = |n| f.value(n).unwrap();
        assert_eq!([v(31), v(34), v(35), v(37)], ["SteamOS", "3.9.10", "—", "—"]);
        assert_eq!([v(41), v(42)], ["1792618285", "2026-10-21"]);
        assert_eq!([v(50), v(51), v(52), v(53), v(55), v(58)], ["Test CPU", "3.50 GHz", "1", "2", "14 GB", "1 GB"]);
        assert_eq!(f.value(45), None);
        assert_eq!(day(0), "1970-01-01");
        assert_eq!(day(951_782_400), "2000-02-29");
    }

    #[test]
    fn every_value_row_of_the_page_is_filled() {
        let pages: serde_json::Value = serde_json::from_str(super::super::PAGES_JSON).unwrap();
        let mut rows = super::super::parse_captured_rows(&pages["system"]);
        fill(&mut rows, Path::new("/nonexistent"));
        for n in [29, 31, 34, 40, 41, 50, 58] {
            let key = format!("settings.capture.system.{n}.label");
            let row = rows.iter().find(|r| r.key == key).unwrap();
            assert!(row.lab.contains(" · ") && !row.lab.starts_with(" · "), "{key}: {}", row.lab);
        }
    }
}
