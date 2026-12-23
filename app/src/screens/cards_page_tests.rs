use super::*;
use crate::screens::osk::field_tests::app;

fn row<'a>(rows: &'a [PRow], tok: &str) -> &'a PRow { rows.iter().find(|r| r.tok == tok).unwrap_or_else(|| panic!("{tok}")) }

#[test]
fn every_page_has_rows_and_unknown_facts_cannot_be_changed() {
    for page in [DISPLAY, KEYBOARD, COMPATIBILITY, REMOTE_PLAY, ACCESSIBILITY, LIBRARY, STORE, audio_page::PAGE] {
        assert!(is(page));
        let rows = rows_for(page, &Value::Null);
        assert!(rows.iter().any(|r| r.f), "{page} is empty");
        for r in rows.iter().filter(|r| r.f && r.k != 4) { assert_eq!(state(page, r, &Value::Null), -1, "{page} {}", r.tok); }
    }
    assert!(!is(super::power_page::PAGE) && !is("storage"));
    // every client setting named here exists in Steam
    let fields: Value = serde_json::from_str(include_str!("../client_settings_fields.json")).unwrap();
    for key in ["compat_show_all_tools", COLOR_FILTER, "accessibility_high_contrast_mode", "accessibility_reduce_motion"] { assert!(fields[key].is_array(), "{key}"); }
}

#[test]
fn hidden_tools_are_offered_only_on_request_or_while_in_use() {
    let mut s = json!({"c": {}, "k": {"selected": "", "standard": "Proton 9", "tools": [
        {"id": "new", "name": "Proton 9"}, {"id": "old", "name": "Proton 4", "hidden": true}]}});
    let names = |s: &Value| choices("power-dd:tool", s).unwrap().0.into_iter().map(|c| c.1).collect::<Vec<_>>();
    assert_eq!(names(&s), [json!(""), json!("new")]);
    s["k"]["selected"] = json!("old");
    assert_eq!(names(&s), [json!(""), json!("new"), json!("old")]);
    assert_eq!(choices("power-dd:tool", &s).unwrap().1, 2);
    s["k"]["selected"] = json!("");
    s["c"]["compat_show_all_tools"] = json!(true);
    assert_eq!(names(&s).len(), 3);
}

#[test]
fn remote_play_follows_its_main_switch_and_the_system_policy() {
    let s = |enabled: bool, locked: bool| json!({"c": {}, "k": {"enabled": enabled, "locked": locked, "scope": 4, "devices": [{"name": "PC", "status": "Connected"}]}});
    let off = rows_for(REMOTE_PLAY, &s(false, false));
    assert_eq!(off.iter().filter(|r| r.f).count(), 1);
    let on = rows_for(REMOTE_PLAY, &s(true, false));
    assert!(on.iter().any(|r| r.k == 1 && r.lab.starts_with("PC")));
    assert_eq!(choices("power-dd:p2p", &s(true, false)).unwrap().1, 3, "Steam's value 4 is the fourth choice");
    assert_eq!(state(REMOTE_PLAY, row(&on, "power-tg:enabled"), &s(true, false)), 1);
    assert_eq!(state(REMOTE_PLAY, row(&on, "power-tg:enabled"), &s(true, true)), -1);
}

#[test]
fn a_look_is_chosen_from_the_menu_and_missing_features_have_no_row() {
    let (_ui, mut a) = app();
    a.se.pages = vec![Page { id: ACCESSIBILITY.into(), label: "Accessibility".into() }];
    a.router.replace(Route::Settings(ACCESSIBILITY.into()));
    a.se.zone = 1;
    a.se.snapshot = json!({"c": {}, "k": {"looks": ["grayscale", "own"], "mono": null}});
    a.push_settings();
    assert!(!a.se.rows.iter().any(|r| r.tok == "power-tg:mono"));
    a.se.cf = a.se.rows.iter().position(|r| r.tok == "power-dd:filter");
    a.handle_settings(Action::A);
    assert_eq!(a.se.rows.iter().filter(|r| r.k == 26).count(), 4, "default, two looks, Cancel");
    a.handle_settings(Action::Down);
    a.handle_settings(Action::A);
    assert_eq!(a.se.snapshot["c"][COLOR_FILTER], json!("grayscale"));
    assert_eq!(row(&a.se.rows, "power-dd:filter").desc, look_name("grayscale"));
    a.se.cf = a.se.rows.iter().position(|r| r.tok == "power-tg:accessibility_reduce_motion");
    a.handle_settings(Action::A);
    assert_eq!(state(ACCESSIBILITY, row(&a.se.rows, "power-tg:accessibility_reduce_motion"), &a.se.snapshot), 1);
    assert!(a.ui().global::<crate::Shell>().get_reduce_motion(), "the shell obeys it at once");
}

#[test]
fn text_size_moves_only_without_the_automatic_scale() {
    let (_ui, mut a) = app();
    a.se.pages = vec![Page { id: DISPLAY.into(), label: "Display".into() }];
    a.router.replace(Route::Settings(DISPLAY.into()));
    a.se.zone = 1;
    a.se.snapshot = json!({"c": {}, "k": {"brightness": 0.5}, "s": {"bDisplayIsUsingAutoScale": true, "flCurrentDisplayScaleFactor": 1.0, "flMinDisplayScaleFactor": 0.5, "flMaxDisplayScaleFactor": 1.5}});
    a.push_settings();
    a.card_slider_set(TEXT_SIZE, 1.0);
    assert_eq!(scale(&a.se.snapshot).unwrap().0, 1.0);
    a.se.cf = a.se.rows.iter().position(|r| r.tok == "power-tg:auto-scale");
    a.handle_settings(Action::A);
    a.card_slider_set(TEXT_SIZE, 1.0);
    assert_eq!(scale(&a.se.snapshot).unwrap().0, 1.5);
    assert_eq!(row(&a.se.rows, TEXT_SIZE).desc, "150%");
    a.card_level_changed(false, 0.8);
    assert_eq!(row(&a.se.rows, BRIGHTNESS).desc, "80%");
    a.se.cf = a.se.rows.iter().position(|r| r.tok == BRIGHTNESS);
    a.handle_settings(Action::Left);
    assert!((level(BRIGHTNESS, &a.se.snapshot).unwrap() - 0.79).abs() < 0.005);
}

#[test]
fn keyboard_values_are_steams_and_foreign_ones_stay_visible() {
    let s = json!({"c": {}, "k": {"haptic": 10, "scale": 1.5, "trigger": true, "layouts": [18, 7]}});
    let (list, i) = choices("power-dd:haptic", &s).unwrap();
    assert_eq!((list.len(), i), (5, 4));
    let (list, i) = choices("power-dd:scale", &s).unwrap();
    assert_eq!((list[i].0.as_str(), list.len()), ("1.5×", 5));
    let rows = rows_for(KEYBOARD, &s);
    assert_eq!(state(KEYBOARD, row(&rows, "power-tg:layout-0"), &s), 0);
    assert_eq!(state(KEYBOARD, row(&rows, "power-tg:layout-18"), &s), 1);
    for (id, _) in LAYOUTS { assert!(crate::screens::osk_model::layout_from_steam(id).is_some()); }
}

#[test]
fn every_store_page_has_its_own_button_and_name() {
    let rows = rows_for(STORE, &Value::Null);
    let buttons: std::collections::HashSet<&str> = rows.iter().filter(|r| r.f).map(|r| r.tok.as_str()).collect();
    assert_eq!(buttons.len(), STORE_PAGES.len());
    assert!(rows.iter().all(|r| !r.lab.is_empty() && !r.lab.starts_with("settings.")), "a name without a translation");
}
