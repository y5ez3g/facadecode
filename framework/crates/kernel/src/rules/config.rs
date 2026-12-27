//! Locates CLI configuration files using the launch environment and the project folder. This
//! module reads JSON with comments and TOML files, merges settings for a run and quotes arguments
//! for POSIX shells and PowerShell. It also encodes and decodes PowerShell commands.

use std::path::{Path, PathBuf};

use facade_base::system::{env_var, home_folder_in};
use serde_json::Value;

use crate::rules::catalog::Env;

/// The command prefix that [`encoded_powershell`] puts before the encoded script.
const ENCODED_POWERSHELL: &str = "powershell.exe -NoProfile -NonInteractive -EncodedCommand ";

/// The home folder of `environment`.
pub fn home(environment: &Env) -> Option<PathBuf> {
    home_folder_in(environment)
}

/// The folder `name` in `environment` names, where it is set and not empty.
pub fn folder_named(environment: &Env, name: &str) -> Option<PathBuf> {
    env_var(environment, name)
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
}

/// The user configuration folder of `environment`: an absolute `XDG_CONFIG_HOME`, or `.config` in
/// the home folder.
pub fn config_home(environment: &Env) -> Option<PathBuf> {
    absolute_folder(environment, "XDG_CONFIG_HOME")
        .or_else(|| Some(home(environment)?.join(".config")))
}

/// The folder for programs' data in `environment`, as the XDG base directories name it. A home
/// folder without a drive or root is taken from `folder`.
pub fn data_folder(environment: &Env, folder: &Path) -> Option<PathBuf> {
    absolute_folder(environment, "XDG_DATA_HOME")
        .or_else(|| Some(folder.join(home(environment)?).join(".local/share")))
}

/// The folders from `cwd` to the nearest repository marker, or `cwd` alone outside a repository.
pub fn project_folders<'a>(cwd: &'a Path, markers: &[&str]) -> impl Iterator<Item = &'a Path> {
    let top = cwd
        .ancestors()
        .position(|folder| markers.iter().any(|marker| folder.join(marker).exists()));
    cwd.ancestors().take(top.map_or(1, |top| top + 1))
}

/// The files named `names` in the project folders, nearest first.
pub fn project_files(cwd: &Path, names: &[&str]) -> Vec<PathBuf> {
    project_folders(cwd, &[".git"])
        .flat_map(|folder| names.iter().map(move |name| folder.join(name)))
        .collect()
}

/// A configuration file's JSON, comments allowed, or None where it is missing or cannot be read.
pub fn read_config(file: &Path) -> Option<Value> {
    parse_jsonc(&std::fs::read_to_string(file).ok()?).ok()
}

/// `text` read as JSON the way a CLI reads its own configuration: comments, a leading byte order
/// mark, and a comma before a closing `}` or `]` are allowed. Strings are kept as they are.
pub fn parse_jsonc(text: &str) -> Result<Value, serde_json::Error> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    serde_json::from_str(&strict_json(text, true))
}

/// `text` read as JSON where comments are allowed and nothing else beyond JSON is: for a file its
/// CLI ignores where a comma stands before a closing `}` or `]`.
pub fn parse_jsonc_strict(text: &str) -> Result<Value, serde_json::Error> {
    serde_json::from_str(&strict_json(text, false))
}

/// Returns the TOML table in `file`, or `None` if the file cannot be read or parsed.
pub fn read_toml_config(file: &Path) -> Option<toml::Table> {
    std::fs::read_to_string(file).ok()?.parse().ok()
}

