//! What an app gets back for each field of a form it opened (a "modal").

use serde_json::{Value, json};

/// A text field: `labelled` in the newer forms, else in an action row.
pub fn text(custom_id: &str, value: &str, labelled: bool) -> Value {
    let input = json!({"type": 4, "custom_id": custom_id, "value": value});
    if labelled {
        json!({"type": 18, "component": input})
    } else {
        json!({"type": 1, "components": [input]})
    }
}

/// A menu of component type `kind`.
pub fn choice(kind: u64, custom_id: &str, values: &[String]) -> Value {
    json!({"type": 18, "component": {"type": kind, "custom_id": custom_id, "values": values}})
}

/// Files, by their places among the form's uploads.
pub fn files(custom_id: &str, ids: &[String]) -> Value {
    json!({"type": 18, "component": {"type": 19, "custom_id": custom_id, "values": ids}})
}
