//! What Facade Framework knows about each CLI it starts by name. Each CLI has a rule file in `framework/rules/`,
//! built into the program and checked as it is read: the program to run and how it reads its
//! arguments, how its session is reported and resumed, how its screen draws its message input and
//! takes a paste, what its screen shows of its state where its own reports do not say it, and how
//! Facade Framework's tools and hooks enter it.
//!
//! A rule's exact name, such as `claude`, selects that rule. Any other word, a path such as
//! `/opt/bin/claude` included, is a program without a rule.

pub mod args;
mod command_line;
mod compose;
mod config_dirs;
mod dialogs;
mod formats;
pub mod input_box;
mod sessions;
mod state;
mod wiring;
mod wrappers;

use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::time::Duration;
use unicode_segmentation::UnicodeSegmentation;

use facade_base::system::{SYSTEM, System};
use facade_base::terminal::KeyRecord;
use regex::Regex;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};

use dialogs::Dialogs;

pub use command_line::{Choices, TrustQuestion, YoloRule, entries};
pub use compose::{
    CommandLine, LaunchChecks, LaunchOrigin, LaunchPolicy, resume_managed_launch_command,
    start_managed_launch_command,
};
pub use dialogs::{dialog_row, read_wait, wait_kind};
pub use formats::shell_word;
pub use sessions::{
    Reported, SESSION_FILE, SESSION_VARIABLES, SavedSession, SessionFile, WriteFailure,
    is_session_variable, list_sessions, live_mcp_session_matches, parse_session_id,
    read_session_file, run_folder, session_evidence, session_for_id, session_from_hook,
    session_from_prompt, session_from_title, session_variable, write_session_file,
};
pub use state::{ScreenState, data::*, read_state, still_starting};
pub use wiring::MuseEffort;
pub use wiring::{
    AGY_PLUGIN_ROOT, EntryFormat, INSTRUCTIONS_FILE, PLUGIN_FOLDER, PLUGIN_MEMBERS, ProjectEntry,
    SKILL_FILE, Server, SessionReport, Tools, guest_entry_serves_run, hook, isolate_agy_plugin,
    managed_cli_for_project_guest, plugin_files, project_entry, project_guest_reply,
    restore_config_environment, session_project_entry, uses_folder_plugin,
};
pub use wrappers::direct_command;

/// The argument that precedes the credential for a managed run's MCP relay.
pub const RUN_CREDENTIAL_ARG: &str = "--run-credential";

/// The MCP server for one managed run, with the relay's arguments kept separately
/// from the CLI's arguments and environment.
#[derive(Clone, Copy)]
pub struct ManagedServer<'a> {
    pub server: Server<'a>,
    pub args: &'a [String],
}

// SET-6. FILES and TEST_FILES are in display order.
include!(concat!(env!("OUT_DIR"), "/catalog.rs"));

/// One CLI's rule: one rule file, read and checked.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// The CLI's name, which is its rule file's name too.
    pub cli: String,
    // build.rs consumes these fields. Keep denying unknown keys without storing them.
    #[serde(rename = "order")]
    _order: serde::de::IgnoredAny,
    #[serde(default, rename = "test_only")]
    _test_only: serde::de::IgnoredAny,
    /// The name people know the CLI by, such as `Claude Code`.
    pub display_name: String,
    /// The program's file name, found on the `PATH` the CLI starts with.
    pub program: String,
    /// What every command line of the CLI adds.
    #[serde(default)]
    pub launch: CommandLineRule,
    /// How the CLI reads its arguments, which of them Facade Framework sets or decides itself, and
    /// which a managed run cannot take: what an entry's `args` cannot hold (SET-11).
    pub arguments: args::ArgsGrammar,
    /// The arguments that give the CLI a model and an effort (SET-12). A CLI that names none
    /// takes neither from Facade Framework.
    #[serde(default)]
    pub choices: Choices,
    #[serde(default)]
    waits: Vec<dialogs::Wait>,
    sign_in: Option<dialogs::SignIn>,
    /// The keyboard instructions and notices of the CLI's other dialogs (MSG-59).
    #[serde(default)]
    dialogs: Dialogs,
    #[serde(default)]
    pub paste: PasteRule,
    pub session: SessionRule,
    /// How Facade Framework reads the CLI's state from its screen or a report's words.
    #[serde(default)]
    pub status: Option<StateRule>,
    /// Tools the CLI downloads at startup if they are missing. During a download, the CLI can show
    /// the message input and report Idle even though pressing Enter only puts the line back in the
    /// input (MSG-28).
    #[serde(default)]
    pub provisioning: Vec<Provisioning>,
    /// The status glyph the CLI puts before its terminal title and leaves out when the terminal takes its reports.
    #[serde(default)]
    pub status_glyph: Option<StatusGlyph>,
    /// What a run's start types so that the CLI starts Facade Framework's tools before its first turn, for a
    /// CLI that starts a folder's servers only with its first turn or its panel of MCP servers
    /// (START-42, START-47).
    #[serde(default)]
    pub ready_tools: Option<ReadyTools>,
    /// What the CLI's MCP client does that Facade Framework's MCP server answers to.
    #[serde(default)]
    pub mcp: McpRule,
    /// The CLI's work options for YOLO and its startup options for agent starts with YOLO.
    #[serde(default)]
    pub yolo: YoloRule,
    /// What typing into the CLI needs where it reads console input records, as Codex and Muse Code
    /// do on Windows (MSG-34). See [`console_typing`].
    #[serde(default)]
    pub console: Option<ConsoleRule>,
}

/// What a CLI's MCP client does that Facade Framework's MCP server answers to. It lives in the rule so that
/// the MCP server names no CLI.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpRule {
    /// The children from the managed process to the relay's parent, in order. An empty
    /// chain means the managed process starts the relay itself.
    #[serde(default)]
    pub native_relay_chain: Option<Vec<NativeRelayHost>>,
    /// The CLI initializes its managed relay at startup and lists tools on its first turn.
    #[serde(default)]
    pub deferred_tool_list: bool,
    /// The `_meta` key in which a tool call names its session, for a CLI whose one MCP server
    /// serves many sessions. A CLI that starts an MCP server for each session names it in the
    /// server's environment instead.
    #[serde(default)]
    pub session_meta_key: Option<String>,
    /// A variable the CLI supplies to each of its stdio servers for the server's own session.
    #[serde(default)]
    pub session_env_key: Option<String>,
    /// The CLI supplies managed instructions through its own channel.
    #[serde(default)]
    pub managed_instructions_from_hook: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeRelayHost {
    /// The helper runs the same executable as the managed process.
    ManagedExecutable,
    /// The helper runs this executable name, as read from its loaded image.
    Executable(String),
}

