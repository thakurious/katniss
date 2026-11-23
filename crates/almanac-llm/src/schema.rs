//! A small JSON Schema checker (PLAN §1.7: "validate the structured output against the schema again
//! in Rust"). It covers the subset Almanac's own schemas use: `type`, `enum`, `properties`,
//! `required`, `additionalProperties: false`, `items`, `maxItems`, `maxLength`, `minimum`, `maximum`.
//! Anything else in a schema is ignored, so a schema may carry extra keywords for the model.

use serde_json::Value;

/// `Ok` when `value` satisfies `schema`; otherwise the first violation with its JSON path.
pub fn validate(schema: &Value, value: &Value) -> Result<(), String> {
    check(schema, value, "$")
}

fn type_ok(t: &str, v: &Value) -> bool {
    match t {
        "string" => v.is_string(),
        "number" => v.is_number(),
        "integer" => v.is_i64() || v.is_u64() || v.as_f64().is_some_and(|f| f.fract() == 0.0),
        "boolean" => v.is_boolean(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        "null" => v.is_null(),
        _ => true,
    }
}

fn check(schema: &Value, v: &Value, path: &str) -> Result<(), String> {
    let Some(s) = schema.as_object() else {
        return Ok(());
    };
    if let Some(t) = s.get("type") {
        let ok = match t {
            Value::String(t) => type_ok(t, v),
            Value::Array(ts) => ts.iter().filter_map(Value::as_str).any(|t| type_ok(t, v)),
            _ => true,
        };
        if !ok {
            return Err(format!("{path}: expected {t}, got {}", kind(v)));
        }
    }
    if let Some(Value::Array(options)) = s.get("enum") {
        if !options.contains(v) {
            return Err(format!(
                "{path}: {v} is not one of {}",
                Value::Array(options.clone())
            ));
        }
    }
    if let (Some(n), Some(max)) = (v.as_str(), s.get("maxLength").and_then(Value::as_u64)) {
        if n.chars().count() as u64 > max {
            return Err(format!("{path}: longer than {max} characters"));
        }
    }
    if let Some(f) = v.as_f64() {
        if s.get("minimum")
            .and_then(Value::as_f64)
            .is_some_and(|m| f < m)
        {
            return Err(format!("{path}: {f} is below the minimum"));
        }
        if s.get("maximum")
            .and_then(Value::as_f64)
            .is_some_and(|m| f > m)
        {
            return Err(format!("{path}: {f} is above the maximum"));
        }
    }
    if let Some(items) = v.as_array() {
        if let Some(max) = s.get("maxItems").and_then(Value::as_u64) {
            if items.len() as u64 > max {
                return Err(format!("{path}: more than {max} items"));
            }
        }
        if let Some(item_schema) = s.get("items") {
            for (i, item) in items.iter().enumerate() {
                check(item_schema, item, &format!("{path}[{i}]"))?;
            }
        }
    }
    if let Some(obj) = v.as_object() {
        if let Some(Value::Array(required)) = s.get("required") {
            for k in required.iter().filter_map(Value::as_str) {
                if !obj.contains_key(k) {
                    return Err(format!("{path}: missing \"{k}\""));
                }
            }
        }
        let props = s.get("properties").and_then(Value::as_object);
        for (k, val) in obj {
            match props.and_then(|p| p.get(k)) {
                Some(sub) => check(sub, val, &format!("{path}.{k}"))?,
                None if s.get("additionalProperties") == Some(&Value::Bool(false)) => {
                    return Err(format!("{path}: unexpected \"{k}\""));
                }
                None => {}
            }
        }
    }
    Ok(())
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({"type":"object","additionalProperties":false,"required":["title","outcome"],
          "properties":{"title":{"type":"string","maxLength":5},
            "outcome":{"enum":["done","partial"]},
            "files":{"type":"array","maxItems":2,"items":{"type":"string"}},
            "hint":{"type":["string","null"]},
            "conf":{"type":"number","minimum":0,"maximum":1}}})
    }

    #[test]
    fn a_valid_value_passes() {
        let v = json!({"title":"ok","outcome":"done","files":["a"],"hint":null,"conf":0.5});
        assert_eq!(validate(&schema(), &v), Ok(()));
    }

    #[test]
    fn each_violation_names_its_path() {
        let s = schema();
        let cases = [
            (json!({"outcome":"done"}), "missing \"title\""),
            (
                json!({"title":"toolong","outcome":"done"}),
                "$.title: longer than 5",
            ),
            (json!({"title":"a","outcome":"gone"}), "$.outcome"),
            (
                json!({"title":"a","outcome":"done","files":["a",2]}),
                "$.files[1]",
            ),
            (
                json!({"title":"a","outcome":"done","files":["a","b","c"]}),
                "more than 2",
            ),
            (
                json!({"title":"a","outcome":"done","extra":1}),
                "unexpected \"extra\"",
            ),
            (
                json!({"title":"a","outcome":"done","conf":2}),
                "above the maximum",
            ),
            (
                json!({"title":1,"outcome":"done"}),
                "expected \"string\", got number",
            ),
            (json!([]), "expected \"object\""),
        ];
        for (value, expect) in cases {
            let e = validate(&s, &value).expect_err(&value.to_string());
            assert!(e.contains(expect), "{e} should contain {expect}");
        }
    }

    #[test]
    fn integers_accept_whole_floats_only() {
        let s = json!({"type":"integer"});
        assert!(validate(&s, &json!(3)).is_ok());
        assert!(validate(&s, &json!(3.0)).is_ok());
        assert!(validate(&s, &json!(3.5)).is_err());
    }
}
