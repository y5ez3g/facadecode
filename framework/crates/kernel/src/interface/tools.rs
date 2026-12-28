//! Defines how a driver handles the CLI's hooks and determines whether a relay belongs to a run.
//! Adds, recognizes and removes configuration entries shared by runs in the same project, including
//! entries from earlier versions. The daemon tracks which runs use each entry and writes the
//! changes to disk.
//!
//! Shared MCP entries get the run credential from the CLI's environment. On Unix, the launcher
//! checks it before starting the relay. On Windows, a relay started directly checks it before
//! connecting. A separate session hook verifies the calling process.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use facade_base::model::error::ErrorBody;
use facade_base::process::ProcessIdentity;
use facade_base::system::{SYSTEM, System, remove_env_var};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::interface::config::toml_string;
use crate::interface::environment::RUN_FOLDER;
use crate::interface::hooks::{Hook, HookHost, HookOutcome, session_start};
use crate::interface::mcp::{RUN_TOKEN, SERVER, launcher};
use crate::interface::rule_text::{Wrong, given, is_literal};
use crate::interface::{Catalog, Cli, Env, Profile};

/// How the CLI receives Facade Framework's tools and managed instructions.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolsRule {
    /// Whether the CLI gets the managed instructions through its own channel.
    #[serde(default)]
    pub(crate) managed_instructions_from_hook: bool,
    /// Whether the CLI starts the relay at launch and defers requesting the tool list until the
    /// model first needs a Facade Framework tool. If so, Facade Framework treats the tools as
    /// available as soon as the relay answers `initialize` (START-46).
    #[serde(default)]
    pub(crate) deferred_tool_list: bool,
    /// What a person types in the CLI to reload its MCP servers.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub(crate) reconnect_command: Option<String>,
    /// The client name that identifies a Guest using this CLI's project server.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub(crate) project_guest: Option<String>,
    /// The arguments that select the shared project entry. A run whose entry cannot be added
    /// starts without them.
    #[serde(default)]
    pub entry_args: Vec<String>,
}

impl ToolsRule {
    pub(crate) fn check(&self) -> Result<(), Wrong> {
        let wrong = |arg: &String| arg.is_empty() || !is_literal(arg);
        if let Some(index) = self.entry_args.iter().position(wrong) {
            return Err(Wrong::value(
                format!("tools.entry_args[{index}]"),
                "each entry in tools.entry_args must be nonempty literal text",
            ));
        }
        Ok(())
    }
}

/// The driver's operations for CLI hooks, MCP relays and shared project entries.
pub trait Tools {
    /// Returns any session change reported by the hook and any text the hook should print.
    fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
        session_start(hook)
    }

    /// Determines whether a relay without a run credential belongs to this run, to another session
    /// or to another program. By default, a relay without a run credential does not belong to this
    /// run.
    fn relay_owner(&self, _relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        Ok(RelayOwner::Other)
    }

    /// What a run found after a restart uses of its project, for the relay `program` and `host`,
    /// the program and home of its hooks. `run` is its folder, None where that is gone.
    fn recover(
        &self,
        _profile: &Profile,
        _run: Option<&Path>,
        _program: &str,
        _host: HookHost<'_>,
    ) -> RecoveredProject {
        RecoveredProject::default()
    }

    /// Returns a daemon log warning explaining why a relay from `project` joined as a Guest
    /// alongside the managed run's own relay.
    fn guest_warning(&self, _project: &Path, _home: &Path) -> Option<String> {
        None
    }

    /// The projects that hold what an earlier version placed for every run there, by their records
    /// among `records`.
    fn placed_projects(&self, _records: &Path) -> Vec<PathBuf> {
        Vec::new()
    }

    /// Takes what an earlier version placed for every run out of `project`, with its record.
    /// Returns why files stay that anyone changed since. An error keeps the record, for another
    /// try.
    fn retire_placed(&self, _records: &Path, _project: &Path) -> Result<Option<String>, String> {
        Ok(None)
    }
}

/// A relay without a run credential and the CLI process it descends from. The daemon has verified
/// that the CLI process matches the one recorded for the run (SEC-25).
pub struct NativeRelay<'a> {
    /// The processes between the CLI and the relay, starting with the one closest to the CLI.
    pub helpers: &'a [ProcessIdentity],
    /// The identity of the run's CLI process.
    pub cli: &'a ProcessIdentity,
    /// The identity of the relay process.
    pub relay: &'a ProcessIdentity,
    /// The folder in which the run started.
    pub folder: &'a Path,
    /// The session ID recorded for the run, if any.
    pub session: Option<&'a str>,
    /// The tool call's `_meta` field, or `None` if the relay has received no call or the call has
    /// no metadata.
    pub meta: Option<&'a Value>,
}