/// What a run's start types to ready the CLI's tools: `text` once the input first reads empty,
/// Enter once the input shows it alone, then `close` once the open panel shows the tools `ready`.
/// The startup allowance bounds the waits for these frames. Patterns match a screen line without
/// its trailing spaces.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadyTools {
    /// The command that opens the CLI's panel of MCP servers, which starts them.
    pub text: String,
    /// A line that shows `text` alone in the input.
    pub typed: Pattern,
    /// A line that shows Facade Framework's MCP server ready.
    pub ready: Pattern,
    /// A line that shows the panel open.
    pub opened: Pattern,
    /// The key that closes the panel.
    pub close: String,
}

/// What typing into a CLI that reads console input records needs: a wait before submission for each
/// character typed, and characters above U+FFFF sent as key-down records.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsoleRule {
    /// The wait before submission, in milliseconds, for each UTF-16 code unit of the text typed.
    pub per_char_ms: u64,
    /// Characters above U+FFFF go as win32-input-mode key-down records: the CLI loses them
    /// otherwise.
    pub records_above_bmp: bool,
    /// The key that puts a line break in the CLI's input. A message's line breaks go as that key
    /// where the CLI submits on Enter and tells a pasted Enter from a typed one only by time.
    #[serde(default)]
    line_break: Option<LineBreakKey>,
    /// The key pressed after the text and before Enter, for a CLI that holds fast typing as a
    /// paste burst until a key that types no character ends it, and takes an Enter during the
    /// burst as a line break.
    #[serde(default)]
    burst_end_key: Option<BurstEndKey>,
    /// The CLI draws an emoji that U+FE0F makes a color emoji as one column wide: it writes the
    /// emoji and then its second column without moving the cursor. Its screen then also clears a
    /// character left after such an emoji and keeps a flag's two letters in one cell (TERM-45).
    #[serde(default)]
    narrow_selector: bool,
}

/// A key that types no character, which ends a CLI's paste burst.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum BurstEndKey {
    Right,
}

impl BurstEndKey {
    fn record(self) -> KeyRecord {
        match self {
            Self::Right => KeyRecord::RIGHT,
        }
    }
}

/// A key that puts a line break in a CLI's input.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum LineBreakKey {
    ShiftEnter,
    AltEnter,
}

impl LineBreakKey {
    fn record(self) -> KeyRecord {
        match self {
            Self::ShiftEnter => KeyRecord::SHIFT_ENTER,
            Self::AltEnter => KeyRecord::ALT_ENTER,
        }
    }
}

/// How the typist types into a CLI on Windows: where it reads console input records, or where it
/// turns on win32-input-mode itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConsoleTyping {
    /// The wait before submission for each UTF-16 code unit of the text typed.
    pub per_char: Duration,
    /// Characters above U+FFFF go as key-down records
    /// ([`facade_base::terminal::key_down_records`]).
    pub records_above_bmp: bool,
    /// The key a line break goes as, pressed, for a CLI whose Enter submits.
    pub line_break: Option<KeyRecord>,
    /// The key pressed after the text, which ends the CLI's paste burst before Enter.
    pub burst_end_key: Option<KeyRecord>,
    /// The whole paste, its brackets and line breaks too, goes as key-down records, for a CLI that
    /// turns on win32-input-mode itself. Keys go as they would without it (MSG-33).
    pub key_records: bool,
}

/// In a measurement build, the wait before Enter, in milliseconds, that replaces the rule's
/// `enter_ms` for CLI `cli`: the number in `<FACADE_HOME>/perf/enter-ms-<cli>`, else the one in
/// `<FACADE_HOME>/perf/enter-ms`. None where neither file holds a number, and in every other
/// build.
pub fn perf_enter_ms(cli: &str) -> Option<u64> {
    #[cfg(feature = "perf")]
    {
        let folder = facade_base::paths::facade_home().ok()?.join("perf");
        perf_wait_ms(&folder, "enter-ms", cli)
    }
    #[cfg(not(feature = "perf"))]
    {
        let _ = cli;
        None
    }
}

/// The measurement build's per-line wait in milliseconds, read from `perf/line-ms-<cli>`
/// or `perf/line-ms` in the Facade home.
#[cfg(feature = "perf")]
pub fn perf_line_ms(cli: &str) -> Option<u64> {
    let folder = facade_base::paths::facade_home().ok()?.join("perf");
    perf_wait_ms(&folder, "line-ms", cli)
}

#[cfg(feature = "perf")]
fn perf_wait_ms(folder: &std::path::Path, setting: &str, cli: &str) -> Option<u64> {
    let read = |name: &str| -> Option<u64> {
        std::fs::read_to_string(folder.join(name))
            .ok()?
            .trim()
            .parse()
            .ok()
    };
    read(&format!("{setting}-{cli}")).or_else(|| read(setting))
}

/// How to type into `rule`'s CLI where it reads console input records: Some only on Windows, for a
/// rule with a `console` section. Elsewhere the CLI reads the terminal's bytes and needs nothing
/// more.
pub fn console_typing(rule: &Rule) -> Option<ConsoleTyping> {
    console_typing_on(rule, SYSTEM == System::Windows)
}

/// Whether CLIs draw through a Windows console here, which the readings that depend on it take as
/// an argument, so that a test can give either answer.
pub fn on_windows() -> bool {
    SYSTEM == System::Windows
}

/// Whether the screen of `rule`'s CLI on this system counts columns as the CLI does: U+FE0F
/// narrow, the cell after such an emoji cleared and a flag in one cell (TERM-45).
pub fn narrows_selector(rule: &Rule) -> bool {
    narrows_selector_on(rule, SYSTEM == System::Windows)
}

/// [`narrows_selector`] as on Windows when `windows`, else as on other systems.
pub fn narrows_selector_on(rule: &Rule, windows: bool) -> bool {
    windows
        && rule
            .console
            .as_ref()
            .is_some_and(|console| console.narrow_selector)
}

