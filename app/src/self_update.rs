//! DeckShell's own update from its public GitHub releases, without a terminal: find the latest release, download it, check
//! the SHA-256 published with it, prove that the new binary starts here, keep the old files, swap. The running copy goes on
//! until the owner restarts DeckShell; the session wrapper then starts the new one. User-level only, like `install.sh`.
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

const REPO: &str = "https://github.com/Kit1112/DeckShell";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_PACKAGE: u64 = 400 << 20;

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// Not looked yet.
    Unknown,
    Checking,
    Current,
    Available(String),
    /// Version, percent.
    Downloading(String, u8),
    Installing(String),
    /// Installed; runs after a restart of DeckShell.
    Ready(String),
    Failed(Failure),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    /// No answer from GitHub.
    Network,
    /// The download does not match its published checksum.
    Checksum,
    /// The new program does not start on this system; nothing was changed.
    DoesNotRun,
    /// This copy was not put in place by the user-level installer.
    NotInstalled,
    Install(String),
}

static PHASE: Mutex<Phase> = Mutex::new(Phase::Unknown);
pub fn phase() -> Phase { PHASE.lock().unwrap().clone() }
fn set(p: Phase) { *PHASE.lock().unwrap() = p; }

impl Phase {
    pub fn busy(&self) -> bool { matches!(self, Phase::Checking | Phase::Downloading(..) | Phase::Installing(_)) }
}

/// Take the phase over for a new job unless one is running.
fn begin(next: impl FnOnce(&Phase) -> Option<Phase>) -> bool {
    let mut now = PHASE.lock().unwrap();
    if now.busy() { return false; }
    let Some(p) = next(&now) else { return false };
    *now = p;
    true
}

/// Look for a newer release. `done` runs on the worker thread.
pub fn check(done: impl FnOnce() + Send + 'static) {
    if crate::actions::dryrun() || !begin(|p| (!matches!(p, Phase::Ready(_))).then_some(Phase::Checking)) { return; }
    std::thread::spawn(move || {
        set(match latest(REPO) {
            Ok(tag) if newer(&tag, VERSION) => Phase::Available(tag),
            Ok(_) => Phase::Current,
            Err(e) => Phase::Failed(e),
        });
        done();
    });
}

/// Download and install the release found by [`check`].
pub fn install(done: impl FnOnce() + Send + 'static) {
    if crate::actions::dryrun() { return; }
    let mut tag = String::new();
    if !begin(|p| match p { Phase::Available(t) => { tag = t.clone(); Some(Phase::Downloading(t.clone(), 0)) } _ => None }) { return; }
    std::thread::spawn(move || {
        let result = package_root().ok_or(Failure::NotInstalled).and_then(|root| update(REPO, &tag, &root, &set));
        if let Err(e) = &result { eprintln!("[deckshell] self-update to {tag} failed: {e:?}"); }
        set(match result { Ok(()) => Phase::Ready(tag), Err(e) => Phase::Failed(e) });
        done();
    });
}

/// `v1.2.3` / `1.2.3` → comparable numbers.
fn numbers(v: &str) -> Option<[u64; 3]> {
    let mut parts = v.strip_prefix('v').unwrap_or(v).split('.').map(|n| n.parse().ok());
    let n = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(n)
}
fn newer(tag: &str, current: &str) -> bool {
    matches!((numbers(tag), numbers(current)), (Some(a), Some(b)) if a > b)
}

/// The directory `install.sh` made: `<root>/bin/deckshell` + `<root>/session`, owned by this user.
fn package_root() -> Option<PathBuf> {
    let exe = fs::read_link("/proc/self/exe").ok()?;
    let bin = exe.parent()?;
    let root = bin.parent()?;
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let ours = bin.ends_with("bin") && root.join("session/deckshell-session.sh").is_file() && root.starts_with(home);
    ours.then(|| root.to_owned())
}

/// Only GitHub and its download hosts, only HTTPS.
fn allowed(url: &str) -> bool {
    #[cfg(test)]
    if url.starts_with("http://127.0.0.1:") { return true; }
    let Some(host) = url.strip_prefix("https://").and_then(|r| r.split('/').next()) else { return false };
    host == "github.com" || (host.ends_with(".githubusercontent.com") && !host.contains(['@', ':']))
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().redirects(0).timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(30))
        .user_agent(concat!("DeckShell/", env!("CARGO_PKG_VERSION"))).build()
}

