//! Settings → «Обновления»: Steam (client and SteamOS, through Steam's own updater) and DeckShell (`self_update`), each with
//! its state, and their buttons side by side.
use serde_json::Value;
use slint::ComponentHandle;
use steam_assets::i18n;

use super::settings::{power_page, PRow, SC};
use super::steam_menu::MenuAct;
use crate::app::App;
use crate::router::Route;
use crate::self_update::{self, Failure, Phase};

pub const PAGE: &str = "updates";
const JS: &str = include_str!("updates_page.js");
const X: f32 = 396.;
const W: f32 = 849.;
const GAP: f32 = 12.;

pub(crate) fn tr(key: &str) -> String { i18n::tr(&format!("updates.{key}")) }
fn tr1(key: &str, value: &str) -> String { i18n::tr_args(&format!("updates.{key}"), &[("value", value)]) }

#[derive(Default)]
pub(crate) struct State {
    /// Last read of Steam's updater; Null = not read (no bridge yet).
    steam: Value,
    /// The owner pressed «restart Steam»; until Steam answers again.
    restarting: bool,
    generation: u64,
}

/// What the Steam button does now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SteamStep { Offline, Check, Checking, Apply, Applying, RestartSteam, RestartDeck, BiosOnly }

pub(crate) fn steam_step(s: &Value) -> SteamStep {
    let available = || s["available"].as_array().into_iter().flatten();
    match s["state"].as_i64() {
        None => SteamStep::Offline,
        Some(3) => SteamStep::Checking,
        Some(4) if available().any(|a| a["type"] != 3) => SteamStep::Apply,
        Some(4) if available().next().is_some() => SteamStep::BiosOnly,
        Some(5) => SteamStep::Applying,
        Some(6) => SteamStep::RestartSteam,
        Some(7) => SteamStep::RestartDeck,
        _ => SteamStep::Check,
    }
}

/// (button, headline, details)
fn steam_texts(s: &Value, restarting: bool, now: i64) -> (String, String, String) {
    let versions = || s["available"].as_array().into_iter().flatten().map(|a| {
        let name = match a["type"].as_i64() { Some(1) => "Steam", Some(2) => "SteamOS", Some(3) => "BIOS", _ => "" };
        format!("{name} {}", a["version"].as_str().unwrap_or_default()).trim().to_owned()
    }).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", ");
    if restarting { return (tr("steam_restart"), tr("steam_restarting"), String::new()); }
    let failed = |key: &str| s[key].as_i64().filter(|&code| code > 1);
    match steam_step(s) {
        SteamStep::Offline => (tr("steam_check"), tr("steam_offline"), String::new()),
        SteamStep::Checking => (tr("steam_check"), tr("checking"), String::new()),
        SteamStep::Apply => (tr("steam_apply"), tr1("available", &versions()), match failed("apply_error") {
            Some(124 | 125) => tr("steam_battery"),
            Some(code) => tr1("steam_failed", &code.to_string()),
            None => tr("steam_apply_hint"),
        }),
        SteamStep::BiosOnly => (tr("steam_check"), tr1("available", &versions()), tr("bios_hint")),
        SteamStep::Applying => (tr("steam_apply"), match s["percent"].as_i64() {
            Some(p) => tr1("installing_percent", &p.to_string()),
            None => tr("installing"),
        }, tr("keep_power")),
        SteamStep::RestartSteam => (tr("steam_restart"), tr("steam_ready"), String::new()),
        SteamStep::RestartDeck => (tr("deck_restart"), tr("deck_ready"), String::new()),
        SteamStep::Check => {
            let ago = s["checked"].as_i64().filter(|&t| t > 0).map(|t| (now - t).max(0) / 60);
            let when = ago.map(|m| match m {
                0..=1 => tr("checked_now"),
                2..=119 => tr1("checked_minutes", &m.to_string()),
                120..=2879 => tr1("checked_hours", &(m / 60).to_string()),
                _ => tr1("checked_days", &(m / 1440).to_string()),
            }).unwrap_or_default();
            match failed("check_error") {
                Some(code) => (tr("steam_check"), tr1("steam_check_failed", &code.to_string()), when),
                None => (tr("steam_check"), tr("steam_current"), when),
            }
        }
    }
}

/// (button, headline, details, enabled)
fn shell_texts(p: &Phase, game: bool) -> (String, String, String, bool) {
    let installed = tr1("installed", self_update::VERSION);
    let check = || tr("shell_check");
    let plain = |tag: &str| tag.trim_start_matches('v').to_owned();
    match p {
        Phase::Unknown => (check(), installed, String::new(), true),
        Phase::Checking => (check(), installed, tr("checking"), false),
        Phase::Current => (check(), installed, tr("shell_current"), true),
        Phase::Available(tag) => (tr("shell_apply"), tr1("available", &plain(tag)), installed, true),
        Phase::Downloading(_, pct) => (tr("shell_apply"), tr1("downloading_percent", &pct.to_string()), installed, false),
        Phase::Installing(_) => (tr("shell_apply"), tr("installing"), installed, false),
        Phase::Ready(tag) => (tr("shell_restart"), tr1("shell_ready", &plain(tag)), if game { tr("after_game") } else { String::new() }, !game),
        Phase::Failed(why) => (check(), installed, match why {
            Failure::Network => tr("no_network"),
            Failure::Checksum => tr("bad_checksum"),
            Failure::DoesNotRun => tr("does_not_run"),
            Failure::NotInstalled => tr("not_installed"),
            Failure::Install(e) => tr1("install_failed", e),
        }, true),
    }
}

