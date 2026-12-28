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
mod formats;
mod input;
mod sessions;
mod state;
mod wiring;
mod wrappers;

use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::time::Duration;

use facade_base::model::agent::WaitKind;
use facade_base::model::terminal::InputMechanism;
use facade_base::system::{SYSTEM, System};
use facade_base::terminal::KeyRecord;
use regex::Regex;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};

pub use command_line::{Choices, TrustQuestion, YoloRule, entries};
pub use compose::{
    CommandLine, LaunchChecks, LaunchOrigin, LaunchPolicy, resume_managed_launch_command,
    start_managed_launch_command,
};
pub use formats::shell_word;
pub use input::{
    BoxReading, CaretBelow, InputLine, LineCell, PasteDisclosure, PasteDrawing, Pasted,
    ProbeVerdict, UnknownCause, canonical_text, could_be_paste_prefix, is_full_draft,
    is_legacy_split_paste, is_only_paste_end, is_own_draft, is_own_paste_tail,
    is_own_recovered_draft, is_paste_placeholder, is_same_draft, moved_input, read_box,
    read_box_for_screen, read_box_for_typing, read_box_with_redraw, read_draft, read_input,
    restored, settle_time, settle_time_with, shape_of, shows_folded_end, shows_original_text,
    shows_paste_end, shows_paste_placeholder, shows_whole, space_taken, verdict_of,
    with_paste_text,
};
pub use sessions::{
    Reported, SESSION_FILE, SESSION_VARIABLES, SavedSession, SessionFile, WriteFailure,
    is_session_variable, list_sessions, live_mcp_session_matches, parse_session_id,
    read_session_file, run_folder, session_evidence, session_for_id, session_from_hook,
    session_from_prompt, session_from_title, session_variable, write_session_file,
};
pub use state::{ScreenState, read_state};
pub use wiring::MuseEffort;
pub use wiring::{
    AGY_PLUGIN_ROOT, EntryFormat, INSTRUCTIONS_FILE, PLUGIN_FOLDER, PLUGIN_MEMBERS, ProjectEntry,
    SKILL_FILE, Server, SessionReport, Tools, guest_entry_serves_run, hook, integration,
    isolate_agy_plugin, managed_cli_for_project_guest, plugin_files, project_entry,
    project_guest_reply, restore_config_environment, runs_start_guest_entry,
    session_ends_with_process, session_project_entry, uses_folder_plugin,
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

/// The rule files of the CLIs Facade Framework starts, by name, in the order `facade` lists them.
const FILES: [(&str, &str); 13] = [
    ("claude", include_str!("../../../rules/claude.json")),
    ("codex", include_str!("../../../rules/codex.json")),
    ("agy", include_str!("../../../rules/agy.json")),
    ("muse", include_str!("../../../rules/muse.json")),
    ("opencode", include_str!("../../../rules/opencode.json")),
    ("pi", include_str!("../../../rules/pi.json")),
    ("devin", include_str!("../../../rules/devin.json")),
    ("grok", include_str!("../../../rules/grok.json")),
    ("kiro-cli", include_str!("../../../rules/kiro-cli.json")),
    ("qoder", include_str!("../../../rules/qoder.json")),
    ("omp", include_str!("../../../rules/omp.json")),
    ("copilot", include_str!("../../../rules/copilot.json")),
    ("kimi", include_str!("../../../rules/kimi.json")),
];

/// The test CLI's rule. Only debug and measurement builds carry it, as only they run test
/// programs: a release starts none.
#[cfg(any(debug_assertions, feature = "perf"))]
const TEST_FILES: [(&str, &str); 1] = [("fake", include_str!("../../../rules/fake.json"))];
#[cfg(not(any(debug_assertions, feature = "perf")))]
const TEST_FILES: [(&str, &str); 0] = [];

/// One CLI's rule: one rule file, read and checked.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// The CLI's name, which is its rule file's name too.
    pub cli: String,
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
    pub input: InputRule,
    #[serde(default)]
    pub paste: PasteRule,
    pub session: SessionRule,
    /// How Facade Framework reads the CLI's state from its screen or a report's words.
    #[serde(default)]
    pub status: Option<StateRule>,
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

/// How the CLI takes a pasted message: its terminal mode, what its input shows, and how long
/// the CLI takes to settle the draft and to show an empty input after submission.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasteRule {
    /// The CLI enables bracketed paste on every screen where Facade can deliver a message.
    #[serde(default)]
    bracketed: bool,
    /// How long a message shows as the input's own draft before submission, in milliseconds.
    #[serde(default)]
    pub enter_ms: u64,
    /// How much longer for each line of the message, in milliseconds.
    #[serde(default)]
    pub line_ms: u64,
    /// The measured upper bound from the submission key to an empty input, in milliseconds.
    #[serde(default)]
    submit_clear_ms: Option<u64>,
    /// Delay before repeating a submission key proven harmless on an empty input.
    #[serde(default)]
    retry_submit_ms: Option<u64>,
    /// The CLI was seen to swallow a submission key without drawing anything: an input it never
    /// redrew after the key still shows the draft from before it (MSG-36).
    #[serde(default)]
    retry_undrawn: bool,
    /// The CLI can draw the paste in pieces on Windows even without console input settings.
    #[serde(default)]
    check_paste_end_on_windows: bool,
    /// On Windows the CLI turns on win32-input-mode itself and keeps a bracketed paste's content as
    /// it arrives, so the whole paste goes as key-down records (MSG-33). A CLI with a `console`
    /// section types as that section says.
    #[serde(default)]
    key_records_on_windows: bool,
    /// What the input shows in place of a long paste.
    #[serde(default)]
    pub placeholders: Vec<PastePlaceholder>,
    /// Prefixes a previous build typed before it pasted the rest of a delivery.
    #[serde(default)]
    legacy_split_prefixes: Vec<String>,
    /// The editor's deletion unit for a literal draft, where it has been established.
    #[serde(default)]
    backspace_unit: Option<BackspaceUnit>,
    /// Characters the editor deletes individually when they end a draft.
    #[serde(default)]
    backspace_single_code_points: Option<Pattern>,
    /// The exact single-row label offering Tab to reveal a collapsed paste.
    #[serde(default)]
    pub tab_to_expand: Option<Pattern>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum BackspaceUnit {
    CodePoint,
    Grapheme,
    LegacyGrapheme,
}

/// What the input shows in place of a long paste, such as `[Pasted text #1 +3 lines]`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PastePlaceholder {
    /// The placeholder without its spaces, or with each run of them as one where `spaced` is
    /// true. A numbered count has one capture for the size shown. An unmeasured form has none.
    pub pattern: Pattern,
    pub count: PasteCount,
    /// The placeholder can stand among text of the paste the CLI shows as typed: the CLI folds
    /// each run of the paste it takes at once and types the rest itself, such as a first
    /// character it takes alone. Its count is of characters, and its pattern, without its `^` and
    /// `$`, finds it among that text (MSG-34).
    #[serde(default)]
    pub amid_text: bool,
    /// Runs of spaces in the placeholder stay as one space rather than going.
    #[serde(default)]
    pub spaced: bool,
    /// The pattern without its anchors, made once where it is needed.
    #[serde(skip)]
    among: std::sync::OnceLock<Regex>,
}