fn get(url: &str) -> Result<ureq::Response, Failure> {
    let mut url = url.to_owned();
    for _ in 0..5 {
        if !allowed(&url) { return Err(Failure::Network); }
        let reply = agent().get(&url).call().map_err(|e| { eprintln!("[deckshell] self-update: {e}"); Failure::Network })?;
        match reply.status() {
            200 => return Ok(reply),
            301..=308 => url = reply.header("location").ok_or(Failure::Network)?.to_owned(),
            _ => return Err(Failure::Network),
        }
    }
    Err(Failure::Network)
}

/// Tag of the latest release, from the redirect of `/releases/latest` (the REST API is rate-limited per address).
fn latest(repo: &str) -> Result<String, Failure> {
    let url = format!("{repo}/releases/latest");
    if !allowed(&url) { return Err(Failure::Network); }
    let reply = agent().get(&url).call().map_err(|_| Failure::Network)?;
    let tag = reply.header("location").and_then(|l| l.rsplit_once("/releases/tag/")).map(|t| t.1.to_owned());
    tag.filter(|t| numbers(t).is_some()).ok_or(Failure::Network)
}

fn update(repo: &str, tag: &str, root: &Path, report: &dyn Fn(Phase)) -> Result<(), Failure> {
    let io = |what: &'static str| move |e: std::io::Error| Failure::Install(format!("{what}: {e}"));
    let work = root.join(".update");
    let _ = fs::remove_dir_all(&work); // left over from an interrupted update
    fs::create_dir_all(work.join("new")).map_err(io("prepare"))?;
    let result = (|| {
        let package = format!("deckshell-{tag}-linux-x86_64.tar.gz");
        let base = format!("{repo}/releases/download/{tag}");
        let sums = get(&format!("{base}/SHA256SUMS"))?.into_string().map_err(|_| Failure::Network)?;
        let expected = sums.lines().filter_map(|l| l.split_once(char::is_whitespace))
            .find(|(_, name)| name.trim_start_matches([' ', '*']) == package).map(|(sum, _)| sum.to_lowercase()).ok_or(Failure::Checksum)?;
        let archive = work.join("package.tar.gz");
        download(&format!("{base}/{package}"), &archive, &expected, &|pct| report(Phase::Downloading(tag.into(), pct)))?;
        report(Phase::Installing(tag.into()));
        let new = work.join("new");
        let unpacked = Command::new("tar").arg("-xzf").arg(&archive).arg("-C").arg(&new).arg("--no-same-owner").status();
        if !unpacked.is_ok_and(|s| s.success()) || !new.join("session/deckshell-session.sh").is_file() {
            return Err(Failure::Install("unpack".into()));
        }
        // The new program must start here (libraries, architecture) and be the version it claims to be.
        let hello = Command::new(new.join("bin/deckshell")).arg("--version").env("LD_LIBRARY_PATH", root.join("lib")).output();
        let said = hello.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        if said.split_whitespace().nth(1).and_then(numbers) != numbers(tag) { return Err(Failure::DoesNotRun); }
        swap(&new, root, &root.join("before-update")).map_err(io("install"))
    })();
    let _ = fs::remove_dir_all(&work);
    result
}

fn download(url: &str, to: &Path, expected: &str, progress: &dyn Fn(u8)) -> Result<(), Failure> {
    let reply = get(url)?;
    let total: u64 = reply.header("content-length").and_then(|n| n.parse().ok()).unwrap_or(0);
    let mut body = reply.into_reader().take(MAX_PACKAGE);
    let mut file = fs::File::create(to).map_err(|e| Failure::Install(e.to_string()))?;
    let (mut hash, mut got, mut shown, mut buffer) = (Sha256::new(), 0u64, 0u8, vec![0; 256 << 10]);
    loop {
        let n = body.read(&mut buffer).map_err(|_| Failure::Network)?;
        if n == 0 { break; }
        file.write_all(&buffer[..n]).map_err(|e| Failure::Install(e.to_string()))?;
        hash.update(&buffer[..n]);
        got += n as u64;
        let pct = if total > 0 { (got * 100 / total).min(100) as u8 } else { 0 };
        if pct != shown { shown = pct; progress(pct); }
    }
    let actual: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if actual == expected { Ok(()) } else { Err(Failure::Checksum) }
}