/// The owner of a relay without a run credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayOwner {
    /// The managed run.
    Run,
    /// Another session of the run's CLI process, or a session that the driver cannot identify.
    OtherSession,
    /// Another program started by the run's CLI process.
    Other,
}

/// What a run found after a restart uses of its project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecoveredProject {
    /// The entries a start gives the run. None for a run that still holds a file that an earlier
    /// version placed in the project for it alone, which goes as the run ends
    /// ([`Launch::end_run`](crate::interface::launch::Launch::end_run)).
    pub entries: ProjectEntries,
    /// Whether the run uses what an earlier version placed in the project for every run there.
    pub uses_legacy_project: bool,
}

/// The entries that the runs in one project share.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectEntries {
    /// Gives the runs the tools. A run without it has none.
    pub tools: Option<ProjectEntry>,
    /// A session hook ([`ProjectEntry::session_hook`]). A run without it does not follow a change
    /// of its session.
    pub session: Option<ProjectEntry>,
}

/// A project file or entry that gives runs their MCP server or native session hook.
#[derive(Clone, PartialEq, Eq)]
pub struct ProjectEntry {
    /// The file, relative to the folder the runs start in.
    pub file: PathBuf,
    format: EntryFormat,
    /// The server or, for a whole file, the entire entry.
    value: Value,
    /// Where a TOML file holds the server: the keys of its table, outermost first.
    table: &'static [&'static str],
    /// The entry as earlier versions wrote it, latest first, which still belongs to this home
    /// (SEC-42).
    previous: Vec<Value>,
    /// A program that owns a whole profile supplies its conflict reason and launch note.
    profile: Option<ProfileTexts>,
    /// See [`selected_by`](Self::selected_by).
    selection: Option<Vec<String>>,
}

impl ProjectEntry {
    /// The entry of `server`, `{ "command": …, "args": [ … ] }`, under `mcpServers` in the JSON
    /// file `file`.
    pub fn json(file: impl Into<PathBuf>, server: Value) -> ProjectEntry {
        ProjectEntry {
            file: file.into(),
            format: EntryFormat::Json,
            value: server,
            table: &[],
            previous: Vec::new(),
            profile: None,
            selection: None,
        }
    }

