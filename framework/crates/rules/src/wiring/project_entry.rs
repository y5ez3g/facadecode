//! A project shared entry holds the `facade` MCP server for the runs in a folder. Devin and Grok
//! Build read the server from a project MCP file. Kiro reads it through a project agent. The entry
//! holds no run's identity. Its launcher takes the run's credential from the CLI's environment and
//! starts no relay without it. The daemon counts the runs using it and restores what the person had.
//! Grok also shares a separate native session-hook file, whose handler checks the calling run's
//! process identity. Refusing that file does not change the independently configured MCP entry.
//!
//! An entry of the values this says is this Facade home's, however its file lays them out: its
//! launcher names this home's facade-mcp and starts no relay without a run's token, so no entry of
//! the person's own is ever the same.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use facade_base::system::{SYSTEM, System};
use serde_json::{Map, Value, json};

use super::servers::{RUN_TOKEN, SERVER, launcher};
use crate::formats::toml_string;

/// The variables of the CLI's environment the launcher and the relay read: the run's credential,
/// and the Facade home whose daemon the relay finds, which every run's environment holds. A CLI
/// that gives a project server none of its environment unless the entry lists it, as Grok Build,
/// gets them listed as references to its own; one that passes its environment on, as Devin, needs
/// none, as does Kiro.
const PASSED: [&str; 2] = [RUN_TOKEN, "FACADE_HOME"];

/// How a project file holds the entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryFormat {
    /// `mcpServers.facade` in a file holding one plain JSON object, written back whole.
    Json,
    /// An entire JSON file owned by Facade, recognized by its value (SEC-42).
    Whole,
    /// A `[mcp_servers.facade]` table appended to a TOML file as a block of text. The entry is the
    /// table of Facade's values however the file lays it out, as the CLI may save the file again
    /// in a layout of its own while runs use it (SEC-42). It comes out as it went in, or, where the
    /// CLI saved the file again, as that table alone: the other settings stay as the CLI laid them
    /// out, though comments just above the table go with it and line breaks are written as `\n`.
    Toml,
}

/// A project file or entry that gives runs their MCP server or native session hook.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectEntry {
    /// The file, relative to the folder the runs start in.
    pub file: PathBuf,
    format: EntryFormat,
    /// The server or, for a whole file, the entire entry.
    value: Value,
    /// The entry written by 0.0.3 on Windows, which still belongs to this home (SEC-42).
    previous: Option<Value>,
    /// This entry reports session changes independently of the MCP server.
    session_hook: bool,
}

impl ProjectEntry {
    /// SEC-21, SEC-43: a Windows relay validates the credential before connecting. Older entries
    /// use PowerShell for the same gate and may still be in use by agents in the project.
    pub(super) fn shared(
        file: impl Into<PathBuf>,
        format: EntryFormat,
        program: &str,
        entry: impl Fn(Value) -> Value,
    ) -> Self {
        let (command, args) = launcher(program, true);
        let shell = entry(json!({ "command": command, "args": args }));
        let (value, previous) = if SYSTEM == System::Windows {
            let direct =
                entry(json!({ "command": program, "args": ["--run-credential-from-env"] }));
            (direct, Some(shell))
        } else {
            (shell, None)
        };
        Self {
            file: file.into(),
            format,
            value,
            previous,
            session_hook: false,
        }
    }

    /// The entry of `server`, `{ "command": …, "args": [ … ] }`, under `mcpServers` in the JSON
    /// file `file`.
    pub fn json(file: impl Into<PathBuf>, server: Value) -> ProjectEntry {
        ProjectEntry {
            file: file.into(),
            format: EntryFormat::Json,
            value: server,
            previous: None,
            session_hook: false,
        }
    }

    /// A project JSON file whose entire value belongs to Facade.
    pub fn whole(file: impl Into<PathBuf>, value: Value) -> ProjectEntry {
        ProjectEntry {
            file: file.into(),
            format: EntryFormat::Whole,
            value,
            previous: None,
            session_hook: false,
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
            value: server,
            previous: None,
            session_hook: false,
        }
    }

