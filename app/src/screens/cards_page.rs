//! Settings → «Дисплей», «Клавиатура», «Совместимость», «Remote Play», «Спец. возможности», «Библиотека», «Магазин»: pages the captured layout left empty, drawn with the cards
//! of the power page. Facts come from `steam_bridge::settings_cards` (`k` of the page snapshot) and from the client settings
//! (`c`). A row whose fact is unknown shows "—" and cannot be changed; what the device does not offer is left out, as in Steam.
use super::power_page::Layout;
use super::{audio_page, *};
use serde_json::json;

pub(super) const DISPLAY: &str = "display";
pub(super) const KEYBOARD: &str = "keyboard";
pub(super) const COMPATIBILITY: &str = "compatibility";
pub(super) const REMOTE_PLAY: &str = "remoteplay";
pub(super) const ACCESSIBILITY: &str = "accessibility";
pub(super) const LIBRARY: &str = "library";
pub(super) const STORE: &str = "store";
/// Buttons that open a page of the store site; Steam's own settings do the same (sp.js `Un`): (name, path).
const STORE_PAGES: [(&str, &str); 7] = [
    ("MatureContent", "account/preferences#MatureContentPreferences"), ("Exclusions", "account/preferences#StoreContentPreferences"),
    ("DiscoveryQueue", "account/preferences#DiscoveryQueuePreferences"), ("NewOnSteamQueue", "account/preferences#DiscoveryQueuePreferences"),
    ("Platforms", "account/preferences#PlatformPreferences"), ("SteamDeckFeedback", "account/preferences#Feedback%20Preferences"),
    ("LiveBroadcasts", "account/preferences#BroadcastPreferences"),
];
const REGISTER_KEY: (&str, &str) = ("RegisterKey", "account/registerkey");
const COLOR_FILTER: &str = "accessibility_color_filter_name";
const REDUCE_MOTION: &str = "accessibility_reduce_motion";
const OPEN_STEAM: &str = "cards:steam";
const KEYBOARD_PREVIEW: &str = "cards:keyboard";
const OPEN_STORE: &str = "cards:store";
/// Layouts DeckShell's own keyboard has, by Steam's ids (`osk_model::layout_from_steam`).
const LAYOUTS: [(i64, &str); 2] = [(0, "settings.cards.layout_qwerty"), (18, "settings.cards.layout_russian")];
const BRIGHTNESS: &str = "display-brightness";
const TEXT_SIZE: &str = "display-text";

fn text(token: &str, fallback: &str) -> String { t_or(&format!("#Settings_{token}"), i18n::tr_ref(fallback)) }

/// Pages built from cards; the audio page is one with sliders.
pub(super) fn is(page: &str) -> bool { matches!(page, DISPLAY | KEYBOARD | audio_page::PAGE | COMPATIBILITY | REMOTE_PLAY | ACCESSIBILITY | LIBRARY | STORE) }

/// Steam's own names of the gamescope looks (sp.js `rgOptions`); any other look keeps its id.
fn look_name(id: &str) -> String {
    match id {
        "" => text("ColorFilter_Default", "settings.cards.filter_default"),
        "grayscale" => text("ColorFilter_Grayscale", "settings.cards.filter_grayscale"),
        "invertcolors" => text("ColorFilter_InvertColors", "settings.cards.filter_invert_colors"),
        "invertbrightness" => text("ColorFilter_InvertBrightness", "settings.cards.filter_invert_brightness"),
        "cb_deut" => text("ColorFilter_ColorBlindness_Deut", "settings.cards.filter_deuteranopia"),
        "cb_prot" => text("ColorFilter_ColorBlindness_Prot", "settings.cards.filter_protanopia"),
        "cb_trit" => text("ColorFilter_ColorBlindness_Trit", "settings.cards.filter_tritanopia"),
        other => other.to_owned(),
    }
}

/// A Boolean client setting that is off by default; Steam leaves a setting out while it holds its default.
fn client_flag(s: &Value, key: &str) -> Option<bool> { s["c"].as_object().map(|c| c.get(key).and_then(Value::as_bool).unwrap_or(false)) }

/// (current, min, max) of Steam's interface scale.
fn scale(s: &Value) -> Option<(f64, f64, f64)> {
    let of = |k: &str| s["s"][k].as_f64();
    let (now, min, max) = (of("flCurrentDisplayScaleFactor")?, of("flMinDisplayScaleFactor")?, of("flMaxDisplayScaleFactor")?);
    (max > min).then_some((now, min, max))
}

