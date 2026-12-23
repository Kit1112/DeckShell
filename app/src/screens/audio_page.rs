//! Settings → «Звук»: Steam's output and microphone sections (sp.js: the audio page, its device drop-down and volume slider)
//! drawn with the cards of the power page. The device list and the choice come from Steam (`steam_bridge::audio`); the levels
//! are those of the default sink and source, written through the same queues as the quick access menu.
use super::power_page::Layout;
use super::*;
use serde_json::json;

pub(super) const PAGE: &str = "audio";
const OUTPUT: u8 = 1;
const INPUT: u8 = 0;

/// Names Steam replaces with its own words (sp.js `Ue` / `Re`).
const ONBOARD: [&str; 3] = ["Raven/Raven2/FireFlight/Renoir Audio Processor", "ACP/ACP3X/ACP6x Audio Coprocessor", "Audio Coprocessor"];
const EXTERNAL: [&str; 3] = ["Rembrandt Radeon High Definition Audio Controller", "Radeon High Definition Audio Controller", "HD-Audio Generic"];

fn device_name(name: &str, direction: u8) -> String {
    if ONBOARD.contains(&name) {
        if direction == OUTPUT { t_or("#Audio_DeviceSpeakers", i18n::tr_ref("settings.audio.speakers")) }
        else { t_or("#Audio_DeviceMicrophone", i18n::tr_ref("settings.audio.microphone")) }
    } else if direction == OUTPUT && EXTERNAL.contains(&name) {
        t_or("#Audio_DeviceExternal", i18n::tr_ref("settings.audio.external"))
    } else { name.to_owned() }
}

fn automatic(active: Option<&str>) -> String {
    match active {
        Some(name) if steam_assets::has_loc("#Audio_DeviceDefaultWithDevice") => crate::assets::tf("#Audio_DeviceDefaultWithDevice", &[name]),
        Some(name) => i18n::tr_args("settings.audio.automatic_device", &[("device", name)]),
        None => t_or("#Audio_DeviceDefault", i18n::tr_ref("settings.audio.automatic")),
    }
}

/// Choices of a direction (the automatic one first, then by name, as in Steam) and the index of the current one.
/// `None` until Steam has answered.
fn choices(s: &Value, direction: u8) -> Option<(Vec<(String, Value)>, usize)> {
    let d = &s["a"][direction.to_string()];
    let mut devices: Vec<(String, i64)> = d["devices"].as_array()?.iter()
        .filter_map(|x| Some((device_name(x["name"].as_str()?, direction), x["id"].as_i64()?))).collect();
    devices.sort_by_cached_key(|x| x.0.to_lowercase());
    let chosen = d["override"].as_i64().unwrap_or(steam_bridge::audio::AUTOMATIC);
    let auto = chosen == steam_bridge::audio::AUTOMATIC;
    let active = devices.iter().find(|x| Some(x.1) == d["active"].as_i64()).map(|x| x.0.as_str());
    let mut list = vec![(automatic(active.filter(|_| auto)), json!(steam_bridge::audio::AUTOMATIC))];
    let current = if auto { 0 } else { devices.iter().position(|x| Some(x.1) == d["active"].as_i64()).map_or(0, |i| i + 1) };
    list.extend(devices.into_iter().map(|(name, id)| (name, json!(id))));
    Some((list, current))
}

fn volume_key(tok: &str) -> Option<&'static str> {
    match tok { "audio-volume:1" => Some("out_volume"), "audio-volume:0" => Some("in_volume"), _ => None }
}
fn direction(tok: &str) -> Option<u8> {
    match tok { "power-dd:audio-1" => Some(OUTPUT), "power-dd:audio-0" => Some(INPUT), _ => None }
}

pub(super) fn rows_for(s: &Value) -> Vec<PRow> {
    let mut l = Layout::new();
    for (dir, title, volume, device, none) in [
        (OUTPUT, t_or("#Audio_Header_Output", i18n::tr_ref("settings.audio.output")), "settings.capture.audio.2.label", "settings.capture.audio.3.label",
            t_or("#Audio_No_Output_Devices_Detected", i18n::tr_ref("settings.audio.no_output"))),
        (INPUT, t_or("#Audio_Header_Voice", i18n::tr_ref("settings.audio.voice")), "settings.capture.audio.6.label", "settings.capture.audio.7.label",
            t_or("#Audio_No_Input_Devices_Detected", i18n::tr_ref("settings.audio.no_input"))),
    ] {
        l.header(title);
        let list = choices(s, dir);
        if list.as_ref().is_some_and(|(v, _)| v.len() == 1) {
            l.note(none);
        } else {
            let tok = format!("audio-volume:{dir}");
            l.slider(&tok, i18n::tr(volume), level(&tok, s).map_or_else(|| "—".into(), |v| format!("{:.0}%", v * 100.)));
            l.dropdown(&format!("audio-{dir}"), i18n::tr(device), list.map_or_else(|| "—".into(), |(v, i)| v[i].0.clone()));
        }
        l.gap();
    }
    l.toggle("ui-sounds", i18n::tr("settings.capture.audio.9.label"), String::new());
    l.rows
}

