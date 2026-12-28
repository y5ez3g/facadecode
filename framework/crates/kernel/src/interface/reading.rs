//! Interprets a CLI's screen and reports to determine its state and detect when it needs a
//! response from the person (MSG-30, MSG-59).
//!
//! The default state reader must work even before anyone types. In a single frame, `input_edge`
//! looks for a border or uses the prompt and cursor position to locate the input box. Its edge
//! tells the reader where to look for signs of activity. For message delivery,
//! [`input_box`](crate::interface::input_box) checks where the message symbol appeared and tracks
//! that box across frames.
//!
//! Readers share one [`Frame`] so they see the same cells and cursor position when checking the
//! input box, waits, CLI state and the person's line (MSG-29, MSG-30, MSG-60). During a
//! synchronized update, the frame still shows the previous rows and marks the update as pending.
//!
//! The `reading` section of the CLI's JSON file defines the patterns. Unless a field specifies
//! otherwise, the reader matches them against logical lines after joining soft wraps and trimming
//! trailing spaces.

use std::borrow::Cow;
use std::num::NonZeroUsize;
use std::ops::{Deref, Range};
use std::sync::OnceLock;

use facade_base::model::agent::WaitKind;
use facade_screen::{BlockKind, ReportedState, Screen, ScreenView, VisibleCell};
use regex::{Regex, RegexSet, RegexSetBuilder};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use unicode_width::UnicodeWidthStr;

use crate::interface::catalog::{Cli, Profile, given};
use crate::interface::rule_text::Wrong;

/// Number of rows to search, counting up from the last row with text. For the row below a stored
/// input box, count all rows (MSG-33). For key hints in dialogs and hints about searching or
/// signing in, count only rows with text (MSG-59). A wrapped key hint may start above this range.
///
/// All CLIs use this limit. The drivers crate checks it against recorded screens in
/// `tests/input_box.rs`.
pub const BOTTOM_ROWS: usize = 6;

/// How the CLI's screen and reports are read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadingRule {
    /// What shows, around the message input, whether the CLI works, rests or waits (MSG-48). A CLI
    /// without it is not read that way.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "ComposerRule")]
    pub(crate) composer: Option<ComposerRule>,
    /// The glyph the CLI puts before its terminal title and leaves out when the terminal takes
    /// its reports.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Glyph")]
    pub(crate) glyph: Option<Glyph>,
    /// What shows that the CLI waits for the person (MSG-30, MSG-59).
    #[serde(default)]
    pub dialogs: Dialogs,
    /// What a start recognizes, and what it types then.
    #[serde(default)]
    pub(crate) startup: StartupRule,
    /// What differs on Windows.
    #[serde(default)]
    pub(crate) windows: ReadingWindows,
}

impl ReadingRule {
    pub(crate) fn check(&self) -> Result<(), Wrong> {
        if let Some(glyph) = &self.glyph {
            let empty = glyph.working.is_empty() || glyph.working.iter().any(String::is_empty);
            if empty || glyph.resting.is_empty() || glyph.frame_ms == 0 {
                return Err(Wrong::value(
                    "reading.glyph",
                    "reading.glyph requires at least one working glyph, a resting glyph and a \
                     positive frame_ms. Each glyph must be nonempty",
                ));
            }
        }
        let (trust, tools) = (&self.startup.trust, &self.startup.tools);
        let empty = trust.as_ref().is_some_and(|trust| {
            trust.confirm.is_empty() || trust.keys.iter().any(String::is_empty)
        }) || (tools.as_ref())
            .is_some_and(|tools| tools.text.is_empty() || tools.close.is_empty());
        if empty {
            return Err(Wrong::value(
                "reading.startup",
                "reading.startup contains an empty key or empty text",
            ));
        }
        Ok(())
    }
}

/// What the CLI draws around its message input, by which its state is read (MSG-48).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ComposerRule {
    /// Whether the CLI draws a frame around its message input or horizontal lines above and below
    /// it. If so, the reader uses the lowest row containing only frame characters as the input's
    /// edge. Otherwise, it searches upward from the cursor's line for the first line that begins
    /// with a prompt symbol to the left of the cursor. The search can skip only blank lines,
    /// indented lines and rows containing only frame characters.
    #[serde(default)]
    pub(crate) framed: bool,
    /// Shown on a launch or recovery screen that already shows the message input.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Pattern")]
    pub(crate) starting: Option<Pattern>,
    /// A line shown on the message input's edge or above it while the CLI works.
    #[serde(default)]
    pub(crate) working: Vec<Pattern>,
    /// Shown where the message input is not, while the CLI waits for a sign-in.
    #[serde(default)]
    pub(crate) authentication: Vec<Pattern>,
    /// Shown where the message input is not, while the CLI waits for an approval.
    #[serde(default)]
    pub(crate) permission: Vec<Pattern>,
}

/// The glyph before the CLI's terminal title.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Glyph {
    /// The frames shown in turn while the CLI works.
    pub working: Vec<String>,
    /// The glyph shown otherwise.
    pub resting: String,
    /// How long each frame shows, in milliseconds.
    pub frame_ms: u64,
}

/// What shows that the CLI waits for the person.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Dialogs {
    /// A fixed sign-in notice. If the message input is visible, the notice counts only next to it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "SignIn")]
    pub sign_in: Option<SignIn>,
    /// Menus and questions whose kind is known. The first that shows counts.
    #[serde(default)]
    pub menus: Vec<Menu>,
    /// Key hints and shell mode indicators in the last six nonblank rows. A wrapped hint may start
    /// higher.
    #[serde(default)]
    pub controls: PatternSet,
    /// Search and sign-in hints in the last six rows with text.
    #[serde(default)]
    pub notices: PatternSet,
    /// Keyboard instructions for a list or a status line for a running shell command, on any row.
    #[serde(default)]
    pub lists: PatternSet,
}

/// A fixed sign-in notice.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SignIn {
    /// The whole notice, which may wrap between words.
    pub text: String,
    /// Whether it is drawn bold.
    pub bold: bool,
}

/// A menu or question whose kind is known.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Menu {
    /// The line that shows it.
    pub selected: Pattern,
    /// What the line right under that one shows.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Pattern")]
    pub next: Option<Pattern>,
    /// A further line below it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Hint")]
    pub hint: Option<Hint>,
    /// What the CLI waits for.
    pub wait_kind: MenuKind,
}

/// A line below a menu's own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Hint {
    /// The line.
    pub pattern: Pattern,
    /// How many lines below it may stand. Any without it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "NonZeroUsize")]
    pub within: Option<NonZeroUsize>,
}

