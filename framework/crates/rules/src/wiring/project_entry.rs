//! A project shared entry: Facade Framework's `facade` server in a project MCP file of a CLI's,
//! which the runs in a folder share where the CLI reads MCP servers only from its own and the
//! project's files (Devin, Grok Build). The entry holds no run's identity: its launcher takes the
//! run's credential from the CLI's environment and starts no relay without it. This says what the
//! entry looks like in the file's bytes, in one of two formats; the daemon keeps the file, counts
//! the runs using it, and restores what the person had.
//!
//! An entry identical to the one this says is this Facade home's: its launcher names this home's
//! facade-mcp and starts no relay without a run's token, so no entry of the person's own is ever
//! the same.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::servers::{RUN_TOKEN, SERVER, launcher};
use crate::formats::toml_string;

/// The variables of the CLI's environment the launcher and the relay read: the run's credential,
/// and the Facade home whose daemon the relay finds, which every run's environment holds. A CLI
/// that gives a project server none of its environment unless the entry lists it, as Grok Build,
/// gets them listed as references to its own; one that passes its environment on, as Devin, needs
/// none.
const PASSED: [&str; 2] = [RUN_TOKEN, "FACADE_HOME"];

/// The server of a project entry: a launcher of `program`, the relay, that takes the run's
/// credential from the CLI's environment and starts no relay without it.
pub(super) fn shared_server(program: &str) -> Value {
    let (command, args) = launcher(program, true);
    json!({ "command": command, "args": args })
}

/// How a project MCP file holds the entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryFormat {
    /// `mcpServers.facade` in a file holding one plain JSON object, written back whole.
    Json,
    /// A `[mcp_servers.facade]` table appended to a TOML file as a block of text, and taken out
    /// as it went in: the person's own text is never written again.
    Toml,
}

/// A `facade` server the runs in a folder share in a project MCP file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectEntry {
    /// The file, relative to the folder the runs start in.
    pub file: PathBuf,
    format: EntryFormat,
    /// The server: its `command` and `args`.
    server: Value,
}

impl ProjectEntry {
    /// The entry of `server`, `{ "command": …, "args": [ … ] }`, under `mcpServers` in the JSON
    /// file `file`.
    pub fn json(file: impl Into<PathBuf>, server: Value) -> ProjectEntry {
        ProjectEntry {
            file: file.into(),
            format: EntryFormat::Json,
            server,
        }
    }

    /// The entry of `server`, `{ "command": …, "args": [ … ] }`, as a `[mcp_servers.facade]` table
    /// appended to the TOML file `file`, for a CLI that gives a project server only the variables
    /// its table lists: the table lists the launcher's and the relay's ([`PASSED`]) as references
    /// to the CLI's own, `${NAME}`.
    pub fn toml(file: impl Into<PathBuf>, server: Value) -> ProjectEntry {
        ProjectEntry {
            file: file.into(),
            format: EntryFormat::Toml,
            server,
        }
    }

    pub fn format(&self) -> EntryFormat {
        self.format
    }

