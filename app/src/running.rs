//! Reconcile Steam UI's running list with independent local launch evidence.
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Processes {
    pub reapers: Vec<u32>,
    pub disk_games: HashSet<u32>,
}

#[derive(Default)]
pub struct Running {
    pub account: Option<u32>,
    pub steam: Option<Vec<u32>>,
    pub processes: Processes,
    pub app_types: HashMap<u32, bool>,
    backed: HashSet<u32>,
    previous_account_reapers: HashSet<u32>,
    // Steam can keep reporting a game after its last reaper exits. Accept it
    // again when a new reaper appears or Steam reports a new running edge.
    exited: HashSet<u32>,
    last_observation: Option<serde_json::Value>,
}

impl Running {
    pub fn switch_account(&mut self, account: Option<u32>) {
        if self.account != account {
            if self.account.is_some() {
                self.previous_account_reapers.extend(&self.backed);
            }
            self.account = account;
            self.steam = None;
            self.app_types.clear();
            self.backed.clear();
            self.exited.clear();
        }
    }

    pub fn locally_running(&self, id: u32) -> bool {
        self.backed.contains(&id)
    }

    pub fn retained_by_reaper(&self, id: u32) -> bool {
        self.locally_running(id) && self.steam.as_ref().is_none_or(|ids| !ids.contains(&id))
    }

    pub fn reconcile(&mut self, previous: &[u32], shortcuts: &HashSet<u32>) -> Vec<u32> {
        let steam = self.steam.as_deref().unwrap_or_default();
        self.previous_account_reapers.retain(|id| self.processes.reapers.contains(id));
        let backed: HashSet<_> = self.processes.reapers.iter().copied().filter(|id| {
            !self.previous_account_reapers.contains(id)
                && self.app_types.get(id).copied().unwrap_or_else(|| {
                    shortcuts.contains(id) || self.processes.disk_games.contains(id) || self.backed.contains(id)
                })
        }).collect();

        let lost_backing: HashSet<_> = self.backed.difference(&backed).copied().collect();
        self.exited.extend(&lost_backing);
        self.exited.retain(|id| !backed.contains(id) && (self.steam.is_none() || steam.contains(id)));
        self.backed = backed;

        let mut current = Vec::new();
        for id in steam.iter().chain(previous).chain(&self.processes.reapers).copied() {
            if current.contains(&id) { continue; }
            let steam_game = steam.contains(&id) && !self.exited.contains(&id)
                && !self.previous_account_reapers.contains(&id) && self.app_types.get(&id).copied().unwrap_or_else(|| {
                    shortcuts.contains(&id) || self.processes.disk_games.contains(&id)
                });
            if steam_game || self.backed.contains(&id) {
                current.push(id);
            }
        }

        let retained: Vec<_> = current.iter().filter(|id| !steam.contains(id)).collect();
        let removed: Vec<_> = previous.iter().filter(|id| !current.contains(id)).map(|&id| {
            let reason = if self.previous_account_reapers.contains(&id) {
                "previous_account"
            } else if lost_backing.contains(&id) && !self.processes.reapers.contains(&id) {
                "last_reaper_exited"
            } else if !self.processes.reapers.contains(&id) && !steam.contains(&id) {
                "no_steam_or_process_evidence"
            } else {
                "outside_game_catalog"
            };
            (id, reason)
        }).collect();
        let mut exited: Vec<_> = self.exited.iter().copied().collect();
        exited.sort_unstable();
        let mut previous_account: Vec<_> = self.previous_account_reapers.iter().copied().collect();
        previous_account.sort_unstable();
        let observation = serde_json::json!({
            "steam": self.steam, "reapers": self.processes.reapers, "running": current,
            "retained_by_reaper": retained, "exited_awaiting_steam_clear": exited,
            "previous_account_reapers": previous_account,
        });
        if self.last_observation.as_ref() != Some(&observation) || !removed.is_empty() {
            crate::diag::log("running.games", serde_json::json!({
                "sources": observation, "previous": previous, "removed": removed,
            }));
            self.last_observation = Some(observation);
        }
        current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORTCUT: u32 = 3_000_000_000;
    const NATIVE: u32 = 42;
    const REMOTE: u32 = 43;
    const TOOL: u32 = 44;

    #[test]
    fn keeps_local_games_across_steam_loss_and_removes_exited_games() {
        let mut state = Running {
            steam: Some(vec![SHORTCUT, REMOTE, TOOL, SHORTCUT]),
            processes: Processes { reapers: vec![NATIVE, TOOL, SHORTCUT], disk_games: HashSet::from([NATIVE, TOOL]) },
            app_types: HashMap::from([(SHORTCUT, true), (REMOTE, true), (TOOL, false)]),
            ..Default::default()
        };
        let shortcuts = HashSet::from([SHORTCUT]);
        let running = state.reconcile(&[], &shortcuts);
        assert_eq!(running, [SHORTCUT, REMOTE, NATIVE]);
        state.steam = Some(vec![]);
        let running = state.reconcile(&running, &shortcuts);
        assert_eq!(running, [SHORTCUT, NATIVE]);
        assert!(state.retained_by_reaper(SHORTCUT));

        state.steam = None; // bridge down
        assert_eq!(state.reconcile(&running, &shortcuts), running);
        state.steam = Some(vec![SHORTCUT]); // stale result on reconnect
        state.processes.reapers.retain(|&id| id != SHORTCUT);
        let running = state.reconcile(&running, &shortcuts);
        assert_eq!(running, [NATIVE]);
        assert_eq!(state.reconcile(&running, &shortcuts), running);
        state.processes.reapers.push(SHORTCUT);
        assert_eq!(state.reconcile(&running, &shortcuts), [SHORTCUT, NATIVE]);
    }

    #[test]
    fn cold_start_uses_current_shortcuts_and_classified_steam_games() {
        let mut state = Running {
            processes: Processes { reapers: vec![NATIVE, TOOL, SHORTCUT, SHORTCUT + 1], disk_games: HashSet::from([NATIVE]) },
            ..Default::default()
        };
        let shortcuts = HashSet::from([SHORTCUT]);
        state.switch_account(Some(1));
        assert_eq!(state.reconcile(&[], &shortcuts), [NATIVE, SHORTCUT]);

        state.switch_account(Some(2));
        state.steam = Some(vec![NATIVE, SHORTCUT]);
        state.app_types = HashMap::from([(NATIVE, true), (SHORTCUT, true)]);
        assert!(state.reconcile(&[NATIVE, SHORTCUT], &shortcuts).is_empty());
        state.steam = Some(vec![]);
        state.processes.reapers.clear();
        assert!(state.reconcile(&[], &shortcuts).is_empty());
        state.processes.reapers.push(SHORTCUT);
        assert_eq!(state.reconcile(&[], &shortcuts), [SHORTCUT]);
    }
}
