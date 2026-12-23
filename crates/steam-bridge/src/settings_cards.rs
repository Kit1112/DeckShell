//! Settings → Compatibility, Remote Play, Accessibility and Keyboard. Expressions only (`js/settings_cards.js`, which names the fields).
use serde_json::{json, Value};

const SCRIPT: &str = include_str!("../js/settings_cards.js");
fn expression(page: &str, command: Value) -> String {
    SCRIPT.replace("__PAGE__", &json!(page).to_string()).replace("__COMMAND__", &command.to_string())
}

pub fn read(page: &str) -> String { expression(page, Value::Null) }
/// `key`: one of the script's commands. Evaluates to the page's facts after the change.
pub fn set(page: &str, key: &str, value: Value) -> String { expression(page, json!({"key": key, "value": value})) }
