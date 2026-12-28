//! Parses JSON with comments and optionally allows trailing commas. Reads JSON from files and
//! merges JSON values.

use std::path::Path;

use serde_json::Value;

/// Reads `file` with [`parse`]. Returns `None` if the file is missing or cannot be read or parsed.
pub fn read(file: &Path) -> Option<Value> {
    parse(&std::fs::read_to_string(file).ok()?).ok()
}

/// Parses `text` as JSON, allowing comments, a leading byte order mark and a trailing comma before
/// `}` or `]`. Leaves the contents of strings unchanged.
pub fn parse(text: &str) -> Result<Value, serde_json::Error> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    serde_json::from_str(&strict_json(text, true))
}

/// Parses `text` as JSON with comments as the only extension.
pub fn parse_strict(text: &str) -> Result<Value, serde_json::Error> {
    serde_json::from_str(&strict_json(text, false))
}

/// Merges `ours` into `theirs`. Merges objects by key, appends missing array items and replaces
/// existing values with scalars from `ours`. If `ours` is an object or array and `theirs` has a
/// different type, leaves `theirs` unchanged.
pub fn merge(theirs: &mut Value, ours: &Value) {
    match (theirs, ours) {
        (Value::Object(theirs), Value::Object(ours)) => {
            for (key, value) in ours {
                match theirs.get_mut(key) {
                    Some(their) => merge(their, value),
                    None => {
                        theirs.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (Value::Array(theirs), Value::Array(ours)) => {
            for item in ours {
                if !theirs.contains(item) {
                    theirs.push(item.clone());
                }
            }
        }
        (_, Value::Object(_) | Value::Array(_)) => {}
        (theirs, ours) => *theirs = ours.clone(),
    }
}

/// Each comment becomes one space, so the tokens on either side stay apart.
fn strict_json(text: &str, trailing_commas: bool) -> String {
    let mut strict = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('"', _) => {
                strict.push('"');
                while let Some(c) = chars.next() {
                    strict.push(c);
                    if c == '\\' {
                        strict.extend(chars.next());
                    } else if c == '"' {
                        break;
                    }
                }
            }
            ('/', Some('/')) => {
                while chars.next_if(|c| *c != '\n').is_some() {}
                strict.push(' ');
            }
            ('/', Some('*')) => {
                chars.next();
                let mut star = false;
                for c in chars.by_ref() {
                    if star && c == '/' {
                        break;
                    }
                    star = c == '*';
                }
                strict.push(' ');
            }
            ('}' | ']', _) if trailing_commas => {
                let end = strict.trim_end().len();
                if strict[..end].ends_with(',') {
                    strict.truncate(end - 1);
                }
                strict.push(c);
            }
            _ => strict.push(c),
        }
    }
    strict
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Checks that merging combines objects by key, appends missing array items and replaces
    /// existing values with scalars. A supplied object or array leaves an existing value of a
    /// different type unchanged.
    #[test]
    fn one_value_merges_into_another() {
        let mut own = json!({
            "sandbox": { "enabled": true, "excludedCommands": ["git"] }, "skip": false,
            "list": ["a"], "odd": "text", "keep": 1,
        });
        merge(
            &mut own,
            &json!({
                "sandbox": { "enabled": false }, "skip": true, "list": ["a", "b"], "odd": ["x"],
                "new": { "on": true },
            }),
        );
        assert_eq!(
            own,
            json!({
                "sandbox": { "enabled": false, "excludedCommands": ["git"] }, "skip": true,
                "list": ["a", "b"], "odd": "text", "keep": 1, "new": { "on": true },
            })
        );
    }

    #[test]
    fn comments_and_trailing_commas_are_allowed() {
        let text = "\u{feff}{\n\t// a line comment, with \"quotes\"\n\t\"a\": \"http://x/*y*/\", \
                    /* a block\n comment */ \"b\": [1, 2,],\n\t\"c\": {\"d\": \"\\\"//\",},\n}\n";
        assert_eq!(
            parse(text).unwrap(),
            json!({ "a": "http://x/*y*/", "b": [1, 2], "c": { "d": "\"//" } })
        );
        assert!(parse("{\"a\": 1,, }").is_err(), "only one comma goes");
        assert!(parse("{\"a\": /* never closed").is_err());
        assert_eq!(parse("[1 /* , */ , // ]\n ]").unwrap(), json!([1]));
    }
}
