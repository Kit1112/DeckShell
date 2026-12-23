//! The drop-downs of the captured System, Downloads and Notifications pages DeckShell can fill itself: language, system update
//! channel, download region and when pop-up notifications are shown. Values of the first three come from Steam (`steam_bridge::settings_cards`, page `selectors`). Until it has answered, or
//! where Steam offers no choice, the button stays "Open in Steam".
use super::{PRow, Value};
use serde_json::json;
use steam_assets::i18n;

/// Steam's language ids with the languages' own names.
static LANGUAGES: std::sync::LazyLock<std::collections::HashMap<String, String>> =
    std::sync::LazyLock::new(|| serde_json::from_str(include_str!("../steam_languages.json")).expect("built-in list of languages"));

const LIMIT: &str = "limit";
const TOASTS: &str = "toasts";
const TOAST_FIELDS: [&str; 2] = ["disable_all_toasts", "disable_toasts_in_game"];
/// (Steam's name, value of each of `TOAST_FIELDS`), sp.js:553231.
const TOAST_MODES: [(&str, bool, bool); 3] = [("Always", false, false), ("WhenNotInGame", false, true), ("Never", true, true)];

fn name(key: &str, value: &Value, given: Option<&str>) -> String {
    match (key, value.as_str()) {
        ("language", Some(id)) => LANGUAGES.get(id).map_or(id, String::as_str).to_owned(),
        ("channel", Some("stable")) => crate::assets::t_or("#Settings_UpdateChannel_Stable", i18n::tr_ref("settings.channel.stable")),
        ("channel", Some("beta")) => crate::assets::t_or("#Settings_UpdateChannel_Beta", i18n::tr_ref("settings.channel.beta")),
        ("channel", Some("preview")) => crate::assets::t_or("#Settings_UpdateChannel_Preview", i18n::tr_ref("settings.channel.preview")),
        _ => given.map_or_else(|| value.to_string(), str::to_owned),
    }
}

/// Which selector button `i` is: the label right above it says so.
pub(super) fn key(rows: &[PRow], i: usize) -> Option<&'static str> {
    let label = rows[..i.min(rows.len())].iter().rev().find(|r| r.k == 1)?.key.trim_start_matches('#');
    if rows.get(i)?.tok == "#FriendSettings_Flash_Always" && label == "NotificationsSettings_ShowNotifications" { return Some(TOASTS); }
    if rows[i].k == 2 && label == "DownloadSettings_BandwidthLimit" { return Some(LIMIT); }
    if rows[i].tok != "#DeckShell_OpenInSteam" { return None; }
    match label {
        "Settings_Language_Select" => Some("language"),
        "Settings_UpdateChannelSelection" => Some("channel"),
        "DownloadSettings_SelectRegion" => Some("region"),
        _ => None,
    }
}

/// Choices and the index of the current one. `None` = leave the button to Steam. A current value outside the list (a custom
/// update channel) is shown as such and is never one of the choices to press.
pub(super) fn choices(key: &str, s: &Value) -> Option<(Vec<(String, Value)>, Option<usize>)> {
    if key == TOASTS {
        // Steam leaves a setting out while it holds its default (off)
        let c = s["c"].as_object()?;
        let flag = |k: &str| c.get(k).and_then(Value::as_bool).unwrap_or(false);
        let list = TOAST_MODES.iter().map(|(name, all, _)| {
            let own = match (*all, *name) { (true, _) => "settings.toasts.never", (_, "Always") => "settings.toasts.always", _ => "settings.toasts.not_in_game" };
            (crate::assets::t_or(&format!("#NotificationsSettings_Show{name}"), i18n::tr_ref(own)), json!(name))
        }).collect();
        let (all, game) = (flag(TOAST_FIELDS[0]), flag(TOAST_FIELDS[1]));
        return Some((list, if all { Some(2) } else { Some(usize::from(game)) }));
    }
    if key == LIMIT {
        use super::super::downloads_menu::{choices, Setting};
        let settings = steam_bridge::DownloadSettings { throttle_rate: Some(s["c"]["download_throttle_rate"].as_i64()?), rate_bits: s["c"]["download_rate_bits_per_s"].as_bool(), ..Default::default() };
        let list = choices(Setting::Limit, &settings);
        let now = list.iter().position(|v| Some(v.0) == settings.throttle_rate);
        return Some((list.into_iter().map(|(v, name)| (name, json!(v))).collect(), now));
    }
    let x = &s["selectors"][key];
    let list: Vec<(String, Value)> = x["list"].as_array()?.iter().map(|v| (name(key, &v["id"], v["name"].as_str()), v["id"].clone())).collect();
    if list.is_empty() { return None; }
    let now = list.iter().position(|v| v.1 == x["now"]);
    Some((list, now))
}

pub(super) fn shown(rows: &[PRow], i: usize, s: &Value) -> Option<String> {
    if rows.get(i)?.k != 4 { return None; }
    let (list, now) = choices(key(rows, i)?, s)?;
    Some(now.map_or_else(|| i18n::tr("settings.channel.other"), |n| list[n].0.clone()))
}