    /// The entry of `server` as the table at `table`, its keys outermost first, appended to the
    /// TOML file `file`. The table holds `server`'s values in their order, one to a line, a list or
    /// table inline, such as the variables a CLI passes a project server only where its table
    /// lists them, as references to its own. The entry is written, recognized and taken out by
    /// these alone.
    pub fn toml(
        file: impl Into<PathBuf>,
        table: &'static [&'static str],
        server: Value,
    ) -> ProjectEntry {
        ProjectEntry {
            format: EntryFormat::Toml,
            table,
            ..Self::json(file, server)
        }
    }

    /// LIFE-48: a whole native hook file, with diagnostics independent of MCP availability.
    pub fn session_hook(file: impl Into<PathBuf>, value: Value) -> ProjectEntry {
        ProjectEntry {
            format: EntryFormat::Whole,
            ..Self::json(file, value)
        }
    }

    /// A whole file that is a profile of the CLI: why a run cannot have it where the project has
    /// another, `conflict`, and what the launch notes say of it, `note`.
    pub fn profile(
        file: impl Into<PathBuf>,
        value: Value,
        conflict: &'static str,
        note: &'static str,
    ) -> Self {
        Self {
            profile: Some(ProfileTexts { conflict, note }),
            format: EntryFormat::Whole,
            ..Self::json(file, value)
        }
    }

    /// This entry, which also counts as this home's where it is as an earlier version wrote it:
    /// one of `previous`, latest first.
    pub fn or_earlier(mut self, previous: impl IntoIterator<Item = Self>) -> Self {
        self.previous = previous.into_iter().map(|entry| entry.value).collect();
        self
    }

    /// The entry as earlier versions wrote it, latest first.
    pub fn earlier(&self) -> impl Iterator<Item = Self> {
        self.previous.iter().map(|value| Self {
            value: value.clone(),
            previous: Vec::new(),
            ..self.clone()
        })
    }

    /// This entry, which the CLI selects with `args` and which has it report its session. A run
    /// that cannot have the entry starts without the arguments and without a session report.
    pub fn selected_by(mut self, args: Vec<String>) -> Self {
        self.selection = Some(args);
        self
    }

    /// The format of the entry in the project file.
    pub fn format(&self) -> EntryFormat {
        self.format
    }

    /// The server or, for a whole file, the entire entry.
    pub fn value(&self) -> &Value {
        &self.value
    }

    /// LIFE-48: whether this is a whole native hook file.
    pub fn is_session_hook(&self) -> bool {
        self.format == EntryFormat::Whole && self.profile.is_none()
    }

    /// What the launch notes say of an entry that is a whole profile.
    pub(crate) fn launch_note(&self) -> Option<&'static str> {
        self.profile.as_ref().map(|p| p.note)
    }

    /// Whether `value` is this entry, as this version or an earlier one writes it.
    pub fn matches_value(&self, value: &Value) -> bool {
        &self.value == value || self.previous.contains(value)
    }

    /// START-39. Leave links in place and keep whole files inside the project.
    pub fn check_links(&self, file: &Path) -> Result<(), String> {
        let levels = match self.format {
            EntryFormat::Whole => self.file.components().count(),
            _ => 1,
        };
        for path in file.ancestors().take(levels) {
            if std::fs::symlink_metadata(path)
                .is_ok_and(|metadata| metadata.file_type().is_symlink())
            {
                return Err(if self.is_session_hook() {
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
                Some(_) => match &self.profile {
                    Some(profile) => Err(refused(profile.conflict)),
                    None => Err(format!(
                        "The existing file at {} does not match the required session hook configuration. The file was left unchanged.",
                        file.display()
                    )),
                },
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
                let block = self.toml_block(&self.value);
                let Some(bytes) = bytes else {
                    return Ok(Some(block));
                };
                let (text, config) = toml_config(bytes).map_err(|why| refused(&why))?;
                if table_in(&config, self.table).is_some() {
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
                // TOML forbids adding a subtable to an inline table such as `mcp_servers = {}`.
                toml_config(added.as_bytes()).map_err(|_| refused(&closed(self.table)))?;
                Ok(Some(added))
            }
        }
    }

    /// Whether `bytes` hold the entry, which then this Facade home wrote.
    pub fn is_in(&self, bytes: &[u8]) -> bool {
        match self.format {
            EntryFormat::Json => plain_object(bytes).is_ok_and(|config| {
                let servers = config.get("mcpServers");
                let theirs = servers.and_then(|servers| servers.get(SERVER));
                theirs.is_some_and(|theirs| self.matches_value(theirs))
            }),
            EntryFormat::Whole => {
                serde_json::from_slice::<Value>(bytes).is_ok_and(|value| self.matches_value(&value))
            }
            EntryFormat::Toml => toml_config(bytes)
                .is_ok_and(|(_, config)| self.matching_toml_block(&config).is_some()),
        }
    }

    /// Returns the text left after removing the entry and a flag that is `true` if none of the
    /// person's content remains. Returns `None` if the entry is missing, has changed or cannot be
    /// removed without changing other settings.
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
                // If the CLI reformatted the table, fall back to removing it by key.
                let rest = without_block(text, self.table, &block)
                    .or_else(|| without_table(text, self.table))?;
                let empty = rest.trim().is_empty();
                lacks_only(&rest, config, self.table).then_some((rest, empty))
            }
        }
    }

    /// The text of whichever of this home's entries the file holds, even if the CLI reformatted it.
    fn matching_toml_block(&self, config: &toml::Table) -> Option<String> {
        let theirs = table_in(config, self.table)?;
        std::iter::once(&self.value)
            .chain(&self.previous)
            .map(|value| self.toml_block(value))
            .find(|block| {
                block
                    .parse::<toml::Table>()
                    .ok()
                    .as_ref()
                    .and_then(|ours| table_in(ours, self.table))
                    == Some(theirs)
            })
    }

    /// The TOML table of `value`, as Facade appends it: its header, then a line for each value.
    fn toml_block(&self, value: &Value) -> String {
        let mut block = format!("[{}]\n", dotted(self.table));
        for (key, value) in members(value) {
            block.push_str(&format!("{} = {}\n", toml_key(key), inline_value(value)));
        }
        block
    }
}

// Keep the diagnostic form of a project entry independent of its launch messages.
impl std::fmt::Debug for ProjectEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProjectEntry")
            .field("file", &self.file)
            .field("format", &self.format)
            .field("value", &self.value)
            .field("previous", &self.previous)
            .field("session_hook", &self.is_session_hook())
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
struct ProfileTexts {
    conflict: &'static str,
    note: &'static str,
}

