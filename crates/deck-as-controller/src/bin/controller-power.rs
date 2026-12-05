//! Steam's timers live in SharedJSContext, which only the unprivileged companion uses.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use deck_as_controller::KEEP_AWAKE_MARKER;
use serde::{Deserialize, Serialize};
use steam_bridge::Bridge;

const JOURNAL: &str = "/var/lib/deckshell-controller-power/timers.json";
const READ: &str = include_str!("controller-power-read.js");
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Timers {
    battery: u32,
    ac: u32,
}

fn main() -> std::process::ExitCode {
    if std::env::var("DECKSHELL_DRYRUN").as_deref() == Ok("1") || unsafe { libc::geteuid() } == 0 {
        return std::process::ExitCode::FAILURE;
    }
    let bridge = Bridge::lazy();
    match std::env::args().nth(1).as_deref() {
        Some("restore") => {
            if Path::new(KEEP_AWAKE_MARKER).exists() {
                return std::process::ExitCode::SUCCESS;
            }
            match update(&bridge, false) {
                Ok(()) => std::process::ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("Steam timer recovery pending: {e}");
                    std::process::ExitCode::FAILURE
                }
            }
        }
        None => {
            let mut last_log: Option<Instant> = None;
            loop {
                let active = Path::new(KEEP_AWAKE_MARKER).exists();
                if let Err(e) = update(&bridge, active) {
                    if last_log.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)) {
                        eprintln!("Steam controller timers: {e}");
                        last_log = Some(Instant::now());
                    }
                }
                sleep(Duration::from_secs(1));
            }
        }
        _ => std::process::ExitCode::FAILURE,
    }
}

fn read(bridge: &Bridge) -> Result<Timers> {
    Ok(serde_json::from_value(bridge.eval_json(READ)?)?)
}

fn encoded(timers: Timers) -> String {
    let mut bytes = Vec::new();
    for mut n in [24003 << 3, timers.battery, 24004 << 3, timers.ac] {
        while n >= 128 {
            bytes.push((n as u8 & 127) | 128);
            n >>= 7;
        }
        bytes.push(n as u8);
    }
    // Send both fields in the same client setting transaction.
    serde_json::to_string(&bytes).unwrap()
}

fn write(bridge: &Bridge, timers: Timers) -> Result<()> {
    let args = encoded(timers);
    let ok = bridge.eval_json_once(&format!(
        "(async()=>{{await SteamClient.Settings.SetSetting(btoa(String.fromCharCode(...{args})));return true}})()"
    ))?;
    if ok != true || read(bridge)? != timers {
        return Err("Steam timer readback differs".into());
    }
    Ok(())
}

fn journal(timers: Timers) -> Result<()> {
    let tmp = format!("{JOURNAL}.tmp");
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&tmp)?;
    file.write_all(&serde_json::to_vec(&timers)?)?;
    file.sync_all()?;
    fs::rename(tmp, JOURNAL)?;
    sync_journal_dir()?;
    Ok(())
}

fn sync_journal_dir() -> io::Result<()> {
    File::open(Path::new(JOURNAL).parent().unwrap())?.sync_all()
}

fn prefer_changed(latest: Timers, backup: Timers) -> Timers {
    Timers {
        battery: if latest.battery != 0 {
            latest.battery
        } else {
            backup.battery
        },
        ac: if latest.ac != 0 { latest.ac } else { backup.ac },
    }
}

fn update(bridge: &Bridge, active: bool) -> Result<()> {
    let backup: Option<Timers> = match fs::read(JOURNAL) {
        Ok(data) => Some(serde_json::from_slice(&data)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    if !active && backup.is_none() {
        return Ok(());
    }
    let latest = read(bridge)?;
    if active {
        if latest == Timers::default() {
            return Ok(());
        }
        journal(prefer_changed(latest, backup.unwrap_or(latest)))?;
        // Closing the root session during the D-Bus/CDP round trip cancels the hold.
        if Path::new(KEEP_AWAKE_MARKER).exists() {
            write(bridge, Timers::default())?;
        }
    } else if let Some(backup) = backup {
        let restore = prefer_changed(latest, backup);
        if latest != restore {
            write(bridge, restore)?;
        }
        fs::remove_file(JOURNAL)?;
        sync_journal_dir()?;
    }
    Ok(())
}

#[test]
fn steam_timer_field_encoding_and_partial_restore() {
    assert_eq!(
        encoded(Timers {
            battery: 300,
            ac: 0
        }),
        "[152,220,11,172,2,160,220,11,0]"
    );
    assert_eq!(
        prefer_changed(
            Timers {
                battery: 0,
                ac: 700
            },
            Timers {
                battery: 300,
                ac: 600
            }
        ),
        Timers {
            battery: 300,
            ac: 700
        }
    );
}