/// Value of a slider, 0..1 of its range; `None` = unknown or not adjustable now.
pub(super) fn level(tok: &str, s: &Value) -> Option<f32> {
    match tok {
        BRIGHTNESS => s["k"]["brightness"].as_f64().map(|v| v as f32),
        // Steam's slider works only while the automatic scale is off
        TEXT_SIZE if s["s"]["bDisplayIsUsingAutoScale"].as_bool() == Some(false) => scale(s).map(|(now, min, max)| ((now - min) / (max - min)).clamp(0., 1.) as f32),
        TEXT_SIZE => None,
        _ => audio_page::level(tok, s),
    }
}
pub(super) fn slider_fill(r: &PRow, s: &Value) -> String { (level(&r.tok, s).unwrap_or(0.).clamp(0., 1.) * 100.).to_string() }

/// Choices of a drop-down and the index of the current one; `None` = unknown.
fn choices(tok: &str, s: &Value) -> Option<(Vec<(String, Value)>, usize)> {
    let k = &s["k"];
    let (list, current): (Vec<(String, Value)>, Value) = match tok {
        "power-dd:tool" => {
            let selected = k["selected"].as_str()?;
            let all = client_flag(s, "compat_show_all_tools").unwrap_or(false);
            let standard = match k["standard"].as_str() {
                Some(name) if steam_assets::has_loc("#Settings_SteamPlay_DefaultToolEntry") => crate::assets::tf("#Settings_SteamPlay_DefaultToolEntry", &[name]),
                Some(name) => i18n::tr_args("settings.cards.tool_standard_name", &[("name", name)]),
                None => t_or("#Settings_SteamPlay_DefaultToolEntry_Fallback", i18n::tr_ref("settings.cards.tool_standard")),
            };
            let mut list = vec![(standard, json!(""))];
            // the tool in use stays in the list even when Steam hides it
            list.extend(k["tools"].as_array()?.iter().filter(|t| all || t["hidden"].as_bool() != Some(true) || t["id"] == selected)
                .filter_map(|t| Some((t["name"].as_str()?.to_owned(), t["id"].clone()))));
            (list, json!(selected))
        }
        "power-dd:haptic" => {
            let now = k["haptic"].as_i64()?;
            let mut list: Vec<(String, Value)> = [(0, "Off", "settings.cards.haptic_off"), (1, "Low", "settings.cards.haptic_low"), (2, "Medium", "settings.cards.haptic_medium"), (3, "High", "settings.cards.haptic_high")]
                .iter().map(|(v, token, key)| (text(&format!("Keyboard_Haptics_{token}"), key), json!(v))).collect();
            if !(0..=3).contains(&now) { list.push((i18n::tr("recording_settings.current_value_other"), json!(now))); }
            (list, json!(now))
        }
        "power-dd:scale" => {
            let now = k["scale"].as_f64()?;
            let mut steps = vec![1.0, 1.25, 1.5, 1.75, 2.0];
            if !steps.contains(&now) { steps.push(now); }
            (steps.into_iter().map(|v| (format!("{v}×"), json!(v))).collect(), json!(now))
        }
        "power-dd:p2p" => (
            [(0, "Automatic", "settings.cards.p2p_automatic"), (1, "Disabled", "settings.cards.p2p_disabled"), (2, "OnlyMe", "settings.cards.p2p_mine"), (4, "Everyone", "settings.cards.p2p_all")]
                .iter().map(|(v, token, key)| (text(&format!("RemotePlay_P2PScope{token}"), key), json!(v))).collect(),
            json!(k["scope"].as_i64()?)),
        "power-dd:filter" => (
            std::iter::once("").chain(k["looks"].as_array()?.iter().filter_map(Value::as_str)).map(|id| (look_name(id), json!(id))).collect(),
            json!(s["c"].as_object()?.get(COLOR_FILTER).and_then(Value::as_str).unwrap_or(""))),
        _ => return None,
    };
    let at = list.iter().position(|(_, v)| *v == current)?;
    Some((list, at))
}

