//! Adds one server to the `mcpServers` of a JSON file that the person also writes and takes it out
//! again (START-39, START-69). The rest of the file keeps its text.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use serde_json::{Map, Value};

use crate::platform::files::replace_file;

/// Adds the server `name` to `file` if it is missing, in the first of `forms`. The other forms are
/// those that earlier versions wrote, which count as the same server. On failure, leaves the file
/// unchanged and returns `Err` with the reason.
pub fn add(file: &Path, name: &str, forms: &[Value]) -> Result<(), String> {
    if file.is_symlink() {
        return Err(format!(
            "{} is a symbolic link. The link was left unchanged. Facade Framework tools are unavailable for this run",
            file.display()
        ));
    }
    let bytes = match fs::read(file) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(format!("Could not read {}: {error}", file.display())),
    };
    let added = with_server(bytes.as_deref(), name, forms)
        .map_err(|why| {
            format!(
                "{} {why}. This file was left unchanged. Facade Framework tools are unavailable for this run",
                file.display()
            )
        })?;
    let Some(text) = added else {
        return Ok(());
    };
    file.parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| replace_file(file, text.as_bytes()))
        .map_err(|error| format!("{} could not be written: {error}", file.display()))
}

/// Takes the server `name` out of `file` if it has one of `forms`, and preserves the person's
/// settings. Deletes the file if it contained only that server.
pub fn take_out(file: &Path, name: &str, forms: &[Value]) -> Result<(), String> {
    if file.is_symlink() {
        return Ok(());
    }
    let bytes = match fs::read(file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "could not read {} to take the {name} server out of it: {error}",
                file.display()
            ));
        }
    };
    let changed = match without_server(&bytes, name, forms) {
        None => return Ok(()),
        Some(rest) if rest.is_empty() => fs::remove_file(file).map(|()| {
            // Remove the folder only if it is empty. Skip symbolic links because Windows can delete
            // a link even when its target is not empty.
            let folder = file.parent().filter(|folder| !folder.is_symlink());
            let _ = folder.map(fs::remove_dir);
        }),
        Some(rest) => replace_file(file, rest.as_bytes()),
    };
    changed.map_err(|error| {
        format!(
            "could not take the {name} server out of {}: {error}",
            file.display()
        )
    })
}

/// Inserts the server into the file contents in `bytes`, or builds a new file if `bytes` is `None`.
/// Preserves the original text byte for byte. Returns `Ok(None)` if the server is already present.
fn with_server(
    bytes: Option<&[u8]>,
    name: &str,
    forms: &[Value],
) -> Result<Option<String>, String> {
    let unreadable = || {
        "is not a plain JSON object that Facade Framework can update without losing existing content"
            .to_owned()
    };
    let Some(bytes) = bytes else {
        // A new file has its own layout. An insertion into an existing empty object must
        // leave that object in place when the server comes out (START-39).
        let config = serde_json::json!({ "mcpServers": { (name): &forms[0] } });
        return Ok(Some(format!("{config}\n")));
    };
    // A map alone would hide repeated server maps or names.
    let (text, top, in_servers) = places(bytes).ok_or_else(unreadable)?;
    let config: Map<String, Value> = serde_json::from_slice(bytes).map_err(|_| unreadable())?;
    let servers = match config.get("mcpServers") {
        None => None,
        Some(Value::Object(servers)) => Some(servers),
        Some(_) => return Err("has an mcpServers value that is not an object".into()),
    };
    match servers.and_then(|servers| servers.get(name)) {
        None => {}
        Some(theirs) if forms.contains(theirs) => return Ok(None),
        Some(_) => {
            return Err(format!(
                "defines a {name} server that does not match this Facade Framework installation"
            ));
        }
    }
    let last = servers.unwrap_or(&config).is_empty();
    let member = member(name, &forms[0], in_servers.is_some(), last);
    let (before, after) = text.split_at(in_servers.unwrap_or(top));
    Ok(Some(format!("{before}{member}{after}")))
}

/// Returns the text in `bytes` without the server. An empty string means the file can be deleted.
/// Returns `None` if the file has no such server.
fn without_server(bytes: &[u8], name: &str, forms: &[Value]) -> Option<String> {
    let mut config: Map<String, Value> = serde_json::from_slice(bytes).ok()?;
    let servers = config.get_mut("mcpServers")?.as_object_mut()?;
    if !forms.contains(servers.get(name)?) {
        return None;
    }
    // A repeated map or server name makes both text deletion and rewriting unsafe.
    let (text, top, in_servers) = places(bytes)?;
    for (at, within) in [(Some(top), false), (in_servers, true)] {
        let Some((before, after)) = at.map(|at| text.split_at(at)) else {
            continue;
        };
        for last in [false, true] {
            let Some(after) = after.strip_prefix(&*member(name, &forms[0], within, last)) else {
                continue;
            };
            let rest = format!("{before}{after}");
            // If someone appended a member after the server, removing the server could leave a
            // stray comma.
            if serde_json::from_str::<Map<String, Value>>(&rest).is_ok() {
                return Some(rest);
            }
        }
    }
    // A new file, a reformatted file or one written by an earlier version. Remove the server by key.
    servers.shift_remove(name);
    if servers.is_empty() && config.len() == 1 {
        return Some(String::new());
    }
    Some(format!("{:#}\n", Value::Object(config)))
}

