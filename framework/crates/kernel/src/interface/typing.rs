//! Encodes keys, pastes and the parts of a message as terminal input. The encoder uses the CLI's
//! `typing` rules and the terminal's current modes. The typist decides when to write each
//! sequence and what the screen must show first.

use std::time::Duration;

use facade_base::key_input::{Key, PASTE_END, PASTE_START};
use facade_base::terminal::{KeyRecord, key_down_records, key_down_records_len};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::interface::catalog::{Cli, given};
use crate::interface::rule_text::Wrong;

/// [`PASTE_START`] as text.
const OPENER: &str = "\x1b[200~";

/// [`PASTE_END`] as text.
const CLOSER: &str = "\x1b[201~";

/// How to type into a CLI.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Typing {
    /// The wait before Enter after text typed directly, in milliseconds.
    pub(crate) enter_ms: u64,
    /// How much longer for each line of that text, in milliseconds.
    pub(crate) line_ms: u64,
    /// What differs on Windows (MSG-33, MSG-34).
    pub windows: ConsoleRule,
}

impl Typing {
    pub(crate) fn check(&self) -> Result<(), Wrong> {
        let windows = &self.windows;
        let console_only = windows.per_char_ms != 0
            || windows.records_above_bmp
            || windows.line_break.is_some()
            || windows.after_paste.is_some();
        if console_only && windows.mode != WindowsMode::Console {
            return Err(Wrong::value(
                "typing.windows",
                "typing.windows includes settings that require console mode",
            ));
        }
        Ok(())
    }
}

/// How to type into a CLI on Windows. Only `mode` and `drop_final_breaks` apply to all modes. The
/// other fields apply only to `console` mode.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ConsoleRule {
    /// How text goes to the CLI.
    pub mode: WindowsMode,
    /// Whether to remove all trailing whitespace from a message if that whitespace includes a line
    /// break (MSG-33).
    pub(crate) drop_final_breaks: bool,
    /// The wait before Enter for each UTF-16 code unit of the text typed, in milliseconds.
    pub per_char_ms: u64,
    /// Characters above U+FFFF go as win32-input-mode key-down records: the CLI loses them
    /// otherwise.
    pub records_above_bmp: bool,
    /// The key that puts a line break in the CLI's input. A message's line breaks go as that key
    /// where the CLI submits on Enter and tells a pasted Enter from a typed one only by time.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    #[schemars(with = "LineBreakKey")]
    pub line_break: Option<LineBreakKey>,
    /// The key pressed after the text and before Enter, for a CLI that holds fast typing as a
    /// paste burst until a key that types no character ends it, and takes an Enter during the
    /// burst as a line break.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    #[schemars(with = "BurstEndKey")]
    pub after_paste: Option<BurstEndKey>,
}

impl ConsoleRule {
    /// How to type into the CLI on Windows. None where text goes as on other systems.
    pub fn typing(&self) -> Option<ConsoleTyping> {
        match self.mode {
            WindowsMode::Paste => None,
            WindowsMode::KeyRecords => Some(ConsoleTyping::KEY_RECORDS),
            WindowsMode::Console => Some(ConsoleTyping {
                per_char: Duration::from_millis(self.per_char_ms),
                records_above_bmp: self.records_above_bmp,
                line_break: self.line_break.map(LineBreakKey::record),
                burst_end_key: self.after_paste.map(BurstEndKey::record),
                key_records: false,
            }),
        }
    }
}

/// How text goes to a CLI on Windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WindowsMode {
    /// As a paste, as on other systems.
    #[default]
    Paste,
    /// For a CLI that reads console input records.
    Console,
    /// As a paste sent whole as key-down records, for a CLI that turns on win32-input-mode itself
    /// and keeps a bracketed paste's content as it arrives (MSG-33).
    KeyRecords,
}

/// A key that puts a line break in a CLI's input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LineBreakKey {
    /// Shift+Enter.
    ShiftEnter,
    /// Alt+Enter.
    AltEnter,
}

impl LineBreakKey {
    /// The key as a console takes it.
    fn record(self) -> KeyRecord {
        match self {
            Self::ShiftEnter => KeyRecord::SHIFT_ENTER,
            Self::AltEnter => KeyRecord::ALT_ENTER,
        }
    }
}

