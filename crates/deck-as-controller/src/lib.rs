pub mod ipc;
pub mod profiles;

pub(crate) fn dry_run() -> bool {
    std::env::var("DECKSHELL_DRYRUN").as_deref() == Ok("1")
}

/// Root-owned marker consumed by the unprivileged Steam power companion.
pub const KEEP_AWAKE_MARKER: &str = "/run/deckshell-controller-power/keep-awake";