/// What a menu waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MenuKind {
    /// A sign-in.
    Auth,
    /// An approval.
    Permission,
    /// An answer.
    Question,
}

impl From<MenuKind> for WaitKind {
    fn from(kind: MenuKind) -> WaitKind {
        match kind {
            MenuKind::Auth => WaitKind::Auth,
            MenuKind::Permission => WaitKind::Permission,
            MenuKind::Question => WaitKind::Question,
        }
    }
}

/// What a start recognizes, and what it types then.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartupRule {
    /// The question whether to trust the folder.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "TrustQuestion")]
    pub trust: Option<TrustQuestion>,
    /// The CLI's panel of MCP servers (START-42, START-47).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "ToolsPanel")]
    pub tools: Option<ToolsPanel>,
}

/// The question whether to trust the folder, and the keys that answer it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrustQuestion {
    /// Some line of the question.
    pub shown: Pattern,
    /// The trusting answer, selected or not.
    pub answer: Pattern,
    /// The trusting answer while it is selected.
    pub selected: Pattern,
    /// Pressed in order, these bring the selection from the first answer to the trusting one.
    pub keys: Vec<String>,
    /// Pressed last, this gives the selected answer.
    pub confirm: String,
}

/// The CLI's panel of MCP servers, and what opens and closes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolsPanel {
    /// The command that opens the panel, which starts the servers.
    pub text: String,
    /// The line that shows the panel's command alone in the input.
    pub typed: Pattern,
    /// The line that shows Facade Framework's server ready.
    pub ready: Pattern,
    /// A line that shows the panel open.
    pub opened: Pattern,
    /// The key that closes it.
    pub close: String,
}

/// What differs on Windows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadingWindows {
    /// Whether the CLI draws an emoji with U+FE0F one column wide, clears the cell after it and
    /// keeps a flag in one cell (TERM-45).
    #[serde(default)]
    pub(crate) narrow_selector: bool,
}

/// A regular expression of a rule file, compiled as the file is read.
#[derive(Clone, Debug)]
pub struct Pattern(Regex);

impl Deref for Pattern {
    type Target = Regex;

    fn deref(&self) -> &Regex {
        &self.0
    }
}

impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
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

impl Serialize for Pattern {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl JsonSchema for Pattern {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "Pattern".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "format": "regex" })
    }
}

/// A regular expression with exactly one capture.
#[derive(Clone, Debug, PartialEq)]
pub struct CapturePattern(Pattern);

impl CapturePattern {
    /// Whether the expression matches `text`, whatever its capture holds.
    pub fn is_match(&self, text: &str) -> bool {
        self.0.is_match(text)
    }

    /// What the capture holds where the expression matches `text`: none too where the match leaves
    /// the capture out, which `is_match` tells apart.
    pub fn capture<'t>(&self, text: &'t str) -> Option<&'t str> {
        Some(self.0.captures(text)?.get(1)?.as_str())
    }
}

impl<'de> Deserialize<'de> for CapturePattern {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let pattern = Pattern::deserialize(deserializer)?;
        if pattern.captures_len() != 2 {
            let source = pattern.as_str();
            return Err(D::Error::custom(format!(
                "{source:?} must contain exactly one capture group"
            )));
        }
        Ok(CapturePattern(pattern))
    }
}

/// Regular expressions tried together, without regard to case, on lines without the spaces around
/// them.
#[derive(Clone, Debug, Default)]
pub struct PatternSet(RegexSet);

impl Deref for PatternSet {
    type Target = RegexSet;

    fn deref(&self) -> &RegexSet {
        &self.0
    }
}

impl PartialEq for PatternSet {
    fn eq(&self, other: &Self) -> bool {
        self.patterns() == other.patterns()
    }
}

impl<'de> Deserialize<'de> for PatternSet {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let sources = Vec::<String>::deserialize(deserializer)?;
        RegexSetBuilder::new(sources)
            .case_insensitive(true)
            .build()
            .map(PatternSet)
            .map_err(D::Error::custom)
    }
}

impl Serialize for PatternSet {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.patterns().serialize(serializer)
    }
}

impl JsonSchema for PatternSet {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "PatternSet".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        Vec::<Pattern>::json_schema(generator)
    }
}

/// How a CLI's driver reads its state.
pub trait Reading {
    /// Whether to read the screen given the current state and its source. By default, the driver
    /// does so only if the CLI defines `reading.composer` and no native report supplies the current
    /// state.
    fn reads_frame(
        &self,
        profile: &Profile,
        source: StateSource,
        _base: Option<BaseState>,
    ) -> bool {
        profile.reading.composer.is_some() && source != StateSource::Reports
    }

    /// Interprets a frame to replace the current state or correct a native report when
    /// `reads_frame` returns `true`. By default, frames captured during a synchronized update yield
    /// no state.
    fn read_frame(&self, profile: &Profile, frame: &Frame) -> FrameReading {
        // The rows are the ones from before the update the CLI is drawing.
        let settled = !frame.synchronized_update;
        FrameReading::Replace(settled.then(|| composer_state(profile, frame)).flatten())
    }

    /// MSG-30: what the frame asks the person for where the CLI's state reads as blocked. Like
    /// every wait it is read whatever the state came from, and from the rows that show, also while
    /// an update holds the next ones.
    fn read_block(&self, profile: &Profile, frame: &Frame) -> Option<BlockKind> {
        match composer_state(profile, frame)? {
            ScreenState::Blocked(kind) => Some(kind),
            ScreenState::Working | ScreenState::Idle | ScreenState::Error(_) => None,
        }
    }

    /// MSG-28: whether the frame shows that the CLI still prepares its start, so that its message
    /// input takes no line yet, whatever state the CLI reports.
    fn still_starting(&self, _profile: &Profile, _frame: &Frame) -> bool {
        false
    }

    /// The state that a report of `state` with the words `text` means. A report that clears the
    /// state is no such report.
    fn rewrite_report(
        &self,
        _profile: &Profile,
        state: ReportedState,
        _text: Option<&str>,
    ) -> ReportedState {
        state
    }

    /// Whether the CLI's reports call a question that its answer asks a wait. A driver that says so
    /// also gives [`Reading::answer_rows`], which end that wait (MSG-48).
    fn answers_ask(&self) -> bool {
        false
    }

    /// The three rows that show the CLI's input frame again after an answer, by which the actor
    /// tells that the turn has ended, for a CLI whose reports end a turn before the answer is drawn
    /// (MSG-48). The actor asks whatever the state came from.
    fn answer_rows(&self, _profile: &Profile, _frame: &Frame) -> Option<[usize; 3]> {
        None
    }
}

