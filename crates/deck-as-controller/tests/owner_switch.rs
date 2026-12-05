//! Runs the sandbox test of the root owner-switch script (non-root, fake tree, stubbed systemctl).
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

#[test]
fn owner_switch_script_sandbox() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let script = root.join("session/deck-as-controller/owner-switch.sh");
    let mode = std::fs::metadata(&script).unwrap().permissions().mode();
    assert!(mode & 0o111 != 0, "owner-switch.sh must be executable");
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: the sandbox test refuses root");
        return;
    }
    let out = Command::new("bash")
        .arg(root.join("session/tests/owner-switch-test.sh"))
        .env("DECKSHELL_DRYRUN", "1")
        .env_remove("DECKSHELL_OWNER_SWITCH_TEST")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
