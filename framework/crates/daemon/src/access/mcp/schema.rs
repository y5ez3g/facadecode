//! A tool call's arguments, normalized against the input schema. Collects missing arguments and
//! other problems for the caller to report.

use serde_json::{Map, Number, Value, json};

use crate::access::mcp::Problems;

/// The arguments `given` to `tool`, read as its input `schema` describes them: each argument left
/// out takes its default, and absent arguments are none at all. Every problem goes to `problems`.
pub(super) fn read_arguments(
    tool: &str,
    schema: &Value,
    given: &Value,
    problems: &mut Problems,
) -> Map<String, Value> {
    let no_fields = Map::new();
    let given = match given {
        Value::Null => &no_fields,
        Value::Object(given) => given,
        other => {
            problems.add(format!(
                "Arguments must be an object, not {}",
                kind_of(other)
            ));
            return Map::new();
        }
    };
    let properties = schema["properties"].as_object().unwrap_or(&no_fields);
    let required = |key: &str| {
        schema["required"]
            .as_array()
            .is_some_and(|names| names.iter().any(|name| name.as_str() == Some(key)))
    };
    for key in given.keys().filter(|key| !properties.contains_key(*key)) {
        problems.add_unknown_argument(tool, key);
    }
    let mut read = Map::new();
    for (key, property) in properties {
        match given.get(key) {
            Some(value) => {
                if let Some(value) = read_value(property, value, key, problems) {
                    read.insert(key.clone(), value);
                }
            }
            None if required(key) => problems.missing.push(key.clone()),
            None => {
                if let Some(default) = property.get("default") {
                    read.insert(key.clone(), default.clone());
                }
            }
        }
    }
    read
}

/// Reads `field` according to `schema`. Accepts a string, a boolean, an integer or an array of
/// these values. On error, adds the details to `problems` and returns `None`.
fn read_value(
    schema: &Value,
    given: &Value,
    field: &str,
    problems: &mut Problems,
) -> Option<Value> {
    let kind = schema["type"].as_str().unwrap_or_default();
    // Some CLIs send an array as JSON text or send its only item as a string.
    if kind == "array"
        && let Value::String(text) = given
    {
        let list = serde_json::from_str::<Value>(text)
            .ok()
            .filter(Value::is_array)
            .unwrap_or_else(|| json!([text]));
        return read_value(schema, &list, field, problems);
    }
    let found_before = problems.total();
    let at_most = |key: &str| schema[key].as_u64();
    let read = match (kind, given) {
        ("string", Value::String(text)) => {
            let length = text.chars().count() as u64;
            if at_most("minLength").is_some_and(|min| length < min) {
                problems.add(format!("{field} must not be empty"));
            } else if let Some(max) = at_most("maxLength").filter(|max| length > *max) {
                problems.add(format!("{field} has {length} characters; maximum: {max}"));
            }
            given.clone()
        }
        ("boolean", Value::Bool(_)) => given.clone(),
        ("integer", Value::Number(number)) if whole(number).is_some() => {
            let n = whole(number).unwrap_or_default();
            let min = schema["minimum"].as_i64().unwrap_or(i64::MIN);
            let max = schema["maximum"].as_i64().unwrap_or(i64::MAX);
            if n < min || n > max {
                problems.add(format!(
                    "{field} must be between {min} and {max}; received {n}"
                ));
            }
            json!(n)
        }
        ("array", Value::Array(items)) => {
            let count = items.len() as u64;
            if let Some(min) = at_most("minItems").filter(|min| count < *min) {
                let plural = if min == 1 { "" } else { "s" };
                problems.add(format!("{field} must have at least {min} item{plural}"));
            } else if let Some(max) = at_most("maxItems").filter(|max| count > *max) {
                problems.add(format!("{field} has {count} items; maximum: {max}"));
            }
            let mut read = Vec::with_capacity(items.len());
            for (at, item) in items.iter().enumerate() {
                let path = format!("{field}[{at}]");
                read.extend(read_value(&schema["items"], item, &path, problems));
            }
            Value::Array(read)
        }
        _ => {
            problems.add(format!(
                "{field} must be {}, not {}",
                kind_name(kind),
                kind_of(given)
            ));
            return None;
        }
    };
    (problems.total() == found_before).then_some(read)
}