    /// LIFE-48: a whole native hook file, with diagnostics independent of MCP availability.
    pub(super) fn session_hook(file: impl Into<PathBuf>, value: Value) -> ProjectEntry {
        ProjectEntry {
            session_hook: true,
            ..Self::whole(file, value)
        }
    }

    pub fn is_session_hook(&self) -> bool {
        self.session_hook
    }

    pub fn format(&self) -> EntryFormat {
        self.format
    }

    /// The entry, where the runs in `cwd` can have it as its file is now, or why they cannot.
    /// MCP wiring checks this as it composes a launch, so that a refusal leaves the run without
    /// tools and says why; the daemon adds the entry as the run starts.
    pub(super) fn checked_in(self, cwd: &Path) -> Result<ProjectEntry, String> {
        let file = cwd.join(&self.file);
        self.check_links(&file)?;
        let bytes = match std::fs::read(&file) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(format!("Could not read {}: {error}", file.display())),
        };
        self.add(&file, bytes.as_deref())?;
        Ok(self)
    }

    /// START-39: leave links in place. For Kiro, also keep the agent file inside the project.
    pub fn check_links(&self, file: &Path) -> Result<(), String> {
        let levels = match self.format {
            EntryFormat::Whole => self.file.components().count(),
            _ => 1,
        };
        for path in file.ancestors().take(levels) {
            if std::fs::symlink_metadata(path)
                .is_ok_and(|metadata| metadata.file_type().is_symlink())
            {
                return Err(if self.session_hook {
                    format!(
                        "The path {} contains a symbolic link. The link was left unchanged.",
                        path.display()
                    )
                } else {
                    format!(
                        "{} is a symbolic link. The link was left unchanged. Facade Framework tools are unavailable for this run",
                        path.display()
                    )
                });
            }
        }
        Ok(())
    }

    /// The `bytes` of `file` with the entry added, None where they hold the entry already, or why
    /// the run cannot have it: a `facade` server of the person's own, or a file Facade cannot add
    /// to without losing or breaking what the person wrote in it. No bytes are a file that does
    /// not exist.
    pub fn add(&self, file: &Path, bytes: Option<&[u8]>) -> Result<Option<String>, String> {
        let refused = |why: &str| {
            format!(
                "{} {why}. The configuration was left unchanged. Facade Framework tools are unavailable for this run",
                file.display()
            )
        };
        match self.format {
            EntryFormat::Whole => match bytes {
                None => Ok(Some(format!("{:#}\n", self.value))),
                Some(bytes) if self.is_in(bytes) => Ok(None),
                Some(_) if self.session_hook => Err(format!(
                    "The existing file at {} does not match the required session hook configuration. The file was left unchanged.",
                    file.display()
                )),
                Some(_) => Err(refused(
                    "is an existing Kiro agent profile that does not match this Facade Framework installation",
                )),
            },
            EntryFormat::Json => {
                let mut config = match bytes {
                    None => Map::new(),
                    Some(bytes) => plain_object(bytes).map_err(|why| refused(&why))?,
                };
                let servers = config
                    .entry("mcpServers")
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .ok_or_else(|| refused("has an mcpServers value that is not an object"))?;
                match servers.get(SERVER) {
                    Some(theirs) if self.matches_value(theirs) => Ok(None),
                    Some(_) => Err(refused(&foreign())),
                    None => {
                        servers.insert(SERVER.into(), self.value.clone());
                        Ok(Some(format!("{:#}\n", Value::Object(config))))
                    }
                }
            }
            EntryFormat::Toml => {
                let block = Self::toml_block(&self.value);
                let Some(bytes) = bytes else {
                    return Ok(Some(block));
                };
                let (text, config) = toml_config(bytes).map_err(|why| refused(&why))?;
                if facade_table(&config).is_some() {
                    return if self.matching_toml_block(&config).is_some() {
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
                toml_config(added.as_bytes()).map_err(|_| {
                    refused("has an mcp_servers structure that Facade Framework cannot extend")
                })?;
                Ok(Some(added))
            }
        }
    }

    /// Whether `bytes` hold the entry, which then this Facade home wrote.
    pub fn is_in(&self, bytes: &[u8]) -> bool {
        match self.format {
            EntryFormat::Json => plain_object(bytes)
                .is_ok_and(|config| self.matches_value(&config["mcpServers"][SERVER])),
            EntryFormat::Whole => {
                serde_json::from_slice::<Value>(bytes).is_ok_and(|value| self.matches_value(&value))
            }
            EntryFormat::Toml => toml_config(bytes)
                .is_ok_and(|(_, config)| self.matching_toml_block(&config).is_some()),
        }
    }

    /// `bytes` without the entry, and whether nothing of the person's is left in them. None where
    /// they do not hold the entry, as someone changed it.
    pub fn take_out(&self, bytes: &[u8]) -> Option<(String, bool)> {
        match self.format {
            EntryFormat::Whole => self.is_in(bytes).then(|| (String::new(), true)),
            EntryFormat::Json => {
                let mut config = plain_object(bytes).ok()?;
                let servers = config.get_mut("mcpServers")?.as_object_mut()?;
                if !self.matches_value(servers.get(SERVER)?) {
                    return None;
                }
                servers.shift_remove(SERVER);
                let empty = servers.is_empty() && config.len() == 1;
                Some((format!("{:#}\n", Value::Object(config)), empty))
            }
            EntryFormat::Toml => {
                let (text, config) = toml_config(bytes).ok()?;
                let block = self.matching_toml_block(&config)?;
                let rest = match text.rfind(&block) {
                    Some(at) => {
                        let (before, after) = (&text[..at], &text[at + block.len()..]);
                        // The blank line Facade put before its block goes with it.
                        let before = before
                            .strip_suffix('\n')
                            .filter(|_| before.ends_with("\n\n"));
                        format!("{}{after}", before.unwrap_or(&text[..at]))
                    }
                    // The CLI saved the file again in a layout of its own: the table goes with
                    // its subtables and the comments just above them, and the other settings
                    // stay as the CLI laid them out, with `\n` line breaks.
                    None => {
                        let mut document: toml_edit::DocumentMut = text.parse().ok()?;
                        document
                            .get_mut("mcp_servers")?
                            .as_table_like_mut()?
                            .remove(SERVER)?;
                        document.to_string()
                    }
                };
                let empty = rest.trim().is_empty();
                Some((rest, empty))
            }
        }
    }

    pub(super) fn matches_value(&self, value: &Value) -> bool {
        &self.value == value || self.previous.as_ref() == Some(value)
    }

    /// The text of whichever of this home's entries the file holds, even if the CLI reformatted it.
    fn matching_toml_block(&self, config: &toml::Table) -> Option<String> {
        let theirs = facade_table(config)?;
        std::iter::once(&self.value)
            .chain(self.previous.as_ref())
            .map(Self::toml_block)
            .find(|block| {
                block
                    .parse::<toml::Table>()
                    .ok()
                    .as_ref()
                    .and_then(facade_table)
                    == Some(theirs)
            })
    }

    /// The TOML table of the entry, as Facade appends it.
    fn toml_block(value: &Value) -> String {
        let command = value["command"].as_str().unwrap_or_default();
        let args: Vec<String> = value["args"]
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
    format!("defines a {SERVER} server that does not match this Facade Framework installation")
}

/// `bytes` as a JSON object without comments or trailing commas, the one form Facade can write
/// back keeping all of the person's content.
fn plain_object(bytes: &[u8]) -> Result<Map<String, Value>, String> {
    match serde_json::from_slice(bytes) {
        Ok(Value::Object(config)) => Ok(config),
        _ => Err("is not a plain JSON object that Facade Framework can update without losing existing content".into()),
    }
}

/// `bytes` as TOML text, which Facade appends to and takes its entry out of, and what it holds.
fn toml_config(bytes: &[u8]) -> Result<(&str, toml::Table), String> {
    let text =
        std::str::from_utf8(bytes).map_err(|_| "is not valid UTF-8 text for TOML".to_string())?;
    let config = text
        .parse::<toml::Table>()
        .map_err(|_| "is not valid TOML".to_string())?;
    Ok((text, config))
}

/// The `facade` server the TOML `config` names under `mcp_servers`.
fn facade_table(config: &toml::Table) -> Option<&toml::Value> {
    config.get("mcp_servers")?.get(SERVER)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn the_same_home_recognizes_and_removes_its_0_0_3_shared_entries() {
        let program = r"C:\test\facade-mcp.exe";
        for current in [
            super::super::devin::project_entry(program),
            super::super::grok::project_entry(program),
            super::super::kiro::project_entry(program, r"C:\test\facade.exe"),
        ] {
            let previous = ProjectEntry {
                value: current.previous.clone().unwrap(),
                previous: None,
                ..current.clone()
            };
            let format = current.format();
            let file = &current.file;
            let original = match format {
                EntryFormat::Json => Some(br#"{"note":"mine"}"#.as_slice()),
                EntryFormat::Toml => Some(b"note = \"mine\"\n".as_slice()),
                EntryFormat::Whole => None,
            };
            let before = previous.add(file, original).unwrap().unwrap();
            assert!(before.contains("powershell.exe"));
            assert!(current.is_in(before.as_bytes()));
            assert_eq!(current.add(file, Some(before.as_bytes())), Ok(None));
            let (rest, empty) = current.take_out(before.as_bytes()).unwrap();
            assert_eq!(empty, original.is_none());
            assert_eq!(rest.contains("mine"), original.is_some());
            assert!(!rest.contains("powershell.exe"));
            let fresh = current.add(file, original).unwrap().unwrap();
            assert!(fresh.contains("--run-credential-from-env"));
            let foreign = super::super::grok::project_entry(r"C:\other\facade-mcp.exe");
            if format == EntryFormat::Toml {
                let saved =
                    toml::to_string(&toml::from_str::<toml::Table>(&before).unwrap()).unwrap();
                assert!(current.take_out(saved.as_bytes()).is_some());
                assert!(foreign.take_out(saved.as_bytes()).is_none());
            }
        }
    }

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
            EntryFormat::Whole => unreachable!("use the whole-file fixture"),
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
            EntryFormat::Whole => unreachable!("use the whole-file fixture"),
        }
    }

    /// A server of the person's own named `facade`, in each format.
    fn their_facade(format: EntryFormat) -> &'static str {
        match format {
            EntryFormat::Json => r#"{"mcpServers":{"facade":{"command":"their-server"}}}"#,
            EntryFormat::Toml => "[mcp_servers.facade]\ncommand = \"their-server\"\n",
            EntryFormat::Whole => unreachable!("use the whole-file fixture"),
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
            EntryFormat::Whole => unreachable!("use the whole-file fixture"),
        }
    }

    /// In each format, the entry goes into a file beside the person's content and comes out of it
    /// as it went in; an entry of the same values is this home's; a server of the person's own, or a
    /// file Facade could not add to, keeps it out.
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
                EntryFormat::Whole => unreachable!("the formats in this fixture merge content"),
            }

            let changed = added.replace("launcher", "edited");
            assert!(!entry.is_in(changed.as_bytes()), "{format:?}");
            assert!(entry.take_out(changed.as_bytes()).is_none(), "{format:?}");
            let why = entry
                .add(&file, Some(their_facade(format).as_bytes()))
                .unwrap_err();
            assert!(
                why.contains("does not match this Facade Framework installation")
                    && why.contains("Facade Framework tools are unavailable"),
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

    /// SEC-42: the whole Kiro entry matches by value and a different file stays in place.
    #[test]
    fn a_whole_kiro_entry_matches_its_json_value() {
        let file = Path::new(".kiro/agents/facade.json");
        let entry = ProjectEntry::whole(file, json!({ "name": "facade", "description": "Facade" }));
        let created = entry.add(file, None).unwrap().unwrap();
        let reformatted = br#" { "description":"Facade", "name":"facade" } "#;
        for bytes in [created.as_bytes(), reformatted] {
            assert!(entry.is_in(bytes));
            assert_eq!(entry.add(file, Some(bytes)), Ok(None));
            assert_eq!(entry.take_out(bytes), Some((String::new(), true)));
        }
        let theirs = br#"{"name":"facade","description":"Review my project"}"#;
        assert!(!entry.is_in(theirs));
        assert_eq!(entry.take_out(theirs), None);
        let why = entry.add(file, Some(theirs)).unwrap_err();
        assert!(
            why.contains("existing Kiro agent profile")
                && why.contains("Facade Framework tools are unavailable")
        );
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

    /// Grok Build saves its settings to `~/.grok/config.toml`, the project file of a run in the
    /// home folder, laying the whole file out again: here as Grok Build 2.0.6 saved it, with a
    /// setting of its own above Facade's table and the environment as a table of its own. The
    /// table is still this home's entry, which a later run shares, and only it comes out; the rest
    /// stays as Grok Build saved it (SEC-42).
    #[test]
    fn a_toml_entry_the_cli_saved_in_its_own_layout_is_still_facade_s() {
        let script = "token=$FACADE_RUN_TOKEN\nunset FACADE_RUN_TOKEN\n\
            if [ -n \"$token\" ]; then exec \"$1\" --run-credential \"$token\"; fi\nexec \"$1\"";
        let relay = "/home/me/.facade/framework/bin/facade-mcp";
        let entry = ProjectEntry::toml(
            ".grok/config.toml",
            json!({ "command": "/bin/sh", "args": ["-c", script, "facade-mcp", relay] }),
        );
        let theirs = "[cli]\nchannel = \"unified\"\n\n[cli.channels.unified]\nbinary = \"agent\"\n\n\
            [[cli.channels.unified.sources]]\nurl = \"https://example.com/a\"\n\n\
            [[cli.channels.unified.sources]]\nurl = \"https://example.com/b\"\n\n\
            [ui]\npermission_mode = \"ask\"\n";
        let facade = format!(
            "[mcp_servers.facade]\ncommand = \"/bin/sh\"\nargs = [\n    \"-c\",\n    \"\"\"\n\
             token=$FACADE_RUN_TOKEN\nunset FACADE_RUN_TOKEN\n\
             if [ -n \"$token\" ]; then exec \"$1\" --run-credential \"$token\"; fi\n\
             exec \"$1\"\"\"\",\n    \"facade-mcp\",\n    \"{relay}\",\n]\n\n\
             [mcp_servers.facade.env]\nFACADE_RUN_TOKEN = \"${{FACADE_RUN_TOKEN}}\"\n\
             FACADE_HOME = \"${{FACADE_HOME}}\"\n"
        );
        let db = "[mcp_servers.db]\ncommand = \"db-mcp\"\n";
        let file = Path::new(".grok/config.toml");
        for (saved, rest) in [
            (format!("{theirs}\n{facade}"), theirs.to_string()),
            // A server of the person's after it stays too.
            (
                format!("{theirs}\n{facade}\n{db}"),
                format!("{theirs}\n{db}"),
            ),
        ] {
            assert!(
                !saved.contains(&ProjectEntry::toml_block(&entry.value)),
                "{saved}"
            );
            assert!(entry.is_in(saved.as_bytes()), "{saved}");
            assert_eq!(entry.add(file, Some(saved.as_bytes())), Ok(None), "shared");
            assert_eq!(entry.take_out(saved.as_bytes()), Some((rest, false)));
        }
        // A value of Facade's changed makes the table the person's.
        let changed = format!("{theirs}\n{facade}").replace("FACADE_HOME}", "OTHER}");
        assert!(!entry.is_in(changed.as_bytes()));
        assert!(entry.take_out(changed.as_bytes()).is_none());
        let why = entry.add(file, Some(changed.as_bytes())).unwrap_err();
        assert!(
            why.contains("does not match this Facade Framework installation"),
            "{why}"
        );
    }
}