/// How a project file holds the entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryFormat {
    /// `mcpServers.facade` in a file holding one plain JSON object, written back whole.
    Json,
    /// An entire JSON file owned by Facade, recognized by its value (SEC-42).
    Whole,
    /// A table where the CLI's driver places it, such as `[mcp_servers.facade]`, appended to a TOML
    /// file as a block of text. The entry is the table of Facade's values however the file lays it
    /// out, as the CLI may save the file again in a layout of its own while runs use it (SEC-42).
    /// If the table still matches the original text, Facade Framework removes the block it
    /// appended. Otherwise it removes the table by key, along with any comments immediately above
    /// it. In that case, the other settings keep their layout, but files with mixed `\n` and `\r\n`
    /// line endings use `\n` outside strings.
    Toml,
}

/// What a run takes out of its launch where its project entry cannot be added as it starts. The
/// run keeps it from its composition on, as a start does not know the CLI.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Withdrawal {
    /// The arguments that select a profile that only the entry supplies, which also has the CLI
    /// report its session. None where the CLI starts the same without the entry.
    args: Option<Vec<String>>,
}

impl Withdrawal {
    /// What a run with `entry` would take out.
    pub fn of(entry: &ProjectEntry) -> Self {
        Self {
            args: entry.selection.clone(),
        }
    }

    /// Takes the run's credential and folder out of `env` (SEC-42) and, for a CLI that selects the
    /// entry's profile, the selection out of `args` (START-36). Returns whether that CLI now starts
    /// without its profile, so that it reports no session and its shown command changes.
    pub fn apply(&self, args: &mut Vec<String>, env: &mut Env) -> bool {
        remove_env_var(env, RUN_TOKEN);
        remove_env_var(env, RUN_FOLDER);
        let Some(selection) = &self.args else {
            return false;
        };
        if !selection.is_empty()
            && let Some(at) = (args.windows(selection.len())).position(|words| words == selection)
        {
            args.drain(at..at + selection.len());
        }
        true
    }
}

/// SEC-21, SEC-43: a Windows relay validates the credential before connecting. Older entries
/// use PowerShell for the same gate and may still be in use by agents in the project.
///
/// `entry` makes the CLI's entry of a server and the home that it names (START-67). It is given
/// None for the entries of 0.1.1 and earlier, which named none.
pub fn shared_entry(
    program: &str,
    home: &str,
    entry: impl Fn(Value, Option<&str>) -> ProjectEntry,
) -> ProjectEntry {
    let (command, args) = launcher(program);
    let shell = json!({ "command": command, "args": args });
    let direct = json!({ "command": program, "args": ["--run-credential-from-env"] });
    let named = |server: &Value| {
        let mut server = server.clone();
        server["env"] = json!({ "FACADE_HOME": home });
        entry(server, Some(home))
    };
    match SYSTEM {
        System::Unix => named(&shell).or_earlier([entry(shell, None)]),
        System::Windows => named(&direct).or_earlier([entry(direct, None), entry(shell, None)]),
    }
}

/// The `entry`, where the runs in `cwd` can have it as its file is now, or why they cannot.
/// MCP wiring checks this as it composes a launch, so that a refusal leaves the run without
/// tools and says why; the daemon adds the entry as the run starts.
pub fn check_entry(entry: ProjectEntry, cwd: &Path) -> Result<ProjectEntry, String> {
    let file = cwd.join(&entry.file);
    entry.check_links(&file)?;
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(format!("Could not read {}: {error}", file.display())),
    };
    entry.add(&file, bytes.as_deref())?;
    Ok(entry)
}

/// See [`Tools::recover`].
pub fn recover(
    cli: &Cli,
    run: Option<&Path>,
    program: &str,
    host: HookHost<'_>,
) -> RecoveredProject {
    (cli.driver()).recover(cli.profile(), run, program, host)
}

impl Catalog {
    /// The CLI whose project server a session of `guest` can use as a Guest.
    pub fn project_host(&self, guest: &str) -> Option<&Cli> {
        (self.clis().iter().copied())
            .find(|cli| cli.profile().tools.project_guest.as_deref() == Some(guest))
    }
}

impl Cli {
    /// See [`Tools::on_hook`].
    pub fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
        self.driver().on_hook(hook)
    }

    /// Calls [`Tools::relay_owner`] on the CLI's driver. This call blocks.
    pub fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        self.driver().relay_owner(relay)
    }

    /// Whether the CLI gets the managed instructions through its own channel, so that the MCP
    /// server leaves them out.
    pub fn instructs_by_hook(&self) -> bool {
        self.profile().tools.managed_instructions_from_hook
    }

    /// Whether the CLI starts the relay at launch and defers requesting the tool list until the
    /// model first needs a Facade Framework tool. If so, Facade Framework treats the tools as
    /// available as soon as the relay answers `initialize` (START-46).
    pub fn defers_tool_list(&self) -> bool {
        self.profile().tools.deferred_tool_list
    }

    /// What a person types in the CLI to reload its MCP servers, where it has such a command.
    pub fn reconnect_command(&self) -> Option<&str> {
        self.profile().tools.reconnect_command.as_deref()
    }

    /// Returns the warning from [`Tools::guest_warning`] for `project` and the run's Facade home
    /// `home`. This call blocks.
    pub fn guest_warning(&self, project: &Path, home: &Path) -> Option<String> {
        self.driver().guest_warning(project, home)
    }
}

