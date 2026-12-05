//! Talks to the running Steam client via steam:// URLs and the filesystem.
//! CONTRACT shared with `app`.
pub use steam_data::Game;
pub mod steam_pipe;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{Error, ErrorKind, Result};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};


#[derive(Debug, Clone)]
pub enum SteamPage { Store, StoreApp(u32), Friends, Downloads, Settings, Achievements(u32), Properties(u32), Controller(u32), Screenshots, Keyboard }

/// Pure mapping page -> steam:// URL.
pub fn url_for(page: &SteamPage) -> String {
    match page {
        SteamPage::Store => "steam://store".into(),
        SteamPage::StoreApp(id) => format!("steam://store/{id}"),
        SteamPage::Friends => "steam://open/friends".into(),
        SteamPage::Downloads => "steam://open/downloads".into(),
        SteamPage::Settings => "steam://open/settings".into(),
        SteamPage::Achievements(id) => format!("steam://url/SteamIDAchievementsPage/{id}"),
        SteamPage::Properties(id) => format!("steam://gameproperties/{id}"),
        SteamPage::Controller(id) => format!("steam://controllerconfig/{id}"),
        SteamPage::Screenshots => "steam://open/screenshots".into(),
        SteamPage::Keyboard => "steam://open/keyboard".into(),
    }
}

fn home() -> PathBuf { std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default() }

fn steam_root() -> PathBuf {
    if let Some(r) = std::env::var_os("STEAM_ROOT") { return PathBuf::from(r); }
    let p = home().join(".local/share/Steam");
    if p.exists() { p } else { home().join(".steam/steam") }
}

/// True if the Steam client process from `~/.steam/steam.pid` is alive.
pub fn steam_running() -> bool {
    let pid = home().join(".steam/steam.pid");
    match fs::read_to_string(pid).ok().and_then(|s| s.trim().parse::<u32>().ok()) {
        Some(p) => fs::read_to_string(format!("/proc/{p}/comm")).map(|c| c.trim().starts_with("steam")).unwrap_or(false),
        None => false,
    }
}

/// Hand a steam:// URL to the *running* Steam over `steam.pipe` (`steam_pipe`). Never starts Steam: with no
/// running client the request fails with `NotConnected`. `steam.sh <url>` / `xdg-open` were used here before;
/// both START a client when none is running, and in the gamescope session that client is the stock Gamepad UI
/// (docs/steam-ui-parallel-2026-11-20.md).
pub fn open_url(url: &str) -> Result<()> {
    if !url.starts_with("steam://") { return Err(Error::new(ErrorKind::InvalidInput, "not a steam:// URL")); }
    if deck_system::guard::deny(&format!("steam open_url {url}")) { return Ok(()); }
    steam_pipe::send(&[url])
}

/// Ask the running Steam to exit. With no running Steam nothing happens (`steam -shutdown` would start one).
pub fn request_shutdown() -> Result<()> { steam_pipe::send(&["-shutdown"]) }

pub fn launch(game: &Game) -> Result<()> { open_url(&format!("steam://rungameid/{}", game.rungame_id())) }
pub fn install(app_id: u32) -> Result<()> { open_url(&format!("steam://install/{app_id}")) }
pub fn uninstall(app_id: u32) -> Result<()> { open_url(&format!("steam://uninstall/{app_id}")) }
pub fn open(page: SteamPage) -> Result<()> { open_url(&url_for(&page)) }

// ------------------------------------------------------------ running game

/// Parse the executable and the Steam launch prefix, before any game arguments.
pub fn parse_reaper_cmdline(cmdline: &[u8]) -> Option<u32> {
    let mut args = cmdline.split(|b| *b == 0);
    if args.next()?.rsplit(|b| *b == b'/').next()? != b"reaper"
        || args.next()? != b"SteamLaunch"
    {
        return None;
    }
    let raw: u64 = std::str::from_utf8(args.next()?).ok()?.strip_prefix("AppId=")?.parse().ok()?;
    if args.next()? != b"--" {
        return None;
    }
    let executable = args.next()?.rsplit(|b| *b == b'/').next()?;
    if executable.is_empty() || matches!(executable, b"steam" | b"steam.exe" | b"installscript" | b"runasadmin") {
        return None;
    }
    let id = match u32::try_from(raw) {
        Ok(id) => id,
        // Steam's shortcut GameID carries the AppID in the upper 32 bits.
        Err(_) if raw as u32 == 0x0200_0000 => (raw >> 32) as u32,
        Err(_) => return None,
    };
    (id != 0).then_some(id)
}

fn reaper_app(pid: u32, uid: u32) -> Option<u32> {
    let proc = PathBuf::from(format!("/proc/{pid}"));
    let c = fs::read(proc.join("cmdline")).ok()?;
    let id = parse_reaper_cmdline(&c)?;
    (fs::metadata(proc).ok()?.uid() == uid).then_some(id)
}

fn proc_pids() -> Result<impl Iterator<Item = u32>> {
    Ok(fs::read_dir("/proc")?.flatten().filter_map(|entry| entry.file_name().to_str()?.parse().ok()))
}