pub(super) fn rows_for(page: &str, s: &Value) -> Vec<PRow> {
    if page == audio_page::PAGE { return audio_page::rows_for(s); }
    let mut l = Layout::new();
    let k = &s["k"];
    let dropdown = |l: &mut Layout, tok: &str, title: String| {
        let current = choices(&format!("power-dd:{tok}"), s).map_or_else(|| "—".into(), |(list, i)| list[i].0.clone());
        l.dropdown(tok, title, current);
    };
    match page {
        DISPLAY => {
            // Steam hides the row on a screen without a backlight
            if k["brightness"].is_number() {
                l.slider(BRIGHTNESS, t_or("#QuickAccess_Tab_Settings_Section_Brightness_Title", i18n::tr_ref("qam.brightness")), format!("{:.0}%", level(BRIGHTNESS, s).unwrap_or(0.) * 100.));
                l.gap();
            }
            l.toggle("auto-scale", i18n::tr("settings.capture.display.1.label"), String::new());
            l.slider(TEXT_SIZE, text("Display_DisplayScaling_Slider_Label", "settings.cards.text_size"), scale(s).map_or_else(|| "—".into(), |(now, _, _)| format!("{:.0}%", now * 100.)));
        }
        KEYBOARD => {
            l.button(KEYBOARD_PREVIEW, text("Keyboard_Preview", "settings.cards.keyboard_preview"));
            let typed = field_text("1");
            if !typed.is_empty() { l.note(typed); }
            l.gap();
            dropdown(&mut l, "haptic", text("Keyboard_Haptics", "settings.cards.haptic"));
            l.toggle("trigger", text("Keyboard_TrackpadingTyping_TriggerAsClick", "settings.cards.trigger"), String::new());
            dropdown(&mut l, "scale", text("Keyboard_TrackpadingTyping_InputScale", "settings.cards.pad_scale"));
            l.gap();
            l.header(text("Keyboard_ActiveKeyboards", "settings.cards.layouts"));
            for (id, name) in LAYOUTS { l.toggle(&format!("layout-{id}"), i18n::tr(name), String::new()); }
            l.gap();
            l.button(OPEN_STORE, text("Keyboard_PointsShop_Visit", "settings.cards.points_shop"));
        }
        COMPATIBILITY => {
            l.header(t_or("#Settings_SteamPlay_SteamPlay", "Steam Play"));
            dropdown(&mut l, "tool", t_or("#Settings_SteamPlay_DefaultTool", i18n::tr_ref("settings.cards.tool")).trim_end().trim_end_matches(':').to_owned());
            l.toggle("compat_show_all_tools", t_or("#Settings_SteamPlay_ShowAll", i18n::tr_ref("properties.show_all_compatibility_tools")), String::new());
        }
        REMOTE_PLAY => {
            let locked = k["locked"].as_bool() == Some(true);
            l.toggle("enabled", text("RemotePlay_Enabled", "settings.cards.remote_enabled"), if locked {
                text("RemotePlay_Description_DisabledBySystemPolicy", "settings.cards.remote_locked")
            } else { text("RemotePlay_Description_UnknownHardware", "settings.cards.remote_description") });
            if k["enabled"].as_bool() == Some(true) {
                l.gap();
                l.header(text("RemotePlay_DeviceName", "settings.cards.remote_devices"));
                let devices = k["devices"].as_array().map(Vec::as_slice).unwrap_or_default();
                if devices.is_empty() { l.note(text("RemotePlay_DevicesEmpty", "settings.cards.remote_no_devices")); }
                for d in devices {
                    let status = t_or(&format!("#Settings_RemotePlay_Status_{}", d["status"].as_str().unwrap_or_default()), "");
                    let name = d["name"].as_str().unwrap_or("—");
                    l.note(if status.is_empty() { name.to_owned() } else { format!("{name} · {status}") });
                }
                l.gap();
                l.header(text("RemotePlay_ConnectionOptions", "settings.cards.remote_connection"));
                dropdown(&mut l, "p2p", text("RemotePlay_P2PScope_Description", "settings.cards.p2p"));
                // pairing and stream quality stay in Steam
                l.button(OPEN_STEAM, i18n::tr("settings.open_in_steam"));
            }
        }
        ACCESSIBILITY => {
            l.toggle("accessibility_high_contrast_mode", text("HighContrastMode", "settings.cards.contrast"), text("HighContrastMode_Description", "settings.cards.contrast_description"));
            l.toggle(REDUCE_MOTION, text("ReduceMotion", "settings.cards.motion"), text("ReduceMotion_Description", "settings.cards.motion_description"));
            if k["looks"].is_array() { dropdown(&mut l, "filter", text("ColorFilter", "settings.cards.filter")); }
            if k["mono"].is_boolean() { l.toggle("mono", text("MonoDownmix", "settings.cards.mono"), text("MonoDownmix_Description", "settings.cards.mono_description")); }
        }
        LIBRARY => {
            l.button(&format!("cards:web:{}", REGISTER_KEY.0), text("Library_ProdKey_Activate", "settings.cards.activate"));
            l.note(text("Library_ProdKey_UseCode", "settings.cards.activate_description"));
            l.gap();
            l.button(OPEN_STORE, text("Library_BrowseStore", "settings.cards.browse_store"));
        }
        STORE => for (name, _) in STORE_PAGES {
            let of = |part: &str| t_or(&format!("#StoreSettings_{name}_{part}"), i18n::tr_ref(&format!("settings.store.{name}_{part}")));
            l.button(&format!("cards:web:{name}"), of("Label"));
            l.note(of("Description"));
        },
        _ => {}
    }
    l.rows
}