/// [`console_typing`] as on Windows when `windows`, else as on other systems.
pub fn console_typing_on(rule: &Rule, windows: bool) -> Option<ConsoleTyping> {
    let console = rule.console.as_ref().filter(|_| windows)?;
    Some(ConsoleTyping {
        per_char: Duration::from_millis(console.per_char_ms),
        records_above_bmp: console.records_above_bmp,
        line_break: console.line_break.map(LineBreakKey::record),
        burst_end_key: perf_burst_end_key(&rule.cli)
            .unwrap_or(console.burst_end_key)
            .map(BurstEndKey::record),
        key_records: false,
    })
}

/// Whether a message to `rule`'s CLI goes without the whitespace that ends it, where that
/// whitespace holds a line break: only on Windows, for a rule that has a `console` section or whose
/// `paste` section sets `drop_final_breaks_on_windows` (MSG-33).
pub fn drops_final_breaks(rule: &Rule) -> bool {
    drops_final_breaks_on(rule, SYSTEM == System::Windows)
}

/// [`drops_final_breaks`] as on Windows when `windows`, else as on other systems.
pub fn drops_final_breaks_on(rule: &Rule, windows: bool) -> bool {
    windows && (rule.console.is_some() || rule.paste.drop_final_breaks_on_windows)
}

/// How to type into `rule`'s CLI where it turns on win32-input-mode itself and keeps a bracketed
/// paste's content as it arrives: Some only on Windows, for a rule whose `paste` section sets
/// `key_records_on_windows`. The whole paste goes as key-down records, with no wait for each
/// character, and keys go as before (MSG-33).
pub fn key_records_typing(rule: &Rule) -> Option<ConsoleTyping> {
    key_records_typing_on(rule, SYSTEM == System::Windows)
}

/// [`key_records_typing`] as on Windows when `windows`, else as on other systems.
pub fn key_records_typing_on(rule: &Rule, windows: bool) -> Option<ConsoleTyping> {
    (windows && rule.paste.key_records_on_windows).then_some(ConsoleTyping {
        per_char: Duration::ZERO,
        records_above_bmp: false,
        line_break: None,
        burst_end_key: None,
        key_records: true,
    })
}

/// In a measurement build, the key that replaces the rule's `burst_end_key` for CLI `cli`:
/// `<FACADE_HOME>/perf/burst-end-key-<cli>` holding `right`, or `none` for no key. None where the
/// file is absent or holds neither, and in every other build.
fn perf_burst_end_key(cli: &str) -> Option<Option<BurstEndKey>> {
    #[cfg(feature = "perf")]
    {
        let folder = facade_base::paths::facade_home().ok()?.join("perf");
        match std::fs::read_to_string(folder.join(format!("burst-end-key-{cli}")))
            .ok()?
            .trim()
        {
            "right" => Some(Some(BurstEndKey::Right)),
            "none" => Some(None),
            _ => None,
        }
    }
    #[cfg(not(feature = "perf"))]
    {
        let _ = cli;
        None
    }
}

/// Paste transport, direct typing cadence and keyboard editing.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasteRule {
    /// Delay for direct typing in milliseconds.
    #[serde(default)]
    pub enter_ms: u64,
    /// How much longer for each line of the message, in milliseconds.
    #[serde(default)]
    pub line_ms: u64,
    /// On Windows the CLI turns on win32-input-mode itself and keeps a bracketed paste's content as
    /// it arrives, so the whole paste goes as key-down records (MSG-33). A CLI with a `console`
    /// section types as that section says.
    #[serde(default)]
    key_records_on_windows: bool,
    /// Whether to remove all trailing whitespace from a message on Windows if that whitespace
    /// includes a line break. The typist already does this for any CLI with a `console` section
    /// (MSG-33).
    #[serde(default)]
    drop_final_breaks_on_windows: bool,
    /// The editor's deletion unit for a literal draft, where it has been established.
    #[serde(default)]
    backspace_unit: Option<BackspaceUnit>,
    /// Characters the editor deletes individually when they end a draft.
    #[serde(default)]
    backspace_single_code_points: Option<Pattern>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum BackspaceUnit {
    CodePoint,
    Grapheme,
    LegacyGrapheme,
}

impl PasteRule {
    /// The prefix one Backspace leaves when the editor's erase unit is known. ASCII has
    /// the same boundary in each unit.
    pub fn after_backspace<'a>(&self, text: &'a str) -> Option<&'a str> {
        let end = if text.is_ascii() {
            text.len().checked_sub(1)
        } else {
            match self.backspace_unit? {
                BackspaceUnit::CodePoint => code_point_backspaces(text).next(),
                unit => self.grapheme_backspaces(text, unit).next(),
            }
        }?;
        Some(&text[..end])
    }

    /// Walks the grapheme boundaries once. Only each cluster's trailing exceptions are split
    /// out as separate keys, before removing the rest of that cluster in one key.
    fn grapheme_backspaces<'a>(
        &'a self,
        text: &'a str,
        unit: BackspaceUnit,
    ) -> impl Iterator<Item = usize> + 'a {
        let singles = self.backspace_single_code_points.as_ref();
        text.grapheme_indices(unit == BackspaceUnit::Grapheme)
            .rev()
            .flat_map(move |(at, mut cluster)| {
                std::iter::from_fn(move || {
                    let (offset, ch) = cluster.char_indices().next_back()?;
                    if singles.is_some_and(|pattern| pattern.is_match(ch.encode_utf8(&mut [0; 4])))
                    {
                        cluster = &cluster[..offset];
                        Some(at + offset)
                    } else {
                        cluster = "";
                        Some(at)
                    }
                })
            })
    }
}

fn code_point_backspaces(text: &str) -> impl Iterator<Item = usize> + '_ {
    text.char_indices().rev().map(|(at, _)| at)
}

/// Delay for direct typing with an explicit Enter. Automatic delivery uses MSG-34.
pub fn settle_time(paste: &PasteRule, text: &str) -> Duration {
    settle_time_with(paste, text, None, None)
}

/// [`settle_time`], with the supplied waits replacing the corresponding rule settings (MSG-34).
pub fn settle_time_with(
    paste: &PasteRule,
    text: &str,
    enter_ms: Option<u64>,
    line_ms: Option<u64>,
) -> Duration {
    Duration::from_millis(
        enter_ms.unwrap_or(paste.enter_ms)
            + line_count(text) as u64 * line_ms.unwrap_or(paste.line_ms),
    )
}