fn reapers() -> Result<BTreeMap<u32, Vec<u32>>> {
    let mut apps = BTreeMap::<u32, Vec<u32>>::new();
    let uid = unsafe { libc::geteuid() };
    for pid in proc_pids()? {
        if let Some(app) = reaper_app(pid, uid) {
            apps.entry(app).or_default().push(pid);
        }
    }
    Ok(apps)
}

/// Candidate AppIDs from all active Steam launches. The caller checks app type and account.
pub fn running_game_apps() -> Result<Vec<u32>> {
    Ok(reapers()?.into_keys().collect())
}

/// Single candidate for the session's foreign-Steam-UI guard.
pub fn running_game() -> Option<u32> {
    running_game_apps().ok()?.into_iter().next()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ProcStat {
    parent: u32,
    started: u64,
}

fn proc_stat(pid: u32) -> Option<ProcStat> {
    let s = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut fields = s.get(s.rfind(')')? + 2..)?.split_whitespace();
    Some(ProcStat {
        parent: fields.nth(1)?.parse().ok()?,
        started: fields.nth(17)?.parse().ok()?,
    })
}

/// Walk the process tree of the selected app's reapers. Other Steam launches
/// can share a process group, so group membership alone cannot authorize a signal.
fn stop_targets(
    app_id: u32,
    apps: &BTreeMap<u32, Vec<u32>>,
    stats: &HashMap<u32, ProcStat>,
) -> Vec<u32> {
    let Some(roots) = apps.get(&app_id) else { return Vec::new() };
    let other_roots: HashSet<_> = apps.iter().filter(|(id, _)| **id != app_id)
        .flat_map(|(_, pids)| pids.iter().copied()).collect();
    let mut children = HashMap::<u32, Vec<u32>>::new();
    for (&pid, stat) in stats {
        children.entry(stat.parent).or_default().push(pid);
    }
    let mut pending: Vec<_> = roots.iter().map(|&pid| (pid, false)).collect();
    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    while let Some((pid, children_visited)) = pending.pop() {
        if children_visited {
            targets.push(pid);
        } else if seen.insert(pid) && !other_roots.contains(&pid) {
            // Children first, before their reaper can exit and they are reparented.
            pending.push((pid, true));
            pending.extend(children.get(&pid).into_iter().flatten().map(|&child| (child, false)));
        }
    }
    targets
}

pub fn kill_running_game(app_id: u32) -> Result<()> {
    if deck_system::guard::deny(&format!("kill game appid {app_id}")) { return Ok(()); }
    let stats: HashMap<_, _> = proc_pids()?.filter_map(|pid| Some((pid, proc_stat(pid)?))).collect();
    let mut apps = reapers()?;
    for pids in apps.values_mut() {
        pids.retain(|pid| stats.get(pid).is_some_and(|expected| proc_stat(*pid) == Some(*expected)));
    }
    let targets = stop_targets(app_id, &apps, &stats);
    if targets.is_empty() {
        return Err(Error::new(ErrorKind::NotFound, "no reaper for selected game"));
    }
    let mut failure = None;
    for pid in targets {
        // Skip a vanished or reused PID between enumeration and dispatch.
        let Some(expected) = stats.get(&pid) else { continue };
        if proc_stat(pid).is_none_or(|current| current.started != expected.started) { continue; }
        if unsafe { libc::kill(pid as i32, libc::SIGTERM) } != 0 {
            let error = Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) { failure = Some(error); }
        }
    }
    failure.map_or(Ok(()), Err)
}

// ------------------------------------------------------------ downloads

#[derive(Debug, Clone)]
pub struct Download { pub app_id: u32, pub name: String, pub downloaded: u64, pub total: u64, pub paused: bool }

/// Top-level `"key"  "value"` fields of an ACF file (nested blocks are skipped).
fn acf_fields(text: &str) -> std::collections::HashMap<String, String> {
    let mut m = std::collections::HashMap::new();
    let mut depth = 0i32;
    for line in text.lines() {
        let l = line.trim();
        if l == "{" { depth += 1; continue; }
        if l == "}" { depth -= 1; continue; }
        if depth != 1 { continue; }
        let q: Vec<&str> = l.split('"').collect(); // ["", k, "\t", v, ""]
        if q.len() >= 4 { m.insert(q[1].to_string(), q[3].to_string()); }
    }
    m
}

fn library_dirs(root: &Path) -> Vec<PathBuf> {
    let mut v = vec![root.join("steamapps")];
    if let Ok(t) = fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) {
        for l in t.lines() {
            let q: Vec<&str> = l.trim().split('"').collect();
            if q.len() >= 4 && q[1] == "path" {
                let d = Path::new(&q[3].replace("\\\\", "\\")).join("steamapps");
                if !v.contains(&d) { v.push(d); }
            }
        }
    }
    v
}

// StateFlags bits
const UPDATE_REQUIRED: u32 = 2;
const FULLY_INSTALLED: u32 = 4;
const UPDATE_RUNNING: u32 = 256;
const UPDATE_PAUSED: u32 = 512;
const UPDATE_STARTED: u32 = 1024;
const UNINSTALLING: u32 = 2048;