fn rows(steam: &Value, restarting: bool, shell: &Phase, game: bool, now: i64) -> (Vec<PRow>, Vec<i32>) {
    let (steam_button, steam_head, steam_more) = steam_texts(steam, restarting, now);
    let (shell_button, shell_head, shell_more, shell_on) = shell_texts(shell, game);
    let step = steam_step(steam);
    let steam_on = !restarting && !matches!(step, SteamStep::Offline | SteamStep::Checking | SteamStep::Applying)
        && !(game && step == SteamStep::RestartSteam);
    let steam_more = if game && step == SteamStep::RestartSteam { tr("after_game") } else { steam_more };
    let (mut out, mut on, mut y) = (Vec::new(), Vec::new(), 163.);
    let mut push = |k: i32, tok: &str, lab: String, desc: String, x: f32, y: f32, w: f32, h: f32, value: i32| {
        let button = k == 4;
        out.push(PRow { k, tok: tok.into(), lab, desc, x: x / SC, y: y / SC, w: w / SC, h: h / SC, f: button && value >= 0,
            role: if button { "push-button".into() } else { String::new() },
            pad: if button && value >= 0 { "A,FOCUS,touch,mouse".into() } else { String::new() }, ..Default::default() });
        on.push(value);
    };
    for (title, head, more) in [(tr("steam_title"), steam_head, steam_more), ("DeckShell".into(), shell_head, shell_more)] {
        push(31, "", title, String::new(), X, y, W, 31., 0);
        y += 42.;
        let h = 31. + 22. * power_page::wrap_lines(&more, 17., W - 20.) as f32;
        push(1, "", head, more, X, y, W, h, 0);
        y += h + 24.;
    }
    let half = (W - GAP) / 2.;
    push(4, "update-steam", steam_button, String::new(), X, y, half, 56., if steam_on { 0 } else { -1 });
    push(4, "update-shell", shell_button, String::new(), X + half + GAP, y, half, 56., if shell_on { 0 } else { -1 });
    (out, on)
}

fn script(action: &str) -> String { JS.replace("ACTION", &format!("\"{action}\"")) }

impl App {
    fn updates_visible(&self) -> bool { matches!(self.router.current(), Route::Settings(p) if p == PAGE) }

    pub(super) fn updates_open(&mut self) {
        self.se.updates.generation += 1;
        self.se.cf = None;
        self.se.vy = 0.;
        self.se.recording_menu = None;
        self.ui().global::<crate::SettingsState>().set_vy(0.);
        self.updates_render();
        self.updates_poll(self.se.updates.generation);
        if matches!(self_update::phase(), Phase::Unknown | Phase::Current | Phase::Failed(_)) { self_update::check(refresh); }
    }

    /// Read Steam's updater off the UI thread, show it, and again while the page is open.
    fn updates_poll(&mut self, generation: u64) {
        std::thread::spawn(move || {
            let read = crate::actions::bridge().and_then(|b| b.eval_json(&script("read")).ok()).unwrap_or(Value::Null);
            super::defer(move |a| {
                if a.se.updates.generation != generation || !a.updates_visible() { return; }
                if a.se.updates.restarting && steam_step(&read) != SteamStep::RestartSteam && !read.is_null() { a.se.updates.restarting = false; }
                a.se.updates.steam = read;
                a.updates_render();
                slint::Timer::single_shot(std::time::Duration::from_millis(1000), move || {
                    crate::with_app(|a| if a.se.updates.generation == generation && a.updates_visible() { a.updates_poll(generation); });
                });
            });
        });
    }

    fn updates_render(&mut self) {
        if !self.updates_visible() { return; }
        let game = self.controller_local_game();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let (rows, on) = rows(&self.se.updates.steam, self.se.updates.restarting, &self_update::phase(), game, now);
        let focus = self.se.cf.and_then(|i| self.se.rows.get(i)).map(|r| (r.tok.clone(), r.y));
        self.se.rows = rows;
        self.se.on = on;
        if self.se.zone == 1 {
            self.se.cf = power_page::refocus(&self.se.rows, focus.as_ref().map(|f| f.0.as_str()), focus.as_ref().map_or(0., |f| f.1));
            if self.se.cf.is_none() { self.se.zone = 0; }
        }
        self.render_settings();
    }

