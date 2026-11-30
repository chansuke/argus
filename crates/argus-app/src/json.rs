//! serde_json <-> argus_json at the edge; nothing past these functions sees serde.

use argus_json::{Json, Number};
use serde_json::Value;

pub fn from_serde(v: &Value) -> Json {
    match v {
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Number(n) => Json::Num(
            n.as_i64()
                .map(Number::from_i64)
                .or_else(|| n.as_u64().map(Number::from_u64))
                .or_else(|| n.as_f64().and_then(Number::from_f64))
                .expect("a serde_json number is an i64, a u64, or a finite f64"),
        ),
        Value::String(s) => Json::Str(s.clone()),
        Value::Array(items) => Json::Arr(items.iter().map(from_serde).collect()),
        Value::Object(fields) => Json::Obj(
            fields
                .iter()
                .map(|(k, v)| (k.clone(), from_serde(v)))
                .collect(),
        ),
    }
}

/// A number JavaScript cannot hold becomes `null`: only `reading` in the raw log, which
/// is another tool's JSON, can have one, and the stored text beside it is exact.
pub fn to_serde(v: &Json) -> Value {
    match v {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Num(n) => n
            .as_i64()
            .map(Value::from)
            .or_else(|| n.as_u64().map(Value::from))
            .or_else(|| n.as_f64().map(Value::from))
            .unwrap_or(Value::Null),
        Json::Str(s) => Value::String(s.clone()),
        Json::Arr(items) => Value::Array(items.iter().map(to_serde).collect()),
        Json::Obj(fields) => Value::Object(
            fields
                .iter()
                .map(|(k, v)| (k.clone(), to_serde(v)))
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_cross_the_edge_unchanged() {
        let text =
            r#"{"a":[null,true,"é\n",-9223372036854775808,18446744073709551615,1.5],"b":{}}"#;
        let value: Value = serde_json::from_str(text).unwrap();
        assert_eq!(to_serde(&from_serde(&value)), value);
    }

    #[test]
    fn a_number_out_of_range_does_not_stop_the_page() {
        let v = argus_json::parse(b"[1e999,2]").unwrap();
        assert_eq!(to_serde(&v), serde_json::json!([null, 2]));
    }
}