    /// The entry, where the runs in `cwd` can have it as its file is now, or why they cannot.
    /// Wiring checks this as it composes a launch, so that a refusal leaves the run without tools
    /// and says why; the daemon adds the entry as the run starts.
    pub(super) fn checked_in(self, cwd: &Path) -> Result<ProjectEntry, String> {
        let file = cwd.join(&self.file);
        let bytes = match std::fs::read(&file) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(format!("{} could not be read: {error}", file.display())),
        };
        self.add(&file, bytes.as_deref())?;
        Ok(self)
    }

    /// The `bytes` of `file` with the entry added, None where they hold the entry already, or why
    /// the run cannot have it: a `facade` server of the person's own, or a file Facade cannot add
    /// to without losing or breaking what the person wrote in it. No bytes are a file that does
    /// not exist.
    pub fn add(&self, file: &Path, bytes: Option<&[u8]>) -> Result<Option<String>, String> {
        let refused = |why: &str| {
            format!(
                "{} {why}; Facade leaves it as it is, and the run has no Facade tools",
                file.display()
            )
        };
        match self.format {
            EntryFormat::Json => {
                let mut config = match bytes {
                    None => Map::new(),
                    Some(bytes) => plain_object(bytes).map_err(|why| refused(&why))?,
                };
                let servers = config
                    .entry("mcpServers")
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .ok_or_else(|| refused("has an mcpServers that is not an object"))?;
                match servers.get(SERVER) {
                    Some(theirs) if *theirs == self.server => Ok(None),
                    Some(_) => Err(refused(&foreign())),
                    None => {
                        servers.insert(SERVER.into(), self.server.clone());
                        Ok(Some(format!("{:#}\n", Value::Object(config))))
                    }
                }
            }
            EntryFormat::Toml => {
                let block = self.toml_block();
                let Some(bytes) = bytes else {
                    return Ok(Some(block));
                };
                let text = toml_text(bytes).map_err(|why| refused(&why))?;
                if names_facade(text) {
                    return if text.contains(&block) {
                        Ok(None)
                    } else {
                        Err(refused(&foreign()))
                    };
                }
                let separator = match text {
                    "" => "",
                    text if text.ends_with('\n') => "\n",
                    _ => "\n\n",
                };
                let added = format!("{text}{separator}{block}");
                // An `mcp_servers` written as an inline table cannot take another table.
                toml_text(added.as_bytes()).map_err(|_| {
                    refused("has an mcp_servers that Facade cannot add its server to")
                })?;
                Ok(Some(added))
            }
        }
    }

    /// Whether `bytes` hold the entry, which then this Facade home wrote.
    pub fn is_in(&self, bytes: &[u8]) -> bool {
        match self.format {
            EntryFormat::Json => {
                plain_object(bytes).is_ok_and(|config| config["mcpServers"][SERVER] == self.server)
            }
            EntryFormat::Toml => {
                toml_text(bytes).is_ok_and(|text| text.contains(&self.toml_block()))
            }
        }
    }

    /// `bytes` without the entry, and whether nothing of the person's is left in them. None where
    /// they do not hold the entry, as someone changed it.
    pub fn take_out(&self, bytes: &[u8]) -> Option<(String, bool)> {
        match self.format {
            EntryFormat::Json => {
                let mut config = plain_object(bytes).ok()?;
                let servers = config.get_mut("mcpServers")?.as_object_mut()?;
                if servers.get(SERVER) != Some(&self.server) {
                    return None;
                }
                servers.shift_remove(SERVER);
                let empty = servers.is_empty() && config.len() == 1;
                Some((format!("{:#}\n", Value::Object(config)), empty))
            }
            EntryFormat::Toml => {
                let text = toml_text(bytes).ok()?;
                let block = self.toml_block();
                let at = text.rfind(&block)?;
                let (before, after) = (&text[..at], &text[at + block.len()..]);
                // The blank line Facade put before its block goes with it.
                let before = before
                    .strip_suffix('\n')
                    .filter(|_| before.ends_with("\n\n"));
                let rest = format!("{}{after}", before.unwrap_or(&text[..at]));
                let empty = rest.trim().is_empty();
                Some((rest, empty))
            }
        }
    }

    /// The TOML table of the entry, as Facade appends it.
    fn toml_block(&self) -> String {
        let command = self.server["command"].as_str().unwrap_or_default();
        let args: Vec<String> = self.server["args"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(toml_string)
            .collect();
        let env: Vec<String> = PASSED
            .iter()
            .map(|name| format!("{name} = {}", toml_string(&format!("${{{name}}}"))))
            .collect();
        format!(
            "[mcp_servers.{SERVER}]\ncommand = {}\nargs = [{}]\nenv = {{ {} }}\n",
            toml_string(command),
            args.join(", "),
            env.join(", ")
        )
    }
}

fn foreign() -> String {
    format!("names a {SERVER} server that is not Facade's")
}

/// `bytes` as a JSON object without comments or trailing commas, the one form Facade can write
/// back keeping all of the person's content.
fn plain_object(bytes: &[u8]) -> Result<Map<String, Value>, String> {
    match serde_json::from_slice(bytes) {
        Ok(Value::Object(config)) => Ok(config),
        _ => Err("is not a plain JSON object, which Facade could change without losing what is written in it".into()),
    }
}

/// `bytes` as TOML text, which Facade appends to and takes its block out of as it is.
fn toml_text(bytes: &[u8]) -> Result<&str, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "is not TOML text".to_string())?;
    text.parse::<toml::Table>()
        .map_err(|_| "is not TOML Facade can read".to_string())?;
    Ok(text)
}