pub(super) fn state(page: &str, r: &PRow, s: &Value) -> i32 {
    if r.k == 27 { return if level(&r.tok, s).is_some() { 0 } else { -1 }; }
    if page == audio_page::PAGE { return audio_page::state(r, s); }
    if r.k == 30 { return if choices(&r.tok, s).is_some() { 0 } else { -1 }; }
    let Some(key) = r.tok.strip_prefix("power-tg:") else { return 0 };
    if let Some(id) = key.strip_prefix("layout-").and_then(|v| v.parse::<i64>().ok()) {
        return s["k"]["layouts"].as_array().map_or(-1, |l| i32::from(l.iter().any(|v| v.as_i64() == Some(id))));
    }
    let on = match key {
        "enabled" if s["k"]["locked"].as_bool() == Some(true) => None,
        "enabled" | "mono" | "trigger" => s["k"][key].as_bool(),
        "auto-scale" => s["s"]["bDisplayIsUsingAutoScale"].as_bool(),
        _ => client_flag(s, key),
    };
    on.map_or(-1, i32::from)
}

/// `k` of the page snapshot. Off the UI thread.
pub(super) fn fetch(page: &str, ds: &crate::data::DataSource) -> Value {
    if page == DISPLAY { return json!({"brightness": ds.brightness()}); }
    if matches!(page, LIBRARY | STORE) { return Value::Null; }
    crate::actions::bridge().and_then(|b| b.eval_json(&steam_bridge::settings_cards::read(page))
        .map_err(|e| eprintln!("[deckshell] settings {page}: {e}")).ok()).unwrap_or(Value::Null)
}

thread_local! {
    /// Start and last step of a held Left/Right: a hold moves faster, as in the quick access menu.
    static HOLD: std::cell::Cell<Option<(std::time::Instant, std::time::Instant)>> = const { std::cell::Cell::new(None) };
}

impl App {
    /// A level changed elsewhere (buttons, STEAM chord): the open page follows.
    pub(crate) fn card_level_changed(&mut self, volume: bool, value: f32) {
        let (page, group, key) = if volume { (audio_page::PAGE, "a", "out_volume") } else { (DISPLAY, "k", "brightness") };
        if self.se.page_id() != page || !self.se.snapshot[group][key].is_number() { return; }
        self.se.snapshot[group][key] = json!(value.clamp(0., 1.));
        if self.se.recording_menu.is_none() && matches!(self.router.current(), Route::Settings(_)) { self.push_settings(); }
    }

    pub(super) fn card_slider_set(&mut self, tok: &str, value: f32) {
        if level(tok, &self.se.snapshot).is_none() { return; }
        match tok {
            BRIGHTNESS => {
                let value = crate::display::clamp(value);
                self.se.snapshot["k"]["brightness"] = json!(value);
                self.qm.st.brightness = Some(value);
                crate::actions::set_brightness(&self.ds, value);
            }
            TEXT_SIZE => {
                let Some((_, min, max)) = scale(&self.se.snapshot) else { return };
                let factor = min + f64::from(value.clamp(0., 1.)) * (max - min);
                self.se.snapshot["s"]["flCurrentDisplayScaleFactor"] = json!(factor);
                self.act(crate::actions::Act::UiScaleFactor(factor as f32));
            }
            _ => return self.audio_set_volume(tok, value),
        }
        self.push_settings();
    }

    /// Left/Right on a focused slider. Returns true when the key was consumed.
    pub(super) fn card_slider_step(&mut self, a: Action) -> bool {
        let Some(r) = self.se.cf.and_then(|i| self.se.rows.get(i)).filter(|r| r.k == 27).cloned() else { return false };
        if !matches!(a, Action::Left | Action::Right) { return false; }
        let Some(cur) = level(&r.tok, &self.se.snapshot) else {
            self.toast(&i18n::tr("power.toast.unavailable"));
            return true;
        };
        let now = std::time::Instant::now();
        let start = HOLD.get().filter(|(_, last)| now.duration_since(*last).as_millis() < 200).map_or(now, |(start, _)| start);
        HOLD.set(Some((start, now)));
        let step = if r.tok == TEXT_SIZE { 0.05 } else { crate::level::hold_step(now.duration_since(start).as_millis() as f32) };
        let next = (cur + if a == Action::Right { step } else { -step }).clamp(0., 1.);
        if (next - cur).abs() < 1e-4 {
            crate::sound::play(crate::sound::Snd::FailedNav);
        } else {
            crate::sound::play(if next > cur { crate::sound::Snd::SliderUp } else { crate::sound::Snd::SliderDown });
            self.card_slider_set(&r.tok, next);
        }
        true
    }