/// Where the current state came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateSource {
    /// Nowhere: nothing has told it.
    Unreported,
    /// The state comes from the terminal screen.
    Screen,
    /// The state comes from the CLI's native reports.
    Reports,
}

/// The state before a correction from the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BaseState {
    /// The CLI is idle.
    Idle,
    /// The CLI is working.
    Working,
    /// The CLI has finished a turn.
    Done,
    /// The CLI is waiting for the person.
    Blocked,
    /// The CLI's last turn failed.
    Error,
    /// The CLI asked to report what it is doing and has not reported since.
    Asked,
    /// The CLI took back what it reported.
    TakenBack,
    /// The CLI's screen shows nothing its rule recognizes.
    Unrecognized,
}

/// What a CLI's screen shows it doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScreenState {
    /// The screen shows work in progress.
    Working,
    /// The screen shows that the CLI is idle.
    Idle,
    /// Waiting for the person.
    Blocked(BlockKind),
    /// Its last turn failed, with the CLI's own words.
    Error(String),
}

/// What one frame says of the state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameReading {
    /// The screen becomes the source, and this the state. None where the screen shows nothing that
    /// is recognized.
    Replace(Option<ScreenState>),
    /// This covers the state the reports gave. None takes an earlier correction back.
    Correct(Option<ScreenState>),
}

/// See [`Reading::reads_frame`].
pub fn reads_frame(cli: &Cli, source: StateSource, base: Option<BaseState>) -> bool {
    cli.driver().reads_frame(cli.profile(), source, base)
}

/// See [`Reading::read_frame`].
pub fn read_frame(cli: &Cli, frame: &Frame) -> FrameReading {
    cli.driver().read_frame(cli.profile(), frame)
}

/// See [`Reading::still_starting`].
pub fn still_starting(cli: &Cli, frame: &Frame) -> bool {
    cli.driver().still_starting(cli.profile(), frame)
}

/// See [`Reading::rewrite_report`].
pub fn rewrite_report(cli: &Cli, state: ReportedState, text: Option<&str>) -> ReportedState {
    cli.driver().rewrite_report(cli.profile(), state, text)
}

/// MSG-30, MSG-59. Checks the visible rows for a sign-in notice, a menu, a blocked state or dialog
/// controls, in that order. Dialog controls alone yield `WaitKind::Unknown`. These checks apply
/// regardless of the source of the state, even during a synchronized update.
pub fn read_wait(cli: &Cli, frame: &Frame) -> Option<WaitKind> {
    let dialogs = &cli.profile().reading.dialogs;
    let notice = dialogs.sign_in.as_ref();
    if notice.is_some_and(|notice| notice.shows(frame)) {
        return Some(WaitKind::Auth);
    }
    if !dialogs.menus.is_empty() {
        let page = Page::of(frame);
        if let Some(menu) = dialogs.menus.iter().find(|menu| menu.shows(&page)) {
            return Some(menu.wait_kind.into());
        }
    }
    if let Some(kind) = read_block(cli, frame) {
        return Some(wait_kind(kind));
    }
    control_row(cli.profile(), frame).map(|_| WaitKind::Unknown)
}

/// The wait that a block, reported or read from the screen, is.
pub fn wait_kind(kind: BlockKind) -> WaitKind {
    match kind {
        BlockKind::Auth => WaitKind::Auth,
        BlockKind::Question => WaitKind::Question,
        BlockKind::Permission => WaitKind::Permission,
    }
}

/// See [`Reading::answers_ask`].
pub fn answers_ask(cli: &Cli) -> bool {
    cli.driver().answers_ask()
}

/// See [`Reading::answer_rows`].
pub fn answer_rows(cli: &Cli, frame: &Frame) -> Option<[usize; 3]> {
    cli.driver().answer_rows(cli.profile(), frame)
}

/// What a start recognizes and types.
pub fn startup(cli: &Cli) -> &StartupRule {
    &cli.profile().reading.startup
}

/// What the CLI's title shows for its state.
pub fn glyph(cli: &Cli) -> Option<&Glyph> {
    cli.profile().reading.glyph.as_ref()
}

/// Whether the CLI, on Windows, draws an emoji with U+FE0F one column wide (TERM-45).
pub fn narrow_selector(cli: &Cli) -> bool {
    cli.profile().reading.windows.narrow_selector
}

/// What a screen showed at one moment. It reads as its [`ScreenView`] and never changes.
#[derive(Debug, Default)]
pub struct Frame {
    view: ScreenView,
    lines: OnceLock<Vec<String>>,
}

impl Frame {
    /// The frame `screen` shows now, in the row storage of `storage`, whatever that held.
    pub fn of(screen: &Screen, mut storage: ScreenView) -> Frame {
        screen.refresh_view(&mut storage);
        Frame::from(storage)
    }

    /// Each row's text, from the top, with the spaces it ends in. A row that the terminal wrapped
    /// into the next is a row of its own.
    pub fn lines(&self) -> &[String] {
        self.lines.get_or_init(|| {
            let text = |row: &Vec<VisibleCell>| row.iter().map(VisibleCell::text).collect();
            self.view.rows.iter().map(text).collect()
        })
    }

    /// A row's text without its trailing spaces; a row past either end of the screen is blank.
    pub fn line(&self, row: usize) -> &str {
        self.lines().get(row).map_or("", |line| line.trim_end())
    }

    /// The view, whose row storage another frame can take.
    pub fn into_view(self) -> ScreenView {
        self.view
    }
}

impl From<ScreenView> for Frame {
    fn from(view: ScreenView) -> Frame {
        Frame {
            view,
            lines: OnceLock::new(),
        }
    }
}

impl Deref for Frame {
    type Target = ScreenView;

    fn deref(&self) -> &ScreenView {
        &self.view
    }
}

/// The screen as logical lines, from the top. A driver reads it and cannot change it.
pub struct Page {
    lines: Vec<Line>,
    /// The top line began above the screen, so its start is not known.
    cut_at_top: bool,
    width: usize,
    cursor: Option<(usize, usize)>,
    cursor_visible: bool,
}

