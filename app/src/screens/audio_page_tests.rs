use super::*;
use crate::screens::osk::field_tests::app;

fn live() -> Value {
    json!({"c": {}, "a": {"out_volume": 0.5, "in_volume": null,
        "1": {"devices": [{"id": 9, "name": "Zed headset"}, {"id": 5, "name": ONBOARD[1]}, {"id": 7, "name": EXTERNAL[2]}], "active": 5, "override": -1},
        "0": {"devices": [], "active": -1, "override": -1}}})
}

fn open(snapshot: Value) -> (AppWindow, App) {
    let (ui, mut a) = app();
    a.se.pages = vec![Page { id: PAGE.into(), label: "Audio".into() }];
    a.router.replace(Route::Settings(PAGE.into()));
    a.se.zone = 1;
    a.se.snapshot = snapshot;
    a.se.rows = rows_for(&a.se.snapshot);
    a.se.cf = a.se.rows.iter().position(|r| r.f);
    a.push_settings();
    (ui, a)
}

#[test]
fn the_list_starts_with_steams_choice_and_marks_the_device_in_use() {
    let mut s = live();
    let (list, current) = choices(&s, OUTPUT).unwrap();
    assert_eq!((list.len(), current, list[0].1.as_i64()), (4, 0, Some(-1)));
    assert!(list[0].0.contains(&device_name(ONBOARD[1], OUTPUT)), "{}", list[0].0);
    assert!(list.iter().all(|(name, _)| !name.contains("Audio Coprocessor") && !name.contains("HD-Audio")), "Steam's own names");
    s["a"]["1"]["override"] = json!(9);
    s["a"]["1"]["active"] = json!(9);
    let (list, current) = choices(&s, OUTPUT).unwrap();
    assert_eq!(list[current].1, json!(9));
    assert!(!list[0].0.contains("Zed"), "the automatic choice names a device only while it is in use");
    assert!(choices(&Value::Null, OUTPUT).is_none());
}

#[test]
fn unknown_values_are_dashes_and_cannot_be_changed() {
    let rows = rows_for(&Value::Null);
    assert_eq!(rows.iter().filter(|r| r.f).count(), 5);
    for r in rows.iter().filter(|r| r.f) {
        assert_eq!(super::super::cards_page::state(PAGE, r, &Value::Null), -1, "{}", r.tok);
        assert!(r.k == 29 || r.desc == "—", "{}", r.desc);
    }
    // no microphone: a line of text in place of its cards
    let rows = rows_for(&live());
    assert!(!rows.iter().any(|r| r.tok.ends_with(":0") || r.tok.ends_with("-0")));
    assert_eq!(rows.iter().filter(|r| r.k == 1).count(), 1);
    assert_eq!(state(rows.last().unwrap(), &live()), 1, "Steam omits the default");
}

#[test]
fn keys_and_track_move_the_level_and_the_menu_closes_without_a_change() {
    let (_ui, mut a) = open(live());
    assert_eq!(a.se.rows[a.se.cf.unwrap()].tok, "audio-volume:1");
    a.handle_settings(Action::Right);
    assert!((a.se.snapshot["a"]["out_volume"].as_f64().unwrap() - 0.51).abs() < 1e-3);
    a.audio_set_volume("audio-volume:1", 2.0);
    assert_eq!(a.se.snapshot["a"]["out_volume"], json!(1.0));
    a.audio_set_volume("audio-volume:0", 0.4);
    assert!(a.se.snapshot["a"]["in_volume"].is_null(), "an unknown level is not written");
    a.card_level_changed(true, 0.3);
    assert_eq!(a.se.rows.iter().find(|r| r.tok == "audio-volume:1").unwrap().desc, "30%");

    a.handle_settings(Action::Down);
    assert_eq!(a.se.rows[a.se.cf.unwrap()].tok, "power-dd:audio-1");
    a.handle_settings(Action::A);
    assert_eq!(a.se.rows.iter().filter(|r| r.k == 26).count(), 5, "four choices and Cancel");
    a.handle_settings(Action::A);
    assert!(a.se.recording_menu.is_none());
    assert_eq!(a.se.rows[a.se.cf.unwrap()].tok, "power-dd:audio-1");
}