/// `selectors` of the page snapshot. Off the UI thread.
pub(super) fn fetch() -> Value {
    crate::actions::bridge().and_then(|b| b.eval_json(&steam_bridge::settings_cards::read("selectors"))
        .map_err(|e| eprintln!("[deckshell] settings selectors: {e}")).ok()).unwrap_or(Value::Null)
}

impl crate::app::App {
    pub(super) fn selector_open(&mut self, i: usize) -> bool {
        let Some((list, now)) = key(&self.se.rows, i).and_then(|k| choices(k, &self.se.snapshot)) else { return false };
        let row = self.se.rows[i].clone();
        self.se.selector = Some(i);
        self.open_card_menu(&row, list, now.unwrap_or(0));
        true
    }

    /// A press on an option of an open selector.
    pub(super) fn selector_chosen(&mut self, option: usize) {
        let (Some((_, values)), Some(i)) = (self.se.recording_menu.clone(), self.se.selector) else { return };
        self.close_recording_menu();
        let (Some(key), Some((_, value))) = (key(&self.se.rows, i), values.get(option).cloned()) else { return };
        if key == TOASTS {
            let Some((_, all, game)) = TOAST_MODES.iter().find(|m| value == m.0) else { return };
            for (field, on) in TOAST_FIELDS.into_iter().zip([*all, *game]) {
                crate::setters::client_setting(field, &json!(on));
                self.se.snapshot["c"][field] = json!(on);
            }
            return self.push_settings();
        }
        if key == LIMIT {
            crate::setters::client_setting("download_throttle_rate", &value);
            self.se.snapshot["c"]["download_throttle_rate"] = value;
            self.apply_values();
            return self.push_settings();
        }
        if self.se.snapshot["selectors"][key]["now"] == value { return; }
        use steam_bridge::settings_cards as js;
        let page = self.se.page_id();
        crate::setters::write_then_read("settings-selector", js::set("selectors", key, value.clone()), js::read("selectors"), move |a, now| {
            let changed = now[key]["now"] == value;
            a.toast(i18n::tr_ref(match (changed, key) {
                (false, _) => "settings.selector_failed",
                (true, "channel") => "settings.channel.changed",
                (true, _) => "settings.selector_restart",
            }));
            if a.se.page_id() != page || !a.se.snapshot.is_object() { return; }
            a.se.snapshot["selectors"] = now;
            if a.se.recording_menu.is_none() { a.push_settings(); }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_captured_buttons_are_the_three_selectors() {
        let pages: Value = serde_json::from_str(super::super::PAGES_JSON).unwrap();
        let of = |page: &str, i: usize| key(&super::super::parse_captured_rows(&pages[page]), i);
        assert_eq!([of("system", 2), of("system", 6), of("downloads", 2), of("system", 4)], [Some("language"), Some("channel"), Some("region"), None]);
    }

    #[test]
    fn the_download_limit_is_chosen_from_a_list() {
        let pages: Value = serde_json::from_str(super::super::PAGES_JSON).unwrap();
        let rows = super::super::parse_captured_rows(&pages["downloads"]);
        assert_eq!((key(&rows, 4), key(&rows, 6)), (Some(LIMIT), None));
        let (list, now) = choices(LIMIT, &json!({"c": {"download_throttle_rate": 7000, "download_rate_bits_per_s": true}})).unwrap();
        assert_eq!((list[0].1.clone(), list[now.unwrap()].1.clone()), (json!(0), json!(7000)), "the current limit is always listed");
        assert!(choices(LIMIT, &json!({"c": {}})).is_none() && shown(&rows, 4, &json!({"c": {"download_throttle_rate": 0}})).is_none());
    }

    #[test]
    fn pop_up_notifications_have_three_modes() {
        let pages: Value = serde_json::from_str(super::super::PAGES_JSON).unwrap();
        let rows = super::super::parse_captured_rows(&pages["notifications"]);
        assert_eq!((key(&rows, 2), key(&rows, 30)), (Some(TOASTS), None));
        let now = |c: Value| choices(TOASTS, &json!({"c": c})).unwrap().1;
        assert_eq!([now(json!({})), now(json!({"disable_toasts_in_game": true})), now(json!({"disable_all_toasts": true}))], [Some(0), Some(1), Some(2)]);
        assert!(choices(TOASTS, &Value::Null).is_none());
        let fields: Value = serde_json::from_str(include_str!("../client_settings_fields.json")).unwrap();
        for f in TOAST_FIELDS { assert!(fields[f].is_array(), "{f}"); }
    }

    #[test]
    fn a_value_steam_does_not_list_is_not_a_choice() {
        let s = json!({"selectors": {"channel": {"now": null, "list": [{"id": "stable"}, {"id": "beta"}]}, "language": {"now": "russian", "list": [{"id": "english"}, {"id": "russian"}, {"id": "new"}]},
            "region": {"now": 5, "list": [{"id": 5, "name": "Poland - Warsaw"}]}}});
        assert_eq!(choices("channel", &s).unwrap().1, None);
        let (list, now) = choices("language", &s).unwrap();
        assert_eq!((list[now.unwrap()].0.as_str(), list[2].0.as_str()), ("Русский", "new"));
        assert_eq!(choices("region", &s).unwrap().0[0].0, "Poland - Warsaw");
        assert!(choices("channel", &Value::Null).is_none());
    }
}
