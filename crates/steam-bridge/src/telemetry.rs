//! "Enable SteamOS crash reports" and its parts. Expressions only; the app runs them through its setters.
use serde_json::{json, Value};

const SCRIPT: &str = include_str!("../js/telemetry.js");

/// Evaluates to `{enabled, "<plugin type>": bool | null}`, or null without the service.
pub fn read() -> String { SCRIPT.replace("__COMMAND__", &Value::Null.to_string()) }
/// `key`: `enabled` or a plugin type as in `read`.
pub fn set(key: &str, on: bool) -> String { SCRIPT.replace("__COMMAND__", &json!({"key": key, "on": on}).to_string()) }

#[cfg(test)]
mod tests {
    #[test]
    fn commands_replace_the_placeholder() {
        assert!(super::read().ends_with("(null)\n"));
        assert!(super::set("3", true).contains(r#""key":"3""#) && !super::set("3", true).contains("__COMMAND__"));
    }
}