/// Lines end at `\n`, `\r` or `\r\n`.
fn line_count(text: &str) -> usize {
    1 + text.replace("\r\n", "\n").matches(['\n', '\r']).count()
}

/// What every command line of the CLI adds.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandLineRule {
    /// Arguments right after the program.
    #[serde(default)]
    pub args: Vec<String>,
    /// Literal overrides for an unattended run, after the other launch arguments.
    #[serde(default)]
    pub unattended_args: Vec<String>,
    /// The nonpersistent updater switches for unattended starts and resumes.
    #[serde(default)]
    pub agent_env: BTreeMap<String, String>,
    /// Variables every start and resume of the CLI sets for the run alone. Like `agent_env`, a child
    /// launch gets back what they replaced. Grok Build's `GROK_PROMPT_SUGGESTIONS=0` turns off the
    /// suggested prompt it can draw in its empty input box, which reading the screen could take
    /// for a draft and a submitted message could take in.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// How the CLI's session is reported and resumed.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionRule {
    pub capture: Capture,
    /// The arguments that resume a session, before the rule's own arguments; `${session_id}`
    /// stands for its ID.
    #[serde(default)]
    pub resume: Option<Vec<String>>,
    /// The arguments that start a new session with the ID Facade Framework picks, for a CLI whose
    /// session is captured at launch; `${session_id}` stands for the ID.
    #[serde(default)]
    pub new: Option<Vec<String>>,
    /// A stopped managed run can resume only if the CLI has saved the session in its history.
    #[serde(default)]
    pub resume_requires_saved_session: bool,
    /// The CLI's own options that choose a session at start, in every spelling it takes: an
    /// existing session, the most recent, a picker, a fork, a new session's ID, or how the chosen
    /// one goes on (START-64).
    #[serde(default)]
    pub options: Vec<String>,
    /// The CLI's own subcommands that choose a session at start, as Codex's `resume`: the first
    /// argument that is no option's, with the next such argument naming the session (START-64).
    #[serde(default)]
    pub subcommands: Vec<String>,
    /// For a CLI whose session Facade Framework names at launch: options a start may hold only
    /// with a session ID as their value. Without one, as `--continue`, `--fork-session`, a bare
    /// `--resume` or a session's title, Facade Framework cannot tell which session the CLI opens,
    /// and the start is refused (LIFE-48).
    #[serde(default)]
    pub needs_id: Vec<String>,
    /// How the CLI takes a start prompt, which the words saved for a resume leave out (START-64).
    /// Without it, they keep the prompt.
    #[serde(default)]
    pub prompt: args::Prompt,
}

/// How a running CLI reports its session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capture {
    /// The CLI reports the session it selects to the run's session file, through its own
    /// session-start hook, which runs `facade hook session-start`, or through a plugin or extension
    /// of the run's.
    SessionStart,
    /// Facade Framework picks a new session's ID and gives it to the CLI with `session.new`, as
    /// Grok Build's `--session-id`; the run's session file records it at launch.
    Launch,
    /// The CLI does not report its session.
    None,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusGlyph {
    /// The glyph frames shown in turn while the CLI works.
    pub working: Vec<String>,
    /// The glyph shown while it is idle, just done, waits for the person or is in error.
    pub resting: String,
    /// How long each working glyph frame shows.
    pub frame_ms: u64,
}

/// A regular expression of a rule file, compiled as the file is read.
#[derive(Debug)]
pub struct Pattern(Regex);

impl std::ops::Deref for Pattern {
    type Target = Regex;

    fn deref(&self) -> &Regex {
        &self.0
    }
}

impl<'de> Deserialize<'de> for Pattern {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let source = String::deserialize(deserializer)?;
        let regex = Regex::new(&source).map_err(|err| {
            D::Error::custom(format!(
                "{source:?} is not a valid regular expression: {err}"
            ))
        })?;
        Ok(Pattern(regex))
    }
}

impl Rule {
    /// Reads one rule file, `<name>.json`, and checks it. Every problem names the file.
    fn parse(name: &str, text: &str) -> Result<Rule, String> {
        serde_json::from_str::<Rule>(text)
            .map_err(|err| err.to_string())
            .and_then(|rule| rule.problem(name).map_or(Ok(rule), Err))
            .map_err(|err| format!("{name}.json: {err}"))
    }

    /// The first thing wrong with the rule read from `<name>.json`: who it is, then each section
    /// as the file lists them, then how its session is reported and resumed.
    fn problem(&self, name: &str) -> Option<String> {
        let sections = [
            self.identity_problem(name).err(),
            self.waits.iter().find_map(|wait| wait.problem()),
            self.yolo.check().err(),
            self.choices.check().err(),
            self.state_problem().err(),
            self.status_glyph
                .as_ref()
                .and_then(|glyph| glyph.check().err()),
            self.session_problem().err(),
        ];
        sections.into_iter().flatten().next()
    }

    /// The rule's name, program and fixed arguments.
    fn identity_problem(&self, name: &str) -> Result<(), String> {
        let cli = self.cli.as_str();
        if cli != name {
            return Err(format!(
                "cli is {cli:?}; it must be the file's name, {name:?}"
            ));
        }
        if !is_cli_name(cli) {
            return Err(format!(
                "cli {cli:?} must be lowercase letters, digits, and hyphens"
            ));
        }
        let program = self.program.as_str();
        if program.is_empty() || program.contains(['/', '\0']) {
            return Err(format!(
                "program {program:?} must be an executable's file name"
            ));
        }
        match self
            .launch
            .args
            .iter()
            .chain(&self.launch.unattended_args)
            .find(|arg| !is_literal(arg))
        {
            Some(arg) => Err(format!(
                "launch argument {arg:?} must be literal text without NUL"
            )),
            None => Ok(()),
        }
    }

    /// The input layout a screen-based `status` mechanism may need.
    fn state_problem(&self) -> Result<(), String> {
        let Some(state) = &self.status else {
            return Ok(());
        };
        match state {
            StateRule::Composer(_) => Ok(()),
            StateRule::FrameTranscript(transcript) => transcript.check(),
            StateRule::BackgroundCorrection(correction) => correction.check(),
            StateRule::BackgroundReport(_) => Ok(()),
            StateRule::TurnError(error) => error.check(),
        }
    }

