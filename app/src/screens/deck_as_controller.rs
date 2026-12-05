use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use deck_as_controller::ipc::{self, Operation, Options, Reply, Status, Transport};
use deck_as_controller::profiles::Profile;
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Timer, TimerMode};
use steam_assets::i18n;

use super::settings::{power_page, PRow, SC};
use super::steam_menu::MenuAct;
use crate::actions::Act;
use crate::app::App;
use crate::router::Route;
use crate::{AppWindow, ControllerSessionState};

pub const PAGE: &str = "deckascontroller";
// Staged on the Deck by tools/deck-as-controller/stage-on-deck.sh; only the owner runs it.
const INSTALL: &str = "sudo bash /home/deck/.local/share/deckshell/deck-as-controller/install.sh /home/deck/.local/share/deckshell/deck-as-controller/bin";
const PROFILES: [Profile; 5] = [
    Profile::Dualsense,
    Profile::DualsenseEdge,
    Profile::XboxElite,
    Profile::SwitchPro,
    Profile::SteamController,
];
static ARMED: AtomicBool = AtomicBool::new(false);

// Written by the broker before unbinding usbhid, and removed after it restores
// input. Check at dispatch as well as displaying the polled snapshot so queued
// hotkeys and Steam virtual gamepad events cannot race the hardware handover.
pub fn owns_input() -> bool {
    !crate::actions::dryrun() && std::path::Path::new(ipc::INPUT_JOURNAL).exists()
}

pub fn screen_blanked() -> bool {
    !crate::actions::dryrun() && std::path::Path::new(ipc::SCREEN_JOURNAL).exists()
}

pub fn wake_screen() {
    super::defer(|a| a.controller_wake_screen());
}

pub fn armed() -> bool {
    ARMED.load(Ordering::Relaxed)
}

pub fn hold_stop() {
    super::defer(|a| a.controller_request_stop());
}

pub(crate) fn tr(key: &str) -> String {
    i18n::tr(&format!("deck_as_controller.{key}"))
}

fn formatted(key: &str, value: &str) -> String {
    i18n::tr_args(&format!("deck_as_controller.{key}"), &[("value", value)])
}

fn service_error(message: &str) -> String {
    let key = match message {
        "Decky Deck as Controller plugin conflict" => "decky_hint",
        "controller mode already active; stop it first" => "already_active",
        "start Bluetooth mode first" => "bluetooth_required",
        "address is not remembered for this profile" | "address is not remembered" => {
            "unknown_device"
        }
        "Bluetooth pairing is missing; pair the device again" => "pair_again",
        "no connected host" => "no_host_connected",
        "stop controller mode before changing USB mode" => "stop_before_usb",
        "USB mode confirmation missing or expired" => "usb_expired",
        _ => return message.to_owned(),
    };
    tr(key)
}

fn profile_name(profile: Profile) -> String {
    tr(match profile {
        Profile::Dualsense => "dualsense",
        Profile::DualsenseEdge => "dualsense_edge",
        Profile::XboxElite => "xbox_elite",
        Profile::SwitchPro => "switch_pro",
        Profile::SteamController => "steam_controller",
    })
}