    pub(super) fn updates_activate(&mut self, row: &PRow) {
        match row.tok.as_str() {
            "update-steam" => match steam_step(&self.se.updates.steam) {
                SteamStep::Check | SteamStep::BiosOnly => self.updates_steam("check"),
                SteamStep::Apply => self.updates_steam("apply"),
                SteamStep::RestartSteam if !self.controller_local_game() => {
                    self.se.updates.restarting = true;
                    // In a DeckShell session the wrapper starts Steam again, with the arguments DeckShell needs.
                    let call = if std::env::var_os("DECKSHELL_SESSION_MODE").is_some() { "StartShutdown" } else { "StartRestart" };
                    crate::setters::write("restart-steam", format!("(()=>{{SteamClient.User.{call}(false);return true}})()"));
                }
                SteamStep::RestartDeck => self.menu_confirm_show(MenuAct::Restart),
                _ => {}
            },
            "update-shell" => match self_update::phase() {
                Phase::Available(_) => self_update::install(refresh),
                Phase::Ready(_) if !self.controller_local_game() => {
                    // Exit code 0: the session wrapper starts the installed (new) DeckShell again.
                    if !crate::actions::dryrun() { let _ = slint::quit_event_loop(); }
                }
                p if !p.busy() => self_update::check(refresh),
                _ => {}
            },
            _ => return,
        }
        self.updates_render();
    }

    fn updates_steam(&mut self, action: &'static str) {
        self.se.updates.steam["state"] = if action == "check" { 3 } else { 5 }.into();
        crate::setters::write(if action == "check" { "steam-update-check" } else { "steam-update-apply" }, script(action));
    }

    /// «Проверить обновления» of the «Система» page: the check itself is shown here.
    pub(super) fn updates_check_from_system(&mut self) {
        crate::setters::write("steam-update-check", script("check"));
        self.router.replace(Route::Settings(PAGE.into()));
        self.sync_settings(PAGE);
    }
}

/// A DeckShell update job ended (or the page must follow it): redraw; tell the owner elsewhere in the UI.
fn refresh() {
    super::defer(|a| {
        if a.updates_visible() { a.updates_render(); return; }
        match self_update::phase() {
            Phase::Ready(tag) => a.toast(&tr1("shell_ready", tag.trim_start_matches('v'))),
            Phase::Failed(why) if why != Failure::Network => a.toast(&tr("shell_failed")),
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn buttons(steam: &Value, shell: &Phase, game: bool) -> Vec<(String, bool)> {
        let (rows, on) = rows(steam, false, shell, game, 10_000);
        assert_eq!(rows.len(), on.len());
        let b: Vec<_> = rows.iter().filter(|r| r.k == 4).collect();
        assert_eq!(b.len(), 2);
        assert!(b[0].y == b[1].y && b[0].x + b[0].w < b[1].x, "side by side");
        assert!(b[1].x + b[1].w <= (X + W) / SC + 0.01);
        b.iter().map(|r| (r.lab.clone(), r.f)).collect()
    }

    #[test]
    fn steam_button_follows_the_updater_state() {
        let av = |t: i64| json!([{"type": t, "version": "20261217.1"}]);
        for (s, step) in [
            (Value::Null, SteamStep::Offline), (json!({"state": 0}), SteamStep::Check), (json!({"state": 2}), SteamStep::Check),
            (json!({"state": 3}), SteamStep::Checking), (json!({"state": 4, "available": av(2)}), SteamStep::Apply),
            (json!({"state": 4, "available": av(3)}), SteamStep::BiosOnly), (json!({"state": 5, "percent": 4}), SteamStep::Applying),
            (json!({"state": 6}), SteamStep::RestartSteam), (json!({"state": 7}), SteamStep::RestartDeck), (json!({"state": 8}), SteamStep::Check),
        ] {
            assert_eq!(steam_step(&s), step, "{s}");
            let enabled = !matches!(step, SteamStep::Offline | SteamStep::Checking | SteamStep::Applying);
            assert_eq!(buttons(&s, &Phase::Current, false)[0].1, enabled, "{s}");
        }
        let (_, head, _) = steam_texts(&json!({"state": 4, "available": av(2)}), false, 0);
        assert!(head.contains("SteamOS 20261217.1"), "{head}");
    }

    #[test]
    fn shell_button_offers_the_new_version_and_waits_for_the_game() {
        let s = json!({"state": 2});
        assert_eq!(buttons(&s, &Phase::Available("v9.0.0".into()), false)[1], (tr("shell_apply"), true));
        assert_eq!(buttons(&s, &Phase::Downloading("v9.0.0".into(), 40), false)[1], (tr("shell_apply"), false));
        assert_eq!(buttons(&s, &Phase::Ready("v9.0.0".into()), false)[1], (tr("shell_restart"), true));
        assert_eq!(buttons(&s, &Phase::Ready("v9.0.0".into()), true)[1], (tr("shell_restart"), false));
        assert!(shell_texts(&Phase::Failed(Failure::Checksum), false).3, "a failed update can be retried");
    }
}