pub(super) fn state(r: &PRow, s: &Value) -> i32 {
    if let Some(d) = direction(&r.tok) { return if choices(s, d).is_some() { 0 } else { -1 }; }
    if r.tok == "power-tg:ui-sounds" {
        // Steam leaves a setting out while it holds its default (on)
        return if !s["c"].is_object() { -1 } else { i32::from(s["c"]["enable_ui_sounds"].as_bool().unwrap_or(true)) };
    }
    0
}
pub(super) fn level(tok: &str, s: &Value) -> Option<f32> { volume_key(tok).and_then(|k| s["a"][k].as_f64()).map(|v| v as f32) }

/// `a` of the page snapshot. Off the UI thread: it asks Steam and the sound server.
pub(super) fn fetch(ds: &crate::data::DataSource) -> Value {
    let steam = crate::actions::bridge().and_then(|b| b.eval_json(&steam_bridge::audio::read()).ok()).unwrap_or(Value::Null);
    let mut a = if steam.is_object() { steam } else { json!({}) };
    a["out_volume"] = json!(ds.volume().map(|(v, _)| v.min(1.0)));
    a["in_volume"] = json!(deck_system::mic_volume().map(crate::screens::qam::mic_to_slider));
    a
}

impl App {
    fn audio_reload(&mut self) {
        let (ds, generation) = (self.ds.clone(), self.se.storage_generation);
        std::thread::spawn(move || {
            let read = fetch(&ds);
            crate::screens::defer(move |a| {
                if a.se.page_id() != PAGE || a.se.storage_generation != generation { return; }
                if !a.se.snapshot.is_object() { a.se.snapshot = json!({}); }
                a.se.snapshot["a"] = read;
                if a.se.recording_menu.is_none() { a.push_settings(); }
            });
        });
    }

    pub(super) fn audio_set_volume(&mut self, tok: &str, value: f32) {
        let Some(key) = volume_key(tok) else { return };
        if !self.se.snapshot["a"][key].is_number() { return; }
        let value = value.clamp(0., 1.);
        self.se.snapshot["a"][key] = json!(value);
        if key == "out_volume" {
            if let Some((_, muted)) = self.qm.st.volume { self.qm.st.volume = Some((value, muted)); }
            crate::level::note_own_volume(value);
            crate::actions::set_volume(&self.ds, value);
        } else {
            crate::actions::set_mic_volume(crate::screens::qam::slider_to_mic(value));
        }
        self.push_settings();
    }

    pub(super) fn audio_activate(&mut self, r: &PRow) {
        if let Some(index) = r.tok.strip_prefix("recording-option:").and_then(|s| s.parse::<usize>().ok()) {
            let Some((token, values)) = self.se.recording_menu.clone() else { return };
            self.close_recording_menu();
            let (Some(d), Some(id)) = (direction(&token), values.get(index).and_then(|v| v.1.as_i64())) else { return };
            if choices(&self.se.snapshot, d).is_some_and(|(list, i)| list[i].1.as_i64() != Some(id)) {
                crate::setters::write_then_read("audio-device", steam_bridge::audio::set_device(d, id), steam_bridge::audio::read(), |a, _| a.audio_reload());
            }
            return;
        }
        if !r.f { return; }
        let on = state(r, &self.se.snapshot);
        if on < 0 {
            self.toast(&i18n::tr("power.toast.unavailable"));
        } else if let Some((list, current)) = direction(&r.tok).and_then(|d| choices(&self.se.snapshot, d)) {
            self.open_card_menu(r, list, current);
        } else if r.tok == "power-tg:ui-sounds" {
            let v = Value::Bool(on == 0);
            crate::setters::client_setting("enable_ui_sounds", &v);
            crate::sound::play(if on == 0 { crate::sound::Snd::ToggleOn } else { crate::sound::Snd::ToggleOff });
            crate::sound::set_ui_sounds(on == 0);
            self.se.snapshot["c"]["enable_ui_sounds"] = v;
            self.push_settings();
        }
        // A on a slider does nothing: Left/Right change the value
    }
}

#[cfg(test)]
#[path = "audio_page_tests.rs"]
mod tests;