impl Page {
    /// Joins soft-wrapped rows into logical lines.
    pub fn of(view: &Frame) -> Page {
        // For each logical line, keep its first screen row, all its cells and the end column on its
        // last row.
        let mut joined: Vec<(usize, Vec<&VisibleCell>, usize)> =
            Vec::with_capacity(view.rows.len());
        let mut cursor = None;
        // How many rows the line has over the current one.
        let mut over = 0;
        for (at, (row, &continues)) in view.rows.iter().zip(&view.continues).enumerate() {
            let end = row
                .iter()
                .rfind(|cell| !cell.text().trim().is_empty())
                .map_or(0, |cell| cell.column + cell.text().width().max(1));
            match joined.last_mut() {
                Some((_, line, last)) if continues => {
                    line.extend(row);
                    *last = end;
                    over += 1;
                }
                _ => {
                    joined.push((at, row.iter().collect(), end));
                    over = 0;
                }
            }
            if at == view.cursor.1 {
                cursor = Some((joined.len() - 1, over * view.cols + view.cursor.0));
            }
        }
        Page {
            lines: joined
                .iter()
                .map(|(row, cells, end)| Line::of(*row, cells, *end))
                .collect(),
            cut_at_top: view.continues.first().copied().unwrap_or(false),
            width: view.cols,
            cursor,
            cursor_visible: view.cursor_visible,
        }
    }

    /// The number of logical lines on the page.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Whether the page contains no logical lines.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// How many columns the screen has.
    pub fn width(&self) -> usize {
        self.width
    }

    /// What each line shows, from the top.
    pub fn texts(&self) -> impl DoubleEndedIterator<Item = &str> + ExactSizeIterator {
        self.lines.iter().map(|line| line.text.as_str())
    }

    /// Whether the first cell of line `at` is drawn bold.
    pub fn bold(&self, at: usize) -> bool {
        self.lines[at].bold
    }

    /// Whether line `at` shows something, and every cell from its first character to its last is
    /// drawn dim.
    pub fn dim(&self, at: usize) -> bool {
        self.lines[at].dim
    }

    /// What line `at` shows, without the spaces it ends in.
    pub fn text(&self, at: usize) -> &str {
        &self.lines[at].text
    }

    /// Whether line `at` shows nothing.
    pub fn blank(&self, at: usize) -> bool {
        self.lines[at].text.is_empty()
    }

    /// Whether line `at` starts with two spaces or more.
    pub fn indented(&self, at: usize) -> bool {
        self.lines[at].text.starts_with("  ")
    }

    /// The screen row that line `at` starts on.
    fn row(&self, at: usize) -> usize {
        self.lines[at].row
    }

    /// The line the terminal's cursor is on, visible or hidden, and its column in that line.
    fn cursor(&self) -> Option<(usize, usize)> {
        self.cursor
    }

    /// Whether line `at` shows the upper or lower edge of a frame and nothing else: a horizontal
    /// line, with or without a corner at either end.
    fn frame_edge(&self, at: usize) -> bool {
        let text = self.lines[at].text.trim_start();
        let text = text.strip_prefix(corner).unwrap_or(text);
        let text = text.strip_suffix(corner).unwrap_or(text);
        !text.is_empty() && text.chars().all(horizontal)
    }

    /// The column of the prompt sign that line `at` starts with: after spaces alone, one character
    /// that is neither a letter, a digit nor a braille pattern, as spinners draw, with a space or
    /// nothing after it.
    fn prompt_sign(&self, at: usize) -> Option<usize> {
        let text = &self.lines[at].text;
        let mut shown = text.trim_start().chars();
        let sign = (shown.next())
            .filter(|c| !c.is_alphanumeric() && !matches!(c, '\u{2800}'..='\u{28ff}'));
        let alone = shown.next().is_none_or(char::is_whitespace);
        (sign.is_some() && alone).then(|| text.chars().take_while(|c| c.is_whitespace()).count())
    }

    /// Whether line `at` ends at the screen's right edge.
    pub fn reaches_edge(&self, at: usize) -> bool {
        self.lines[at].end >= self.width
    }

    /// Whether all of line `at` is on the screen.
    pub fn whole(&self, at: usize) -> bool {
        !(at == 0 && self.cut_at_top)
    }

    /// Whether line `at` holds the rest of the line over it, wrapped at a word: the line over it
    /// reaches so far right that this line's first word would not have fit after it and a space,
    /// with the margin on the right that the line over it has on the left. A line that is blank,
    /// follows a blank one or is indented by more than that space holds no rest.
    pub fn wraps_on(&self, at: usize) -> bool {
        let Some(over) = at.checked_sub(1).filter(|&over| !self.blank(over)) else {
            return false;
        };
        let text = self.text(at);
        let rest = text.strip_prefix(' ').unwrap_or(text);
        match rest.split(' ').next() {
            Some(word) if !word.is_empty() => {
                !fits_after(self.text(over), self.lines[over].end, word, self.width)
            }
            _ => false,
        }
    }

    /// MSG-59. The last line of the text that `pattern` matches from line `at` on: that line alone,
    /// or with the lines under it that its text wraps onto at words. A visible cursor on a line
    /// keeps it apart from the line over it.
    pub fn matched(&self, pattern: &Pattern, at: usize) -> Option<usize> {
        if pattern.is_match(self.text(at)) {
            return Some(at);
        }
        let mut text = self.text(at).to_owned();
        for last in at + 1..self.len() {
            let apart = self.cursor_visible && self.cursor.is_some_and(|(line, _)| line == last);
            if apart || !self.wraps_on(last) {
                break;
            }
            text.push(' ');
            text.push_str(self.text(last).trim_start());
            if pattern.is_match(&text) {
                return Some(last);
            }
        }
        None
    }

    /// The nearest line at or over `from` that `skip` does not skip; None past the top.
    pub fn climb(&self, from: Option<usize>, skip: impl Fn(usize) -> bool) -> Option<usize> {
        (0..=from?).rev().find(|&at| !skip(at))
    }
}

/// MSG-48. The state that the screen shows around the message input. A working line counts on the
/// input's edge, as in the hint of an empty input, or above it. Sign-in and approval screens take
/// its place, so their cues count only where no input shows. The frame is read as it is, also while
/// the CLI is drawing an update.
fn composer_state(profile: &Profile, frame: &Frame) -> Option<ScreenState> {
    let rule = profile.reading.composer.as_ref()?;
    let page = Page::of(frame);
    let shows = |lines: Range<usize>, patterns: &[Pattern]| {
        lines.filter(|&at| page.whole(at)).any(|at| {
            patterns
                .iter()
                .any(|pattern| pattern.is_match(page.text(at)))
        })
    };
    let starting = (rule.starting.as_ref())
        .is_some_and(|starting| page.texts().any(|text| starting.is_match(text)));
    let asks = |patterns: &[Pattern]| {
        (0..page.len()).filter(|&at| page.whole(at)).any(|at| {
            patterns
                .iter()
                .any(|pattern| page.matched(pattern, at).is_some())
        })
    };
    let edge = input_edge(&page, rule.framed).filter(|&edge| {
        !starting && control_row(profile, frame).is_none_or(|control| control < page.row(edge))
    });
    match edge {
        Some(edge) if shows(0..edge + 1, &rule.working) => Some(ScreenState::Working),
        Some(_) => Some(ScreenState::Idle),
        None if asks(&rule.authentication) => Some(ScreenState::Blocked(BlockKind::Auth)),
        None if asks(&rule.permission) => Some(ScreenState::Blocked(BlockKind::Permission)),
        None => None,
    }
}

