//! Embeds the icon and text pack, so an installed DeckShell never needs Node, the source tree or a Steam client whose
//! files still look the way they did when it was built. The pack comes from local, uncommitted files:
//!   1. `DECKSHELL_ASSET_PACK` (a directory), 2. `tools/cdp/build/asset-pack`, 3. the local icon cache.
//! Layout: `index.json`, `icons/*.svg`, optional `loc/<steam language>.json`. Make it with `tools/extract-assets/make-pack.sh`.
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

fn read(path: &Path) -> Option<Value> { serde_json::from_slice(&std::fs::read(path).ok()?).ok() }

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    for name in ["DECKSHELL_ASSET_PACK", "XDG_CACHE_HOME"] { println!("cargo:rerun-if-env-changed={name}"); }
    let env = |n: &str| std::env::var_os(n).map(PathBuf::from);
    let cache = env("XDG_CACHE_HOME").or_else(|| env("HOME").map(|h| h.join(".cache"))).unwrap_or_default().join("deckshell/assets");
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/cdp/build/asset-pack");
    let dir = env("DECKSHELL_ASSET_PACK").or_else(|| [repo, cache].into_iter().find(|d| d.join("index.json").is_file()));
    let mut pack = json!({});
    if let Some(dir) = dir {
        println!("cargo:rerun-if-changed={}", dir.join("index.json").display());
        println!("cargo:rerun-if-changed={}", dir.join("loc").display());
        let index = read(&dir.join("index.json")).unwrap_or_else(|| panic!("no asset pack in {}", dir.display()));
        let mut files = Map::new();
        for (name, icon) in index["icons"].as_object().expect("index.json has no icons") {
            let file = icon["file"].as_str().expect("icon without a file");
            let svg = std::fs::read_to_string(dir.join("icons").join(file)).unwrap_or_else(|e| panic!("icon {name}: {e}"));
            files.insert(file.to_owned(), svg.into());
        }
        let loc: Map<String, Value> = ["russian", "english"].iter()
            .filter_map(|l| Some((l.to_string(), read(&dir.join(format!("loc/{l}.json")))?))).collect();
        pack = json!({"index": {"icons": index["icons"], "aliases": index["aliases"]}, "files": files, "loc": loc});
    } else {
        println!("cargo:warning=no Steam asset pack: this build has no icons of its own (run tools/extract-assets/make-pack.sh)");
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("pack.z"), miniz_oxide::deflate::compress_to_vec_zlib(pack.to_string().as_bytes(), 9)).unwrap();
}
