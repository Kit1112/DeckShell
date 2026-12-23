//! Settings -> Audio. Expressions only (`js/audio_devices.js`); the app runs them through its setters. All of them
//! evaluate to `{"0": input, "1": output}` with `{devices: [{id, name}], active, override}`, or null.
use serde_json::{json, Value};

const SCRIPT: &str = include_str!("../js/audio_devices.js");
fn expression(command: Value) -> String { SCRIPT.replace("__COMMAND__", &command.to_string()) }

/// Override id of the automatic choice.
pub const AUTOMATIC: i64 = -1;

pub fn read() -> String { expression(Value::Null) }
pub fn set_device(direction: u8, id: i64) -> String { expression(json!({"dir": direction, "id": id})) }
