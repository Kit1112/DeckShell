//! Decky 0.6.8 shares the controller and BlueZ with the native service.
//! Reserve them for Decky while its plugin is installed, even between sessions.
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub fn conflict() -> bool {
    Path::new("/run/systemd/system/bluetooth.service.d/sd-controller.conf").exists()
        || Path::new("/sys/kernel/config/usb_gadget/deck_as_controller").exists()
        || installed(Path::new("/home/deck/homebrew/plugins"))
        || running(Path::new("/proc"))
}

fn installed(plugins: &Path) -> bool {
    fs::read_dir(plugins)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            let path = entry.path();
            if path
                .file_name()
                .is_some_and(|name| name == "deck-as-controller")
            {
                return true;
            }
            // The plugin directory name can differ when a ZIP is installed manually.
            let Ok(file) = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
                .open(path.join("plugin.json"))
            else {
                return false;
            };
            if !file.metadata().is_ok_and(|meta| meta.is_file()) {
                return false;
            }
            serde_json::from_reader::<_, serde_json::Value>(file.take(16 * 1024))
                .is_ok_and(|manifest| manifest["name"] == "Deck as Controller")
        })
}

fn running(proc: &Path) -> bool {
    fs::read_dir(proc)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .as_encoded_bytes()
                .iter()
                .all(u8::is_ascii_digit)
        })
        .any(|entry| {
            let Ok(file) = fs::File::open(entry.path().join("cmdline")) else {
                return false;
            };
            let mut args = Vec::new();
            if file.take(8192).read_to_end(&mut args).is_err() {
                return false;
            }
            let args: Vec<_> = args.split(|&byte| byte == 0).collect();
            args.windows(3)
                .any(|window| window == [b"-m".as_slice(), b"sdcd", b"--settings-dir"])
        })
}

#[test]
fn detects_a_renamed_plugin_and_its_active_daemon() {
    let root = std::env::temp_dir().join(format!("deckshell-decky-test-{}", std::process::id()));
    let plugin = root.join("plugins/plugin-installed-from-a-zip");
    let proc = root.join("proc/123");
    fs::create_dir_all(&plugin).unwrap();
    fs::create_dir_all(&proc).unwrap();
    let manifest = plugin.join("plugin.json");
    fs::write(&manifest, br#"{"name":"Another plugin"}"#).unwrap();
    assert!(!installed(&root.join("plugins")));
    fs::write(&manifest, br#"{"name":"Deck as Controller"}"#).unwrap();
    assert!(installed(&root.join("plugins")));

    let cmdline = proc.join("cmdline");
    fs::write(&cmdline, b"/usr/bin/python3\0-m\0sdcd\0--restore\0").unwrap();
    assert!(!running(&root.join("proc")));
    fs::write(
        &cmdline,
        b"/usr/bin/python3\0-m\0sdcd\0--settings-dir\0/settings",
    )
    .unwrap();
    assert!(running(&root.join("proc")));
    fs::remove_dir_all(&root).unwrap();
}
