//! The e-mail column of Settings -> Notifications. Expressions only; the app runs them through its setters.
use serde_json::{json, Value};

const SCRIPT: &str = include_str!("../js/mail_settings.js");

/// Evaluates to `{all, fixed: true, "<ENotificationEmail>": bool | null}`; `fixed` stands for mail Steam always sends.
pub fn read() -> String { SCRIPT.replace("__COMMAND__", &Value::Null.to_string()) }
/// `key`: `all` (no marketing mail) or a subscription as in `read`.
pub fn set(key: &str, on: bool) -> String { SCRIPT.replace("__COMMAND__", &json!({"key": key, "on": on}).to_string()) }