/// Returns the JSON text in `bytes` and the byte offsets just inside the opening braces of the
/// outer object and, if present, `mcpServers`. Rejects repeated maps and repeated server names.
fn places(bytes: &[u8]) -> Option<(&str, usize, Option<usize>)> {
    #[derive(Deserialize)]
    struct Config<'a> {
        #[serde(borrow, rename = "mcpServers")]
        servers: Option<&'a RawValue>,
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let config: Config = serde_json::from_str(text).ok()?;
    let at = |part: &str| part.as_ptr() as usize - text.as_ptr() as usize + 1;
    let servers = config.servers.map(RawValue::get);
    if let Some(object) = servers.filter(|value| value.starts_with('{')) {
        serde_json::Deserializer::from_str(object)
            .deserialize_map(ServerNames)
            .ok()?;
    }
    let servers = servers.map(at);
    Some((text, at(text.trim_start()), servers))
}

/// Check the decoded names before a JSON map can hide an earlier entry.
struct ServerNames;

impl<'de> Visitor<'de> for ServerNames {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a server map with distinct names")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<(), M::Error> {
        let mut names = std::collections::HashSet::new();
        while let Some((name, _)) = map.next_entry::<String, IgnoredAny>()? {
            if !names.insert(name) {
                return Err(serde::de::Error::custom("repeated server name"));
            }
        }
        Ok(())
    }
}

/// Formats `server` as the first member of `mcpServers`, under `name`. If `within` is false, includes
/// the enclosing `mcpServers` member too. If `last` is true, omits the trailing comma.
fn member(name: &str, server: &Value, within: bool, last: bool) -> String {
    match (within, last) {
        (true, true) => format!("\n    \"{name}\": {server}\n  "),
        (true, false) => format!("\n    \"{name}\": {server},"),
        (false, true) => format!("\n  \"mcpServers\": {{\"{name}\": {server}}}\n"),
        (false, false) => format!("\n  \"mcpServers\": {{\"{name}\": {server}}},"),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::test_support::TestFolder;

    /// START-39, START-69. The server goes in beside the person's own. Their text comes back as it
    /// was. A server of another name stays, also one that is the same otherwise.
    #[test]
    fn a_server_goes_in_beside_the_person_s_and_comes_out() {
        let forms = [json!({ "command": "now" }), json!({ "command": "before" })];
        for theirs in [
            None,
            Some("{}\n"),
            Some("{\"mcpServers\": {\"db\": {\"command\": \"now\"}}, \"n\": 1.0}"),
            Some("{\r\n\t\"n\": 1e2\r\n}"),
        ] {
            let folder = TestFolder::new("mcp-config");
            let file = folder.join("person/mcp.json");
            if let Some(theirs) = theirs {
                fs::create_dir(folder.join("person")).unwrap();
                fs::write(&file, theirs).unwrap();
            }
            for _ in 0..2 {
                assert_eq!(add(&file, "ours", &forms), Ok(()));
            }
            let text = fs::read_to_string(&file).unwrap();
            let config: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(config["mcpServers"]["ours"], forms[0]);
            assert_eq!(take_out(&file, "ours", &forms), Ok(()));
            assert_eq!(fs::read_to_string(&file).ok().as_deref(), theirs);
            assert_eq!(folder.join("person").exists(), theirs.is_some());
        }
    }

    /// START-39, START-69. A matching last entry never authorizes discarding an earlier one.
    #[test]
    fn repeated_server_maps_are_left_unchanged() {
        let folder = TestFolder::new("mcp-config-repeated");
        let file = folder.join("mcp.json");
        let forms = [json!({ "command": "now" })];
        for original in [
            r#"{"mcpServers":{"mine":{}},"mcpServers":{"ours":{"command":"now"}}}"#,
            r#"{"mcpServers":{"ours":{"command":"mine"},"ours":{"command":"now"}}}"#,
            r#"{"mcpServers":{"db":{},"d\u0062":{"command":"mine"},"ours":{"command":"now"}}}"#,
        ] {
            fs::write(&file, original).unwrap();
            assert!(add(&file, "ours", &forms).is_err());
            take_out(&file, "ours", &forms).unwrap();
            assert_eq!(fs::read_to_string(&file).unwrap(), original);
        }
    }

    /// START-69. A server that an earlier version wrote is used and taken out as it is. A server of
    /// this name that Facade Framework did not write stays.
    #[test]
    fn only_a_known_form_of_the_server_is_used_and_taken_out() {
        let forms = [json!({ "command": "now" }), json!({ "command": "before" })];
        let folder = TestFolder::new("mcp-config-forms");
        let file = folder.join("mcp.json");
        for (command, known) in [("before", true), ("theirs", false)] {
            let text = json!({ "mcpServers": { "ours": { "command": command } }, "n": 1 });
            fs::write(&file, text.to_string()).unwrap();
            assert_eq!(add(&file, "ours", &forms).is_ok(), known);
            assert_eq!(fs::read_to_string(&file).unwrap(), text.to_string());
            assert_eq!(take_out(&file, "ours", &forms), Ok(()));
            let left: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            assert_eq!(left["mcpServers"].get("ours").is_none(), known);
        }
    }
}
