//! Read-only check of a live Steam client: does every internal object DeckShell needs still resolve, and does the
//! subscription stay up? Run it after a Steam update: `STEAM_CDP_PORT=... cargo run -p steam-bridge --example modules_live`.
use std::time::{Duration, Instant};
use steam_bridge::*;

const NAMES: [&str; 20] = ["SystemPerfStore", "SystemStore", "SteamOSManager", "PublishedFile", "MobileDevice", "GameRecording",
    "ControllerManager", "InstallStore", "Request", "CreateGroupDialog", "ControllerDeadzone", "HardwareUpdate", "WorkshopVote",
    "GameID", "PhoneUpload", "ClipExport", "CMsgClientSettings", "CPublishedFile_GetDetails_Request",
    "CPublishedFile_GetUserVoteSummary_Request", "CMobileDevice_HasMobileDevice_Request"];

fn main() {
    let b = Bridge::connect().expect("connect");
    let mut bad = 0;
    for name in NAMES {
        let t = Instant::now();
        let v = b.eval_json(&format!("(()=>{{const m=window.__dsW('{name}');return typeof m+' '+(typeof m==='function'?String(m).slice(0,70):Object.keys(m).slice(0,3).join())}})()"));
        bad += v.is_err() as i32;
        println!("{name:45} {:?} {v:?}", t.elapsed());
    }
    println!("source {:?}", b.eval_json("window.__dsW.source"));
    println!("collections {:?}", b.collections().map(|c| c.len()));
    println!("system {:?}", b.system().map(|s| (s.network, s.battery)));
    println!("limits {:?}", b.eval_json(&js::POWER_LIMITS.replace("@W@", js::MODULES_W)));
    let rx = b.subscribe();
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(15) {
        if let Ok(e) = rx.recv_timeout(Duration::from_secs(1)) {
            let e = format!("{e:?}");
            bad += e.starts_with("Disconnected") as i32;
            println!("event {:?} {}", started.elapsed(), e.chars().take(100).collect::<String>());
        }
    }
    std::process::exit((bad > 0) as i32);
}
