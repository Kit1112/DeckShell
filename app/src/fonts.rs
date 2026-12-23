//! Steam's UI font. Steam keeps Motiva Sans in an encrypted package and serves it to its own pages; DeckShell asks the
//! running client once and keeps the files in `~/.local/share/deckshell/fonts`, so an installed DeckShell looks like
//! Steam without any script from the source tree. Used from the next start (`load_fonts` in main.rs).
use std::path::Path;

const WEIGHTS: [&str; 8] = ["Regular", "Medium", "Bold", "ExtraBold", "Black", "Light", "Thin", "BoldItalic"];

fn script(weight: &str) -> String {
    format!("(async()=>{{const r=await fetch('/custom_fonts/clientui.uifont?MotivaSans-{weight}');if(r.status!==200)return null;\
const b=new Uint8Array(await r.arrayBuffer());let s='';for(const x of b)s+=(x+256).toString(16).slice(1);return s}})()")
}

/// Hex text of a TrueType/OpenType file.
fn decode(hex: &str) -> Option<Vec<u8>> {
    if hex.len() % 2 != 0 || !hex.is_ascii() { return None; }
    let bytes: Option<Vec<u8>> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok()).collect();
    bytes.filter(|b| b.len() > 1000 && (b.starts_with(&[0, 1, 0, 0]) || b.starts_with(b"OTTO")) && ttf_parser::Face::parse(b, 0).is_ok())
}

fn save(dir: &Path, weight: &str, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let temp = dir.join(format!(".{weight}.tmp"));
    std::fs::write(&temp, bytes)?;
    std::fs::rename(temp, dir.join(format!("MotivaSans-{weight}.ttf")))
}

/// Fetch the weights that are missing on disk. Called from the bridge worker after a connection.
pub fn ensure(bridge: &steam_bridge::Bridge) {
    if crate::actions::dryrun() || std::env::var_os("DECKSHELL_FONT_DIR").is_some() { return; }
    let Some(home) = std::env::var_os("HOME") else { return };
    let dir = Path::new(&home).join(".local/share/deckshell/fonts");
    let mut got = 0;
    for weight in WEIGHTS.iter().filter(|w| !dir.join(format!("MotivaSans-{w}.ttf")).is_file()) {
        let font = bridge.eval_json(&script(weight)).ok().and_then(|v| decode(v.as_str()?));
        if font.is_some_and(|f| save(&dir, weight, &f).is_ok()) { got += 1; }
    }
    if got > 0 { eprintln!("[deckshell] fonts: {got} Motiva Sans files taken from Steam, used from the next start"); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_real_font_is_saved() {
        assert!(decode("zz").is_none() && decode("0").is_none() && decode(&"00".repeat(2000)).is_none());
        assert!(decode(&format!("00010000{}", "00".repeat(2000))).is_none(), "a header alone is not a font");
        assert!(script("Bold").contains("MotivaSans-Bold'"));
    }
}