/// A key that types no character, which ends a CLI's paste burst.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BurstEndKey {
    /// The right arrow.
    Right,
}

impl BurstEndKey {
    /// The key as a console takes it.
    fn record(self) -> KeyRecord {
        match self {
            Self::Right => KeyRecord::RIGHT,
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

impl ConsoleTyping {
    /// The whole paste as key-down records, with no wait for each character.
    const KEY_RECORDS: ConsoleTyping = ConsoleTyping {
        per_char: Duration::ZERO,
        records_above_bmp: false,
        line_break: None,
        burst_end_key: None,
        key_records: true,
    };
}

/// The modes the CLI set in its terminal that change what a key or a paste is written as.
#[derive(Clone, Copy, Debug, Default)]
pub struct Modes {
    /// Whether the terminal expects markers around pasted text.
    pub bracketed_paste: bool,
    /// Whether cursor keys use application mode.
    pub application_cursor_keys: bool,
}

/// One write, by what it is for, which decides its form.
#[derive(Clone, Copy, Debug)]
pub enum TypedInput<'a> {
    /// A key that a call presses, in the terminal's cursor key mode.
    Key(Key),
    /// Text that a call types, in the terminal's paste mode, then the burst end key.
    Paste(&'a str),
    /// A message's symbol, in the terminal's paste mode, without the burst end key.
    Symbol(&'a str),
    /// The rest of a message, between paste brackets in every mode, then the burst end key.
    Body(&'a str),
    /// The Backspace that takes a message's symbol back.
    Retract,
    /// The Enter that submits a message.
    Submit,
    /// The marker that closes a paste cut short, written as the paste was.
    PasteEnd,
}

/// How the CLI takes typing.
pub fn rule(cli: &Cli) -> &Typing {
    &cli.profile().typing
}

/// How to type into the CLI where it reads console input records: Some only on Windows, which
/// `windows` says, for a CLI whose `typing.windows.mode` is `console`. Elsewhere the CLI reads
/// the terminal's bytes and needs nothing more.
pub fn console(cli: &Cli, windows: bool) -> Option<ConsoleTyping> {
    let mut typing = on_windows(cli, windows, WindowsMode::Console)?;
    if let Some(key) = perf_burst_end_key(cli.name()) {
        typing.burst_end_key = key.map(BurstEndKey::record);
    }
    Some(typing)
}

/// How to type into the CLI where it turns on win32-input-mode itself and keeps a bracketed
/// paste's content as it arrives: Some only on Windows, which `windows` says, for a CLI whose
/// `typing.windows.mode` is `key_records`. The whole paste goes as key-down records, with no
/// wait for each character, and keys go as before (MSG-33).
pub fn key_records(cli: &Cli, windows: bool) -> Option<ConsoleTyping> {
    on_windows(cli, windows, WindowsMode::KeyRecords)
}

/// Returns `true` if `windows` is true and the CLI's rule enables
/// `typing.windows.drop_final_breaks`. In that case, the typist removes all trailing whitespace
/// from a message if that whitespace includes a line break (MSG-33).
pub fn drops_final_breaks(cli: &Cli, windows: bool) -> bool {
    windows && rule(cli).windows.drop_final_breaks
}

/// Appends the bytes of `input` for a CLI that takes typing as `typing` says, in the terminal's
/// current `modes`.
pub fn encode(
    typing: Option<ConsoleTyping>,
    input: TypedInput<'_>,
    modes: Modes,
    bytes: &mut Vec<u8>,
) {
    match input {
        TypedInput::Key(Key::Character(c)) => {
            write_text(c.encode_utf8(&mut [0; 4]), records_above_bmp(typing), bytes);
        }
        TypedInput::Key(key) => key.write(modes.application_cursor_keys, bytes),
        TypedInput::Paste(text) => write_paste(text, modes.bracketed_paste, typing, bytes),
        TypedInput::Symbol(text) => write_paste_text(text, modes.bracketed_paste, typing, bytes),
        TypedInput::Body(text) => write_paste(text, true, typing, bytes),
        TypedInput::Retract => Key::Backspace.write(false, bytes),
        TypedInput::Submit => Key::Enter.write(false, bytes),
        TypedInput::PasteEnd if all_key_records(typing) => bytes.extend(key_down_records(CLOSER)),
        TypedInput::PasteEnd => bytes.extend(PASTE_END),
    }
}

/// The most bytes [`encode`] appends for `input` in any terminal mode, which reserves its room
/// before the mode is known. A symbol counts as a whole paste, with the burst end key.
pub fn most_bytes(typing: Option<ConsoleTyping>, input: TypedInput<'_>) -> usize {
    match input {
        TypedInput::Key(Key::Character(c)) => {
            text_size(c.encode_utf8(&mut [0; 4]), records_above_bmp(typing))
        }
        TypedInput::Key(key) => key.most_bytes(),
        TypedInput::Paste(text) | TypedInput::Symbol(text) | TypedInput::Body(text) => {
            paste_size(text, typing)
        }
        TypedInput::Retract => Key::Backspace.most_bytes(),
        TypedInput::Submit => Key::Enter.most_bytes(),
        TypedInput::PasteEnd if all_key_records(typing) => key_down_records_len(CLOSER),
        TypedInput::PasteEnd => PASTE_END.len(),
    }
}

/// How many bytes `text`, which holds no line break, adds to a paste it is part of.
pub fn most_bytes_in_paste(typing: Option<ConsoleTyping>, text: &str) -> usize {
    if all_key_records(typing) {
        key_down_records_len(text)
    } else {
        text_size(text, records_above_bmp(typing))
    }
}

/// Delay for direct typing with an explicit Enter. Automatic delivery uses MSG-34.
pub fn settle_time(rule: &Typing, text: &str) -> Duration {
    Duration::from_millis(rule.enter_ms + line_count(text) as u64 * rule.line_ms)
}

/// How much longer a CLI that reads console input records takes to read `text` a key at a time:
/// its wait for each UTF-16 code unit.
pub fn console_time(console: Option<ConsoleTyping>, text: &str) -> Duration {
    console.map_or(Duration::ZERO, |console| {
        console.per_char * text.encode_utf16().count() as u32
    })
}

fn on_windows(cli: &Cli, windows: bool, mode: WindowsMode) -> Option<ConsoleTyping> {
    let console = &rule(cli).windows;
    (windows && console.mode == mode).then(|| console.typing())?
}

/// In a measurement build, the key that replaces `after_paste` of CLI `cli`:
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

/// Calls [`write_paste_text`], then appends the burst end key if the console defines one.
fn write_paste(text: &str, bracketed: bool, console: Option<ConsoleTyping>, bytes: &mut Vec<u8>) {
    write_paste_text(text, bracketed, console, bytes);
    if let Some(key) = console.and_then(|console| console.burst_end_key) {
        key.write_press(bytes);
    }
}

/// A paste of `text`, between the paste brackets when `bracketed`. Its line breaks go as the
/// `console`'s line break key where it has one. Otherwise they go as returns between the brackets,
/// and as they are without brackets. Where the `console` types key records, every character of the
/// paste, brackets and line breaks too, goes as a key-down record (MSG-33).
fn write_paste_text(
    text: &str,
    bracketed: bool,
    console: Option<ConsoleTyping>,
    bytes: &mut Vec<u8>,
) {
    if all_key_records(console) {
        bytes.extend(key_down_records(&paste_characters(text, bracketed)));
        return;
    }
    let records = records_above_bmp(console);
    let Some(line_break) = console.and_then(|console| console.line_break) else {
        write_text(&paste_characters(text, bracketed), records, bytes);
        return;
    };
    if bracketed {
        bytes.extend(PASTE_START);
    }
    for (index, line) in with_returns(text).split('\r').enumerate() {
        if index > 0 {
            line_break.write_press(bytes);
        }
        write_text(line, records, bytes);
    }
    if bracketed {
        bytes.extend(PASTE_END);
    }
}

/// The characters of a paste of `text` without a console line break key: between the brackets
/// each line break as one return, and without them the text as it is.
fn paste_characters(text: &str, bracketed: bool) -> String {
    if !bracketed {
        return text.to_owned();
    }
    [OPENER, &with_returns(text), CLOSER].concat()
}

/// The most bytes [`write_paste`] writes for `text`, with the paste brackets or without, as the
/// `console` takes it.
fn paste_size(text: &str, console: Option<ConsoleTyping>) -> usize {
    if all_key_records(console) {
        return key_down_records_len(&paste_characters(text, true)).max(key_down_records_len(text));
    }
    let brackets = PASTE_START.len() + PASTE_END.len();
    let burst_end = console
        .and_then(|console| console.burst_end_key)
        .map_or(0, |key| key.press_len());
    let size = brackets + burst_end + text_size(text, records_above_bmp(console));
    let Some(key) = console.and_then(|console| console.line_break) else {
        // A line break goes as it is, or as one return between the brackets.
        return size;
    };
    // Each line break, a return, a line feed or the two together, goes as a press of the key.
    let ends = text.matches(['\r', '\n']).count();
    size - ends + (line_count(text) - 1) * key.press_len()
}

/// `text` as typed: with `records`, each character above U+FFFF as key-down records, which a
/// Windows console takes whole, and the rest as it is.
fn write_text(text: &str, records: bool, bytes: &mut Vec<u8>) {
    if !records {
        bytes.extend(text.as_bytes());
        return;
    }
    for c in text.chars() {
        let mut utf8 = [0; 4];
        let c = c.encode_utf8(&mut utf8);
        if c.len() == 4 {
            bytes.extend(key_down_records(c));
        } else {
            bytes.extend(c.as_bytes());
        }
    }
}

/// How many bytes [`write_text`] writes for `text`.
fn text_size(text: &str, records: bool) -> usize {
    if !records {
        return text.len();
    }
    text.chars()
        .map(|c| match c.len_utf8() {
            4 => key_down_records_len(c.encode_utf8(&mut [0; 4])),
            len => len,
        })
        .sum()
}

/// Whether characters above U+FFFF go as key-down records.
fn records_above_bmp(console: Option<ConsoleTyping>) -> bool {
    console.is_some_and(|console| console.records_above_bmp)
}

/// Whether the whole paste goes as key-down records (MSG-33).
fn all_key_records(console: Option<ConsoleTyping>) -> bool {
    console.is_some_and(|console| console.key_records)
}

fn line_count(text: &str) -> usize {
    1 + with_returns(text).matches('\r').count()
}

/// Replaces each line break (`\n`, `\r` or `\r\n`) with a single carriage return.
fn with_returns(text: &str) -> String {
    let returned = |c| if c == '\n' { '\r' } else { c };
    text.replace("\r\n", "\n").chars().map(returned).collect()
}

#[cfg(test)]
mod tests {
    use facade_base::key_input::NAMED_KEYS;
    use serde_json::{Value, json};

    use super::*;
    use crate::interface::catalog::tests::catalog;

    const PLAIN: Modes = Modes {
        bracketed_paste: false,
        application_cursor_keys: false,
    };

    const BRACKETED: Modes = Modes {
        bracketed_paste: true,
        application_cursor_keys: false,
    };

    /// A CLI that reads console input records, whose Enter submits and which puts a line break in
    /// its input for Shift+Enter.
    const CONSOLE: ConsoleTyping = ConsoleTyping {
        per_char: Duration::from_millis(3),
        records_above_bmp: true,
        line_break: Some(KeyRecord::SHIFT_ENTER),
        burst_end_key: None,
        key_records: false,
    };

    /// Shift+Enter pressed: going down, then up.
    const SHIFT_ENTER: &[u8] = b"\x1b[13;28;13;1;16;1_\x1b[13;28;13;0;16;1_";

    /// MSG-33, MSG-34. The mode of a CLI's rule picks the way, and only on Windows.
    #[test]
    fn msg_33_a_cli_s_windows_mode_picks_how_it_is_typed_into() {
        let ways = |windows: Value| {
            let catalog = catalog(&[("sample", json!({ "typing": { "windows": windows } }))]);
            let cli = catalog.get("sample").unwrap().unwrap();
            assert_eq!((console(cli, false), key_records(cli, false)), (None, None));
            (console(cli, true), key_records(cli, true))
        };
        assert_eq!(ways(json!({})), (None, None));
        assert_eq!(ways(json!({ "mode": "paste" })), (None, None));
        let rule = json!({
            "mode": "console", "per_char_ms": 3, "records_above_bmp": true, "line_break": "shift_enter",
        });
        assert_eq!(ways(rule), (Some(CONSOLE), None));
        let records = Some(ConsoleTyping::KEY_RECORDS);
        assert_eq!(ways(json!({ "mode": "key_records" })), (None, records));
    }

    fn encoded(typing: Option<ConsoleTyping>, input: TypedInput<'_>, modes: Modes) -> Vec<u8> {
        let mut bytes = Vec::new();
        encode(typing, input, modes, &mut bytes);
        bytes
    }

    fn pasted(typing: Option<ConsoleTyping>, text: &str, bracketed: bool) -> Vec<u8> {
        let modes = if bracketed { BRACKETED } else { PLAIN };
        encoded(typing, TypedInput::Paste(text), modes)
    }

    #[test]
    fn keys_go_as_a_terminal_sends_them_in_the_cli_s_cursor_mode() {
        let sent = |name: &str, application: bool| {
            let modes = Modes {
                application_cursor_keys: application,
                ..PLAIN
            };
            encoded(None, TypedInput::Key(Key::named(name).unwrap()), modes)
        };
        assert_eq!(sent("Up", false), b"\x1b[A");
        assert_eq!(sent("Up", true), b"\x1bOA");
        assert_eq!(sent("Home", true), b"\x1bOH");
        assert_eq!(sent("End", false), b"\x1b[F");
        assert_eq!(
            sent("PageUp", true),
            b"\x1b[5~",
            "only cursor keys, Home, and End change"
        );
        assert_eq!(sent("Ctrl+C", false), [3]);
        assert_eq!(sent("Shift+Tab", false), b"\x1b[Z");
        assert_eq!(sent("界", false), "界".as_bytes());
        for name in NAMED_KEYS {
            assert_eq!(
                sent(name, false).len(),
                sent(name, true).len(),
                "{name} counts the same in both modes"
            );
        }
    }

    #[test]
    fn a_paste_is_bracketed_with_carriage_returns_only_when_the_cli_asked_for_bracketed_paste() {
        let pasted = |bracketed| pasted(None, "one\ntwo\r\nthree\rfour\tend", bracketed);
        assert_eq!(
            pasted(true),
            b"\x1b[200~one\rtwo\rthree\rfour\tend\x1b[201~"
        );
        assert_eq!(pasted(false), b"one\ntwo\r\nthree\rfour\tend");
    }

    #[test]
    fn a_line_break_of_a_paste_goes_as_the_console_s_line_break_key_and_never_as_a_return() {
        let text = "📨 Message m1 from s01 (a2@desk)\none\r\ntwo\rthree\n\nfour";
        let lines = [
            [
                key_down_records("📨"),
                b" Message m1 from s01 (a2@desk)".to_vec(),
            ]
            .concat(),
            b"one".to_vec(),
            b"two".to_vec(),
            b"three".to_vec(),
            Vec::new(),
            b"four".to_vec(),
        ];
        for bracketed in [true, false] {
            let out = pasted(Some(CONSOLE), text, bracketed);
            let mut expected = lines.join(SHIFT_ENTER);
            if bracketed {
                expected = [PASTE_START, &expected, PASTE_END].concat();
            }
            assert_eq!(out, expected, "bracketed: {bracketed}");
            assert!(!out.contains(&b'\r') && !out.contains(&b'\n'));
        }
        // A CLI without the key has its line breaks as before.
        let without = ConsoleTyping {
            line_break: None,
            ..CONSOLE
        };
        for (bracketed, expected) in [
            (true, &b"\x1b[200~one\rtwo\x1b[201~"[..]),
            (false, b"one\r\ntwo"),
        ] {
            let out = pasted(Some(without), "one\r\ntwo", bracketed);
            assert_eq!(out, expected, "bracketed: {bracketed}");
        }
    }

    /// MSG-33: a console rule's burst end key goes once, pressed, after the whole text and
    /// its paste brackets, so the CLI ends its paste burst before Enter.
    #[test]
    fn the_burst_end_key_follows_the_text_as_one_press() {
        let console = ConsoleTyping {
            burst_end_key: Some(KeyRecord::RIGHT),
            ..CONSOLE
        };
        let right = b"\x1b[39;77;0;1;256;1_\x1b[39;77;0;0;256;1_";
        for bracketed in [true, false] {
            let out = pasted(Some(console), "one\ntwo", bracketed);
            assert!(
                out.ends_with(right),
                "{bracketed}: {:?}",
                String::from_utf8_lossy(&out)
            );
            let without = pasted(Some(CONSOLE), "one\ntwo", bracketed);
            assert_eq!(out[..out.len() - right.len()], without[..], "{bracketed}");
        }
    }

    /// MSG-33, MSG-37. The symbol follows the terminal's paste mode and has no burst end key. The
    /// rest of the message goes between the brackets in either mode, with it. The keys around them
    /// are the same in every mode, and a cut paste closes in the form it was written in.
    #[test]
    fn a_message_is_written_by_the_purpose_of_each_part() {
        let burst_end = ConsoleTyping {
            burst_end_key: Some(KeyRecord::RIGHT),
            ..CONSOLE
        };
        let mut right = Vec::new();
        KeyRecord::RIGHT.write_press(&mut right);
        let typing = Some(burst_end);
        assert_eq!(encoded(typing, TypedInput::Symbol("x"), PLAIN), b"x");
        assert_eq!(
            encoded(typing, TypedInput::Symbol("x"), BRACKETED),
            b"\x1b[200~x\x1b[201~"
        );
        let application = Modes {
            application_cursor_keys: true,
            ..PLAIN
        };
        for modes in [PLAIN, BRACKETED, application] {
            assert_eq!(
                encoded(typing, TypedInput::Body("rest"), modes),
                [b"\x1b[200~rest\x1b[201~", &right[..]].concat()
            );
            for typing in [None, typing, Some(ConsoleTyping::KEY_RECORDS)] {
                assert_eq!(encoded(typing, TypedInput::Retract, modes), b"\x7f");
                assert_eq!(encoded(typing, TypedInput::Submit, modes), b"\r");
            }
            assert_eq!(encoded(typing, TypedInput::PasteEnd, modes), PASTE_END);
            let records = Some(ConsoleTyping::KEY_RECORDS);
            let closed = encoded(records, TypedInput::PasteEnd, modes);
            assert_eq!(closed, key_down_records("\x1b[201~"));
            assert!(encoded(records, TypedInput::Body("x"), modes).ends_with(&closed));
        }
    }

    /// The bytes a paste is counted are never fewer than it writes, with the paste brackets or
    /// without, for a CLI that reads console input records or not: line breaks alone, of each
    /// kind and together, blank lines, characters above U+FFFF alone and among the rest. Where a
    /// key breaks the lines, the count is what a bracketed paste writes.
    #[test]
    fn a_paste_is_counted_as_its_bytes_in_the_terminal_at_most() {
        let records_only = ConsoleTyping {
            line_break: None,
            ..CONSOLE
        };
        let key_only = ConsoleTyping {
            records_above_bmp: false,
            ..CONSOLE
        };
        let burst_end = ConsoleTyping {
            burst_end_key: Some(KeyRecord::RIGHT),
            ..CONSOLE
        };
        let texts = [
            String::new(),
            "plain".into(),
            "\n".repeat(1000),
            "\r\n".repeat(1000),
            "\r".repeat(1000),
            "\n\r\n\r\r\n\n\n\r\r".repeat(100),
            "😀".repeat(1000),
            "a😀\r\n\n😀b\r😀\u{ffff}\u{10ffff}\r\n".repeat(100),
        ];
        for text in &texts {
            for console in [
                None,
                Some(CONSOLE),
                Some(records_only),
                Some(key_only),
                Some(burst_end),
                Some(ConsoleTyping::KEY_RECORDS),
            ] {
                let counted = most_bytes(console, TypedInput::Paste(text));
                for bracketed in [true, false] {
                    let out = pasted(console, text, bracketed);
                    assert!(
                        out.len() <= counted,
                        "{} > {counted}: {console:?}, bracketed: {bracketed}, {:?}",
                        out.len(),
                        &text[..text.len().min(20)]
                    );
                    if bracketed && console.is_some_and(|console| console.line_break.is_some()) {
                        assert_eq!(out.len(), counted, "{console:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn text_added_to_a_paste_adds_the_bytes_counted_for_it() {
        for typing in [None, Some(CONSOLE), Some(ConsoleTyping::KEY_RECORDS)] {
            let [without, with] = ["one", "one "].map(|text| pasted(typing, text, true).len());
            assert_eq!(
                with - without,
                most_bytes_in_paste(typing, " "),
                "{typing:?}"
            );
        }
    }
}