impl PastePlaceholder {
    /// The pattern that finds the placeholder among other text, for `amid_text`.
    pub(crate) fn among_text(&self) -> &Regex {
        self.among.get_or_init(|| {
            let source = self.pattern.as_str();
            let inner = source
                .strip_prefix('^')
                .and_then(|rest| rest.strip_suffix('$'))
                .unwrap_or(source);
            Regex::new(inner).expect("checked when the rule was read")
        })
    }
}

/// How a paste's size is shown in its placeholder.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PasteCount {
    /// The paste's lines.
    Lines,
    /// Its lines after trimming whitespace from both ends.
    TrimmedLines,
    /// The drawn line count after normalizing CRLF, bare CR, and Unicode line separators.
    GrokLines,
    /// Its lines after the first.
    LinesAfterFirst,
    /// A paste without a line break uses a placeholder with no size count.
    SingleLine,
    /// The placeholder identifies the paste without displaying its size.
    Unmeasured,
    /// Its characters, as code points or as UTF-16 units.
    Chars,
    /// Its characters, as Unicode scalar values. A differing UTF-16 unit count is rejected.
    UnicodeScalars,
    /// Its characters as Unicode scalar values, with each tab counted as four spaces.
    TabExpandedScalars,
    /// Its characters, as UTF-16 units.
    Utf16,
    /// Its characters other than control characters, as UTF-16 units, each tab as four spaces.
    VisibleUtf16,
    /// Its bytes in UTF-8, with CRLF counted as one line ending.
    Utf8Bytes,
    /// Its normalized UTF-8 length in whole thousands of bytes, rounded down.
    Kilobytes,
    /// Its UTF-8 bytes in whole millions, rounded down, as Grok Build's `[Pasted: N MB]`.
    Megabytes,
}

impl PasteCount {
    fn has_number(self) -> bool {
        !matches!(self, Self::SingleLine | Self::Unmeasured)
    }

    fn is_exact(self) -> bool {
        !matches!(
            self,
            Self::SingleLine | Self::Unmeasured | Self::Kilobytes | Self::Megabytes
        )
    }

