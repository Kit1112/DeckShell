//! The icon and text pack embedded by `build.rs`.
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

static BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pack.z"));

fn read() -> Value {
    miniz_oxide::inflate::decompress_to_vec_zlib(BYTES).ok()
        .and_then(|json| serde_json::from_slice(&json).ok()).unwrap_or_default()
}

/// Changes with every pack content (FNV-1a), so an update of DeckShell also refreshes the icons on disk.
pub fn id() -> String {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| format!("{:016x}", crate::fnv(BYTES))).clone()
}

/// (icons, Russian strings, English strings) in this binary.
pub fn counts() -> (usize, usize, usize) {
    let pack = read();
    let n = |v: &Value| v.as_object().map_or(0, |o| o.len());
    (n(&pack["index"]["icons"]), n(&pack["loc"]["russian"]), n(&pack["loc"]["english"]))
}

/// Every icon name and alias in this binary.
pub fn names() -> Vec<String> {
    let pack = read();
    ["icons", "aliases"].iter().filter_map(|k| pack["index"][k].as_object()).flat_map(|o| o.keys().cloned()).collect()
}

pub fn strings(lang: &str) -> HashMap<String, String> { crate::string_map(&read()["loc"][lang]) }

/// Write the icons into the cache directory; the index goes last, so a cut-off copy is seen as incomplete and redone.
pub fn unpack(dir: &Path) -> bool {
    let pack = read();
    let (Some(files), true) = (pack["files"].as_object(), pack["index"].is_object()) else { return false };
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(dir.join("icons"))?;
        for (name, svg) in files { std::fs::write(dir.join("icons").join(name), svg.as_str().unwrap_or_default())?; }
        let temp = dir.join(format!("index.{}.tmp", std::process::id()));
        std::fs::write(&temp, pack["index"].to_string())?;
        std::fs::rename(temp, dir.join("index.json"))?;
        std::fs::write(dir.join("pack-id"), id())
    };
    write().map_err(|e| eprintln!("[deckshell] icons: cannot write {}: {e}", dir.display())).is_ok()
}