/// MSG-48. Returns the index of the logical line that marks the input. One frame is enough, even
/// before anyone types. For framed inputs, uses the lowest line that contains only a frame border.
/// Otherwise, looks for a prompt sign to the left of the cursor column, starting on the cursor's
/// line and working up through any continuation lines. The CLI may hide the cursor or leave it on
/// the lower border while drawing the input.
fn input_edge(page: &Page, framed: bool) -> Option<usize> {
    if framed {
        return page.climb(page.len().checked_sub(1), |at| !page.frame_edge(at));
    }
    let (line, column) = page.cursor()?;
    let prompt = |at: usize| page.prompt_sign(at).is_some_and(|sign| sign < column);
    let goes_on = |at: usize| page.blank(at) || page.indented(at) || page.frame_edge(at);
    page.climb(Some(line), |at| !prompt(at) && goes_on(at))
        .filter(|&at| prompt(at))
}

/// See [`Reading::read_block`].
fn read_block(cli: &Cli, frame: &Frame) -> Option<BlockKind> {
    cli.driver().read_block(cli.profile(), frame)
}

impl SignIn {
    fn shows(&self, frame: &Frame) -> bool {
        // Sign-in instructions can wrap at word boundaries. A bold notice must be
        // uniformly styled, including on terminals with colors turned off.
        let mut rest = self.text.as_str();
        let page = Page::of(frame);
        let input = input_edge(&page, false);
        // The logical line that the row is part of.
        let mut at = 0;
        for (index, (row, line)) in frame.rows.iter().zip(frame.lines()).enumerate() {
            if index > 0 && !frame.continues[index] {
                at += 1;
            }
            let text = line.trim_end();
            if text.is_empty()
                || input.is_some_and(|input| !beside_input(&page, input, at))
                || self.bold
                    && row
                        .iter()
                        .take_while(|cell| cell.column < text.chars().count())
                        .any(|cell| !cell.bold || cell.colored != row[0].colored)
            {
                rest = &self.text;
                continue;
            }
            if text == rest || !self.bold && text.ends_with(rest) {
                return true;
            }
            rest = rest
                .strip_prefix(text)
                .and_then(|s| s.strip_prefix(' '))
                .unwrap_or(&self.text);
        }
        false
    }
}

/// MSG-59. Whether line `at` is one that the CLI draws beside its message input, whose prompt sign
/// line `input` starts with: right above it with no blank line between, or below the lower edge of
/// its frame. The other lines are the conversation and the draft, which can quote a notice. A line
/// that shows only the conversation's scroll bar, at the right edge, counts as blank.
fn beside_input(page: &Page, input: usize, at: usize) -> bool {
    if at < input {
        let blank = |line: usize| {
            page.blank(line) || page.indented(line) && page.text(line).trim_start() == "┃"
        };
        return !(at..input).any(blank);
    }
    let lower_edge = page
        .cursor()
        .and_then(|(line, _)| (line..page.len()).find(|&edge| page.frame_edge(edge)));
    lower_edge.is_some_and(|edge| at > edge)
}

impl Menu {
    fn shows(&self, page: &Page) -> bool {
        (0..page.len()).any(|at| {
            let Some(last) = page.matched(&self.selected, at) else {
                return false;
            };
            let mut below = last + 1..page.len();
            (self.next.as_ref()).is_none_or(|next| {
                (below.clone().next()).is_some_and(|at| page.matched(next, at).is_some())
            }) && self.hint.as_ref().is_none_or(|hint| {
                let within = hint.within.map_or(usize::MAX, NonZeroUsize::get);
                (below.by_ref().take(within)).any(|at| page.matched(&hint.pattern, at).is_some())
            })
        })
    }
}

/// Returns the first screen row of the lowest matching dialog control or notice (MSG-59). A list
/// control that fits on a single row can appear above any number of results. Other controls far
/// above the footer may belong to an earlier conversation.
pub fn control_row(profile: &Profile, frame: &Frame) -> Option<usize> {
    let dialogs = &profile.reading.dialogs;
    let cursor = frame.cursor_visible.then_some(frame.cursor.1);
    let mut wrapped = Vec::<String>::new();
    let mut below = None;
    (frame.lines().iter().enumerate())
        .rev()
        .filter(|(_, line)| !line.trim().is_empty())
        .enumerate()
        .find_map(|(offset, (row, line))| {
            let text = line.trim();
            let second = below.replace(row);
            if dialogs.lists.is_match(text)
                || offset < BOTTOM_ROWS
                    && (dialogs.controls.is_match(text) || dialogs.notices.is_match(text))
            {
                return Some(row);
            }
            // MSG-59. A blank row or a cursor on the next input line separates two
            // independent fragments even if together they would describe a menu.
            // Beyond the bottom rows, extend only a word wrap: the first
            // word below would not have fitted on the preceding row.
            if second != Some(row + 1)
                || cursor == second
                || offset >= BOTTOM_ROWS
                    && wrapped.first().is_some_and(|rest| {
                        let word = rest.split_whitespace().next().unwrap_or_default();
                        let end = line.trim_end().width();
                        fits_after(line, end, word, line.width())
                    })
            {
                wrapped.clear();
            }
            for rest in &mut wrapped {
                let (a, b) = match (text.strip_suffix('│'), rest.strip_prefix('│')) {
                    (Some(a), Some(b)) => (a.trim_end(), b.trim_start()),
                    _ => (text, rest.as_str()),
                };
                *rest = format!("{a} {b}");
                if [&dialogs.controls, &dialogs.notices, &dialogs.lists]
                    .iter()
                    .any(|patterns| patterns.is_match(rest))
                {
                    return Some(row);
                }
            }
            if offset < BOTTOM_ROWS {
                wrapped.push(text.to_owned());
            }
            None
        })
}

/// MSG-59. Whether `word` and a space before it fit after `line`, which ends at column `end`, on a
/// screen of `width` columns. A CLI that indents a line keeps the same margin on its right.
fn fits_after(line: &str, end: usize, word: &str, width: usize) -> bool {
    let margin = line.len() - line.trim_start_matches(' ').len();
    end + 1 + word.width() + margin <= width
}

/// One logical line. The methods of [`Page`] say what `text`, `bold` and `dim` hold.
struct Line {
    /// The screen row it starts on.
    row: usize,
    text: String,
    bold: bool,
    dim: bool,
    /// The column just right of its last character, on the row it ends on.
    end: usize,
}