    /// What each character of a paste adds to a count that counts its characters one by one,
    /// after CRLF became one line ending; `None` for any other count.
    pub(crate) fn weight(self) -> Option<fn(char) -> usize> {
        match self {
            Self::UnicodeScalars => Some(|_| 1),
            Self::TabExpandedScalars => Some(|c| if c == '\t' { 4 } else { 1 }),
            Self::Utf16 => Some(char::len_utf16),
            Self::Utf8Bytes => Some(char::len_utf8),
            _ => None,
        }
    }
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

/// The layout the CLI draws its message input in, and what marks it. Patterns are Rust regular
/// expressions matched against a whole row's text.
#[derive(Debug, Deserialize)]
#[serde(tag = "mechanism", rename_all = "snake_case", deny_unknown_fields)]
pub enum InputRule {
    /// Input in a frame of two rules, with a prompt row unless it scrolled out.
    Frame(Frame),
    /// A prompt row above a model line, or with scroll marks when the model line is absent.
    Prompt(Prompt),
    /// An editor between two rules, with a cursor in its text.
    Editor(Editor),
    /// A box of bar rows above a half-block border.
    Box(BoxInput),
    /// The last row that starts with the prompt holds the input.
    PromptRow {
        prompt: String,
        alternate_prompt: Option<String>,
        /// A native placeholder identifies a cursor-anchored, possibly wrapped composer.
        placeholder: Option<Pattern>,
        /// A colored hint the native CLI shows before its composer is ready.
        unready_hint: Option<Pattern>,
        /// A colored hint that the CLI restores when its composer clears after submission.
        submission_hint: Option<Pattern>,
        /// The CLI hides the terminal cursor and draws its own, one inverse cell in its input box.
        #[serde(default)]
        drawn_cursor: bool,
        /// The CLI can draw its placeholder and submission hint in the default color, as Kiro 3.6.2
        /// does when no terminal answers its background query. Its drawn cursor before the text
        /// still tells a hint from a draft.
        #[serde(default)]
        plain_hints: bool,
        #[serde(default)]
        menus: Vec<Menu>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    /// Blank columns before the prompt and wrapped lines.
    #[serde(default)]
    pub indent: usize,
    pub prompt: String,
    /// The prompt glyph in another permission mode.
    pub alternate_prompt: Option<String>,
    /// The cell after the prompt glyph.
    pub gap: String,
    /// The upper rule of a complete frame (TERM-56, MSG-29). Claude can place a name before
    /// a single dash at the right edge or its history label after three dashes at the left.
    pub upper: Pattern,
    pub lower: Pattern,
    pub scrolled: Scrolled,
    /// A mode's text drawn in an empty input, known by the footer under the frame.
    #[serde(default)]
    pub placeholder: Option<ModePlaceholder>,
    /// A single-row dim hint whose first glyph is under the CLI's inverted cursor.
    #[serde(default)]
    pub(crate) dim_cursor_hint: Option<String>,
    /// The CLI can draw a hint in the same style as a draft in a fresh input.
    #[serde(default)]
    pub probe_unstyled_hint: bool,
    /// A colored hint that the CLI restores when its composer clears after submission.
    pub(crate) submission_hint: Option<Pattern>,
    /// The CLI also scrolls a draft taller than its frame without a mark, its prompt row with the
    /// draft's first rows.
    #[serde(default)]
    pub(crate) scrolls_unmarked: bool,
    /// A hidden terminal cursor supplies its position inside the complete input frame.
    #[serde(default)]
    pub(crate) hidden_cursor_in_frame: bool,
    /// The CLI hides and parks the terminal cursor and draws its caret as one blank cell on a
    /// non-default background inside the frame (TERM-56); that unique cell places the input.
    #[serde(default)]
    pub(crate) drawn_background_cursor: bool,
    /// As [`Prompt::wrap_margin`], the columns the input leaves free before the frame's right side,
    /// or before the screen's edge where the frame has no sides.
    #[serde(default)]
    pub wrap_margin: Option<usize>,
    /// A native menu can leave the input frame intact after removing its drawn cursor.
    #[serde(default)]
    pub(crate) menus_overlay_frame: bool,
    /// A row of the CLI's suggestions for what is typed, after the input's margin, such as a
    /// command and its description under the draft inside its frame. The draft ends above the rows
    /// under the cursor's row that match it down to the lower rule (MSG-56).
    #[serde(default)]
    pub(crate) suggestion: Option<Pattern>,
    /// The glyphs the CLI draws at both ends of each row between the rules, as Grok Build's rounded
    /// box does. The reader blanks them before it reads the frame.
    #[serde(default)]
    pub(crate) sides: Option<FrameSides>,
    /// Whole rows above the upper rule while the CLI is still preparing the input: the first is
    /// the CLI's mark, the others the CLI's own rows between it and the upper rule.
    #[serde(default)]
    pub(crate) waiting_above: Vec<Pattern>,
    /// Text that ends the row under the lower rule, or the row above the upper rule, while the CLI
    /// waits for the person.
    #[serde(default)]
    pub(crate) notice: Option<FrameNotice>,
    pub menus: Vec<Menu>,
}

/// The sides of a frame: `left` in the column where the upper rule starts and `right` in the one
/// where it ends, on every row down to the lower rule.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FrameSides {
    pub(crate) left: String,
    pub(crate) right: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FrameNotice {
    pub(crate) text: String,
    pub(crate) wait_kind: WaitKind,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prompt {
    /// The prompt in the prompt row's first column.
    pub prompt: String,
    /// Another glyph the input may show in that same column.
    #[serde(default)]
    pub alternate_prompt: Option<String>,
    pub model_line: Pattern,
    /// A model line that a narrow window ends before the folder, matched against that row, its
    /// final blanks left out, a line feed and the row below it, where the folder goes on.
    #[serde(default)]
    pub wrapped_model_line: Option<Pattern>,
    /// A bottom hint that can follow several indented rows of the model footer.
    #[serde(default)]
    pub wrapped_footer_hint: Option<Pattern>,
    pub scrolled: Scrolled,
    /// The columns the input leaves free at the screen's right edge. Where a row of input reaches
    /// them, the CLI draws the caret on the next row itself, with no terminal wrap or line feed.
    #[serde(default)]
    pub wrap_margin: Option<usize>,
    pub menus: Vec<Menu>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Editor {
    /// The CLI may use the terminal cursor instead of painting its own cursor.
    #[serde(default)]
    pub hardware_cursor: bool,
    /// An optional one-row status band above the editor's prompt and its styled margin.
    #[serde(default)]
    pub(crate) band: Option<EditorBand>,
    /// Alternate composer layouts with a status line in the frame or under the editor.
    #[serde(default)]
    pub(crate) composer: Option<Box<EditorComposer>>,
    /// An editor with a rail and a plain fallback, both identified by their interactive footer.
    #[serde(default)]
    pub(crate) rail: Option<EditorRail>,
    /// Notices above the editor while the CLI is provisioning its startup tools.
    #[serde(default)]
    pub(crate) provisioning: Vec<EditorProvisioning>,
    pub upper: Pattern,
    pub lower: Pattern,
    pub scrolled: Scrolled,
    /// The editor is at most this many rows tall, or this share of the screen where that is more.
    pub most_rows: usize,
    pub most_share: f64,
    /// The rows the CLI keeps of its editor, rules included, where the screen has no room for it
    /// all. Pi 1.4.0's full-screen layout keeps three: `minSize` of the editor at line 16 of
    /// pi-coding-agent's `dist/modes/interactive/chat-viewport.js`.
    #[serde(default)]
    pub(crate) least_rows: Option<usize>,
    #[serde(default)]
    pub(crate) question: Option<Question>,
    pub menus: Vec<Menu>,
}

/// A question the CLI asks with an editor of its own, in place of its input: a rule, the question,
/// the editor and the keys that answer it, with a blank row between each two. Pi 1.4.0 draws it in
/// pi-coding-agent's `dist/modes/interactive/components/extension-editor.js`, lines 37 to 68.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Question {
    /// The rule over the question.
    pub(crate) top: Pattern,
    /// A transcript notice's visible rows up to its closing rule.
    #[serde(default)]
    pub(crate) transcript_notice: Option<Pattern>,
    /// The row of the keys, the first of them where they wrap.
    pub(crate) keys: Pattern,
    /// How many rows the CLI's own footer has, right under its input. The CLI cuts them before the
    /// keys.
    pub(crate) footer_rows: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EditorProvisioning {
    pub(crate) downloading: String,
    pub(crate) installed: String,
    pub(crate) failed: String,
    pub(crate) executable: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EditorBand {
    pub(crate) top: Pattern,
    pub(crate) prompt: String,
}

/// The composer layouts other than the band. The framed one has its status in its upper border and
/// its last row starts with the band's prompt. The others have their status line under the editor.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EditorComposer {
    /// The upper border of the framed layout, with its status.
    pub(crate) framed_status: Pattern,
    /// The framed layout's other borders.
    pub(crate) frame: ComposerFrame,
    /// The status line under the editor in the other layouts.
    pub(crate) footer: Pattern,
    /// The glyph of a rule: a rule of it, or a blank row, may close the editor over its footer, and
    /// one may stand before the frame's corner.
    pub(crate) rule: String,
    /// Layouts that draw a side in the first column of each of their rows.
    pub(crate) sides: Vec<ComposerSide>,
    /// The prompt of the layouts without a side: their first row starts with it, and their wrapped
    /// rows with as many blank columns. The text of every layout but the framed one starts after it.
    pub(crate) prompt: String,
    pub(crate) hint: String,
    #[serde(default)]
    pub(crate) paste_preview: Option<ComposerPastePreview>,
}

/// A separate preview box identifies a collapsed paste in the editor.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ComposerPastePreview {
    /// The input chip and the preview title each capture the same paste number.
    pub(crate) chip: Pattern,
    pub(crate) title: Pattern,
    pub(crate) bottom: Pattern,
    /// The status row that can stand between the preview and the input.
    pub(crate) status: Pattern,
    /// The preview displays at most this many content rows.
    pub(crate) rows: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ComposerFrame {
    /// The glyph in the first column of each row over the last.
    pub(crate) side: String,
    /// The glyphs that may end those rows in the last column.
    pub(crate) edges: Vec<String>,
    /// The glyph that ends the last row, in the last column.
    pub(crate) corner: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ComposerSide {
    /// The glyph in the first column of each row of the editor.
    pub(crate) left: String,
    /// The glyphs that may end each row in the last column. Without them, the text may reach the
    /// last column.
    #[serde(default)]
    pub(crate) edges: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EditorRail {
    pub(crate) fallback_prompt: String,
    pub(crate) footer: Pattern,
    /// The hidden terminal cursor still supplies its position in the complete editor.
    #[serde(default)]
    pub(crate) hidden_cursor_in_rail: bool,
    #[serde(default)]
    pub(crate) working_footer: Option<Pattern>,
    /// Segments of a matching footer, between ` · ` and without the spaces around them, that show
    /// the editor is in a mode that takes no message.
    #[serde(default)]
    pub(crate) other_modes: Vec<String>,
    #[serde(default)]
    pub(crate) live_notice: Option<EditorLiveNotice>,
    #[serde(default)]
    pub(crate) argument_hint: Option<ArgumentHint>,
}

/// A command's argument hint that the CLI can draw after the cursor in the typed text's own style
/// (MSG-56).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ArgumentHint {
    /// The draft's first row before the cursor.
    pub(crate) command: Pattern,
    /// The rest of that row.
    pub(crate) hint: Pattern,
}

/// A notice the CLI keeps above its editor while it waits for the person, on whole rows anywhere
/// above the upper rule: on one row, or wrapped at word breaks over the rows right above.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EditorLiveNotice {
    pub(crate) text: String,
    #[serde(default)]
    pub(crate) wait_kind: Option<WaitKind>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditorHeight {
    pub min_rows: usize,
    pub reserved_rows: usize,
    pub min_reserved_rows: usize,
}

impl EditorHeight {
    pub(crate) fn visible_rows(&self, screen: usize, maximum: usize) -> usize {
        screen
            .saturating_sub(self.reserved_rows)
            .clamp(self.min_rows, maximum)
            .min(screen.saturating_sub(self.min_reserved_rows))
            .max(1)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoxInput {
    /// The bar that starts each row of the box.
    pub bar: String,
    /// The corner that starts the border under the box.
    pub corner: String,
    /// The half block after the corner.
    pub edge: String,
    /// Below this screen width, the interior gap is one space. Otherwise it is two.
    pub narrow_below: usize,
    /// The text of an empty box.
    pub placeholder: Pattern,
    /// The last row inside a complete box when it takes input from the person.
    #[serde(default)]
    pub(crate) interaction_footer: Option<Pattern>,
    pub menus: Vec<Menu>,
}

/// How Facade Framework reads the CLI's state from its screen or a report's words.
/// Screen patterns match a whole logical line (the rows a soft wrap joins), without its trailing spaces.
#[derive(Debug, Deserialize)]
#[serde(tag = "mechanism", rename_all = "snake_case", deny_unknown_fields)]
pub enum StateRule {
    /// A drawn composer and the native work or question text near it.
    Composer(ComposerStatus),
    /// For a CLI that may send no state reports, read until it reports, around its input frame:
    /// working while its working line stands above the frame, idle in its known resting layout,
    /// waiting for the person while a sign-in or trust question stands in place of the frame.
    FrameTranscript(Box<FrameTranscript>),
    /// For a CLI that reports `working` while commands it left in the background outlive its turn:
    /// a finished turn above its input prompt narrows that report to idle.
    BackgroundCorrection(Box<BackgroundCorrection>),
    /// For a CLI that reports `working` while work it left in the background outlives its turn, and names that work
    /// in the report's words: such a report reads as `idle`.
    BackgroundReport(Box<BackgroundReport>),
    /// For a CLI that reports a turn whose model call failed as a turn that ended: the error drawn
    /// right above the turn's summary, at the end of the conversation over the input box, turns
    /// the report into an error with the error's words. The patterns guard every version: a
    /// layout drawn otherwise stops matching and reads nothing.
    TurnError(Box<TurnError>),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComposerStatus {
    #[serde(default)]
    pub working: Vec<Pattern>,
    /// The working cues count anywhere above a recognized composer, not only in the eight rows
    /// over it, for a CLI that draws other rows between them. Where no composer shows, the eight
    /// rows over the screen's last row still bound every cue.
    #[serde(default)]
    pub working_anywhere_above: bool,
    #[serde(default)]
    pub authentication: Vec<Pattern>,
    #[serde(default)]
    pub permission: Vec<Pattern>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurnError {
    /// The line that begins the error; its one capture starts the error's words.
    pub error: Pattern,
    /// The summary under a turn that produced nothing (one that produced words shows a rate).
    pub summary: Pattern,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameTranscript {
    /// The one line under the frame, which completes it.
    pub footer: Pattern,
    /// The line above the frame while a turn goes on, whole or cut short after its time. A line
    /// that starts with `answer` drawn bold is an answer, not this line.
    pub working: Pattern,
    /// The working line with its mark squeezed out, which the CLI draws where the line is wider
    /// than the screen. It counts only where it reaches the screen's right edge.
    pub squeezed_working: Option<Pattern>,
    /// A usage warning, which may stand between the working line and the frame.
    pub usage: Pattern,
    /// Queued input, which may stand there too; its continuation lines are indented or start with
    /// `queue_continuation`.
    pub queued: Pattern,
    /// Also starts a detail row right under the working line, which may stand between it and the
    /// frame with indented rows under it.
    pub queue_continuation: String,
    /// The CLI's header, above the frame of a new conversation.
    pub header: Pattern,
    /// What starts the line above an idle frame, past the indented lines of an earlier answer.
    pub idle_marks: Vec<String>,
    /// What starts an answer, drawn bold; not bold, the same mark is a working line's.
    pub answer: String,
    /// The sign-in choices, all of which show while the CLI waits for the person to sign in.
    pub sign_in: Vec<Pattern>,
    /// The question whether the person trusts the workspace.
    pub trust: Pattern,
    /// The CLI reports an answer that asks the person something as a question, though its turn has
    /// ended and its input is there. The report then reads as `done`.
    #[serde(default)]
    pub answers_ask: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackgroundCorrection {
    /// A line the CLI may draw under its model line.
    pub hints: Pattern,
    /// The dim line above the prompt that counts the commands running in the background; its one
    /// capture is the count.
    pub background: Pattern,
    /// That line in full, `${count}` for the count and `${s}` for a plural's ending. The CLI crops
    /// it at the screen's right edge.
    pub footer: String,
    /// The dim summary of the finished turn, above that line.
    pub worked: Pattern,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackgroundReport {
    /// The words of a `working` report sent while only background work runs.
    pub background: Pattern,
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

/// How a CLI shows a draft scrolled out of the input.
#[derive(Debug, Deserialize)]
#[serde(tag = "position", rename_all = "snake_case", deny_unknown_fields)]
pub enum Scrolled {
    /// Separate rows inside the frame.
    Rows(CountedScroll),
    /// Markers on the upper and lower border rules.
    Rules(CountedScroll),
    /// Dim glyphs in the last column of the first and last input rows, without counts.
    LastColumn { above: String, below: String },
    /// An editor with a fixed viewport and no scroll markers.
    Unmarked(EditorHeight),
    /// A scrollbar inside a framed input's right side: the `thumb` glyphs, `inset` columns left of
    /// the side, on the rows that show. Rows of the frame above and below the thumb stand for the
    /// draft out of sight there; they count rows of the bar, not of the draft.
    Scrollbar { thumb: Vec<String>, inset: usize },
}

/// Each pattern's one capture counts the hidden rows on that side. A mark without a number, the
/// capture left out, counts as one.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CountedScroll {
    pub above: Pattern,
    pub below: Pattern,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModePlaceholder {
    pub texts: Vec<String>,
    pub footer: Pattern,
}

/// A menu or question drawn in place of the CLI's input, identified by an anchor line and any
/// required lines below it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Menu {
    pub selected: MenuLinePattern,
    /// The reason this menu needs the person, when the rule recognizes it.
    #[serde(default)]
    pub(crate) wait_kind: Option<WaitKind>,
    /// The anchor's first logical line never matches this.
    #[serde(default)]
    pub not_selected: Option<Pattern>,
    #[serde(default)]
    pub next: Option<MenuLinePattern>,
    #[serde(default)]
    pub hint: Option<Hint>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hint {
    pub pattern: MenuLinePattern,
    /// How many logical lines after the anchor may start the hint. None uses the visible screen.
    #[serde(default)]
    pub within: Option<usize>,
}

/// Match a terminal's logical line, or exact text a CLI lays out on successive lines itself.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum MenuLinePattern {
    Regex(Pattern),
    Wrapped(WrappedMenuText),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WrappedMenuText {
    /// The prefix at the start of the first line, including indentation and any option marker.
    pub prefix: Pattern,
    pub text: String,
    /// The number of spaces the CLI adds to each manually continued line.
    pub indent: usize,
    /// The CLI starts a separate hint or explanation with dim text at the same indentation.
    #[serde(default)]
    pub stop_at_dim: bool,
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
            self.input.check().err(),
            self.yolo.check().err(),
            self.choices.check().err(),
            self.paste.check().err(),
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
            StateRule::FrameTranscript(transcript) => transcript.check(&self.input),
            StateRule::BackgroundCorrection(correction) => correction.check(&self.input),
            StateRule::BackgroundReport(_) => Ok(()),
            StateRule::TurnError(error) => error.check(&self.input),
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

impl PasteRule {
    /// Whether automatic delivery uses paste brackets.
    pub fn brackets_delivery(&self) -> bool {
        self.bracketed
    }

    /// How long this CLI has to show an empty input after its submission key reaches it.
    pub fn submit_clear_time(&self) -> Option<Duration> {
        self.submit_clear_ms.map(Duration::from_millis)
    }

    /// How long to wait before repeating a submission key over the same draft.
    pub fn retry_submit_time(&self) -> Option<Duration> {
        self.retry_submit_ms.map(Duration::from_millis)
    }

    /// Whether an input the CLI never redrew after the submission key still shows its draft.
    pub fn trusts_undrawn_input(&self) -> bool {
        self.retry_undrawn
    }

    /// Whether delivery must see the end of the paste before submitting, on Windows when
    /// `windows`, else on other systems.
    pub fn checks_paste_end_on(&self, windows: bool) -> bool {
        windows && self.check_paste_end_on_windows
    }

    fn check(&self) -> Result<(), String> {
        for (index, each) in self.placeholders.iter().enumerate() {
            let expected = usize::from(each.count.has_number());
            if each.pattern.captures_len() != expected + 1 {
                return Err(format!(
                    "paste.placeholders[{index}].pattern must have {expected} captures for {:?}",
                    each.count
                ));
            }
            if each.amid_text {
                if each.count.weight().is_none() {
                    return Err(format!(
                        "paste.placeholders[{index}].amid_text needs a character count, not {:?}",
                        each.count
                    ));
                }
                let source = each.pattern.as_str();
                if !source.starts_with('^') || !source.ends_with('$') {
                    return Err(format!(
                        "paste.placeholders[{index}].pattern must start with ^ and end with $"
                    ));
                }
                if Regex::new(&source[1..source.len() - 1]).is_err() {
                    return Err(format!(
                        "paste.placeholders[{index}].pattern must stay valid without ^ and $"
                    ));
                }
            }
        }
        Ok(())
    }
}

impl InputRule {
    fn check(&self) -> Result<(), String> {
        match self {
            InputRule::Frame(frame) => frame.check()?,
            InputRule::Prompt(prompt) => {
                one_cell("prompt", &prompt.prompt)?;
                if let Some(alternate) = &prompt.alternate_prompt {
                    one_cell("alternate_prompt", alternate)?;
                }
                let Scrolled::LastColumn { above, below } = &prompt.scrolled else {
                    return Err("prompt requires scrolled.position last_column".into());
                };
                one_cell("scrolled.above", above)?;
                one_cell("scrolled.below", below)?;
            }
            InputRule::Editor(editor) => editor.check()?,
            InputRule::Box(input) => {
                for (field, marker) in [
                    ("bar", &input.bar),
                    ("corner", &input.corner),
                    ("edge", &input.edge),
                ] {
                    one_cell(field, marker)?;
                }
            }
            InputRule::PromptRow {
                prompt,
                alternate_prompt,
                placeholder,
                submission_hint,
                drawn_cursor,
                plain_hints,
                ..
            } => {
                if *drawn_cursor && placeholder.is_none() {
                    return Err("drawn_cursor requires a placeholder".into());
                }
                if *plain_hints && !(*drawn_cursor && submission_hint.is_some()) {
                    return Err("plain_hints requires drawn_cursor and a submission_hint".into());
                }
                let visible = std::iter::once(prompt)
                    .chain(alternate_prompt)
                    .all(|prompt| {
                        !prompt.trim().is_empty() && !prompt.chars().any(char::is_control)
                    });
                if !visible {
                    return Err("prompt must be visible text".into());
                }
            }
        }
        for menu in self.menus() {
            if menu.hint.as_ref().and_then(|hint| hint.within) == Some(0) {
                return Err("a menu hint's within must be positive".into());
            }
            if menu.wait_kind == Some(WaitKind::Unrecognized) {
                return Err("a menu needs a recognized wait kind".into());
            }
        }
        Ok(())
    }

    /// A native composer hint can confirm that an issued submission cleared its draft.
    /// Reads for a new paste still need to prove that the input is empty.
    pub fn shows_submission_hint(&self, reading: &BoxReading) -> bool {
        let pattern = match self {
            Self::Frame(Frame {
                submission_hint, ..
            })
            | Self::PromptRow {
                submission_hint, ..
            } => submission_hint,
            _ => return false,
        };
        let Some(pattern) = pattern else { return false };
        let plain = matches!(
            self,
            Self::PromptRow {
                plain_hints: true,
                ..
            }
        );
        reading.unsure
            && reading.line.as_ref().is_some_and(|line| {
                let mut written = line
                    .cells
                    .iter()
                    .filter(|cell| !cell.text.trim().is_empty());
                (plain
                    || written.clone().any(|cell| cell.colored && !cell.dim)
                        && written.all(|cell| cell.colored || cell.dim))
                    && pattern.is_match(
                        line.cells
                            .iter()
                            .map(|cell| cell.text.as_str())
                            .collect::<String>()
                            .trim(),
                    )
            })
    }

    /// The menus and questions the CLI draws in place of its input.
    pub fn menus(&self) -> &[Menu] {
        self.layout().1
    }

    /// The mechanism's name in the protocol.
    pub fn mechanism(&self) -> InputMechanism {
        self.layout().0
    }

    /// The layout's name in the protocol, and its menus.
    fn layout(&self) -> (InputMechanism, &[Menu]) {
        match self {
            InputRule::Frame(Frame { menus, .. }) => (InputMechanism::Frame, menus),
            InputRule::Prompt(Prompt { menus, .. }) => (InputMechanism::Prompt, menus),
            InputRule::Editor(Editor { menus, .. }) => (InputMechanism::Editor, menus),
            InputRule::Box(BoxInput { menus, .. }) => (InputMechanism::Box, menus),
            InputRule::PromptRow { menus, .. } => (InputMechanism::PromptRow, menus),
        }
    }
}

impl Frame {
    fn check(&self) -> Result<(), String> {
        if self.hidden_cursor_in_frame && self.drawn_background_cursor {
            return Err(
                "hidden_cursor_in_frame and drawn_background_cursor cannot both be set".into(),
            );
        }
        one_cell("prompt", &self.prompt)?;
        if let Some(alternate) = &self.alternate_prompt {
            one_cell("alternate_prompt", alternate)?;
        }
        self.indent.checked_add(2).ok_or("indent is too large")?;
        one_cell("gap", &self.gap)?;
        match &self.scrolled {
            Scrolled::Rows(marks) | Scrolled::Rules(marks) => marks.check()?,
            Scrolled::Scrollbar { thumb, inset } => {
                if self.sides.is_none() || *inset == 0 || thumb.is_empty() {
                    return Err("a frame's scrollbar needs sides, an inset and thumb glyphs".into());
                }
                for glyph in thumb {
                    one_cell("scrolled.thumb", glyph)?;
                }
            }
            Scrolled::LastColumn { .. } | Scrolled::Unmarked(_) => {
                return Err("frame requires scrolled.position rows, rules or scrollbar".into());
            }
        }
        if let Some(sides) = &self.sides {
            one_cell("sides.left", &sides.left)?;
            one_cell("sides.right", &sides.right)?;
        }
        let texts = self
            .placeholder
            .iter()
            .flat_map(|placeholder| &placeholder.texts);
        if texts.into_iter().any(String::is_empty) {
            return Err("a placeholder text is empty".into());
        }
        if let Some(notice) = &self.notice {
            if notice.text.is_empty()
                || notice.text.trim() != notice.text
                || notice.text.chars().any(char::is_control)
            {
                return Err("a frame notice needs visible text without edge whitespace".into());
            }
            if notice.wait_kind == WaitKind::Unrecognized {
                return Err("a frame notice needs a recognized wait kind".into());
            }
        }
        Ok(())
    }
}

impl Editor {
    fn check(&self) -> Result<(), String> {
        if let Some(rail) = &self.rail {
            if !self.hardware_cursor
                || self.band.is_some()
                || !matches!(self.scrolled, Scrolled::Unmarked(_))
            {
                return Err(
                    "an editor rail requires a hardware cursor, unmarked scroll and no status band"
                        .into(),
                );
            }
            if !visible_prompt(&rail.fallback_prompt) {
                return Err(
                    "an editor rail needs a visible fallback prompt ending in a space".into(),
                );
            }
            if rail.other_modes.iter().any(|mode| {
                mode.is_empty()
                    || mode.trim() != mode
                    || mode.contains(" · ")
                    || mode.chars().any(char::is_control)
            }) {
                return Err(
                    "an editor rail's other modes need visible text without edge whitespace or ` · `"
                        .into(),
                );
            }
            if let Some(notice) = &rail.live_notice {
                if notice.text.is_empty()
                    || notice.text.trim() != notice.text
                    || notice.text.chars().any(char::is_control)
                {
                    return Err(
                        "an editor live notice needs visible text without edge whitespace".into(),
                    );
                }
                if notice.wait_kind == Some(WaitKind::Unrecognized) {
                    return Err("an editor live notice needs a recognized wait kind".into());
                }
            }
        }
        if let Some(band) = &self.band {
            if !self.hardware_cursor || !matches!(self.scrolled, Scrolled::Unmarked(_)) {
                return Err(
                    "an editor status band requires a hardware cursor and unmarked scroll".into(),
                );
            }
            if !visible_prompt(&band.prompt) {
                return Err(
                    "an editor status band needs a visible prompt ending in a space".into(),
                );
            }
        }
        if let Some(composer) = &self.composer {
            composer.check(self.band.is_some())?;
        }
        if self.most_rows == 0 {
            return Err("most_rows must be positive".into());
        }
        if self.least_rows.is_some_and(|least| least < 3) {
            return Err("least_rows must hold a row between two rules".into());
        }
        if self
            .question
            .as_ref()
            .is_some_and(|question| question.footer_rows == 0)
        {
            return Err("question.footer_rows must be positive".into());
        }
        match &self.scrolled {
            Scrolled::Rules(marks) => marks.check()?,
            Scrolled::Unmarked(height) if (1..=self.most_rows).contains(&height.min_rows) => {}
            _ => return Err("an editor must give scroll markers or its unmarked height".into()),
        }
        if (0.0..=1.0).contains(&self.most_share) && self.most_share != 0.0 {
            Ok(())
        } else {
            Err("most_share must be more than 0 and at most 1".into())
        }
    }
}

impl EditorComposer {
    /// The framed layout's last row starts with the band's prompt.
    fn check(&self, band: bool) -> Result<(), String> {
        if !band {
            return Err("an editor composer requires a status band, whose prompt it shares".into());
        }
        if !visible_prompt(&self.prompt) {
            return Err("an editor composer needs a visible prompt ending in a space".into());
        }
        one_cell("composer.rule", &self.rule)?;
        one_cell("composer.frame.corner", &self.frame.corner)?;
        let sides = std::iter::once((&self.frame.side, &self.frame.edges))
            .chain(self.sides.iter().map(|side| (&side.left, &side.edges)));
        for (left, edges) in sides {
            one_cell("a composer side", left)?;
            for edge in edges {
                one_cell("a composer edge", edge)?;
            }
        }
        if self.frame.edges.is_empty() {
            return Err("composer.frame.edges must list the glyphs that end its rows".into());
        }
        Ok(())
    }
}

impl CountedScroll {
    fn check(&self) -> Result<(), String> {
        counts_rows("scrolled.above", &self.above)?;
        counts_rows("scrolled.below", &self.below)
    }
}

impl FrameTranscript {
    fn check(&self, input: &InputRule) -> Result<(), String> {
        if !matches!(input, InputRule::Frame(_)) {
            return Err("status frame_transcript reads around an input frame".into());
        }
        let mut marks = self
            .idle_marks
            .iter()
            .chain([&self.answer, &self.queue_continuation]);
        if self.sign_in.is_empty() || marks.any(String::is_empty) {
            return Err(
                "status frame_transcript needs sign-in choices and marks that are not empty".into(),
            );
        }
        Ok(())
    }
}

impl BackgroundCorrection {
    fn check(&self, input: &InputRule) -> Result<(), String> {
        if !matches!(input, InputRule::Prompt(_)) {
            return Err("status background_correction reads above an input prompt".into());
        }
        if self.background.captures_len() != 2 {
            return Err("status background must have exactly one capture, the count".into());
        }
        let (count, plural) = (state::COUNT, state::PLURAL);
        let named_once = self.footer.matches(count).count() == 1;
        let rest = self.footer.replace(count, "").replace(plural, "");
        if named_once && !rest.contains("${") {
            return Ok(());
        }
        Err(format!(
            "status footer must name {count} exactly once and nothing else to fill in but {plural}"
        ))
    }
}

impl TurnError {
    fn check(&self, input: &InputRule) -> Result<(), String> {
        if !matches!(input, InputRule::Box(_)) {
            return Err("status turn_error reads above an input box".into());
        }
        if self.error.captures_len() != 2 {
            return Err(
                "status error must have exactly one capture, the start of the error's words".into(),
            );
        }
        Ok(())
    }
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

/// A prompt an editor's reader finds at the start of a row: visible, ending in a space.
fn visible_prompt(prompt: &str) -> bool {
    !prompt.trim().is_empty() && prompt.ends_with(' ') && !prompt.chars().any(char::is_control)
}

/// A marker the input's reader compares with one cell: one character, one column wide.
fn one_cell(field: &str, marker: &str) -> Result<(), String> {
    let mut chars = marker.chars();
    let one = chars.next().filter(|_| chars.next().is_none());
    if one.and_then(unicode_width::UnicodeWidthChar::width) == Some(1) {
        return Ok(());
    }
    Err(format!(
        "{field} {marker:?} must be one character one column wide"
    ))
}

/// A pattern whose one capture counts rows.
fn counts_rows(field: &str, pattern: &Pattern) -> Result<(), String> {
    if pattern.captures_len() == 2 {
        Ok(())
    } else {
        Err(format!(
            "{field} must have exactly one capture, the number of rows"
        ))
    }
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

/// What the rules say about the CLIs' MCP clients, in the order `facade` lists the CLIs. A
/// release always reads its rules: one whose rule files cannot be read fails their tests.
fn mcp_rules() -> impl Iterator<Item = &'static McpRule> {
    rules().unwrap_or_default().iter().map(|rule| &rule.mcp)
}

/// The `_meta` keys in which the CLIs' tool calls name their session.
pub fn session_meta_keys() -> impl Iterator<Item = &'static str> {
    mcp_rules().filter_map(|mcp| mcp.session_meta_key.as_deref())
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
        FILES[0].1.to_string()
    }

    fn refusal(name: &str, text: &str) -> String {
        Rule::parse(name, text).expect_err("the rule must be refused")
    }

    #[test]
    fn embedded_input_rules_use_one_shape_for_hidden_row_markers() {
        for (cli, source) in FILES {
            let rule: serde_json::Value = serde_json::from_str(source).unwrap();
            let input = rule["input"].as_object().unwrap();
            for field in ["above", "below", "scroll_marks"] {
                assert!(!input.contains_key(field), "{cli}: {field}");
            }
            let position = match cli {
                "agy" | "muse" | "devin" | "qoder" => "rows",
                "claude" | "pi" | "kimi" => "rules",
                "codex" => "last_column",
                "omp" | "copilot" => "unmarked",
                "grok" => "scrollbar",
                _ => {
                    assert!(!input.contains_key("scrolled"), "{cli}");
                    continue;
                }
            };
            let scrolled = input["scrolled"].as_object().unwrap();
            assert_eq!(scrolled["position"], position, "{cli}");
            if position == "scrollbar" {
                assert_eq!(scrolled.len(), 3, "{cli}: {scrolled:?}");
                assert!(scrolled["inset"].as_u64().is_some(), "{cli}");
                assert!(scrolled["thumb"].as_array().is_some(), "{cli}");
                continue;
            }
            if position == "unmarked" {
                assert_eq!(scrolled.len(), 4, "{cli}: {scrolled:?}");
                for field in ["min_rows", "reserved_rows", "min_reserved_rows"] {
                    assert!(scrolled[field].as_u64().is_some(), "{cli}: {field}");
                }
                continue;
            }
            assert_eq!(scrolled.len(), 3, "{cli}: {scrolled:?}");
            for field in ["above", "below"] {
                assert!(
                    scrolled[field]
                        .as_str()
                        .is_some_and(|mark| !mark.is_empty()),
                    "{cli}: {field}"
                );
            }
        }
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
        let codex = FILES[1].1;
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
        let codex = FILES[1].1;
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
        let names: Vec<&str> = rules()
            .unwrap()
            .iter()
            .map(|rule| rule.cli.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "claude", "codex", "agy", "muse", "opencode", "pi", "devin", "grok", "kiro-cli",
                "qoder", "omp", "copilot", "kimi", "fake"
            ]
        );
        let names = |files: &[(&str, &str)]| {
            files
                .iter()
                .map(|(name, _)| name.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(&FILES),
            [
                "claude", "codex", "agy", "muse", "opencode", "pi", "devin", "grok", "kiro-cli",
                "qoder", "omp", "copilot", "kimi"
            ],
            "what a release carries"
        );
        assert_eq!(
            names(&TEST_FILES),
            ["fake"],
            "the test CLI's rule, in debug builds only"
        );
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

    #[test]
    fn every_ruled_cli_enables_bracketed_paste_on_its_delivery_screens() {
        for rule in rules().unwrap() {
            assert!(rule.paste.brackets_delivery(), "{}", rule.cli);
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
    fn the_input_layout_s_glyphs_modes_and_geometry_are_checked() {
        let file = |cli: &str| FILES.iter().find(|(name, _)| *name == cli).unwrap().1;
        let without_band: Vec<&str> = file("omp")
            .lines()
            .filter(|line| !line.contains("\"band\""))
            .collect();
        assert!(refusal("omp", &without_band.join("\n")).contains("requires a status band"));
        for (cli, from, to, problem) in [
            (
                "omp",
                r#""prompt": "❯ ","#,
                r#""prompt": "❯","#,
                "visible prompt",
            ),
            (
                "omp",
                r#""corner": "╯""#,
                r#""corner": "─╯""#,
                "frame.corner",
            ),
            ("omp", r#""left": "▎""#, r#""left": """#, "a composer side"),
            ("omp", r#"["▌", "█"]"#, r#"["▌", "██"]"#, "a composer edge"),
            ("omp", r#"["│", "█"]"#, "[]", "composer.frame.edges"),
            ("copilot", r#"["Shell","#, r#"["Shell ","#, "other modes"),
            ("grok", r#""left": "│""#, r#""left": "│ ""#, "sides.left"),
            ("grok", r#""▂", "▃""#, r#""▂▃""#, "scrolled.thumb"),
            (
                "grok",
                r#""inset": 2"#,
                r#""inset": 0"#,
                "scrollbar needs sides",
            ),
            (
                "grok",
                r#""sides": { "left": "│", "right": "│" },"#,
                "",
                "scrollbar needs sides",
            ),
        ] {
            let text = file(cli);
            assert!(Rule::parse(cli, text).is_ok());
            let malformed = text.replacen(from, to, 1);
            assert_ne!(malformed, text, "{from}");
            let refused = refusal(cli, &malformed);
            assert!(refused.contains(problem), "{refused}");
        }
    }

    #[test]
    fn plain_hints_need_a_drawn_caret_and_a_submission_hint() {
        let kiro = FILES
            .iter()
            .find(|(name, _)| *name == "kiro-cli")
            .unwrap()
            .1;
        assert!(Rule::parse("kiro-cli", kiro).is_ok());
        let without_hint: Vec<&str> = kiro
            .lines()
            .filter(|line| !line.contains("\"submission_hint\""))
            .collect();
        assert!(refusal("kiro-cli", &without_hint.join("\n")).contains("plain_hints requires"));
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
            refusal("claude", &claude().replacen("\"frame\"", "\"window\"", 1))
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
                &claude().replacen("\"lower\":", "\"colour\": 1, \"lower\":", 1)
            )
            .contains("unknown field")
        );
        assert!(
            refusal(
                "claude",
                &claude().replacen("\"lower\": \"^─+$\"", "\"lower\": 7", 1)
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
    fn a_rule_file_with_a_bad_pattern_marker_or_count_is_refused() {
        assert!(
            refusal(
                "claude",
                &claude().replacen("\"upper\": \"", "\"upper\": \"(", 1)
            )
            .contains("regular expression")
        );
        assert!(
            refusal(
                "claude",
                &claude().replacen("\"prompt\": \"❯\"", "\"prompt\": \"❯❯\"", 1)
            )
            .contains("one character")
        );
        assert!(
            refusal(
                "claude",
                &claude().replacen("\"prompt\": \"❯\"", "\"prompt\": \"你\"", 1)
            )
            .contains("one column")
        );
        assert!(
            refusal(
                "claude",
                &claude().replacen("↑ (\\\\d+) more", "↑ \\\\d+ more", 1)
            )
            .contains("one capture")
        );
        let pi = FILES[5].1;
        assert!(
            refusal(
                "pi",
                &pi.replacen("\"most_rows\": 5", "\"most_rows\": 0", 1)
            )
            .contains("positive")
        );
        assert!(
            refusal(
                "pi",
                &pi.replacen("\"most_share\": 0.3", "\"most_share\": 1.5", 1)
            )
            .contains("most_share")
        );
        assert!(
            refusal(
                "pi",
                &pi.replacen("\"least_rows\": 3", "\"least_rows\": 2", 1)
            )
            .contains("least_rows")
        );
        assert!(
            refusal("pi", &pi.replacen("\"within\": 40", "\"within\": 0", 1)).contains("positive")
        );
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
        let twin = FILES[2]
            .1
            .replacen("\"cli\": \"agy\"", "\"cli\": \"twin\"", 1);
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
        let twin = FILES[2]
            .1
            .replacen("\"cli\": \"agy\"", "\"cli\": \"twin\"", 1)
            .replacen(session, "\"session\": { \"capture\": \"none\" }", 1);
        let error = read_rules(&[("agy", FILES[2].1), ("twin", &twin)]).unwrap_err();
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

    /// What each CLI's MCP client does that Facade Framework's server answers to: where a tool call names its
    /// session and which CLIs supply managed instructions through their own channel.
    #[test]
    fn each_cli_s_rule_says_what_its_mcp_client_does() {
        let opencode = find("opencode").unwrap().unwrap();
        assert!(matches!(
            opencode.mcp.native_relay_chain.as_deref(),
            Some([NativeRelayHost::ManagedExecutable])
        ));
        assert_eq!(
            session_meta_keys().collect::<Vec<_>>(),
            [
                "sessionId",
                "antigravity.google/root_conversation_id",
                "ai.opencode/sessionID"
            ]
        );
        let from_hook: Vec<&str> = rules()
            .unwrap()
            .iter()
            .map(|rule| rule.cli.as_str())
            .filter(|cli| managed_instructions_from_hook(cli))
            .collect();
        assert_eq!(from_hook, ["agy", "muse", "pi", "copilot", "kimi"]);
    }

    #[test]
    fn kimi_s_rule_uses_native_osc_and_auto_yolo_and_typed_input() {
        // SET-6, SET-12, SEC-2, START-67, MSG-33.
        let kimi = find("kimi").unwrap().unwrap();
        assert_eq!(kimi.display_name, "Kimi Code");
        assert_eq!(kimi.program, "kimi");
        for (name, value) in [
            ("KIMI_CODE_NO_AUTO_UPDATE", "1"),
            ("KIMI_CODE_TRUST_WORKSPACE", "1"),
            ("KIMI_CODE_EXPERIMENTAL_PROMPT_PREDICTION", "0"),
            ("PI_PROGRAM_STATUS", "1"),
        ] {
            assert_eq!(kimi.launch.env.get(name).map(String::as_str), Some(value));
        }
        assert!(kimi.status.is_none() && kimi.status_glyph.is_none());
        assert!(kimi.mcp.managed_instructions_from_hook);
        assert!(matches!(kimi.mcp.native_relay_chain.as_deref(), Some(chain) if chain.is_empty()));
        assert_eq!(kimi.session.capture, Capture::SessionStart);
        assert!(!kimi.session.resume_requires_saved_session);
        assert_eq!(
            kimi.resume_args("session_75cc249e-c4cf-47e1-90d0-7fdcb5f7a82a")
                .unwrap(),
            [
                "--session".to_string(),
                "session_75cc249e-c4cf-47e1-90d0-7fdcb5f7a82a".to_string()
            ]
        );
        assert!(kimi.choices.takes("model") && !kimi.choices.takes("effort"));
        assert!(kimi.paste.brackets_delivery());
        assert!(matches!(kimi.input.mechanism(), InputMechanism::Frame));
        let raw: serde_json::Value =
            serde_json::from_str(FILES.last().unwrap().1).expect("kimi.json parses as JSON");
        assert_eq!(raw["yolo"]["work"]["args"], serde_json::json!(["--auto"]));
        assert_eq!(
            raw["paste"]["enter_ms"],
            serde_json::json!(200),
            "settle time measured on Kimi 2.10.2"
        );
        assert_eq!(raw["paste"]["line_ms"], serde_json::json!(0));
        assert_eq!(raw["paste"]["submit_clear_ms"], serde_json::json!(500));
        assert_eq!(raw["paste"]["retry_submit_ms"], serde_json::json!(1000));
    }

    #[test]
    fn drawn_background_cursor_defaults_off_and_excludes_a_hidden_cursor_position() {
        // TERM-56: existing rules omit the flag and keep their current cursor handling.
        let claude: InputRule = serde_json::from_str(
            &serde_json::json!({
                "mechanism": "frame", "prompt": ">", "gap": " ",
                "upper": "^╭─+╮$", "lower": "^╰─+╯$",
                "scrolled": {"position": "rules", "above": "↑ ([0-9]+)", "below": "↓ ([0-9]+)"},
                "menus": []
            })
            .to_string(),
        )
        .unwrap();
        let InputRule::Frame(frame) = &claude else {
            unreachable!()
        };
        assert!(!frame.drawn_background_cursor && !frame.hidden_cursor_in_frame);

        let kimi: serde_json::Value =
            serde_json::from_str(include_str!("../../../rules/kimi.json")).unwrap();
        assert_eq!(
            kimi["input"]["drawn_background_cursor"],
            serde_json::json!(true)
        );
        let mut both = kimi["input"].clone();
        both["hidden_cursor_in_frame"] = serde_json::json!(true);
        let full: serde_json::Value = {
            let mut rule = kimi.clone();
            rule["input"] = both;
            rule
        };
        assert!(
            refusal("kimi", &full.to_string())
                .contains("hidden_cursor_in_frame and drawn_background_cursor cannot both be set")
        );
    }
}