    /// Writes one of the values Steam keeps outside the client settings and shows what it reads back.
    fn card_write(&mut self, page: &'static str, key: &str, value: Value) {
        use steam_bridge::settings_cards as js;
        crate::setters::write_then_read("settings-card", js::set(page, key, value), js::read(page), move |a, now| {
            if a.se.page_id() != page || !a.se.snapshot.is_object() { return; }
            a.se.snapshot["k"] = now;
            if a.se.recording_menu.is_none() { a.push_settings(); }
        });
    }

    fn card_setting(&mut self, key: &str, value: Value) {
        crate::setters::client_setting(key, &value);
        if key == REDUCE_MOTION { self.set_reduce_motion(value == true); }
        if self.se.snapshot["c"].is_object() { self.se.snapshot["c"][key] = value; }
        self.push_settings();
    }

    pub(super) fn cards_activate(&mut self, r: &PRow) {
        let page = match self.se.page_id().as_str() {
            audio_page::PAGE => return self.audio_activate(r),
            DISPLAY => DISPLAY,
            KEYBOARD => KEYBOARD,
            COMPATIBILITY => COMPATIBILITY,
            REMOTE_PLAY => REMOTE_PLAY,
            ACCESSIBILITY => ACCESSIBILITY,
            LIBRARY => LIBRARY,
            STORE => STORE,
            _ => return,
        };
        if let Some(index) = r.tok.strip_prefix("recording-option:").and_then(|s| s.parse::<usize>().ok()) {
            let Some((token, values)) = self.se.recording_menu.clone() else { return };
            self.close_recording_menu();
            let Some((_, value)) = values.get(index).cloned() else { return };
            if choices(&token, &self.se.snapshot).is_some_and(|(list, i)| list[i].1 == value) { return; }
            match token.strip_prefix("power-dd:") {
                Some("filter") => self.card_setting(COLOR_FILTER, value),
                Some(key) => self.card_write(page, key, value),
                None => {}
            }
            return;
        }
        if !r.f { return; }
        match r.tok.as_str() {
            OPEN_STEAM => return self.act(crate::actions::Act::Open(steam_control::SteamPage::Settings)),
            OPEN_STORE => return self.act(crate::actions::Act::Open(steam_control::SteamPage::Store)),
            tok if tok.starts_with("cards:web:") => {
                let page = STORE_PAGES.into_iter().chain([REGISTER_KEY]).find(|p| tok.strip_prefix("cards:web:") == Some(p.0));
                if let Some((_, path)) = page { self.act(crate::actions::Act::StorePage(path)); }
                return;
            }
            KEYBOARD_PREVIEW => return self.keyboard_preview(),
            _ => {}
        }
        let on = state(page, r, &self.se.snapshot);
        if on < 0 { return self.toast(&i18n::tr("power.toast.unavailable")); }
        if let Some((list, current)) = choices(&r.tok, &self.se.snapshot) { return self.open_card_menu(r, list, current); }
        let Some(key) = r.tok.strip_prefix("power-tg:") else { return };
        crate::sound::play(if on == 0 { crate::sound::Snd::ToggleOn } else { crate::sound::Snd::ToggleOff });
        match key {
            "enabled" | "mono" | "trigger" => self.card_write(page, key, json!(on == 0)),
            _ if key.starts_with("layout-") => {
                let id = json!(key.trim_start_matches("layout-").parse::<i64>().unwrap_or(0));
                // Layouts only Steam's keyboard has stay chosen.
                let mut list = self.se.snapshot["k"]["layouts"].as_array().cloned().unwrap_or_default();
                if on == 0 { list.push(id); } else { list.retain(|v| *v != id); }
                self.card_write(page, "layouts", Value::Array(list));
            }
            "auto-scale" => {
                self.se.snapshot["s"]["bDisplayIsUsingAutoScale"] = json!(on == 0);
                self.act(crate::actions::Act::UiAutoScale(on == 0));
                self.push_settings();
            }
            _ => self.card_setting(key, json!(on == 0)),
        }
    }
}

#[cfg(test)]
#[path = "cards_page_tests.rs"]
mod tests;
