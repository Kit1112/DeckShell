//! dump_strings STEAMUI_DIR OUT_DIR: Russian and English strings of a Steam client as JSON (see tools/extract-assets/make-pack.sh).
fn main() {
    let args: Vec<std::path::PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    for lang in ["russian", "english"] {
        let strings: std::collections::BTreeMap<_, _> = steam_assets::client_strings(&args[0], lang).into_iter().collect();
        assert!(strings.len() > 5000, "{lang}: only {} strings in {}", strings.len(), args[0].display());
        println!("{lang}: {}", strings.len());
        std::fs::write(args[1].join(format!("{lang}.json")), serde_json::to_vec(&strings).unwrap()).unwrap();
    }
}
