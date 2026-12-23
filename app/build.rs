use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let extractor = "../tools/extract-assets";
    for file in ["internet.mjs", "lib.mjs", "sandbox.mjs"] {
        println!("cargo:rerun-if-changed={extractor}/{file}");
    }
    println!("cargo:rerun-if-env-changed=DECKSHELL_SP_JS");
    println!("cargo:rerun-if-changed=src/assets.rs");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    interface_svgs(extractor, &out);
    cache_controller_glyphs(&out);

    let cfg = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into())
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/appwindow.slint", cfg).unwrap();
}

/// The settings and controller SVGs, never kept in Git. Sources, in order: a webpack Steam bundle (`DECKSHELL_SP_JS`, the
/// development copy, the local client), the asset pack, and blanks: Steam clients from Dec 2026 have no such bundle, and
/// the build must not depend on which client is installed.
fn interface_svgs(extractor: &str, out: &Path) {
    let steam = std::env::var_os("DECKSHELL_STEAM").map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share/Steam")));
    let bundle = std::env::var_os("DECKSHELL_SP_JS").map(PathBuf::from).into_iter()
        .chain([PathBuf::from("../tools/cdp/build/src/sp.js")])
        .chain(steam.map(|s| s.join("steamui/sp.js")))
        .find(|p| p.is_file());
    if let Some(bundle) = bundle {
        println!("cargo:rerun-if-changed={}", bundle.display());
        let status = Command::new("node").arg(format!("{extractor}/internet.mjs")).arg(&bundle).arg(out).status()
            .expect("Node.js is required to extract the interface SVGs from the Steam UI bundle");
        assert!(status.success(), "Steam interface SVG extraction failed");
        return;
    }
    let pack = std::env::var_os("DECKSHELL_ASSET_PACK").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("../tools/cdp/build/asset-pack")).join("svgs");
    let source = std::fs::read_to_string("src/assets.rs").unwrap();
    let mut missing = 0;
    for list in source.split("bundled_svgs![").skip(1) {
        for line in list[..list.find("];").unwrap()].lines().filter(|l| !l.trim_start().starts_with("//")) {
            for name in line.split('"').skip(1).step_by(2) {
                let svg = std::fs::read_to_string(pack.join(format!("{name}.svg"))).unwrap_or_else(|_| {
                    missing += 1;
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 36 36"></svg>"#.into()
                });
                std::fs::write(out.join(format!("{name}.svg")), svg).unwrap();
            }
        }
    }
    if missing > 0 {
        println!("cargo:warning={missing} interface icons are blank: no Steam bundle and no asset pack (tools/extract-assets/make-pack.sh)");
    }
}

fn cache_controller_glyphs(out: &Path) {
    for name in ["DECKSHELL_STEAM", "HOME"] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    let steam = std::env::var_os("DECKSHELL_STEAM")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(
                std::env::var_os("HOME").expect("set DECKSHELL_STEAM to a local Steam install"),
            )
            .join(".local/share/Steam")
        });
    let source = steam.join("controller_base/images/api");
    let mut files = Vec::new();
    for variant in ["dark", "knockout", "light"] {
        let dir = source.join(variant);
        println!("cargo:rerun-if-changed={}", dir.display());
        let target = out.join("controller-glyphs").join(variant);
        std::fs::create_dir_all(&target).unwrap();
        let entries = std::fs::read_dir(&dir).unwrap_or_else(|err| {
            panic!("Cannot read Steam glyphs at {}: {err}. Set DECKSHELL_STEAM to a local Steam install.", dir.display());
        });
        let previous_count = files.len();
        for entry in entries {
            let entry = entry.unwrap();
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if !(name.starts_with("sd_") || name.starts_with("shared_")) {
                continue;
            }
            let (style, glyph) = if let Some(glyph) = name.strip_suffix("_md.png") {
                (format!("{variant}.md"), glyph)
            } else if let Some(glyph) = name.strip_suffix(".svg").filter(|_| variant == "knockout")
            {
                (variant.to_owned(), glyph)
            } else {
                continue;
            };
            std::fs::copy(entry.path(), target.join(name)).unwrap();
            files.push(format!(
                "    ({style:?}, {glyph:?}) => Some(include_bytes!({:?}).as_slice()),\n",
                format!("controller-glyphs/{variant}/{name}")
            ));
        }
        assert!(
            files.len() > previous_count,
            "No Steam controller glyphs in {}",
            dir.display()
        );
    }
    files.sort_unstable();
    std::fs::write(out.join("controller_glyphs.rs"), format!(
        "fn controller_glyph_bytes(variant: &str, name: &str) -> Option<&'static [u8]> {{\nmatch (variant, name) {{\n{}    _ => None,\n}}\n}}\n",
        files.concat(),
    )).unwrap();
}