/// Files of a package tree, relative (one directory level is all a package has).
fn files(root: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            for inner in fs::read_dir(entry.path())? {
                let inner = inner?;
                if inner.file_type()?.is_file() { out.push(Path::new(&entry.file_name()).join(inner.file_name())); }
            }
        } else if entry.file_type()?.is_file() { out.push(entry.file_name().into()); }
    }
    out.sort();
    Ok(out)
}

/// The new files must be on the disk before the old names point to them: a power-off right after the rename could otherwise
/// leave an empty program.
fn flush(root: &Path, list: &[PathBuf]) -> std::io::Result<()> {
    for file in list { fs::File::open(root.join(file))?.sync_all()?; }
    Ok(())
}

/// Replace the package files by rename, so a running program or script keeps the file it has open. The previous files stay
/// in `backup`; if any step fails they are put back.
fn swap(new: &Path, root: &Path, backup: &Path) -> std::io::Result<()> {
    let list = files(new)?;
    flush(new, &list)?;
    // the earlier backup goes only when the new one is complete (a full disk must not cost both)
    let fresh = backup.with_extension("new");
    let _ = fs::remove_dir_all(&fresh);
    let save = || -> std::io::Result<()> {
        for file in list.iter().filter(|f| root.join(f).is_file()) {
            fs::create_dir_all(fresh.join(file).parent().unwrap_or(&fresh))?;
            fs::copy(root.join(file), fresh.join(file))?;
        }
        flush(&fresh, &files(&fresh).unwrap_or_default())
    };
    save().inspect_err(|_| { let _ = fs::remove_dir_all(&fresh); })?;
    let _ = fs::remove_dir_all(backup);
    if fresh.exists() { fs::rename(&fresh, backup)?; }
    let put = || -> std::io::Result<()> {
        for file in &list {
            if let Some(dir) = root.join(file).parent() { fs::create_dir_all(dir)?; }
            fs::rename(new.join(file), root.join(file))?;
        }
        Ok(())
    };
    put().inspect_err(|_| {
        for file in &list {
            // a copy next to the target, then a rename: the backup itself stays
            let back = new.join("restore");
            if backup.join(file).is_file() && fs::copy(backup.join(file), &back).is_ok() { let _ = fs::rename(&back, root.join(file)); }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn versions_compare_as_numbers() {
        assert!(newer("v0.10.0", "0.9.9") && newer("v1.0.0", "0.99.0"));
        assert!(!newer("v0.2.0", "0.2.0") && !newer("v0.1.9", "0.2.0"));
        assert!(!newer("nightly", "0.2.0") && !newer("v1.2", "0.2.0") && !newer("v1.2.3.4", "0.2.0"));
    }

    #[test]
    fn only_github_over_https() {
        for ok in ["https://github.com/x", "https://release-assets.githubusercontent.com/a?b"] { assert!(allowed(ok), "{ok}"); }
        for bad in ["http://github.com/x", "https://github.com.evil.org/x", "https://evil.org/github.com", "https://a@b.githubusercontent.com:1/x", "file:///etc/passwd"] {
            assert!(!allowed(bad), "{bad}");
        }
    }

    /// A release server: path → (status, extra header, body).
    fn serve(routes: Vec<(String, u16, String, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut request = Vec::new();
            let mut chunk = [0; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut chunk).unwrap();
                if n == 0 { break; }
                request.extend_from_slice(&chunk[..n]);
            }
            let text = String::from_utf8_lossy(&request).into_owned();
            let path = text.split(' ').nth(1).unwrap_or_default();
            let (status, header, body) = routes.iter().find(|r| r.0 == path).map(|r| (r.1, r.2.clone(), r.3.clone())).unwrap_or((404, String::new(), vec![]));
            let _ = write!(stream, "HTTP/1.1 {status} X\r\n{header}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(&body);
        });
        base
    }

    fn tree(root: &Path, version: &str) {
        for dir in ["bin", "session"] { fs::create_dir_all(root.join(dir)).unwrap(); }
        fs::write(root.join("bin/deckshell"), format!("#!/bin/sh\necho deckshell {version}\n")).unwrap();
        fs::write(root.join("session/deckshell-session.sh"), version).unwrap();
        fs::write(root.join("VERSION"), version).unwrap();
        assert!(Command::new("chmod").arg("755").arg(root.join("bin/deckshell")).status().unwrap().success());
    }

    fn release(says: &str, sum: Option<&str>) -> (String, tempfile::TempDir) {
        let t = tempfile::tempdir().unwrap();
        let (new, old) = (t.path().join("new"), t.path().join("root"));
        tree(&new, says);
        tree(&old, "0.2.0");
        fs::write(old.join("bin/ffmpeg"), "mine").unwrap();
        fs::create_dir_all(old.join("before-update")).unwrap();
        fs::write(old.join("before-update/VERSION"), "0.1.0").unwrap();
        let archive = t.path().join("p.tgz");
        assert!(Command::new("tar").arg("-czf").arg(&archive).arg("-C").arg(&new).args(["bin", "session", "VERSION"]).status().unwrap().success());
        let bytes = fs::read(archive).unwrap();
        let real: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        let name = "deckshell-v9.0.0-linux-x86_64.tar.gz";
        let base = serve(vec![
            ("/releases/latest".into(), 302, "Location: /releases/tag/v9.0.0\r\n".into(), vec![]),
            ("/releases/download/v9.0.0/SHA256SUMS".into(), 200, String::new(), format!("{}  {name}\n", sum.unwrap_or(&real)).into_bytes()),
            (format!("/releases/download/v9.0.0/{name}"), 200, String::new(), bytes),
        ]);
        (base, t)
    }

    #[test]
    fn verified_release_replaces_files_and_keeps_the_old_ones() {
        let (base, t) = release("9.0.0", None);
        let root = t.path().join("root");
        assert_eq!(latest(&base).unwrap(), "v9.0.0");
        let seen = Mutex::new(Vec::new());
        update(&base, "v9.0.0", &root, &|p| seen.lock().unwrap().push(p)).unwrap();
        let read = |p: &str| fs::read_to_string(root.join(p)).unwrap();
        assert!(read("bin/deckshell").contains("9.0.0") && read("before-update/bin/deckshell").contains("0.2.0"));
        assert_eq!((read("VERSION").as_str(), read("bin/ffmpeg").as_str()), ("9.0.0", "mine"));
        assert!(!root.join(".update").exists() && !root.join("before-update.new").exists());
        assert_eq!(seen.lock().unwrap().last(), Some(&Phase::Installing("v9.0.0".into())));
    }

    #[test]
    fn bad_checksum_or_a_program_that_does_not_start_changes_nothing() {
        for (says, sum, why) in [("9.0.0", Some("00"), Failure::Checksum), ("nonsense", None, Failure::DoesNotRun)] {
            let (base, t) = release(says, sum);
            let root = t.path().join("root");
            assert_eq!(update(&base, "v9.0.0", &root, &|_| ()), Err(why));
            assert!(fs::read_to_string(root.join("bin/deckshell")).unwrap().contains("0.2.0"));
            assert_eq!(fs::read_to_string(root.join("before-update/VERSION")).unwrap(), "0.1.0", "the earlier backup stays");
            assert!(!root.join(".update").exists());
        }
    }

    #[test]
    fn a_failed_swap_puts_the_old_files_back() {
        let t = tempfile::tempdir().unwrap();
        let (new, root) = (t.path().join("new"), t.path().join("root"));
        tree(&new, "9.0.0");
        tree(&root, "0.2.0");
        // VERSION and bin/deckshell are replaced first; a directory in the way of the last file stops the update
        fs::remove_file(root.join("session/deckshell-session.sh")).unwrap();
        fs::create_dir_all(root.join("session/deckshell-session.sh/x")).unwrap();
        assert!(swap(&new, &root, &root.join("before-update")).is_err());
        assert_eq!(fs::read_to_string(root.join("VERSION")).unwrap(), "0.2.0");
        assert!(fs::read_to_string(root.join("bin/deckshell")).unwrap().contains("0.2.0"));
    }

    /// The real thing against the latest published release, into a temporary folder: run by hand after a release.
    #[test]
    #[ignore = "downloads the published release"]
    fn published_release_installs() {
        let t = tempfile::tempdir().unwrap();
        tree(t.path(), "0.1.1");
        let tag = latest(REPO).unwrap();
        assert!(newer(&tag, "0.1.1"), "{tag}");
        update(REPO, &tag, t.path(), &|_| {}).unwrap();
        let out = Command::new(t.path().join("bin/deckshell")).arg("--version").output().unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).starts_with(&format!("deckshell {} ", &tag[1..])));
    }
}