/// A whole number, also written with a fraction of zero, such as `5.0`.
fn whole(number: &Number) -> Option<i64> {
    if let Some(n) = number.as_i64() {
        return Some(n);
    }
    let n = number.as_f64()?;
    (n.fract() == 0.0 && n.abs() < 9.0e15).then_some(n as i64)
}

/// A schema type in words.
fn kind_name(kind: &str) -> &str {
    match kind {
        "string" => "a string",
        "boolean" => "a boolean",
        "integer" => "an integer",
        "array" => "an array",
        other => other,
    }
}

/// What a given value is, in words.
fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(number) if whole(number).is_some() => "an integer",
        Value::Number(_) => "a fractional number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "to": { "type": "string", "minLength": 1 },
                "text": { "type": "string", "minLength": 1, "maxLength": 5 },
                "ids": {
                    "type": "array", "items": { "type": "string", "minLength": 1 }, "minItems": 1,
                    "maxItems": 2,
                },
                "all": { "type": "boolean", "default": false },
                "limit": { "type": "integer", "minimum": 1, "maximum": 200, "default": 100 },
            },
            "required": ["to", "text"],
        })
    }

    fn checked(given: Value) -> Result<Map<String, Value>, Value> {
        let mut problems = Problems::default();
        let arguments = read_arguments("send_message", &schema(), &given, &mut problems);
        match problems.into_failure("send_message") {
            Some(failure) => Err(failure),
            None => Ok(arguments),
        }
    }

    #[test]
    fn arguments_get_their_defaults_and_lists_may_come_as_text() {
        let arguments = checked(json!({ "to": "#a2", "text": "hi", "ids": "#m4" })).unwrap();
        assert_eq!(
            Value::Object(arguments),
            json!({ "all": false, "ids": ["#m4"], "limit": 100, "text": "hi", "to": "#a2" })
        );
        assert_eq!(
            checked(json!({
                "to": "#a2", "text": "hi", "ids": "[\"#m4\",\"m5\"]",
            }))
            .unwrap()["ids"],
            json!(["#m4", "m5"])
        );
        assert_eq!(
            checked(json!({ "to": "#a2", "text": "hi", "limit": 5.0 })).unwrap()["limit"],
            json!(5),
            "a whole number written with a fraction"
        );
    }

    /// MCP-5: One failure names each problem on its own line, with missing arguments first.
    #[test]
    fn every_problem_is_reported_together() {
        let failure = checked(
            json!({ "colour": "red", "limit": 0, "all": "yes", "ids": [], "text": "too long" }),
        )
        .unwrap_err();
        assert_eq!(failure["reason"], "invalid_argument");
        assert_eq!(
            failure["message"],
            "send_message requires to\ncolour is not an argument of send_message\ntext has 8 \
             characters; maximum: 5\nids must have at least 1 item\nall must be a boolean, not a \
             string\nlimit must be between 1 and 200; received 0\nThe request was not executed."
        );
        let invalid = checked(json!({ "to": "", "text": "hi", "ids": ["m1", ""], "limit": 2.5 }))
            .unwrap_err();
        assert_eq!(invalid["reason"], "invalid_argument");
        assert_eq!(
            invalid["message"],
            "to must not be empty\nids[1] must not be empty\nlimit must be an integer, not a \
             fractional number\nThe request was not executed."
        );
        assert_eq!(
            checked(json!([1])).unwrap_err()["message"],
            "Arguments must be an object, not an array\nThe request was not executed."
        );
        assert!(
            checked(Value::Null).unwrap_err()["message"]
                == "send_message requires to, text\nThe request was not executed.",
            "absent arguments are none"
        );
    }
}