    /// A captured session must be resumable, and only a captured one is. Each option that takes the
    /// start prompt is written as the CLI takes it, with its dashes.
    fn session_problem(&self) -> Result<(), String> {
        if let Some(option) = self
            .session
            .prompt
            .options
            .iter()
            .find(|option| !option.starts_with('-'))
        {
            return Err(format!(
                "session.prompt.options {option:?} must be an option, written with its dashes"
            ));
        }
        let resume = self.session.resume.as_deref();
        match self.session.capture {
            Capture::None if resume.is_some() => {
                Err("session.resume needs a captured session".into())
            }
            Capture::None if self.session.new.is_some() => {
                Err("session.new needs a session captured at launch".into())
            }
            Capture::None => Ok(()),
            Capture::Launch => {
                let new = self
                    .session
                    .new
                    .as_deref()
                    .ok_or("a CLI whose session is captured at launch needs session.new")?;
                command_line::check_resume(new).map_err(|_| {
                    "session.new must name ${session_id} exactly once and nothing else to fill in"
                })?;
                let resume =
                    resume.ok_or("a CLI whose session is captured needs session.resume")?;
                command_line::check_resume(resume)
            }
            Capture::SessionStart if self.session.new.is_some() => {
                Err("session.new needs a session captured at launch".into())
            }
            Capture::SessionStart => {
                let resume =
                    resume.ok_or("a CLI whose session is captured needs session.resume")?;
                if wiring::reports_sessions(&self.cli) {
                    command_line::check_resume(resume)
                } else {
                    Err(format!(
                        "Facade cannot have {} report its session",
                        self.cli
                    ))
                }
            }
        }
    }

    /// The arguments that resume `session`, its ID filled in as literal text. None for a CLI whose
    /// sessions Facade Framework does not resume.
    pub fn resume_args(&self, session: &str) -> Option<Vec<String>> {
        let resume = self.session.resume.as_ref()?;
        Some(command_line::resume_args(resume, session))
    }

    /// The words of a start that a resume can replay: `words` without the CLI's own choice of a
    /// session, which a resume makes with `session.resume`, and without the start prompt, which the
    /// session already holds (START-64).
    pub fn replayable(&self, words: &[String]) -> Vec<String> {
        let session = &self.session;
        self.arguments.without(
            words,
            &session.options,
            &session.subcommands,
            &session.prompt,
        )
    }

    /// The first option of `session.needs_id` in `words` without a session ID as its value, as
    /// written: Facade Framework could not tell which session the CLI opens (LIFE-48).
    pub fn untold_session(&self, words: &[String]) -> Option<&str> {
        self.session
            .needs_id
            .iter()
            .flat_map(|option| {
                let found = self.arguments.found(words, option);
                found.into_iter().map(move |found| (found, option.as_str()))
            })
            .filter(|(found, _)| {
                found
                    .value
                    .as_deref()
                    .and_then(sessions::parse_session_id)
                    .is_none()
            })
            .min_by_key(|(found, _)| found.index)
            .map(|(_, option)| option)
    }

    /// The session `words` name with a value given to one of `session.options`, the last one
    /// given, as Grok Build's `--resume <id>` or `-s <id>` (LIFE-48).
    pub fn named_session(&self, words: &[String]) -> Option<String> {
        self.session
            .options
            .iter()
            .flat_map(|option| self.arguments.found(words, option))
            .filter(|found| found.value.is_some())
            .max_by_key(|found| found.index)
            .and_then(|found| found.value)
    }

    /// Takes out of `env`, the environment a run of this CLI started with, what Facade Framework added to
    /// wire it: its session-start hook and Facade Framework's tools. What the person set stays, so an agent
    /// this run starts gets the person's environment without this run's wiring.
    pub fn remove_wiring_environment(&self, env: &mut BTreeMap<String, String>) {
        wiring::remove_wiring_environment(&self.cli, env);
    }
}

/// A rule's name: a lowercase letter, then lowercase letters, digits and hyphens.
fn is_cli_name(cli: &str) -> bool {
    let mut chars = cli.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// An argument Facade Framework passes as it is: no NUL, and nothing to fill in.
fn is_literal(arg: &str) -> bool {
    !arg.contains('\0') && !arg.contains("${")
}

impl StatusGlyph {
    fn check(&self) -> Result<(), String> {
        if self.working.is_empty() || self.working.iter().any(String::is_empty) {
            return Err(
                "status_glyph.working must list at least one glyph frame, each nonempty".into(),
            );
        }
        if self.resting.is_empty() {
            return Err("status_glyph.resting must be a nonempty glyph".into());
        }
        if self.frame_ms == 0 {
            return Err("status_glyph.frame_ms must be positive".into());
        }
        Ok(())
    }
}

/// SET-6. The built-in names available in every build, in display order.
pub fn shipping_clis() -> impl Iterator<Item = &'static str> {
    FILES.iter().map(|(cli, _)| *cli)
}

/// Every rule file of this build.
fn files() -> impl Iterator<Item = (&'static str, &'static str)> {
    FILES.into_iter().chain(TEST_FILES)
}

/// Reads every rule file. A program belongs to one rule at most.
fn read_rules(files: &[(&str, &str)]) -> Result<Vec<Rule>, String> {
    let mut rules: Vec<Rule> = Vec::with_capacity(files.len());
    for (name, text) in files {
        let rule = Rule::parse(name, text)?;
        if rules.iter().any(|earlier| earlier.program == rule.program) {
            return Err(format!(
                "{}.json: program {} belongs to another rule too",
                rule.cli, rule.program
            ));
        }
        rules.push(rule);
    }
    Ok(rules)
}

static RULES: LazyLock<Result<Vec<Rule>, String>> =
    LazyLock::new(|| read_rules(&files().collect::<Vec<_>>()));

/// Every rule, in the order `facade` lists them, or why the rule files could not be read. The
/// tests read every rule file, so no release carries rules that fail them.
pub fn rules() -> Result<&'static [Rule], &'static str> {
    RULES.as_deref().map_err(String::as_str)
}

/// Whether a launch rule can set this exact variable and value.
pub fn is_launch_env_value(name: &str, value: &str) -> bool {
    rules().is_ok_and(|rules| {
        rules.iter().any(|rule| {
            [
                &rule.launch.agent_env,
                &rule.launch.env,
                &rule.yolo.work.env,
                &rule.yolo.startup.env,
            ]
            .iter()
            .any(|env| env.get(name).is_some_and(|generated| generated == value))
        })
    }) || wiring::is_launch_switch(name, value)
}