/// Each project with a record, and the CLI whose record it is ([`Tools::placed_projects`]).
pub fn placed_projects<'a>(catalog: &'a Catalog, records: &Path) -> Vec<(&'a Cli, PathBuf)> {
    (catalog.clis().iter().copied())
        .flat_map(|cli| {
            let projects = cli.driver().placed_projects(records).into_iter();
            projects.map(move |project| (cli, project))
        })
        .collect()
}

/// See [`Tools::retire_placed`].
pub fn retire_placed(cli: &Cli, records: &Path, project: &Path) -> Result<Option<String>, String> {
    cli.driver().retire_placed(records, project)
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

/// The value at `table`, its keys outermost first, in the TOML `config`.
fn table_in<'a>(config: &'a toml::Table, table: &[&str]) -> Option<&'a toml::Value> {
    let (first, rest) = table.split_first()?;
    rest.iter()
        .try_fold(config.get(*first)?, |value, key| value.get(*key))
}

/// Removes `block` and its preceding blank line if the table at `table` still has the exact text
/// Facade Framework appended. Returns `None` if the text differs. The parser locates the table
/// because a string elsewhere in the file can contain the same text.
fn without_block(text: &str, table: &[&str], block: &str) -> Option<String> {
    let document = toml_edit::Document::parse(text).ok()?;
    let item = (table.iter()).try_fold(document.as_item(), |item, key| item.get(*key))?;
    let (before, rest) = text.split_at_checked(item.span()?.start)?;
    let after = rest.strip_prefix(block)?;
    let before = before
        .strip_suffix('\n')
        .filter(|kept| kept.ends_with('\n'))
        .unwrap_or(before);
    Some(format!("{before}{after}"))
}

/// Removes the TOML table at `table`, its subtables and the comments immediately above them.
/// Preserves the layout of other settings and the file's line endings if they are consistent.
fn without_table(text: &str, table: &[&str]) -> Option<String> {
    let mut document: toml_edit::DocumentMut = text.parse().ok()?;
    let (key, parents) = table.split_last()?;
    let mut parent = document.as_item_mut();
    for name in parents {
        parent = parent.get_mut(*name)?;
    }
    parent.as_table_like_mut()?.remove(key)?;
    // The TOML serializer uses `\n` outside strings.
    let rest = document.to_string();
    let windows = text.matches("\r\n").count();
    Some(if windows > 0 && windows == text.matches('\n').count() {
        rest.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        rest
    })
}

/// Checks that `rest` contains the same settings as `config` except for the table at `table`. Empty
/// parent tables may remain or disappear. The comparison uses the debug representations of the
/// parsed tables because NaN does not equal itself.
fn lacks_only(rest: &str, mut config: toml::Table, table: &[&str]) -> bool {
    let Ok(mut rest) = rest.parse::<toml::Table>() else {
        return false;
    };
    let gone = table_in(&rest, table).is_none();
    remove_table(&mut rest, table);
    remove_table(&mut config, table);
    gone && format!("{rest:?}") == format!("{config:?}")
}

/// Removes the table at `table` from `config` and any parent tables left empty by its removal.
fn remove_table(config: &mut toml::Table, table: &[&str]) {
    let Some((key, below)) = table.split_first() else {
        return;
    };
    let goes = match config.get_mut(*key) {
        Some(toml::Value::Table(inner)) if !below.is_empty() => {
            remove_table(inner, below);
            inner.is_empty()
        }
        _ => below.is_empty(),
    };
    if goes {
        config.remove(*key);
    }
}

/// The members of the object `value` that TOML can hold: it has no null, so a null is left out.
fn members(value: &Value) -> impl Iterator<Item = (&String, &Value)> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, value)| !value.is_null())
}

/// `key` as a TOML key: bare where TOML allows it, else quoted.
fn toml_key(key: &str) -> String {
    let bare = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if bare {
        key.to_owned()
    } else {
        toml_string(key)
    }
}

/// Formats `table` as a dotted TOML key, starting with the outermost key.
fn dotted(table: &[&str]) -> String {
    let keys: Vec<String> = table.iter().map(|key| toml_key(key)).collect();
    keys.join(".")
}