/// `text` as a TOML basic string, which a key may be too, whatever quotes or control characters it
/// holds.
pub fn toml_string(text: &str) -> String {
    let mut quoted = String::from('"');
    for c in text.chars() {
        match c {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\u{8}' => quoted.push_str("\\b"),
            '\t' => quoted.push_str("\\t"),
            '\n' => quoted.push_str("\\n"),
            '\u{c}' => quoted.push_str("\\f"),
            '\r' => quoted.push_str("\\r"),
            c if c.is_control() => quoted.push_str(&format!("\\u{:04X}", c as u32)),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// `value` as one inline TOML value. None for a date or time, which Facade Framework does not carry
/// over.
pub fn inline_toml(value: &toml::Value) -> Option<String> {
    let text = match value {
        toml::Value::String(text) => toml_string(text),
        toml::Value::Integer(number) => number.to_string(),
        toml::Value::Float(number) if number.is_nan() => "nan".into(),
        toml::Value::Float(number) => format!("{number:?}"),
        toml::Value::Boolean(flag) => flag.to_string(),
        toml::Value::Datetime(_) => return None,
        toml::Value::Array(items) => {
            let items: Vec<String> = items.iter().map(inline_toml).collect::<Option<_>>()?;
            format!("[{}]", items.join(","))
        }
        toml::Value::Table(table) => {
            let entries: Vec<String> = table
                .iter()
                .map(|(key, item)| Some(format!("{}={}", toml_string(key), inline_toml(item)?)))
                .collect::<Option<_>>()?;
            format!("{{{}}}", entries.join(","))
        }
    };
    Some(text)
}

/// Merges `ours`, the settings Facade Framework adds to a run, into `theirs`, the person's: an
/// object key by key, a list with the items it lacks, and any other value of ours in place of
/// theirs. A setting of theirs that is not an object or list where ours is stays as it is.
pub fn merge_settings(theirs: &mut Value, ours: &Value) {
    match (theirs, ours) {
        (Value::Object(theirs), Value::Object(ours)) => {
            for (key, value) in ours {
                match theirs.get_mut(key) {
                    Some(their) => merge_settings(their, value),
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

/// `text` as one word of a POSIX shell command.
pub fn shell_word(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// One literal PowerShell argument, including apostrophes and shell metacharacters.
pub fn powershell_word(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// A PowerShell script carried without quotes through either PowerShell or cmd.exe.
pub fn encoded_powershell(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    format!(
        "{ENCODED_POWERSHELL}{}",
        facade_base::base64::encode(&bytes)
    )
}

/// Decodes a script from a command in the format used by [`encoded_powershell`].
/// Returns `None` if the prefix is missing or the script cannot be decoded.
pub(crate) fn decoded_powershell(command: &str) -> Option<String> {
    let encoded = command.strip_prefix(ENCODED_POWERSHELL)?;
    let bytes = facade_base::base64::decode(encoded).ok()?;
    let (pairs, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let units: Vec<u16> = pairs.iter().copied().map(u16::from_le_bytes).collect();
    String::from_utf16(&units).ok()
}

/// Looks up `name` in the environment and returns `None` unless the value is an absolute path.
/// The XDG specification says applications should ignore relative paths.
fn absolute_folder(environment: &Env, name: &str) -> Option<PathBuf> {
    folder_named(environment, name).filter(|folder| folder.is_absolute())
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

    #[test]
    fn comments_and_trailing_commas_are_read_as_their_cli_reads_them() {
        let text = "\u{feff}{\n\t// a line comment, with \"quotes\"\n\t\"a\": \"http://x/*y*/\", \
                    /* a block\n comment */ \"b\": [1, 2,],\n\t\"c\": {\"d\": \"\\\"//\",},\n}\n";
        assert_eq!(
            parse_jsonc(text).unwrap(),
            json!({ "a": "http://x/*y*/", "b": [1, 2], "c": { "d": "\"//" } })
        );
        assert!(parse_jsonc("{\"a\": 1,, }").is_err(), "only one comma goes");
        assert!(parse_jsonc("{\"a\": /* never closed").is_err());
        assert_eq!(parse_jsonc("[1 /* , */ , // ]\n ]").unwrap(), json!([1]));
    }
}