fn transport_name(transport: Transport) -> String {
    tr(match transport {
        Transport::Bluetooth => "bluetooth",
        Transport::Usb => "usb",
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Preference {
    transport: Transport,
    profile: Profile,
    options: Options,
}

impl Default for Preference {
    fn default() -> Self {
        Self {
            transport: Transport::Bluetooth,
            profile: Profile::default(),
            options: Options::default(),
        }
    }
}

impl Preference {
    fn profiles(self) -> &'static [Profile] {
        &PROFILES[..if self.transport == Transport::Usb {
            2
        } else {
            PROFILES.len()
        }]
    }

    fn normalize(&mut self) {
        if !self.profiles().contains(&self.profile) {
            self.profile = Profile::DualsenseEdge;
        }
    }

    fn path() -> Option<PathBuf> {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
        Some(config.join("deckshell/deck-as-controller.json"))
    }

    fn load() -> Self {
        if crate::actions::dryrun() {
            return Self::default();
        }
        let mut preference: Self = Self::path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        preference.normalize();
        preference
    }

    fn save(self) -> io::Result<()> {
        if crate::actions::dryrun() {
            return Ok(());
        }
        let path = Self::path().ok_or_else(|| io::Error::other("missing config directory"))?;
        std::fs::create_dir_all(path.parent().unwrap())?;
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&temp, serde_json::to_vec(&self)?)?;
        std::fs::rename(temp, path)
    }

    fn start(self) -> Operation {
        Operation::Start {
            transport: self.transport,
            profile: self.profile,
            options: self.options,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Service {
    Checking,
    Ready,
    Outdated,
    Missing,
    Unreachable(String),
}

pub(crate) struct State {
    service: Service,
    status: Status,
    preference: Preference,
    error: Option<String>,
    busy: bool,
    polling: bool,
    revision: u64,
    next_poll: Option<Instant>,
    stop_requested: bool,
    wake_requested: bool,
    local_game: bool,
    restore_focus: Option<(String, f32)>,
    timer: Timer,
}

impl Default for State {
    fn default() -> Self {
        Self {
            service: Service::Checking,
            status: Status::default(),
            preference: Preference::default(),
            error: None,
            busy: false,
            polling: false,
            revision: 0,
            next_poll: None,
            stop_requested: false,
            wake_requested: false,
            local_game: false,
            restore_focus: None,
            timer: Timer::default(),
        }
    }
}

impl State {
    fn reachable(&self) -> bool {
        matches!(self.service, Service::Ready | Service::Outdated)
    }

    fn decky_conflict(&self) -> bool {
        self.status.decky_conflict == Some(true)
    }

    fn active(&self) -> bool {
        self.status.transport.is_some()
    }

    fn selected(&self) -> Preference {
        match (self.status.transport, self.status.profile) {
            (Some(transport), Some(profile)) => Preference {
                transport,
                profile,
                options: self.status.options,
            },
            _ => self.preference,
        }
    }

    fn can_start(&self, preference: Preference, local_game: bool) -> bool {
        !local_game
            && !self.decky_conflict()
            && self.service == Service::Ready
            && (preference.transport == Transport::Bluetooth || self.status.usb_mode.active)
    }
}

fn request(operation: Operation) -> io::Result<Reply> {
    if crate::actions::dryrun() {
        return Err(io::Error::other("controller IPC disabled in dry-run"));
    }
    ipc::request(operation)
}

pub fn wire(ui: &AppWindow) {
    let st = ui.global::<ControllerSessionState>();
    st.set_screen_label(tr("screen_off_now").into());
    st.set_stop_label(tr("stop").into());
    st.set_hold_hint(tr("hold").into());
    st.on_stop(hold_stop);
    st.on_toggle_screen(|| super::defer(|a| a.controller_toggle_screen()));
}

#[derive(Clone, Copy)]
enum After {
    None,
    SaveOptions(Options),
    StartAgain,
    ConfirmUsb(bool),
}

impl App {
    fn controller_page_visible(&self) -> bool {
        matches!(self.router.current(), Route::Settings(p) if p == PAGE)
    }

    pub(crate) fn controller_local_game(&self) -> bool {
        !self.live.running.is_empty() || crate::launch_splash::active()
    }

    pub(crate) fn controller_blocks_launch(&self) -> bool {
        let state = &self.se.deck_controller;
        (state.active() && state.reachable()) || state.busy || owns_input()
    }

    pub fn start_controller_settings(&mut self) {
        self.se.deck_controller.preference = Preference::load();
        self.se.deck_controller.timer.start(
            TimerMode::Repeated,
            Duration::from_millis(250),
            || {
                crate::with_app(|a| a.controller_tick());
            },
        );
        self.controller_tick();
    }

    pub(super) fn open_controller_settings(&mut self) {
        self.se.cf = None;
        self.se.vy = 0.;
        self.se.recording_menu = None;
        self.se.deck_controller.restore_focus = None;
        self.ui().global::<crate::SettingsState>().set_vy(0.);
        self.controller_render();
        self.se.deck_controller.next_poll = None;
        self.controller_tick();
    }

    pub(crate) fn controller_game_changed(&mut self) {
        let local_game = self.controller_local_game();
        self.se.deck_controller.local_game = local_game;
        if local_game && (self.se.deck_controller.busy || self.se.deck_controller.active()) {
            self.controller_request_stop();
        }
        self.controller_render();
    }

    pub(crate) fn controller_render(&mut self) {
        let st = self.ui();
        let st = st.global::<ControllerSessionState>();
        let ctrl = &self.se.deck_controller;
        // A failed status read may be followed by systemd restoring the panel.
        let connected = ctrl.status.connected && (ctrl.reachable() || owns_input());
        st.set_connected(connected);
        st.set_blank(connected && ctrl.status.screen_off);
        st.set_session_visible(
            connected
                || (ctrl.active()
                    && ctrl.reachable()
                    && !self.controller_page_visible()
                    && !self.controller_local_game()),
        );
        st.set_screen_label(
            tr(if ctrl.status.screen_off {
                "screen_on_now"
            } else {
                "screen_off_now"
            })
            .into(),
        );
        st.set_status(
            ctrl.error
                .as_deref()
                .or(ctrl.status.last_error.as_deref())
                .map(|message| formatted("error_detail", message))
                .unwrap_or_default()
                .into(),
        );
        if !self.controller_page_visible() || self.se.recording_menu.is_some() {
            return;
        }
        self.se.vy = -self.ui().global::<crate::SettingsState>().get_vy() / SC;
        let (rows, values) = build_rows(ctrl, self.controller_local_game());
        let old = if self.se.deck_controller.busy {
            None
        } else {
            self.se.deck_controller.restore_focus.take()
        }
        .or_else(|| {
            self.se
                .cf
                .and_then(|i| self.se.rows.get(i))
                .map(|r| (r.tok.clone(), r.y))
        });
        self.se.rows = rows;
        self.se.on = values;
        if self.se.zone == 1 {
            self.se.cf = power_page::refocus(
                &self.se.rows,
                old.as_ref().map(|o| o.0.as_str()),
                old.as_ref().map_or(0., |o| o.1),
            );
        }
        let bottom = 40. + self.ui().global::<crate::SettingsState>().get_viewport_h() / SC;
        let max =
            (self.se.rows.iter().map(|r| r.y + r.h).fold(0., f32::max) + 40. - bottom).max(0.);
        self.se.vy = self.se.vy.clamp(0., max);
        self.render_settings();
    }

    fn controller_tick(&mut self) {
        let local_game = self.controller_local_game();
        if self.se.deck_controller.local_game != local_game {
            self.controller_game_changed();
        }
        let ctrl = &mut self.se.deck_controller;
        let now = Instant::now();
        if ctrl.busy || ctrl.polling || ctrl.next_poll.is_some_and(|next| next > now) {
            return;
        }
        ctrl.next_poll = Some(
            now + if ctrl.active() {
                Duration::from_millis(250)
            } else {
                Duration::from_secs(2)
            },
        );
        ctrl.polling = true;
        let revision = ctrl.revision;
        std::thread::spawn(move || {
            let reply = if crate::actions::dryrun() {
                Err(io::Error::from(io::ErrorKind::NotFound))
            } else {
                ipc::request(Operation::Status)
            };
            super::defer(move |a| {
                a.se.deck_controller.polling = false;
                if a.se.deck_controller.revision == revision {
                    a.controller_reply(reply, false);
                }
            });
        });
    }

    fn controller_send(&mut self, op: Operation, after: After) {
        let focused = self
            .controller_page_visible()
            .then(|| {
                self.se
                    .cf
                    .and_then(|index| self.se.rows.get(index))
                    .map(|row| (row.tok.clone(), row.y))
            })
            .flatten();
        let ctrl = &mut self.se.deck_controller;
        if ctrl.busy {
            return;
        }
        ctrl.revision = ctrl.revision.wrapping_add(1);
        ctrl.busy = true;
        ctrl.error = None;
        ctrl.restore_focus = focused;
        self.controller_render();
        std::thread::spawn(move || {
            let reply = request(op);
            super::defer(move |a| a.controller_finished(reply, after));
        });
    }

    fn controller_finished(&mut self, reply: io::Result<Reply>, after: After) {
        let ctrl = &mut self.se.deck_controller;
        ctrl.busy = false;
        let stop = std::mem::take(&mut ctrl.stop_requested);
        let wake = std::mem::take(&mut ctrl.wake_requested);
        let reply = match reply {
            Ok(Reply::ConfirmUsbMode {
                token,
                enabled,
                reboot_required: true,
                expires_in: 1..,
            }) if matches!(after, After::ConfirmUsb(expected) if expected == enabled) => {
                if !stop && !self.controller_local_game() && self.controller_page_visible() {
                    self.controller_send(Operation::ConfirmUsbMode { token }, After::None);
                } else {
                    self.controller_render();
                }
                return;
            }
            reply => reply,
        };
        let success = self.controller_reply(reply, true);
        if let After::SaveOptions(options) = after {
            if success {
                let mut pref = self.se.deck_controller.preference;
                pref.options = options;
                self.controller_save(pref);
            }
        }
        if stop {
            self.controller_request_stop();
        } else if success && matches!(after, After::StartAgain) {
            self.controller_start();
        } else if wake {
            self.controller_wake_screen();
        }
    }

    fn controller_reply(&mut self, reply: io::Result<Reply>, command: bool) -> bool {
        let local_game = self.controller_local_game();
        let ctrl = &mut self.se.deck_controller;
        let mut redraw = command;
        if command {
            ctrl.next_poll = None;
        }
        let mut success = false;
        match reply {
            Ok(Reply::State { status }) => {
                let service = if status.decky_conflict.is_some() {
                    Service::Ready
                } else {
                    Service::Outdated
                };
                redraw |= ctrl.service != service || ctrl.status != status;
                ctrl.service = service;
                ctrl.status = status;
                success = true;
                ARMED.store(ctrl.active(), Ordering::Relaxed);
            }
            Ok(Reply::Error { message }) => {
                let message = service_error(&message);
                redraw |= ctrl.error.as_ref() != Some(&message);
                ctrl.error = Some(message);
            }
            Err(error) => {
                let service = if error.kind() == io::ErrorKind::NotFound {
                    Service::Missing
                } else {
                    Service::Unreachable(error.to_string())
                };
                redraw |= ctrl.service != service;
                let missing = service == Service::Missing;
                ctrl.service = service;
                if !owns_input() {
                    ARMED.store(false, Ordering::Relaxed);
                    if missing {
                        redraw |= ctrl.active();
                        ctrl.status.transport = None;
                    }
                    redraw |= ctrl.status.connected;
                    ctrl.status.connected = false;
                    ctrl.status.screen_off = false;
                }
            }
            Ok(Reply::ConfirmUsbMode { .. }) => {
                ctrl.error = Some(tr("unexpected_reply"));
                redraw = true;
            }
        }
        if local_game && ctrl.active() && success && !command {
            // Defer this so the completion of a prior command cannot clear a new stop request.
            super::defer(|a| {
                if a.controller_local_game() && a.se.deck_controller.active() {
                    a.controller_request_stop();
                }
            });
        }
        if redraw {
            self.controller_render();
        }
        success
    }

    fn controller_save(&mut self, pref: Preference) {
        let ctrl = &mut self.se.deck_controller;
        ctrl.preference = pref;
        if let Err(error) = pref.save() {
            ctrl.error = Some(formatted("save_failed", &error.to_string()));
        }
        self.controller_render();
    }

    fn controller_start(&mut self) {
        let ctrl = &self.se.deck_controller;
        if ctrl.can_start(ctrl.preference, self.controller_local_game()) {
            self.controller_send(ctrl.preference.start(), After::None);
        }
    }

    pub(crate) fn controller_request_stop(&mut self) {
        let ctrl = &mut self.se.deck_controller;
        if ctrl.busy {
            ctrl.stop_requested = true;
        } else if ctrl.active() || owns_input() {
            self.controller_send(Operation::Stop, After::None);
        }
    }

    fn controller_toggle_screen(&mut self) {
        let status = &self.se.deck_controller.status;
        if status.connected {
            let op = if self.se.deck_controller.service == Service::Outdated {
                Operation::ToggleScreen
            } else {
                Operation::SetScreen {
                    off: !status.screen_off,
                }
            };
            self.controller_send(op, After::None);
        }
    }

    fn controller_wake_screen(&mut self) {
        if !screen_blanked() {
            return;
        }
        if self.se.deck_controller.busy {
            self.se.deck_controller.wake_requested = true;
        } else {
            let op = if self.se.deck_controller.service == Service::Outdated {
                Operation::ToggleScreen
            } else {
                Operation::SetScreen { off: false }
            };
            self.controller_send(op, After::None);
        }
    }

    pub(crate) fn controller_usb_confirm(&mut self, enabled: bool) {
        if !self.controller_page_visible() || self.controller_local_game() {
            return;
        }
        let ctrl = &mut self.se.deck_controller;
        if ctrl.active()
            || ctrl.busy
            || ctrl.service != Service::Ready
            || ctrl.decky_conflict()
            || ctrl.status.usb_mode.configured != Some(!enabled)
        {
            return;
        }
        // A confirmed dialog authorizes both IPC steps. If a local game starts
        // while Prepare is in flight, the UI discards the token.
        self.controller_send(
            Operation::PrepareUsbMode { enabled },
            After::ConfirmUsb(enabled),
        );
    }

    pub(crate) fn controller_usb_restart(&mut self) {
        let ctrl = &self.se.deck_controller;
        if self.controller_page_visible()
            && !self.controller_local_game()
            && !ctrl.active()
            && !ctrl.busy
            && ctrl.service == Service::Ready
            && !ctrl.decky_conflict()
            && ctrl
                .status
                .usb_mode
                .configured
                .is_some_and(|next| next != ctrl.status.usb_mode.active)
        {
            self.act(Act::Power(crate::data::PowerAction::Restart));
        }
    }

    pub(super) fn controller_select(&mut self, row: &PRow, enabled: bool) {
        let ctrl = &self.se.deck_controller;
        if !enabled || ctrl.busy || !ctrl.reachable() {
            return;
        }
        if ctrl.service == Service::Outdated && !matches!(row.tok.as_str(), "use" | "screen") {
            return;
        }
        if let Some(index) = row
            .tok
            .strip_prefix("recording-option:")
            .and_then(|index| index.parse::<usize>().ok())
        {
            let choice = self.se.recording_menu.as_ref().and_then(|(key, values)| {
                let value = values.get(index)?.1.as_u64()? as usize;
                Some((key.clone(), value))
            });
            self.close_recording_menu();
            if self.controller_local_game() || self.se.deck_controller.decky_conflict() {
                return;
            }
            if let Some((key, index)) = choice {
                let mut preference = self.se.deck_controller.selected();
                let previous = preference;
                if key == "transport" {
                    preference.transport = [Transport::Bluetooth, Transport::Usb][index];
                    preference.normalize();
                } else {
                    preference.profile = preference.profiles()[index];
                }
                if previous != preference {
                    let active = self.se.deck_controller.active();
                    self.controller_save(preference);
                    if active {
                        self.controller_send(Operation::Stop, After::StartAgain);
                    }
                }
            }
            return;
        }
        if (self.controller_local_game() || ctrl.decky_conflict())
            && !matches!(row.tok.as_str(), "use" | "screen")
        {
            return;
        }
        match row.tok.as_str() {
            "use" if ctrl.active() => self.controller_request_stop(),
            "use" => self.controller_start(),
            "screen" => self.controller_toggle_screen(),
            "pair" => self.controller_send(Operation::Pair, After::None),
            "usb-on" => self.menu_confirm_show(MenuAct::ControllerUsbMode(true)),
            "usb-off" => self.menu_confirm_show(MenuAct::ControllerUsbMode(false)),
            "usb-restart" => self.menu_confirm_show(MenuAct::ControllerUsbRestart),
            "transport" | "profile" => self.controller_menu(row),
            key => {
                let mut options = ctrl.selected().options;
                let option = match key {
                    "screen_off" => &mut options.screen_off,
                    "keep_awake" => &mut options.keep_awake,
                    "pad_haptics" => &mut options.pad_haptics,
                    "qam_to_host" => &mut options.qam_to_host,
                    "switch_deck_layout" => &mut options.switch_deck_layout,
                    _ => {
                        if let Some(address) = key
                            .strip_prefix("connect:")
                            .and_then(|key| key.parse().ok())
                        {
                            self.controller_send(Operation::Connect { address }, After::None);
                        } else if let Some(address) =
                            key.strip_prefix("forget:").and_then(|key| key.parse().ok())
                        {
                            self.controller_send(Operation::Forget { address }, After::None);
                        }
                        return;
                    }
                };
                *option = !*option;
                self.controller_send(
                    Operation::SetOptions { options },
                    After::SaveOptions(options),
                );
            }
        }
    }

    fn controller_menu(&mut self, row: &PRow) {
        self.se.vy = -self.ui().global::<crate::SettingsState>().get_vy() / SC;
        let preference = self.se.deck_controller.selected();
        let (labels, selected): (Vec<_>, _) = if row.tok == "transport" {
            (
                [Transport::Bluetooth, Transport::Usb]
                    .into_iter()
                    .map(transport_name)
                    .collect(),
                usize::from(preference.transport == Transport::Usb),
            )
        } else {
            (
                preference
                    .profiles()
                    .iter()
                    .copied()
                    .map(profile_name)
                    .collect(),
                preference
                    .profiles()
                    .iter()
                    .position(|&p| p == preference.profile)
                    .unwrap_or(0),
            )
        };
        let start = self.se.rows.len();
        let values = labels
            .iter()
            .enumerate()
            .map(|(i, label)| (label.clone(), serde_json::json!(i)))
            .collect();
        for (i, label) in labels
            .into_iter()
            .chain([i18n::tr("steam_menu.cancel")])
            .enumerate()
        {
            self.se.rows.push(PRow {
                k: 26,
                lab: label,
                tok: format!("recording-option:{i}"),
                f: true,
                pad: "A,touch,mouse".into(),
                ..Default::default()
            });
        }
        self.header_clear();
        self.se.recording_menu = Some((row.tok.clone(), values));
        self.se.cf = Some(start + selected);
        self.render_settings();
    }
}

#[derive(Default)]
struct Rows {
    rows: Vec<PRow>,
    values: Vec<i32>,
    y: f32,
}

impl Rows {
    fn push(
        &mut self,
        kind: i32,
        key: &str,
        label: String,
        desc: String,
        height: f32,
        role: &str,
        value: i32,
    ) {
        let focusable = !role.is_empty() && value >= 0;
        self.rows.push(PRow {
            k: kind,
            tok: key.into(),
            lab: label,
            desc,
            x: 396. / SC,
            y: (self.y + 149.) / SC,
            w: 849. / SC,
            h: height / SC,
            f: focusable,
            role: role.into(),
            pad: if focusable {
                "A,FOCUS,touch,mouse".into()
            } else {
                String::new()
            },
            ..Default::default()
        });
        self.values.push(value);
        self.y += height + 9.;
    }

    fn heading(&mut self, key: &str) {
        self.y += 14.;
        self.push(31, "", tr(key), String::new(), 31., "", 0);
    }

    fn note(&mut self, label: String, description: String) {
        let lines = power_page::wrap_lines(&description, 17., 830.);
        self.push(1, "", label, description, 31. + 22. * lines as f32, "", 0);
    }

    fn info(&mut self, text: String) {
        let lines = power_page::wrap_lines(&text, 17., 830.);
        self.push(
            12,
            "",
            text,
            String::new(),
            22. * lines.max(1) as f32,
            "",
            0,
        );
    }

    fn button(&mut self, key: &str, label: String, enabled: bool) {
        self.push(
            4,
            key,
            label,
            String::new(),
            52.,
            "push-button",
            if enabled { 0 } else { -1 },
        );
    }

    fn dropdown(&mut self, key: &str, value: String, enabled: bool) {
        self.push(
            30,
            key,
            tr(key),
            value,
            96.,
            "combobox",
            if enabled { 0 } else { -1 },
        );
    }

    fn toggle(&mut self, key: &str, on: bool, enabled: bool, description: String) {
        let label = tr(key);
        let lines = power_page::wrap_lines(&label, 24., 710.);
        let details = power_page::wrap_lines(&description, 18., 710.);
        let height = 68_f32.max(
            36. + 30. * lines as f32
                + if details > 0 {
                    6.5 + 23.5 * details as f32
                } else {
                    0.
                },
        );
        self.push(
            29,
            key,
            label,
            description,
            height,
            "switch",
            if enabled { i32::from(on) } else { -1 },
        );
        self.rows.last_mut().unwrap().full = lines.to_string();
    }
}

fn status_text(status: &Status) -> (String, String) {
    let target = status
        .target
        .and_then(|addr| status.hosts.iter().find(|host| host.address == addr));
    let name = target.map(|h| h.name.as_str()).unwrap_or_default();
    match status.transport {
        None => (tr("off"), String::new()),
        Some(Transport::Usb) if status.connected => (tr("usb_connected"), String::new()),
        Some(Transport::Usb) => (tr("waiting"), tr("waiting_hint")),
        Some(Transport::Bluetooth) if status.connected => {
            (formatted("connected", name), String::new())
        }
        Some(Transport::Bluetooth) if status.pairing_seconds > 0 => (
            formatted("pairing", &status.pairing_seconds.to_string()),
            if status.profile == Some(Profile::SwitchPro) {
                tr("pairing_switch")
            } else {
                formatted(
                    "pairing_hint",
                    status.profile.unwrap_or_default().identity().name,
                )
            },
        ),
        Some(Transport::Bluetooth) if target.is_some() && status.reconnecting => {
            (formatted("connecting", name), tr("connecting_hint"))
        }
        Some(Transport::Bluetooth) if target.is_some() => {
            (formatted("disconnected", name), String::new())
        }
        Some(Transport::Bluetooth) => (tr("no_host"), tr("no_host_hint")),
    }
}

fn build_rows(ctrl: &State, local_game: bool) -> (Vec<PRow>, Vec<i32>) {
    let mut list = Rows::default();
    match &ctrl.service {
        Service::Ready => {}
        Service::Outdated => list.note(tr("outdated"), formatted("install", INSTALL)),
        Service::Checking => list.info(tr("checking")),
        Service::Missing => list.note(tr("missing"), formatted("install", INSTALL)),
        Service::Unreachable(message) => list.note(tr("unreachable"), message.clone()),
    }
    let status = &ctrl.status;
    let active = ctrl.active();
    let ready = ctrl.service == Service::Ready;
    let reachable = ctrl.reachable();
    let pref = ctrl.selected();
    let usb = pref.transport == Transport::Usb;
    let editable = ready && !ctrl.busy && !ctrl.decky_conflict() && !local_game;
    if ctrl.decky_conflict() {
        list.note(tr("decky_conflict"), tr("decky_hint"));
    }
    if local_game {
        list.info(tr("local_game"));
    }

    list.toggle(
        "use",
        active,
        if active {
            !ctrl.busy && reachable
        } else {
            !ctrl.busy && ctrl.can_start(pref, local_game)
        },
        if usb && !status.usb_mode.active && ready {
            tr("usb_needed")
        } else {
            String::new()
        },
    );
    if reachable {
        let (title, hint) = if ctrl.busy {
            (tr("busy"), String::new())
        } else {
            status_text(status)
        };
        list.note(title, hint);
    }
    if let Some(message) = ctrl.error.as_deref().or(status.last_error.as_deref()) {
        list.note(tr("last_error"), message.into());
    }
    if status.connected {
        list.button(
            "screen",
            tr(if status.screen_off {
                "screen_on_now"
            } else {
                "screen_off_now"
            }),
            reachable && !ctrl.busy,
        );
    }

    list.heading("connection");
    list.dropdown("transport", transport_name(pref.transport), editable);
    if usb && ready {
        let mode = &status.usb_mode;
        if let Some(configured) = mode
            .configured
            .filter(|configured| *configured != mode.active)
        {
            list.info(tr(if configured {
                "usb_pending_on"
            } else {
                "usb_pending_off"
            }));
            list.button("usb-restart", tr("restart_now"), editable && !active);
        } else if let Some(configured) = mode.configured {
            list.info(tr(if configured {
                "usb_active"
            } else {
                "usb_explain"
            }));
            list.button(
                if configured { "usb-off" } else { "usb-on" },
                tr(if configured {
                    "usb_disable"
                } else {
                    "usb_enable"
                }),
                editable && !active,
            );
        } else {
            let bios = if mode.bios.is_empty() {
                tr("unknown_bios")
            } else {
                mode.bios.clone()
            };
            if mode.active {
                list.info(tr("usb_active"));
            }
            list.note(tr("bios_title"), formatted("bios_steps", &bios));
        }
    }

    list.dropdown("profile", profile_name(pref.profile), editable);
    list.info(tr(if usb { "usb_profiles" } else { "bt_profiles" }));
    if pref.profile == Profile::SteamController {
        list.info(tr("steam_profile_hint"));
    }

    list.heading("while_connected");
    list.info(tr(
        if pref.profile == Profile::SteamController && pref.options.qam_to_host {
            "screen_chord"
        } else {
            "screen_tap"
        },
    ));
    list.info(tr("hold"));
    if !usb {
        list.info(tr("bluetooth_warning"));
    }

    if !usb {
        list.heading("devices");
        for host in &status.hosts {
            let connected = status.connected && status.target == Some(host.address);
            let same_profile = host.profile == pref.profile;
            list.note(
                host.name.clone(),
                if connected {
                    tr("device_connected")
                } else {
                    formatted(
                        if same_profile {
                            "device_paired"
                        } else {
                            "device_other_profile"
                        },
                        &profile_name(host.profile),
                    )
                },
            );
            list.button(
                &format!("connect:{}", host.address),
                tr("connect"),
                editable && active && same_profile && !connected,
            );
            let connect = list.rows.len() - 1;
            list.button(&format!("forget:{}", host.address), tr("forget"), editable);
            let forget = list.rows.len() - 1;
            list.rows[connect].w = 418. / SC;
            list.rows[forget].w = 418. / SC;
            list.rows[forget].x += 431. / SC;
            list.rows[forget].y = list.rows[connect].y;
            list.y -= 61.;
        }
        if active && status.pairing_seconds == 0 {
            list.button("pair", tr("pair"), editable);
        } else if !active && status.hosts.is_empty() {
            list.info(tr("devices_empty"));
        }
    }

    list.heading("options");
    list.toggle(
        "screen_off",
        pref.options.screen_off,
        editable,
        String::new(),
    );
    list.toggle(
        "keep_awake",
        pref.options.keep_awake,
        editable,
        tr("keep_awake_hint"),
    );
    if pref.profile != Profile::SteamController {
        list.toggle(
            "pad_haptics",
            pref.options.pad_haptics,
            editable,
            String::new(),
        );
    }
    if pref.profile == Profile::SteamController {
        list.toggle(
            "qam_to_host",
            pref.options.qam_to_host,
            editable,
            tr("qam_to_host_hint"),
        );
    }
    if pref.profile == Profile::SwitchPro {
        list.toggle(
            "switch_deck_layout",
            pref.options.switch_deck_layout,
            editable,
            tr("switch_layout_hint"),
        );
    }
    (list.rows, list.values)
}

#[cfg(test)]
#[path = "deck_as_controller_tests.rs"]
mod tests;