/// Whether the TOML `text` names a `facade` server under `mcp_servers`.
fn names_facade(text: &str) -> bool {
    text.parse::<toml::Table>().is_ok_and(|config| {
        config
            .get("mcp_servers")
            .and_then(|servers| servers.get(SERVER))
            .is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORMATS: [(EntryFormat, &str); 2] = [
        (EntryFormat::Json, ".devin/mcp_config.local.json"),
        (EntryFormat::Toml, ".grok/config.toml"),
    ];

    fn entry(format: EntryFormat, file: &str) -> ProjectEntry {
        let server =
            json!({ "command": "/bin/sh", "args": ["-c", "launcher \"x\"", "facade-mcp"] });
        match format {
            EntryFormat::Json => ProjectEntry::json(file, server),
            EntryFormat::Toml => ProjectEntry::toml(file, server),
        }
    }

    /// The person's content in each format: another server and a setting of theirs.
    fn theirs(format: EntryFormat) -> &'static str {
        match format {
            EntryFormat::Json => {
                "{\"mcpServers\":{\"db\":{\"command\":\"db-mcp\"}},\"note\":\"mine\"}"
            }
            EntryFormat::Toml => {
                "# my servers\nmodel = \"m\"\n\n[mcp_servers.db]\ncommand = \"db-mcp\"\n"
            }
        }
    }

    /// A server of the person's own named `facade`, in each format.
    fn their_facade(format: EntryFormat) -> &'static str {
        match format {
            EntryFormat::Json => r#"{"mcpServers":{"facade":{"command":"their-server"}}}"#,
            EntryFormat::Toml => "[mcp_servers.facade]\ncommand = \"their-server\"\n",
        }
    }

    /// Text Facade could not add its entry to, in each format.
    fn unreadable(format: EntryFormat) -> &'static [&'static str] {
        match format {
            EntryFormat::Json => &[
                "{ // a comment\n}",
                "[]",
                "{\"mcpServers\": []}",
                "{\"a\": 1,}",
            ],
            EntryFormat::Toml => &["model = ", "mcp_servers = { db = { command = \"db\" } }\n"],
        }
    }

    /// In each format, the entry goes into a file beside the person's content and comes out of it
    /// as it went in; an identical entry is this home's; a server of the person's own, or a file
    /// Facade could not add to, keeps it out.
    #[test]
    fn an_entry_goes_in_and_out_of_the_file_in_each_format() {
        for (format, name) in FORMATS {
            let entry = entry(format, name);
            let file = Path::new("project").join(name);
            let alone = entry.add(&file, None).unwrap().unwrap();
            assert!(entry.is_in(alone.as_bytes()), "{format:?}");
            assert_eq!(
                entry.add(&file, Some(alone.as_bytes())),
                Ok(None),
                "{format:?}"
            );
            assert!(entry.take_out(alone.as_bytes()).unwrap().1, "{format:?}");

            let theirs = theirs(format);
            let added = entry.add(&file, Some(theirs.as_bytes())).unwrap().unwrap();
            assert!(entry.is_in(added.as_bytes()), "{format:?}");
            let (rest, empty) = entry.take_out(added.as_bytes()).unwrap();
            assert!(!empty, "{format:?}");
            match format {
                EntryFormat::Json => assert_eq!(
                    serde_json::from_str::<Value>(&rest).unwrap(),
                    serde_json::from_str::<Value>(theirs).unwrap()
                ),
                // The person's TOML comes back as they wrote it, comments and all.
                EntryFormat::Toml => {
                    assert!(added.starts_with(theirs), "{added}");
                    assert_eq!(rest, theirs);
                }
            }

            let changed = added.replace("launcher", "edited");
            assert!(!entry.is_in(changed.as_bytes()), "{format:?}");
            assert!(entry.take_out(changed.as_bytes()).is_none(), "{format:?}");
            let why = entry
                .add(&file, Some(their_facade(format).as_bytes()))
                .unwrap_err();
            assert!(
                why.contains("not Facade's") && why.contains("no Facade tools"),
                "{format:?}: {why}"
            );
            for unread in unreadable(format) {
                let why = entry.add(&file, Some(unread.as_bytes())).unwrap_err();
                assert!(
                    why.starts_with(&file.display().to_string()),
                    "{format:?}: {why}"
                );
            }
        }
    }

    /// The TOML entry lists the variables its launcher and relay read as references to the CLI's
    /// own, which a CLI that passes a project server nothing else expands; the JSON entry, for a CLI
    /// that passes its environment on, holds no variables. Neither holds a value of the run's.
    #[test]
    fn a_toml_entry_lists_the_variables_its_launcher_reads() {
        let toml = entry(EntryFormat::Toml, ".grok/config.toml");
        let text = toml.add(Path::new("f"), None).unwrap().unwrap();
        let table: toml::Table = text.parse().unwrap();
        let env = &table["mcp_servers"]["facade"]["env"];
        assert_eq!(
            env["FACADE_RUN_TOKEN"].as_str(),
            Some("${FACADE_RUN_TOKEN}"),
            "{text}"
        );
        assert_eq!(
            env["FACADE_HOME"].as_str(),
            Some("${FACADE_HOME}"),
            "{text}"
        );
        assert_eq!(env.as_table().unwrap().len(), PASSED.len());
        let json = entry(EntryFormat::Json, ".devin/mcp_config.local.json");
        let text = json.add(Path::new("f"), None).unwrap().unwrap();
        let config: Value = serde_json::from_str(&text).unwrap();
        assert!(
            config["mcpServers"]["facade"].get("env").is_none(),
            "{text}"
        );
    }

    /// A TOML file without a final line break keeps its last line as it was when the entry goes.
    #[test]
    fn a_toml_entry_comes_out_of_a_file_without_a_final_line_break() {
        let entry = entry(EntryFormat::Toml, ".grok/config.toml");
        let file = Path::new(".grok/config.toml");
        let theirs = "model = \"m\"";
        let added = entry.add(file, Some(theirs.as_bytes())).unwrap().unwrap();
        assert!(
            added.starts_with("model = \"m\"\n\n[mcp_servers.facade]"),
            "{added}"
        );
        let (rest, empty) = entry.take_out(added.as_bytes()).unwrap();
        assert!(!empty);
        assert_eq!(rest, "model = \"m\"\n");
    }
}
