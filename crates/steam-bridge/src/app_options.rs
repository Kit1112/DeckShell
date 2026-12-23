//! Per-game switches behind Steam's service calls: "Mark as Private" and "Record this game". Expressions only; the
//! app runs them through its setters, which log instead of writing under DRYRUN.
use serde_json::{json, Value};

const SCRIPT: &str = include_str!("../js/app_options.js");
fn expression(command: Value) -> String { SCRIPT.replace("__COMMAND__", &command.to_string()) }

/// `with_dlc`: the Properties page sends the game's DLC along, the game menu does not.
pub fn set_private(app_id: u32, with_dlc: bool, on: bool) -> String {
    expression(json!({"kind":"private","id":app_id,"dlc":with_dlc,"on":on}))
}
/// Evaluates to true/false, or null when Steam did not answer.
pub fn recording(game_id: u64) -> String { expression(json!({"kind":"recording","gameid":game_id.to_string()})) }
pub fn set_recording(game_id: u64, on: bool) -> String {
    expression(json!({"kind":"set-recording","gameid":game_id.to_string(),"on":on}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_ids_stay_text_because_a_js_number_would_round_them() {
        let shortcut = 12_884_901_888_033_554_432_u64;
        for js in [recording(shortcut), set_recording(shortcut, false)] {
            assert!(js.contains(r#""gameid":"12884901888033554432""#), "{js}");
            assert!(!js.contains("__COMMAND__"));
        }
        assert!(set_private(42, true, false).contains(r#""on":false"#));
    }
}
