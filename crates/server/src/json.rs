use serde::Serialize;
use serde_json::Value;

/// Recursively convert MongoDB extended JSON (`{"$oid": "..."}`) into plain
/// hex strings so the browser gets nice `_id` values it can put into URLs.
pub fn normalize(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            if map.len() == 1 {
                if let Some(Value::String(hex)) = map.get("$oid") {
                    return Value::String(hex.clone());
                }
            }
            Value::Object(map.into_iter().map(|(k, v)| (k, normalize(v))).collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(normalize).collect()),
        other => other,
    }
}

pub fn to_json<T: Serialize>(value: &T) -> Value {
    normalize(serde_json::to_value(value).unwrap_or(Value::Null))
}