/// Whether this generated wiring value needs the original user value restored on a child launch.
pub fn is_wiring_env_value(name: &str, value: &str) -> bool {
    wiring::is_wiring_env_value(name, value)
}

/// The rule `name` selects: a rule's exact CLI name, such as `claude`. Any other word, a path
/// included, selects none. A rule's name fails while the rule files cannot be read, so that name
/// never runs as a program without its rule.
pub fn find(name: &str) -> Result<Option<&'static Rule>, String> {
    find_in(rules(), name)
}

fn find_in<'a>(rules: Result<&'a [Rule], &str>, name: &str) -> Result<Option<&'a Rule>, String> {
    let is_rule_name = files().any(|(file, _)| file == name);
    match rules {
        _ if !is_rule_name => Ok(None),
        Ok(rules) => Ok(rules.iter().find(|rule| rule.cli == name)),
        Err(error) => Err(format!("the CLI rules could not be read: {error}")),
    }
}

/// Whether this CLI gets a managed run's instructions through its native wiring.
pub fn managed_instructions_from_hook(cli: &str) -> bool {
    matches!(find(cli), Ok(Some(rule)) if rule.mcp.managed_instructions_from_hook)
}

#[cfg(test)]
pub(crate) mod test_folder {
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};

    /// A folder for one test, `facade-<name>-<process ID>` in the system's temporary folder. It is
    /// empty when made, and it is removed with everything in it when the test ends, so that test
    /// runs leave nothing behind.
    pub(crate) struct TestFolder(PathBuf);

    impl TestFolder {
        pub(crate) fn new(name: &str) -> TestFolder {
            facade_base::test_support::require_isolated_home();
            let path = std::env::temp_dir().join(format!("facade-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            TestFolder(path)
        }
    }

    impl std::ops::Deref for TestFolder {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl AsRef<Path> for TestFolder {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }

    impl AsRef<OsStr> for TestFolder {
        fn as_ref(&self) -> &OsStr {
            self.0.as_os_str()
        }
    }

    impl Drop for TestFolder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Runs `script`, an ES module, with Node, and returns whether it ran: false where this machine
    /// has no Node.
    pub(crate) fn run_with_node(script: &str) -> bool {
        let Ok(output) = std::process::Command::new("node")
            .args(["--input-type=module", "-e", script])
            .output()
        else {
            eprintln!("node is not installed: the plugin and extension code is not run");
            return false;
        };
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        true
    }
}

#[cfg(test)]
#[path = "../../../tests/support/catalog.rs"]
mod catalog;

#[cfg(test)]
fn rule_file(cli: &str) -> &'static str {
    files().find(|(name, _)| *name == cli).unwrap().1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "perf")]
    #[test]
    fn measurement_files_override_the_per_line_settle_time() {
        // MSG-34 uses the measured per-line wait for each line of the draft.
        let folder = test_folder::TestFolder::new("perf-line-wait");
        let paste = PasteRule {
            enter_ms: 80,
            line_ms: 45,
            ..PasteRule::default()
        };
        let settle = || {
            settle_time_with(
                &paste,
                "first\r\nsecond",
                Some(0),
                perf_wait_ms(&folder, "line-ms", "agy"),
            )
        };
        assert_eq!(settle(), Duration::from_millis(90));
        std::fs::write(folder.join("line-ms"), "7\n").unwrap();
        assert_eq!(settle(), Duration::from_millis(14));
        std::fs::write(folder.join("line-ms-agy"), "0\n").unwrap();
        assert_eq!(settle(), Duration::ZERO);
    }

    fn claude() -> String {
        rule_file("claude").to_string()
    }

    fn refusal(name: &str, text: &str) -> String {
        Rule::parse(name, text).expect_err("the rule must be refused")
    }

    #[test]
    fn claude_s_rule_reads_background_reports_and_status_glyph() {
        let claude = find("claude").unwrap().unwrap();
        let status = claude.status.as_ref().unwrap();
        let StateRule::BackgroundReport(report) = status else {
            panic!("Claude Code's status must use background_report");
        };
        assert!(report.background.is_match("2 tasks still running"));
        assert!(!report.background.is_match("Still working"));
        assert!(
            !report
                .background
                .is_match("2 tasks still running in parallel")
        );

        let glyph = claude.status_glyph.as_ref().unwrap();
        assert_eq!(glyph.working, ["◐", "◑"]);
        assert_eq!(glyph.resting, "✳");
        assert_eq!(glyph.frame_ms, 960);
    }

    #[test]
    fn a_rule_file_with_an_empty_status_glyph_or_zero_interval_is_refused() {
        for (field, replacement, problem) in [
            (r#"["◐", "◑"]"#, "[]", "status_glyph.working"),
            (r#"["◐", "◑"]"#, r#"["", "◑"]"#, "status_glyph.working"),
            (r#""✳""#, r#""""#, "status_glyph.resting"),
            (
                r#""frame_ms": 960"#,
                r#""frame_ms": 0"#,
                "status_glyph.frame_ms",
            ),
        ] {
            let malformed = claude().replacen(field, replacement, 1);
            assert!(refusal("claude", &malformed).contains(problem));
        }
    }

    #[test]
    fn a_console_cli_s_line_breaks_go_as_the_key_its_rule_names() {
        // Grok Build's own footer on Windows reads "Alt+Enter:newline".
        for (cli, key, record) in [
            ("codex", LineBreakKey::ShiftEnter, KeyRecord::SHIFT_ENTER),
            ("muse", LineBreakKey::ShiftEnter, KeyRecord::SHIFT_ENTER),
            ("grok", LineBreakKey::AltEnter, KeyRecord::ALT_ENTER),
        ] {
            let rule = find(cli).unwrap().unwrap();
            let console = rule.console.as_ref().unwrap();
            assert_eq!(console.line_break, Some(key), "{cli}");
            assert!(console.records_above_bmp, "{cli}");
            let typing = console_typing(rule);
            if SYSTEM == System::Windows {
                let typing = typing.unwrap();
                assert_eq!(typing.line_break, Some(record), "{cli}");
                assert!(typing.records_above_bmp, "{cli}");
            } else {
                assert_eq!(
                    typing, None,
                    "{cli}: elsewhere it reads the terminal's bytes"
                );
            }
        }
        // The typist tests type into Grok Build with these settings.
        let grok = find("grok").unwrap().unwrap().console.as_ref().unwrap();
        assert_eq!(
            (grok.per_char_ms, grok.records_above_bmp, grok.line_break),
            (3, true, Some(LineBreakKey::AltEnter))
        );
        // A rule that names none keeps the terminal's carriage return.
        let codex = rule_file("codex");
        let without = Rule::parse(
            "codex",
            &codex.replacen(", \"line_break\": \"shift_enter\"", "", 1),
        )
        .unwrap();
        assert_eq!(without.console.as_ref().unwrap().line_break, None);
        assert!(console_typing(&without).is_none_or(|typing| typing.line_break.is_none()));
        let refused = refusal(
            "codex",
            &codex.replacen("\"shift_enter\"", "\"meta_enter\"", 1),
        );
        assert!(refused.contains("unknown variant"), "{refused}");
    }

    /// START-64: a rule without `session.prompt` keeps the start prompt in the words a resume
    /// replays, as before, and a prompt option is written as an option.
    #[test]
    fn a_rule_without_a_start_prompt_keeps_it_and_a_prompt_option_has_its_dashes() {
        let codex = rule_file("codex");
        let field = ", \"prompt\": {\"words\": \"all\"}";
        assert_eq!(codex.matches(field).count(), 1);
        let without = Rule::parse("codex", &codex.replacen(field, "", 1)).unwrap();
        let words = ["-m", "gpt-5", "Fix the bug"].map(String::from);
        assert_eq!(without.replayable(&words), words);
        assert_eq!(
            find("codex").unwrap().unwrap().replayable(&words),
            ["-m", "gpt-5"]
        );
        let unwritten = ", \"prompt\": {\"options\": [\"prompt\"]}";
        let refused = refusal("codex", &codex.replacen(field, unwritten, 1));
        assert!(
            refused.contains("session.prompt.options \"prompt\" must be an option"),
            "{refused}"
        );
    }

    #[test]
    fn every_rule_file_reads_with_its_name_and_a_unique_program() {
        let shipping = catalog::names(|rule| rule["test_only"] != true);
        let tests = catalog::names(|rule| rule["test_only"] == true);
        assert_eq!(shipping_clis().collect::<Vec<_>>(), shipping);
        assert_eq!(TEST_FILES.map(|(cli, _)| cli), tests.as_slice());
        let loaded: Vec<_> = rules()
            .unwrap()
            .iter()
            .map(|rule| rule.cli.as_str())
            .collect();
        assert_eq!(loaded, catalog::names(|_| true));
        // START-35. The former command remains available as a custom entry.
        assert!(find("agent").unwrap().is_none());
        assert!(shipping.iter().any(|id| id == "grok"));
        assert!(tests.iter().any(|id| id == "fake"));
        assert_eq!(
            find("fake").unwrap().map(|rule| rule.program.as_str()),
            Some("facade-fakecli")
        );
        for raw in [
            "/opt/bin/claude",
            "./claude",
            "Claude",
            "facade-fakecli",
            "sh",
        ] {
            assert!(
                find(raw).unwrap().is_none(),
                "{raw} is a program without a rule"
            );
        }
    }

    fn rule(name: &str) -> &'static PasteRule {
        &crate::find(name).unwrap().unwrap().paste
    }

    #[test]
    fn backspaces_use_the_established_editor_unit() {
        let pi = rule("pi");
        let code_point: PasteRule =
            serde_json::from_str(r#"{"backspace_unit":"code_point"}"#).unwrap();
        let unknown = PasteRule::default();
        assert_eq!(pi.after_backspace("e\u{301}"), Some(""));
        assert_eq!(code_point.after_backspace("e\u{301}"), Some("e"));
        assert_eq!(unknown.after_backspace("e\u{301}"), None);
        assert_eq!(unknown.after_backspace("x"), Some(""));
    }

    #[test]
    fn the_managed_editors_use_their_observed_backspace_boundaries() {
        let plain = "q\u{301}!";
        let thai = "\u{e01}\u{e48}!";
        for (cli, unit, thai_left) in [
            ("agy", BackspaceUnit::Grapheme, "\u{e01}\u{e48}"),
            ("claude", BackspaceUnit::Grapheme, "\u{e01}\u{e48}"),
            ("codex", BackspaceUnit::LegacyGrapheme, "\u{e01}\u{e48}"),
            ("muse", BackspaceUnit::Grapheme, "\u{e01}\u{e48}"),
            ("opencode", BackspaceUnit::Grapheme, "\u{e01}\u{e48}"),
            ("pi", BackspaceUnit::Grapheme, "\u{e01}\u{e48}"),
        ] {
            let paste = rule(cli);
            assert_eq!(paste.backspace_unit, Some(unit), "{cli}");
            assert_eq!(paste.after_backspace(plain), Some("q\u{301}"), "{cli}");
            assert_eq!(paste.after_backspace(thai), Some(thai_left), "{cli}");
        }
    }

    #[test]
    fn resume_arguments_name_the_session_once_as_literal_text() {
        let resumed = |cli: &str| {
            find(cli)
                .unwrap()
                .unwrap()
                .resume_args("86da4482-2bae-4a45-b193-a5664c19826a")
        };
        assert_eq!(
            resumed("claude").unwrap(),
            ["--resume", "86da4482-2bae-4a45-b193-a5664c19826a"]
        );
        assert_eq!(
            resumed("codex").unwrap(),
            ["resume", "86da4482-2bae-4a45-b193-a5664c19826a"]
        );
        assert_eq!(
            resumed("fake").unwrap(),
            ["--resume", "86da4482-2bae-4a45-b193-a5664c19826a"]
        );
        assert_eq!(
            resumed("opencode").unwrap(),
            ["--session", "86da4482-2bae-4a45-b193-a5664c19826a"]
        );
        assert_eq!(
            resumed("pi").unwrap(),
            ["--session", "86da4482-2bae-4a45-b193-a5664c19826a"]
        );
        assert_eq!(
            resumed("agy").unwrap(),
            ["--conversation", "86da4482-2bae-4a45-b193-a5664c19826a"]
        );
        assert_eq!(
            resumed("muse").unwrap(),
            ["resume", "86da4482-2bae-4a45-b193-a5664c19826a"]
        );
        let rule = find("claude").unwrap().unwrap();
        assert_eq!(
            rule.resume_args("${session_id}$1").unwrap(),
            ["--resume", "${session_id}$1"],
            "the ID is filled in once, as text"
        );
    }

    #[test]
    fn a_rule_file_with_an_unknown_field_mechanism_or_capture_is_refused() {
        assert!(
            refusal(
                "claude",
                &claude().replacen("\"program\"", "\"programme\"", 1)
            )
            .contains("unknown field")
        );
        assert!(
            refusal(
                "claude",
                &claude().replacen("\"background_report\"", "\"window\"", 1)
            )
            .contains("unknown variant")
        );
        assert!(
            refusal(
                "claude",
                &claude().replacen("\"session_start\"", "\"session_end\"", 1)
            )
            .contains("unknown variant")
        );
        assert!(
            refusal(
                "claude",
                &claude().replacen("\"selected\":", "\"colour\": 1, \"selected\":", 1)
            )
            .contains("unknown field")
        );
        assert!(
            refusal(
                "claude",
                &claude().replacen("\"selected\":", "\"selected\": 7, \"ignored\":", 1)
            )
            .contains("invalid type")
        );
    }

    #[test]
    fn a_rule_file_with_a_wrong_name_program_argument_or_variable_is_refused() {
        assert!(refusal("codex", &claude()).contains("must be the file's name"));
        assert!(
            refusal(
                "claude",
                &claude().replacen(
                    "\"program\": \"claude\"",
                    "\"program\": \"/usr/bin/claude\"",
                    1
                )
            )
            .contains("file name")
        );
        let launch = |launch: &str| {
            let mut rule: serde_json::Value = serde_json::from_str(&claude()).unwrap();
            rule["launch"] = serde_json::from_str(&format!("{{ {launch} }}")).unwrap();
            rule.to_string()
        };
        assert!(refusal("claude", &launch("\"args\": [\"a\\u0000b\"]")).contains("without NUL"));
        assert!(
            refusal("claude", &launch("\"args\": [\"--session=${session_id}\"]"))
                .contains("literal")
        );
    }

    #[test]
    fn msg_59_bad_wait_patterns_and_unknown_kinds_are_rejected() {
        let mut data: serde_json::Value = serde_json::from_str(&claude()).unwrap();
        for (key, value, why) in [
            ("selected", serde_json::json!("("), "regular expression"),
            (
                "wait_kind",
                serde_json::json!("other"),
                "a menu needs a recognized wait kind",
            ),
            (
                "hint",
                serde_json::json!({"pattern":"x","within":0}),
                "a menu hint's within must be positive",
            ),
        ] {
            let saved = data["waits"][0][key].take();
            data["waits"][0][key] = value;
            assert!(refusal("claude", &data.to_string()).contains(why));
            data["waits"][0][key] = saved;
        }
    }

    #[test]
    fn a_session_rule_resumes_exactly_when_it_is_captured() {
        let with = |session: &str| {
            claude().replacen(
                "\"session\": { \"capture\": \"session_start\", \"resume\": [\"--resume\", \
                 \"${session_id}\"], \"options\": [\"--resume\", \"-r\", \"--continue\", \"-c\", \
                 \"--fork-session\", \"--session-id\", \"--resume-session-at\", \"--from-pr\", \
                 \"--teleport\"], \"prompt\": {\"words\": \"all\"} }",
                session,
                1,
            )
        };
        assert!(
            refusal(
                "claude",
                &with("\"session\": { \"capture\": \"session_start\" }")
            )
            .contains("needs session.resume")
        );
        assert!(
            refusal(
                "claude",
                &with(
                    "\"session\": { \"capture\": \"none\", \"resume\": [\"-r\", \
                     \"${session_id}\"] }"
                )
            )
            .contains("captured")
        );
        assert!(
            refusal(
                "claude",
                &with(
                    "\"session\": { \"capture\": \"session_start\", \"resume\": [\"--resume\"] }"
                )
            )
            .contains("exactly once")
        );
        assert!(
            refusal(
                "claude",
                &with(
                    "\"session\": { \"capture\": \"session_start\", \"resume\": \
                     [\"${session_id}\", \"${session_id}\"] }"
                )
            )
            .contains("exactly once")
        );
        assert!(
            refusal(
                "claude",
                &with(
                    "\"session\": { \"capture\": \"session_start\", \"resume\": \
                     [\"${session_id}\", \"${model}\"] }"
                )
            )
            .contains("nothing else")
        );
        let twin = rule_file("agy").replacen("\"cli\": \"agy\"", "\"cli\": \"twin\"", 1);
        assert!(
            refusal("twin", &twin).contains("cannot have twin report its session"),
            "only CLIs Facade Framework can have report their session capture it"
        );
    }

    #[test]
    fn rules_that_share_a_program_are_refused_and_a_broken_catalog_never_runs_a_rule_s_name_as_a_program()
     {
        let session = "\"session\": { \"capture\": \"session_start\", \"resume\": \
                       [\"--conversation\", \"${session_id}\"], \"options\": [\"--conversation\", \
                       \"--resume\", \"-r\", \"--continue\", \"-c\"], \"prompt\": {\"options\": \
                       [\"--prompt-interactive\", \"-i\"]} }";
        let twin = rule_file("agy")
            .replacen("\"cli\": \"agy\"", "\"cli\": \"twin\"", 1)
            .replacen(session, "\"session\": { \"capture\": \"none\" }", 1);
        let error = read_rules(&[("agy", rule_file("agy")), ("twin", &twin)]).unwrap_err();
        assert!(error.contains("belongs to another rule"), "{error}");
        let broken = read_rules(&[("claude", "{")]).unwrap_err();
        assert!(
            find_in(Err(&broken), "claude")
                .unwrap_err()
                .contains("could not be read"),
            "a rule's name fails rather than running as a program"
        );
        assert!(
            find_in(Err(&broken), "/bin/sh").unwrap().is_none(),
            "a program without a rule still starts"
        );
    }

    /// The relay chain and instruction channels used by managed MCP clients.
    #[test]
    fn each_cli_s_rule_says_what_its_mcp_client_does() {
        let opencode = find("opencode").unwrap().unwrap();
        assert!(matches!(
            opencode.mcp.native_relay_chain.as_deref(),
            Some([NativeRelayHost::ManagedExecutable])
        ));
        let from_hook: Vec<&str> = rules()
            .unwrap()
            .iter()
            .map(|rule| rule.cli.as_str())
            .filter(|cli| managed_instructions_from_hook(cli))
            .collect();
        assert_eq!(from_hook, ["agy", "muse", "pi", "copilot"]);
    }
}
