//! Steam's localization since the Dec 2026 client: ES module chunks (`steamui/chunk~<hash>.js`), one per language and bundle:
//! ``var a=`Text`,b=`…`;export{a as Token,b as "Odd-Token",…}``. The main chunk maps `steamui_russian.json` to its chunk.
//! The files are parsed, never executed.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn is_ident(c: u8) -> bool { c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80 }

/// `export{a as b, c as "d-e", f}` at the end of a chunk → (local, exported).
fn exports(source: &str) -> Vec<(&str, String)> {
    let Some(body) = source.rfind("export{").map(|i| &source[i + 7..]) else { return Vec::new() };
    let body = &body[..body.rfind('}').unwrap_or(0)];
    body.split(',').filter_map(|item| {
        let (local, name) = item.trim().split_once(" as ").unwrap_or((item.trim(), item.trim()));
        (!local.is_empty()).then(|| (local, name.trim_matches(['"', '\'', '`']).to_owned()))
    }).collect()
}

/// Token → text of one localization chunk.
pub fn parse_chunk(source: &str) -> HashMap<String, String> {
    let bytes = source.as_bytes();
    let mut locals = HashMap::new();
    let mut i = 0;
    // `name=<literal>`: jump from string literal to string literal and take the identifier before each `=`.
    while i < bytes.len() {
        if !matches!(bytes[i], b'`' | b'"' | b'\'') { i += 1; continue; }
        let Some((text, end)) = crate::js_string(&source[i..]) else { i += 1; continue };
        if i > 0 && bytes[i - 1] == b'=' {
            let mut start = i - 1;
            while start > 0 && is_ident(bytes[start - 1]) { start -= 1; }
            if start < i - 1 { locals.insert(&source[start..i - 1], text); }
        }
        i += end;
    }
    exports(source).into_iter().filter(|(_, name)| name != "default")
        .filter_map(|(local, name)| Some((name, locals.get(local)?.clone()))).collect()
}

/// The chunk file that a `import(`./chunk~x.js?…`)` right after `<bundle>.json"` names.
fn mapped_chunk(main: &str, bundle: &str) -> Option<String> {
    let mut rest = main;
    loop {
        rest = &rest[rest.find(bundle)? + bundle.len()..];
        let mut end = rest.len().min(200);
        while !rest.is_char_boundary(end) { end -= 1; }
        let near = &rest[..end];
        if let Some(import) = near.find("import(") {
            let name = near[import + 7..].trim_start_matches(['`', '"', '\'', '.', '/']);
            let name = &name[..name.find(".js").map_or(0, |n| n + 3)];
            if !name.is_empty() && !name.contains(['/', '\\']) { return Some(name.to_owned()); }
        }
    }
}

fn scripts(dir: &Path) -> Vec<(u64, PathBuf)> {
    let mut files: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| {
        let path = e.path();
        (path.extension()? == "js").then_some((e.metadata().ok()?.len(), path))
    }).collect();
    files.sort_by(|a, b| b.cmp(a));
    files
}

/// Changes whenever Steam replaces its UI files.
pub fn fingerprint(dir: &Path) -> String {
    let list: String = scripts(dir).iter().map(|(n, p)| format!("{n}{}", p.file_name().unwrap_or_default().to_string_lossy())).collect();
    format!("{:016x}", crate::fnv(list.as_bytes()))
}

/// All strings of a language, or empty if this client has another layout.
pub fn load(dir: &Path, lang: &str) -> HashMap<String, String> {
    let mut all = HashMap::new();
    let mut wanted: Vec<String> = ["steamui", "shared", "friendsui"].iter().map(|k| format!("{k}_{lang}.json")).collect();
    // The map sits in the main bundle, one of the largest scripts.
    for (_, path) in scripts(dir).into_iter().take(40) {
        if wanted.is_empty() { break; }
        let Ok(main) = std::fs::read_to_string(&path) else { continue };
        wanted.retain(|bundle| {
            let Some(chunk) = mapped_chunk(&main, bundle) else { return true };
            let Ok(text) = std::fs::read_to_string(dir.join(chunk)) else { return true };
            for (k, v) in parse_chunk(&text) { all.entry(k).or_insert(v); }
            false
        });
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_is_parsed_without_running_it() {
        let m = parse_chunk("var ee=`russian`,a=`Назад`,b=`it\\`s \\u0041=\\\"x\\\"`,$c=\"line\\nbreak\",d={k:`no`};export{a as Back,b as Odd,$c as \"With-Dash\",d as default,ee as language};");
        assert_eq!(m["Back"], "Назад");
        assert_eq!(m["Odd"], "it`s A=\"x\"");
        assert_eq!(m["With-Dash"], "line\nbreak");
        assert!(!m.contains_key("default"));
        assert!(parse_chunk("garbage `unterminated").is_empty());
    }

    #[test]
    fn language_is_found_through_the_import_map() {
        let dir = tempfile::tempdir().unwrap();
        let w = |n: &str, t: &str| std::fs::write(dir.path().join(n), t).unwrap();
        w("chunk~main.js", &format!("/*{}*/var m={{\"../../localization/steamui_russian.json\":()=>D(()=>import(`./chunk~1.js?contenthash=x`),[]),\"../../../../shared/localization/shared_russian.json\":()=>D(()=>import(`./chunk~2.js?contenthash=y`),[])}}", "x".repeat(500)));
        w("chunk~1.js", "var a=`Играть`,b=`Общее UI`;export{a as Play,b as Both};");
        w("chunk~2.js", "var a=`Отмена`,b=`Общее`;export{a as Cancel,b as Both};");
        let m = load(dir.path(), "russian");
        assert_eq!((m["Play"].as_str(), m["Cancel"].as_str(), m["Both"].as_str()), ("Играть", "Отмена", "Общее UI"));
        assert!(load(dir.path(), "klingon").is_empty());
        let before = fingerprint(dir.path());
        w("chunk~3.js", "x");
        assert_ne!(before, fingerprint(dir.path()));
    }
}