/// `value` as one inline TOML value: a string, number or boolean, or a list or table of them.
fn inline_value(value: &Value) -> String {
    match value {
        Value::String(text) => toml_string(text),
        Value::Array(items) => {
            let items: Vec<String> = items
                .iter()
                .filter(|item| !item.is_null())
                .map(inline_value)
                .collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(_) => {
            let pairs: Vec<String> = members(value)
                .map(|(key, value)| format!("{} = {}", toml_key(key), inline_value(value)))
                .collect();
            if pairs.is_empty() {
                "{}".to_owned()
            } else {
                format!("{{ {} }}", pairs.join(", "))
            }
        }
        // Numbers and booleans read alike in JSON and TOML; the callers leave nulls out.
        other => other.to_string(),
    }
}

/// Explains why Facade Framework cannot add the table at `table` when a parent table is inline.
fn closed(table: &[&str]) -> String {
    let above = dotted(table.split_last().map_or(&[], |(_, above)| above));
    // "MCP" is read letter by letter.
    let vowel = above.starts_with(['a', 'e', 'i', 'o', 'u']) || above.starts_with("mcp");
    let article = if vowel { "an" } else { "a" };
    format!("has {article} {above} structure that Facade Framework cannot extend")
}

/// Explains why an existing `facade` entry prevents this installation from adding its own.
fn foreign() -> String {
    format!("defines a {SERVER} server that does not match this Facade Framework installation")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::history::{History, SavedSession};
    use crate::interface::launch::{Launch, LaunchPlan, Run};
    use crate::interface::reading::Reading;
    use crate::interface::session::Session;
    use crate::interface::{Program, Registration};
    use crate::test_support::{catalog, profile_json, rule_only};

    /// The table of the tests' TOML entries, where Grok Build places its own.
    const TABLE: &[&str] = &["mcp_servers", "facade"];

    const FORMATS: [(EntryFormat, &str); 2] = [
        (EntryFormat::Json, ".cli/mcp.json"),
        (EntryFormat::Toml, ".cli/config.toml"),
    ];

    fn entry(format: EntryFormat, file: &str) -> ProjectEntry {
        let server =
            json!({ "command": "/bin/sh", "args": ["-c", "launcher \"x\"", "facade-mcp"] });
        match format {
            EntryFormat::Json => ProjectEntry::json(file, server),
            EntryFormat::Toml => ProjectEntry::toml(file, TABLE, server),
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

    /// Fails to retire anything, in its own name.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Failing {
        name: String,
    }

    impl Program for Failing {}

    impl Session for Failing {
        fn history(&self, _: &History) -> Result<Vec<SavedSession>, ErrorBody> {
            Ok(Vec::new())
        }
    }

    impl Reading for Failing {}

    impl Launch for Failing {
        fn prepare(&self, _: &Run, _: &mut LaunchPlan) -> Result<(), ErrorBody> {
            Ok(())
        }
    }

    impl Tools for Failing {
        fn placed_projects(&self, records: &Path) -> Vec<PathBuf> {
            vec![records.join(&self.name)]
        }

        fn retire_placed(&self, _: &Path, _: &Path) -> Result<Option<String>, String> {
            Err(format!("{} project", self.name))
        }
    }

    /// Checks that, by default, a relay without a run credential does not belong to the run even if
    /// the CLI starts it directly (SEC-25).
    #[test]
    fn a_relay_without_a_run_credential_is_not_the_run_s_by_default() {
        let process = |pid| ProcessIdentity {
            pid,
            birth: "1".into(),
        };
        let relay = NativeRelay {
            helpers: &[],
            cli: &process(1),
            relay: &process(9),
            folder: Path::new("/work"),
            session: None,
            meta: None,
        };
        let catalog = catalog(&[("plain", json!({}))]);
        let owner = catalog.get("plain").unwrap().unwrap().relay_owner(&relay);
        assert_eq!(owner, Ok(RelayOwner::Other));
    }

    /// In each format, the entry goes into a file beside the person's content and comes out of it
    /// as it went in; an entry of the same values is this home's; a server of the person's own, or
    /// a file Facade could not add to, keeps it out.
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

    /// START-39, STORE-16. If the file lists no servers or has no matching entry for this
    /// installation, `is_in` returns `false` and `take_out` returns `None`.
    #[test]
    fn a_file_without_the_entry_holds_none() {
        for (format, name) in FORMATS {
            let entry = entry(format, name);
            let without: &[&str] = match format {
                EntryFormat::Json => &[
                    "{}",
                    "{\"note\":\"mine\"}",
                    "{\"mcpServers\":{}}",
                    "{\"mcpServers\":[]}",
                ],
                EntryFormat::Toml => &[
                    "",
                    "model = \"m\"\n",
                    "[mcp_servers]\n",
                    "mcp_servers = 1\n",
                ],
                EntryFormat::Whole => unreachable!("use the whole-file fixture"),
            };
            for text in without.iter().copied().chain([theirs(format)]) {
                assert!(!entry.is_in(text.as_bytes()), "{format:?}: {text}");
                assert_eq!(entry.take_out(text.as_bytes()), None, "{format:?}: {text}");
            }
        }
    }

    /// SEC-42: a whole-file entry matches by value and a different file stays in place.
    #[test]
    fn a_whole_entry_matches_its_json_value() {
        let file = Path::new(".cli/agents/facade.json");
        let entry = ProjectEntry::profile(
            file,
            json!({ "name": "facade", "description": "Facade" }),
            "is another profile",
            "Added the profile.",
        );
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
            why.contains("is another profile")
                && why.contains("Facade Framework tools are unavailable")
        );
    }

    /// An entry holds the values its driver gives and adds no variable of its own: a CLI that
    /// passes a project server only the variables its table lists gives references to its own, as
    /// Grok Build does, and a CLI that passes its environment on gives none, as Devin does.
    #[test]
    fn an_entry_adds_no_variable_its_driver_does_not_give() {
        let toml = entry(EntryFormat::Toml, ".cli/config.toml");
        let text = toml.add(Path::new("f"), None).unwrap().unwrap();
        let table: toml::Table = text.parse().unwrap();
        assert!(
            table["mcp_servers"]["facade"].get("env").is_none(),
            "{text}"
        );
        let json = entry(EntryFormat::Json, ".cli/mcp.json");
        let text = json.add(Path::new("f"), None).unwrap().unwrap();
        let config: Value = serde_json::from_str(&text).unwrap();
        assert!(
            config["mcpServers"]["facade"].get("env").is_none(),
            "{text}"
        );
    }

    /// A TOML entry is the table its driver places, as deep in the file as the driver says: a
    /// header, then a line for each value in its order, recognized by its values however the CLI
    /// saves the file again, and taken out whole.
    #[test]
    fn a_toml_entry_is_the_table_its_driver_places() {
        let file = Path::new(".cli/config.toml");
        let server = json!({
            "command": "facade-mcp",
            "args": ["--x", "a \"b\""],
            "env": { "A": "${A}", "B C": "x" },
        });
        let entry = ProjectEntry::toml(file, &["tools", "servers", "facade"], server);
        assert_eq!(
            entry.add(file, None),
            Ok(Some(
                "[tools.servers.facade]\ncommand = \"facade-mcp\"\n\
                 args = [\"--x\", \"a \\\"b\\\"\"]\nenv = { A = \"${A}\", \"B C\" = \"x\" }\n"
                    .to_owned()
            ))
        );
        let theirs = "[tools]\nname = \"mine\"\n";
        let added = entry.add(file, Some(theirs.as_bytes())).unwrap().unwrap();
        assert!(entry.is_in(added.as_bytes()), "{added}");
        assert_eq!(
            entry.take_out(added.as_bytes()),
            Some((theirs.to_owned(), false))
        );
        let inline = entry
            .add(file, Some("tools = {}\n".as_bytes()))
            .unwrap_err();
        assert!(
            inline.contains("has a tools.servers structure that Facade Framework cannot extend"),
            "{inline}"
        );
        let saved = "[tools]\nname = \"mine\"\n\n[tools.servers.facade]\ncommand = \"facade-mcp\"\n\
                     args = [\"--x\", 'a \"b\"']\n\n[tools.servers.facade.env]\nA = \"${A}\"\n\
                     \"B C\" = \"x\"\n";
        assert!(entry.is_in(saved.as_bytes()), "{saved}");
        assert_eq!(
            entry.take_out(saved.as_bytes()),
            Some((theirs.to_owned(), false))
        );
    }

    /// SEC-42. Cleanup removes Facade Framework's table and preserves a copy of its text inside a
    /// string, even if the CLI reordered the keys. This holds for both LF and CRLF line endings.
    #[test]
    fn a_toml_entry_comes_out_from_its_own_place_beside_text_that_repeats_it() {
        let entry = entry(EntryFormat::Toml, ".cli/config.toml");
        let block = entry.add(Path::new("f"), None).unwrap().unwrap();
        let mut lines: Vec<_> = block.lines().collect();
        lines[1..].reverse();
        let saved_again = format!("{}\n", lines.join("\n"));
        let notes = format!("[notes]\nexample = '''\n{block}'''\n");
        for table in [block, saved_again] {
            for (text, rest) in [
                (format!("{table}\n{notes}"), format!("\n{notes}")),
                (format!("{notes}\n{table}"), notes.clone()),
                (
                    format!("{notes}\n{table}\n[after]\nx = 1\n"),
                    format!("{notes}\n[after]\nx = 1\n"),
                ),
            ] {
                for (text, rest) in [
                    (text.replace('\n', "\r\n"), rest.replace('\n', "\r\n")),
                    (text, rest),
                ] {
                    assert!(entry.is_in(text.as_bytes()), "{text}");
                    assert_eq!(entry.take_out(text.as_bytes()), Some((rest, false)));
                }
            }
        }
    }

    /// A TOML file without a final line break keeps its last line as it was when the entry goes.
    #[test]
    fn a_toml_entry_comes_out_of_a_file_without_a_final_line_break() {
        let entry = entry(EntryFormat::Toml, ".cli/config.toml");
        let file = Path::new(".cli/config.toml");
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

    /// A CLI may save its settings to the same file as the project's, as in a run in the home
    /// folder, laying the whole file out again: here with a setting of its own above Facade's
    /// table and the environment as a table of its own. The table is still this home's entry,
    /// which a later run shares, and only it comes out; the rest stays as the CLI saved it
    /// (SEC-42).
    #[test]
    fn a_toml_entry_the_cli_saved_in_its_own_layout_is_still_facade_s() {
        let script = "token=$FACADE_RUN_TOKEN\nunset FACADE_RUN_TOKEN\n\
            if [ -n \"$token\" ]; then exec \"$1\" --run-credential \"$token\"; fi\nexec \"$1\"";
        let relay = "/home/me/.facade/framework/bin/facade-mcp";
        let entry = ProjectEntry::toml(
            ".cli/config.toml",
            TABLE,
            json!({
                "command": "/bin/sh",
                "args": ["-c", script, "facade-mcp", relay],
                "env": {
                    "FACADE_RUN_TOKEN": "${FACADE_RUN_TOKEN}",
                    "FACADE_HOME": "${FACADE_HOME}",
                },
            }),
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
        let file = Path::new(".cli/config.toml");
        for (saved, rest) in [
            (format!("{theirs}\n{facade}"), theirs.to_string()),
            // A server of the person's after it stays too.
            (
                format!("{theirs}\n{facade}\n{db}"),
                format!("{theirs}\n{db}"),
            ),
        ] {
            assert!(!saved.contains(&entry.toml_block(&entry.value)), "{saved}");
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

    #[test]
    fn a_run_without_its_project_entry_drops_the_credential_and_its_selection() {
        let server = || json!({ "command": "relay" });
        let words = ["--agent", "own", "--agent", "shared", "-v"].map(String::from);
        for (entry, changed, left) in [
            (ProjectEntry::json("f", server()), false, words.to_vec()),
            (
                ProjectEntry::json("f", server())
                    .selected_by(["--agent", "shared"].map(String::from).to_vec()),
                true,
                ["--agent", "own", "-v"].map(String::from).to_vec(),
            ),
        ] {
            let mut args = words.to_vec();
            let mut env = Env::from([RUN_TOKEN, RUN_FOLDER].map(|name| (name.into(), "x".into())));
            assert_eq!(Withdrawal::of(&entry).apply(&mut args, &mut env), changed);
            assert_eq!(args, left);
            assert!(env.is_empty());
        }
    }

    #[test]
    fn one_cli_s_failure_leaves_the_others_their_turn() {
        let more = |order: u32| json!({ "catalog": { "order": order } });
        let failing = |name: &'static str, order: u32| {
            let mut json = profile_json(name, &more(order));
            json["own"] = json!({ "name": name });
            Registration::new::<Failing>(name, json.to_string().leak())
        };
        let plain = profile_json("plain", &more(2)).to_string().leak();
        let registrations = vec![
            failing("one", 1),
            rule_only("plain", plain),
            failing("two", 3),
        ];
        let catalog = Catalog::new(registrations.leak());
        let cli = |name| catalog.get(name).unwrap().unwrap();
        let (run, records) = (Path::new("run"), Path::new("records"));

        let projects: Vec<_> = placed_projects(&catalog, records)
            .into_iter()
            .map(|(cli, project)| (cli.name(), project))
            .collect();
        assert_eq!(
            projects,
            [("one", records.join("one")), ("two", records.join("two"))]
        );
        assert_eq!(
            retire_placed(cli("two"), records, run),
            Err("two project".into())
        );
        assert_eq!(retire_placed(cli("plain"), records, run), Ok(None));
    }
}