pub fn downloads(lib: &steam_data::Library) -> Vec<Download> {
    let mut out = Vec::new();
    for dir in library_dirs(&lib.steam_root) {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let fname = e.file_name();
            let fname = fname.to_string_lossy();
            if !(fname.starts_with("appmanifest_") && fname.ends_with(".acf")) { continue; }
            let Ok(text) = fs::read_to_string(e.path()) else { continue };
            let f = acf_fields(&text);
            let num = |k: &str| f.get(k).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            let Some(app_id) = f.get("appid").and_then(|v| v.parse::<u32>().ok()) else { continue };
            let flags = num("StateFlags") as u32;
            if flags & UNINSTALLING != 0 { continue; }
            let in_dl_dir = dir.join("downloading").join(app_id.to_string()).is_dir();
            let active = flags & (UPDATE_RUNNING | UPDATE_PAUSED | UPDATE_STARTED) != 0
                || (flags & UPDATE_REQUIRED != 0 && flags & FULLY_INSTALLED == 0)
                || in_dl_dir;
            if !active { continue; }
            let total = num("BytesToDownload");
            let downloaded = num("BytesDownloaded").min(if total > 0 { total } else { u64::MAX });
            let name = f.get("name").cloned()
                .or_else(|| lib.games.iter().find(|g| g.app_id == app_id).map(|g| g.name.clone()))
                .unwrap_or_else(|| app_id.to_string());
            out.push(Download { app_id, name, downloaded, total, paused: flags & UPDATE_PAUSED != 0 });
        }
    }
    out.sort_by_key(|d| d.app_id);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn urls() {
        assert_eq!(url_for(&SteamPage::Store), "steam://store");
        assert_eq!(url_for(&SteamPage::StoreApp(220)), "steam://store/220");
        assert_eq!(url_for(&SteamPage::Friends), "steam://open/friends");
        assert_eq!(url_for(&SteamPage::Downloads), "steam://open/downloads");
        assert_eq!(url_for(&SteamPage::Settings), "steam://open/settings");
        assert_eq!(url_for(&SteamPage::Achievements(7)), "steam://url/SteamIDAchievementsPage/7");
        assert_eq!(url_for(&SteamPage::Properties(7)), "steam://gameproperties/7");
        assert_eq!(url_for(&SteamPage::Controller(7)), "steam://controllerconfig/7");
        assert_eq!(url_for(&SteamPage::Screenshots), "steam://open/screenshots");
        assert_eq!(url_for(&SteamPage::Keyboard), "steam://open/keyboard");
    }
    #[test]
    fn reaper() {
        let c = b"/home/deck/.steam/root/ubuntu12_32/reaper\0SteamLaunch\0AppId=227300\0--\0/bin/true\0";
        assert_eq!(parse_reaper_cmdline(c), Some(227300));
        assert_eq!(parse_reaper_cmdline(b"/usr/bin/bash\0SteamLaunch\0AppId=1\0"), None);
    }
    #[test]
    fn shortcut_game_id_and_bare_reaper_prefix() {
        assert_eq!(parse_reaper_cmdline(b"reaper\0SteamLaunch\0AppId=12884901888033554432\0--\0game\0"), Some(3_000_000_000));
        assert_eq!(parse_reaper_cmdline(b"reaper\0SteamLaunch\0AppId=4294967297\0--\0game\0"), None);
        assert_eq!(parse_reaper_cmdline(b"not-a-reaper\0SteamLaunch\0AppId=1\0--\0game\0"), None);
        assert_eq!(parse_reaper_cmdline(b"reaper\0other\0SteamLaunch\0AppId=1\0--\0game\0"), None);
        assert_eq!(parse_reaper_cmdline(b"reaper\0SteamLaunch\0AppId=1\0--\0/steam/installscript\0"), None);
    }

    #[test]
    fn stop_scopes_all_reapers_and_descendants_to_the_selected_app() {
        let apps = BTreeMap::from([(42, vec![111, 121]), (43, vec![130, 113])]);
        let stats = [(111, 100), (112, 111), (113, 111), (114, 113), (121, 100), (122, 121), (130, 100), (131, 130)]
            .into_iter().map(|(pid, parent)| (pid, ProcStat { parent, started: 0 })).collect();
        let targets = stop_targets(42, &apps, &stats);
        assert_eq!(targets, [122, 121, 112, 111]);
        assert!(stop_targets(99, &apps, &stats).is_empty());
    }
    #[test]
    fn acf() {
        let t = "\"AppState\"\n{\n\t\"appid\"\t\t\"5\"\n\t\"StateFlags\"\t\t\"1026\"\n\t\"Depots\"\n\t{\n\t\t\"x\"\t\t\"1\"\n\t}\n}\n";
        let f = acf_fields(t);
        assert_eq!(f["appid"], "5");
        assert_eq!(f["StateFlags"], "1026");
        assert!(!f.contains_key("x"));
    }
}