impl Line {
    fn of(row: usize, cells: &[&VisibleCell], end: usize) -> Line {
        let drawn: Vec<usize> = (0..cells.len())
            .filter(|&at| !cells[at].text().trim().is_empty())
            .collect();
        let (text, dim) = match (drawn.first(), drawn.last()) {
            (Some(&first), Some(&last)) => (
                cells[..=last].iter().map(|cell| cell.text()).collect(),
                cells[first..=last].iter().all(|cell| cell.dim),
            ),
            _ => (String::new(), false),
        };
        Line {
            row,
            text,
            bold: cells.first().is_some_and(|cell| cell.bold),
            dim,
            end,
        }
    }
}

fn horizontal(c: char) -> bool {
    matches!(c, '─' | '━' | '┄' | '┅' | '┈' | '┉' | '╌' | '╍' | '═')
}

fn corner(c: char) -> bool {
    matches!(c, '┌'..='┛' | '╒'..='╝' | '╭'..='╰')
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::interface::catalog::Catalog;
    use crate::test_support::catalog;

    #[test]
    fn a_capture_pattern_has_exactly_one_capture() {
        let read = |source: &str| serde_json::from_value::<CapturePattern>(source.into());
        let count = read("^(\\d+) (?:job|jobs)$").unwrap();
        assert_eq!(count.capture("12 jobs"), Some("12"));
        assert_eq!(count.capture("no jobs"), None);
        assert!(!count.is_match("no jobs"));
        let optional = read("^(\\d+ )?jobs$").unwrap();
        assert_eq!(optional.capture("jobs"), None);
        assert!(optional.is_match("jobs"));
        for source in ["^\\d+$", "^(\\d+) (jobs)$"] {
            let error = read(source).unwrap_err().to_string();
            assert!(
                error.contains("must contain exactly one capture group"),
                "{error}"
            );
        }
        assert!(read("(").unwrap_err().to_string().contains("not a valid"));
    }

    fn screen(cols: u16, rows: u16, scrollback: usize, output: &str) -> Screen {
        let mut screen = Screen::new(cols, rows, scrollback);
        screen.feed(output.as_bytes());
        screen
    }

    fn composers() -> Catalog {
        let reading = json!({ "reading": {
            "composer": {
                "framed": true, "starting": "^Starting", "working": ["^\\* Working"],
                "authentication": ["^Sign in$"], "permission": ["^Allow\\?$"],
            },
            "dialogs": { "controls": ["^enter select · esc cancel$"] },
        } });
        let mut unframed = reading.clone();
        unframed["reading"]["composer"]["framed"] = json!(false);
        unframed["catalog"] = json!({ "order": 3 });
        catalog(&[
            ("reads", reading),
            ("unframed", unframed),
            ("reports", json!({ "catalog": { "order": 2 } })),
        ])
    }

    /// MSG-48. A driver that reads nothing of its own: the screen gives the state until the CLI
    /// reports, whatever the state before a correction, and only for a CLI with a composer. A
    /// screen that shows nothing known leaves no state, and a report means what it says.
    #[test]
    fn msg_48_a_cli_with_a_composer_is_read_until_it_reports() {
        use BaseState::{Asked, Blocked, Done, Error, Idle, TakenBack, Unrecognized, Working};
        let bases = [
            Idle,
            Working,
            Done,
            Blocked,
            Error,
            Asked,
            TakenBack,
            Unrecognized,
        ];
        let sources = [
            StateSource::Unreported,
            StateSource::Screen,
            StateSource::Reports,
        ];
        let catalog = composers();
        for (name, composer) in [("reads", true), ("unframed", true), ("reports", false)] {
            let cli = catalog.get(name).unwrap().unwrap();
            for source in sources {
                for base in bases.map(Some).into_iter().chain([None]) {
                    assert_eq!(
                        reads_frame(cli, source, base),
                        composer && source != StateSource::Reports,
                        "{name} {source:?} {base:?}"
                    );
                }
            }
            let blank = Screen::new(80, 24, 0).view().into();
            assert_eq!(
                read_frame(cli, &blank),
                FrameReading::Replace(None),
                "{name}"
            );
            for state in [ReportedState::Working, ReportedState::Idle] {
                assert_eq!(rewrite_report(cli, state, None), state, "{name}");
            }
        }
    }

    fn reads(cli: &str, output: &str) -> Option<ScreenState> {
        let catalog = composers();
        let cli = catalog.get(cli).unwrap().unwrap();
        let frame = Frame::of(&screen(40, 24, 100, output), ScreenView::default());
        let FrameReading::Replace(state) = read_frame(cli, &frame) else {
            panic!("{output:?} corrects a report");
        };
        let block = match &state {
            Some(ScreenState::Blocked(kind)) => Some(*kind),
            _ => None,
        };
        assert_eq!(read_block(cli, &frame), block, "{output:?}");
        state
    }

    #[test]
    fn msg_48_a_framed_input_shows_the_state_at_any_distance() {
        let far = "text\r\n".repeat(18);
        for (output, state) in [
            ("answer\r\n────\r\n> ", Some(ScreenState::Idle)),
            ("answer\r\n╭──╮\r\n│> │", Some(ScreenState::Idle)),
            ("* Working\r\n────\r\n> ", Some(ScreenState::Working)),
            (
                &format!("* Working\r\n{far}────\r\n> "),
                Some(ScreenState::Working),
            ),
            ("────\r\n> \r\n* Working", Some(ScreenState::Idle)),
            ("* Working\r\n> ", None),
            ("Starting\r\n────\r\n> ", None),
            (&format!("Starting\r\n{far}────\r\n> "), None),
            ("Sign in", Some(ScreenState::Blocked(BlockKind::Auth))),
            ("Allow?", Some(ScreenState::Blocked(BlockKind::Permission))),
            (
                &format!("Allow?\r\n{far}"),
                Some(ScreenState::Blocked(BlockKind::Permission)),
            ),
            ("Allow?\r\n────\r\n> ", Some(ScreenState::Idle)),
            ("────\r\n> One\r\nEnter select · Esc cancel", None),
            ("plain text", None),
            ("", None),
        ] {
            assert_eq!(reads("reads", output), state, "{output:?}");
        }
    }

    #[test]
    fn msg_48_an_unframed_input_is_the_line_the_cursor_is_on() {
        let far = "text\r\n".repeat(18);
        for (output, state) in [
            ("answer\r\n> ", Some(ScreenState::Idle)),
            ("answer\r\n> \x1b[?25l", Some(ScreenState::Idle)),
            (
                "answer\r\n> one\r\n  two\r\n\r\n  ",
                Some(ScreenState::Idle),
            ),
            ("> \r\n────\x1b[2D", Some(ScreenState::Idle)),
            (&format!("* Working\r\n{far}> "), Some(ScreenState::Working)),
            ("* Working\x1b[1;3H", Some(ScreenState::Working)),
            ("> \r\n* Working\x1b[1;3H", Some(ScreenState::Idle)),
            ("> \r\nStarting\x1b[1;3H", None),
            // The cursor is elsewhere, or not right of the sign.
            ("> \r\nanswer", None),
            (
                "Allow?\r\n> Yes\r\n  No\r\n",
                Some(ScreenState::Blocked(BlockKind::Permission)),
            ),
            ("Allow?\r\n> ", Some(ScreenState::Idle)),
            ("> One\r\nEnter select · Esc cancel\x1b[1;3H", None),
            // MSG-59. A visible cursor on the lower row prevents the reader from treating the two
            // rows as one wrapped control.
            (
                "> One\r\n  Enter select ·\r\n  Esc cancel",
                Some(ScreenState::Idle),
            ),
            ("> One\r\n  Enter select ·\r\n  Esc cancel\x1b[?25l", None),
        ] {
            assert_eq!(reads("unframed", output), state, "{output:?}");
        }
    }

    /// MSG-30: an update the CLI has begun hides its state, and not that it waits.
    #[test]
    fn a_wait_shows_while_an_update_is_drawn() {
        let catalog = composers();
        let cli = catalog.get("reads").unwrap().unwrap();
        let mut screen = Screen::new(40, 14, 100);
        screen.feed(b"Sign in");
        let mut view = screen.view();
        view.synchronized_update = true;
        let frame = Frame::from(view);
        assert_eq!(read_frame(cli, &frame), FrameReading::Replace(None));
        assert_eq!(read_block(cli, &frame), Some(BlockKind::Auth));
    }

    #[test]
    fn a_report_means_what_it_says_unless_the_driver_differs() {
        let catalog = composers();
        let cli = catalog.get("reports").unwrap().unwrap();
        let state = rewrite_report(cli, ReportedState::Working, Some("words"));
        assert_eq!(state, ReportedState::Working);
        assert_eq!(answer_rows(cli, &Frame::default()), None);
    }

    fn dialogs() -> Catalog {
        let more = json!({ "reading": {
            "composer": { "framed": true, "permission": ["^Allow\\?$"] },
            "dialogs": {
                "sign_in": { "text": "Sign in to go on", "bold": true },
                "menus": [{
                    "selected": "^> \\S", "next": "^  \\S",
                    "hint": { "pattern": "^Pick one$", "within": 3 }, "wait_kind": "question",
                }],
                "controls": ["^enter select · esc cancel$"],
                "notices": ["^type to find$"],
                "lists": ["^↑ up · ↓ down · / search$"],
            },
        } });
        catalog(&[("sample", more)])
    }

    fn wait(output: &str) -> Option<WaitKind> {
        let catalog = dialogs();
        read_wait(
            catalog.get("sample").unwrap().unwrap(),
            &screen(40, 14, 0, output).view().into(),
        )
    }

    #[test]
    fn msg_30_the_most_specific_wait_counts() {
        let controls = "Enter select · Esc cancel";
        for (output, kind) in [
            ("\x1b[1mSign in to go on", Some(WaitKind::Auth)),
            ("\x1b[1mSign in\r\nto go on", Some(WaitKind::Auth)),
            ("Sign in to go on", None),
            ("> One\r\n  Two\r\nPick one", Some(WaitKind::Question)),
            ("> One\r\n  Two\r\n\r\n\r\nPick one", None),
            ("Allow?", Some(WaitKind::Permission)),
            (&format!("Allow?\r\n{controls}"), Some(WaitKind::Permission)),
            (controls, Some(WaitKind::Unknown)),
            ("an answer\r\n────\r\n", None),
        ] {
            assert_eq!(wait(output), kind, "{output:?}");
        }
    }

    #[test]
    fn msg_59_hints_count_in_the_bottom_rows_and_list_controls_anywhere() {
        let over =
            |control: &str, rows: usize| wait(&format!("{control}{}", "\r\nrow".repeat(rows)));
        for (control, within) in [
            ("enter select · esc cancel", Some(5)),
            ("type to find", Some(5)),
            ("↑ up · ↓ down · / search", None),
        ] {
            for rows in 0..13 {
                let shows = within.is_none_or(|within| rows <= within);
                assert_eq!(over(control, rows).is_some(), shows, "{control} {rows}");
            }
        }
    }

    #[test]
    fn msg_59_a_control_may_wrap_and_a_cursor_separates_its_parts() {
        for (upper, lower) in [
            ("enter select ·", "esc cancel"),
            ("↑ up · ↓ down ·", "/ search"),
        ] {
            // The cursor is on the lower part, as on an input line of its own.
            assert_eq!(wait(&format!("{upper}\r\n{lower}")), None);
            let hidden = format!("{upper}\r\n{lower}\x1b[?25l");
            assert_eq!(wait(&hidden), Some(WaitKind::Unknown));
            let apart = format!("{upper}\r\n\r\n{lower}\x1b[?25l");
            assert_eq!(wait(&apart), None);
        }
    }

    /// MSG-59. A question, a menu's lines and a notice count where their text wraps at words. Lines
    /// that end early, that a blank line parts or that the cursor is on are texts of their own.
    #[test]
    fn msg_59_a_dialog_s_text_may_wrap_at_words() {
        let more = json!({ "reading": {
            "composer": { "framed": true, "permission": ["^Trust this workspace\\?$"] },
            "dialogs": {
                "menus": [{
                    "selected": "^> Use the first$", "next": "^  Use the second$",
                    "hint": { "pattern": "^Pick one of these$", "within": 3 },
                    "wait_kind": "question",
                }],
                "notices": ["^type a name to find$"],
            },
        } });
        let catalog = catalog(&[("sample", more)]);
        let cli = catalog.get("sample").unwrap().unwrap();
        let menu = "> Use the\r\nfirst\r\n  Use the\r\nsecond";
        for (output, kind) in [
            (
                "Trust this\r\nworkspace?\x1b[?25l",
                Some(WaitKind::Permission),
            ),
            ("Trust this\r\nworkspace?\r\n", Some(WaitKind::Permission)),
            ("Trust this\r\nworkspace?", None),
            ("Trust this\r\n\r\nworkspace?\r\n", None),
            ("Trust\r\nthis\r\nworkspace?\r\n", None),
            (
                &format!("{menu}\r\nPick one of\r\nthese\r\n"),
                Some(WaitKind::Question),
            ),
            (&format!("{menu}\r\n\r\n\r\nPick one of\r\nthese\r\n"), None),
            ("type a name\r\nto find\r\n", Some(WaitKind::Unknown)),
        ] {
            let frame = screen(13, 14, 0, output).view().into();
            assert_eq!(read_wait(cli, &frame), kind, "{output:?}");
        }
    }

    /// MSG-59. A line indented on the left keeps the same margin on the right, so a word that would
    /// only fit in that margin wraps.
    #[test]
    fn msg_59_a_wrapped_line_keeps_its_margin_on_the_right() {
        for (text, wraps) in [
            (" enter select\r\n esc", true),
            (" enter selec\r\n esc", false),
            ("enter select\r\nesc", false),
            ("enter selects\r\nesc", false),
            ("enter selects.\r\nesc", true),
        ] {
            assert_eq!(Page::of(&view(17, 4, text)).wraps_on(1), wraps, "{text:?}");
        }
    }

    #[test]
    fn a_frame_keeps_what_the_screen_showed_when_it_was_taken() {
        let mut screen = Screen::new(8, 3, 0);
        screen.feed("你 a  \r\n\r\nlast".as_bytes());
        let frame = Frame::of(&screen, ScreenView::default());
        let shown = screen.view();
        screen.feed(b"\x1b[2J\x1b[Hnew");
        assert_eq!(*frame, shown, "its rows and cursor");
        assert_eq!(frame.lines(), ["你 a    ", "        ", "last    "]);
        assert_eq!(
            [0, 1, 2, 3].map(|row| frame.line(row)),
            ["你 a", "", "last", ""]
        );
    }

    #[test]
    fn a_frame_in_used_storage_shows_only_its_own_screen() {
        let mut large = Screen::new(12, 4, 0);
        large.feed(b"one\r\ntwo\r\nthree\r\nfour");
        let used = Frame::of(&large, ScreenView::default());
        assert_eq!(used.line(3), "four");
        let mut small = Screen::new(5, 2, 0);
        small.feed(b"x");
        let frame = Frame::of(&small, used.into_view());
        assert_eq!(*frame, small.view());
        assert_eq!(frame.lines(), ["x    ", "     "]);
    }

    fn view(cols: u16, rows: u16, output: &str) -> Frame {
        screen(cols, rows, 100, output).view().into()
    }

    #[test]
    fn a_page_joins_soft_wraps_and_knows_bold_starts_dim_text_and_a_cut_top_line() {
        let page = Page::of(&view(
            8,
            4,
            "\x1b[1m◆\x1b[22m answer wraps\r\n\x1b[2m  dim\x1b[22m  \r\n\x1b[2mdim\x1b[22m x",
        ));
        let read: Vec<(&str, bool, bool)> = page
            .lines
            .iter()
            .map(|line| (line.text.as_str(), line.bold, line.dim))
            .collect();
        assert_eq!(
            read,
            [
                ("◆ answer wraps", true, false),
                ("  dim", false, true),
                ("dim x", false, false)
            ]
        );
        assert!(!page.cut_at_top);
        assert_eq!(page.width, 8);
        let ends: Vec<bool> = (0..page.len()).map(|at| page.reaches_edge(at)).collect();
        assert_eq!(ends, [false, false, false]);
        let page = Page::of(&view(4, 2, "abcdefghij"));
        assert!(page.cut_at_top, "the first line began above the screen");
        let texts: Vec<&str> = page.lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["efghij"]);
        assert!(!page.reaches_edge(0), "the row it ends on counts");
        assert!(Page::of(&view(4, 2, "abcd")).reaches_edge(0));
    }

    #[test]
    fn a_page_knows_the_edges_of_frames_and_prompt_signs() {
        let edge = |text: &str| Page::of(&view(20, 1, text)).frame_edge(0);
        for text in ["────", "─", "  ╭──╮", " └━━┘", "┌──", "══"]
        {
            assert!(edge(text), "{text:?}");
        }
        for text in [
            "",
            "╭",
            "╭╮",
            "│",
            "├──┤",
            "─┬─",
            "── a ──",
            "╰── a ─╯",
            "---",
            "——",
        ] {
            assert!(!edge(text), "{text:?}");
        }
        let sign = |text: &str| Page::of(&view(20, 1, text)).prompt_sign(0);
        for (text, column) in [
            ("›", Some(0)),
            (" > text", Some(1)),
            ("* ", Some(0)),
            ("", None),
            ("text", None),
            ("1 text", None),
            ("/text", None),
            ("⠋ text", None),
        ] {
            assert_eq!(sign(text), column, "{text:?}");
        }
    }

    #[test]
    fn a_page_gives_the_cursor_its_column_in_a_wrapped_line() {
        let cursor = |output: &str| Page::of(&view(8, 4, output)).cursor();
        assert_eq!(cursor("one\r\ntwo"), Some((1, 3)));
        assert_eq!(cursor("one\r\nabcdefghij"), Some((1, 10)));
        assert_eq!(cursor("one\x1b[?25l"), Some((0, 3)));
    }

    /// MSG-59. A dialog that only a menu describes shows no control, and still waits.
    #[test]
    fn msg_59_a_dialog_may_be_known_by_its_menu_alone() {
        let menu = json!({
            "selected": "^> \\S", "hint": { "pattern": "^Pick one$" }, "wait_kind": "question",
        });
        let dialogs = json!({ "reading": { "dialogs": { "menus": [menu] } } });
        let catalog = catalog(&[("sample", dialogs)]);
        let cli = catalog.get("sample").unwrap().unwrap();
        let frame = view(40, 10, "> One\r\n  Two\r\nPick one");
        assert_eq!(control_row(cli.profile(), &frame), None);
        assert_eq!(read_wait(cli, &frame), Some(WaitKind::Question));
    }

    /// MSG-30. A control that only one CLI draws holds no other CLI's delivery.
    #[test]
    fn msg_30_a_control_counts_only_for_the_cli_that_draws_it() {
        let draws = |order: u64, control: &str| {
            let dialogs = json!({ "controls": [control] });
            json!({ "catalog": { "order": order }, "reading": { "dialogs": dialogs } })
        };
        let catalog = catalog(&[
            ("one", draws(1, "^enter next · esc skip$")),
            ("other", draws(2, "^enter confirm$")),
        ]);
        let wait_of = |cli| {
            let row = view(80, 24, "Enter next · Esc skip");
            read_wait(catalog.get(cli).unwrap().unwrap(), &row)
        };
        assert_eq!(wait_of("one"), Some(WaitKind::Unknown));
        assert_eq!(wait_of("other"), None);
    }
}
