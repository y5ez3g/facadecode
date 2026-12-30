//! Reads the host's terminal colors and grapheme cluster mode for Attach.

use std::borrow::Cow;
use std::io::{self, Write};
use std::time::{Duration, Instant};

use facade_base::console::{ConsoleRead, ConsoleReader};
use facade_base::model::terminal::TerminalColors;

use super::ConsoleLease;
use super::display::escapes;

const NAMED_COLORS: usize = 3;
const QUERIES: [&str; 19] = [
    "10;", "11;", "12;", "4;0;", "4;1;", "4;2;", "4;3;", "4;4;", "4;5;", "4;6;", "4;7;", "4;8;",
    "4;9;", "4;10;", "4;11;", "4;12;", "4;13;", "4;14;", "4;15;",
];
const GRAPHEME_MODE_QUERY: &[u8] = b"\x1b[?2027$p";
/// Asks for the terminal's name and version (XTVERSION). macOS Terminal implements no mode query
/// and prints the last character of the grapheme mode query; it answers no version query and
/// prints nothing for it. So only a terminal that reports its version is asked for the mode
/// (TERM-43).
const VERSION_QUERY: &[u8] = b"\x1b[>0q";
const VERSION_REPORT: &[u8] = b"\x1bP>|";
/// Asks for the terminal's device attributes. Every terminal answers, and after the replies to the
/// queries before it, so the answer ends the wait, and one that comes before a version report
/// means the terminal reports none.
const LAST_QUERY: &[u8] = b"\x1b[c";
/// The longest a launch waits for the answers. A nearby terminal takes a few milliseconds and one
/// at the far end of an SSH connection a round trip, or two when it reports its version.
const RESPONSE_TIME: Duration = Duration::from_secs(1);
const MAX_VALUE_LEN: usize = 64;

/// Whether Shell can ask the terminal for its colors: a shell's background job may not read it,
/// and a terminal without escape sequences would print the question.
pub(super) fn asks_colors() -> bool {
    facade_base::console::owns_input()
        && std::env::var("TERM").map_or(cfg!(windows), |term| term != "dumb")
}

#[derive(Default)]
pub(super) struct Probe {
    pub(super) colors: TerminalColors,
    lease: Option<ConsoleLease>,
    reader: Option<ConsoleReader>,
    keys: Vec<u8>,
    replies: Replies,
}

impl Probe {
    pub(super) fn read() -> io::Result<Self> {
        Self::read_queries(QUERIES.len(), asks_colors())
    }

    /// Reads the host colors used for handback of an already running agent's attachment.
    pub(super) fn read_named() -> io::Result<Self> {
        Self::read_queries(NAMED_COLORS, true)
    }

    fn read_queries(count: usize, grapheme_mode: bool) -> io::Result<Self> {
        let Ok(mut reader) = ConsoleReader::new() else {
            return Ok(Self::default());
        };
        let Ok(lease) = ConsoleLease::acquire() else {
            return Ok(Self::default());
        };
        {
            let mut out = io::stdout().lock();
            out.write_all(&first_queries(count, grapheme_mode))?;
            out.flush()?;
        }
        let mut probe = Self {
            lease: Some(lease),
            replies: Replies::awaiting_queries(count, grapheme_mode),
            ..Self::default()
        };
        let deadline = Instant::now() + RESPONSE_TIME;
        let mut buf = [0; super::READ_BYTES];
        loop {
            match reader.read_until(&mut buf, deadline) {
                Ok(Some(ConsoleRead::Keys(n @ 1..))) => {
                    probe
                        .replies
                        .take_replies(&buf[..n], &mut probe.keys, Some(&mut probe.colors));
                    if probe.replies.ask_grapheme_mode() {
                        let mut out = io::stdout().lock();
                        out.write_all(GRAPHEME_MODE_QUERY)?;
                        out.write_all(LAST_QUERY)?;
                        out.flush()?;
                    } else if !probe.replies.awaiting {
                        break;
                    }
                }
                Ok(Some(ConsoleRead::Keys(0)) | None) | Err(_) => break,
                Ok(Some(_)) => {}
            }
        }
        probe.reader = Some(reader);
        Ok(probe)
    }

    /// Reads the colors for a launch that leaves the console to the shell. What the person typed
    /// meanwhile goes back to the shell.
    pub(super) fn read_colors() -> io::Result<TerminalColors> {
        let mut probe = Self::read_queries(QUERIES.len(), false)?;
        let lease = probe.lease.take();
        let colors = probe.colors;
        let (_, keys, _) = probe.into_input();
        drop(lease);
        facade_base::console::return_input(&keys);
        Ok(colors)
    }

    pub(super) fn take_lease(&mut self) -> Option<ConsoleLease> {
        self.lease.take()
    }

    pub(super) fn take_host_colors(&mut self) -> HostColors {
        HostColors {
            original: std::mem::take(&mut self.replies.named),
            ..HostColors::default()
        }
    }

    pub(super) fn host_grapheme_mode(&self) -> Option<bool> {
        self.replies.grapheme_mode
    }

    /// Gives Attach its first keys and keeps any confirmed reply prefix for the next read.
    pub(super) fn into_input(mut self) -> (Option<ConsoleReader>, Vec<u8>, Replies) {
        self.replies.release_short_prefix(&mut self.keys);
        (self.reader, self.keys, self.replies)
    }
}

/// The queries a probe starts with: the colors, the version when it may ask for the grapheme
/// cluster mode, and the device attributes.
fn first_queries(count: usize, grapheme_mode: bool) -> Vec<u8> {
    let mut queries = Vec::new();
    for query in &QUERIES[..count] {
        queries.extend_from_slice(format!("\x1b]{query}?\x1b\\").as_bytes());
    }
    if grapheme_mode {
        queries.extend_from_slice(VERSION_QUERY);
    }
    queries.extend_from_slice(LAST_QUERY);
    queries
}

#[derive(Default)]
pub(super) struct Replies {
    /// Whether an answer can still arrive: not after the answer to the last query.
    awaiting: bool,
    unanswered: [bool; QUERIES.len()],
    pending: Vec<u8>,
    /// Whether the version report can still arrive: it was asked, and the device attributes have
    /// not arrived.
    version_pending: bool,
    /// Whether the terminal reported its version, until the grapheme cluster mode is asked.
    version_reported: bool,
    grapheme_mode_pending: bool,
    grapheme_mode: Option<bool>,
    /// The host can report more than eight bits per channel.
    named: [Option<Vec<u8>>; NAMED_COLORS],
}

impl Replies {
    fn awaiting_queries(count: usize, grapheme_mode: bool) -> Self {
        let mut replies = Self {
            awaiting: true,
            version_pending: grapheme_mode,
            ..Self::default()
        };
        replies.unanswered[..count].fill(true);
        replies
    }

    /// Whether to ask for the grapheme cluster mode now: once, after the device attributes, when a
    /// version report came before them. Then waits for the mode and the device attributes again.
    fn ask_grapheme_mode(&mut self) -> bool {
        if self.awaiting || !std::mem::take(&mut self.version_reported) {
            return false;
        }
        self.awaiting = true;
        self.grapheme_mode_pending = true;
        true
    }

    /// Filters one Attach read without changing the launch colors.
    pub(super) fn filter<'a>(&mut self, input: &'a [u8]) -> Cow<'a, [u8]> {
        if !self.awaiting {
            return Cow::Borrowed(input);
        }
        let mut keys = Vec::new();
        self.take_replies(input, &mut keys, None);
        self.release_short_prefix(&mut keys);
        Cow::Owned(keys)
    }

    fn release_short_prefix(&mut self, keys: &mut Vec<u8>) {
        if self.pending.len() < 3 {
            keys.append(&mut self.pending);
        }
    }

    fn take_replies(
        &mut self,
        input: &[u8],
        keys: &mut Vec<u8>,
        mut colors: Option<&mut TerminalColors>,
    ) {
        self.pending.extend_from_slice(input);
        let mut bytes = self.pending.as_slice();
        while self.awaiting {
            let Some(start) = bytes.iter().position(|&byte| byte == 0x1b) else {
                break;
            };
            keys.extend_from_slice(&bytes[..start]);
            bytes = &bytes[start..];
            match reply(
                bytes,
                &self.unanswered,
                self.version_pending,
                self.grapheme_mode_pending,
            ) {
                Reply::Partial => {
                    let consumed = self.pending.len() - bytes.len();
                    self.pending.drain(..consumed);
                    return;
                }
                Reply::Other => {
                    keys.push(bytes[0]);
                    bytes = &bytes[1..];
                }
                Reply::Last { len } => {
                    self.awaiting = false;
                    bytes = &bytes[len..];
                }
                Reply::Version { len } => {
                    self.version_pending = false;
                    self.version_reported = true;
                    bytes = &bytes[len..];
                }
                Reply::GraphemeMode { enabled, len } => {
                    self.grapheme_mode_pending = false;
                    self.grapheme_mode = enabled;
                    bytes = &bytes[len..];
                }
                Reply::Color { slot, value, len } => {
                    self.unanswered[slot] = false;
                    if let Some(colors) = colors.as_deref_mut() {
                        let color = rgb_color(value);
                        if slot < NAMED_COLORS && color.is_some() {
                            self.named[slot] = Some(value.to_vec());
                        }
                        match slot {
                            0 => colors.foreground = color,
                            1 => colors.background = color,
                            2 => colors.cursor = color,
                            _ => colors.ansi[slot - 3] = color,
                        }
                    }
                    bytes = &bytes[len..];
                }
            }
        }
        keys.extend_from_slice(bytes);
        self.pending.clear();
    }
}

#[derive(Default)]
pub(super) struct HostColors {
    original: [Option<Vec<u8>>; NAMED_COLORS],
    changed: [bool; NAMED_COLORS],
}

impl HostColors {
    /// Records the named colors that the CLI's forwarded OSC setters and resets can change.
    pub(super) fn observe_output(&mut self, bytes: &[u8]) {
        if self.original.iter().all(Option::is_none) {
            return;
        }
        for body in escapes(bytes).filter_map(|sequence| sequence.strip_prefix(b"]")) {
            let body = body.split(|&byte| byte == 0x07).next().unwrap_or_default();
            let mut fields = body.split(|&byte| byte == b';');
            let first = match fields.next() {
                Some([b'1', number @ b'0'..=b'2']) => usize::from(number - b'0'),
                Some([b'1', b'1', number @ b'0'..=b'2']) => {
                    self.changed[usize::from(number - b'0')] = true;
                    continue;
                }
                _ => continue,
            };
            for (changed, value) in self.changed[first..].iter_mut().zip(fields) {
                *changed |= !value.is_empty() && value != b"?";
            }
        }
    }

    pub(super) fn restore(&self, output: &mut Vec<u8>) {
        for ((query, original), changed) in QUERIES.iter().zip(&self.original).zip(self.changed) {
            if changed && let Some(value) = original {
                output.extend_from_slice(b"\x1b]");
                output.extend_from_slice(query.as_bytes());
                output.extend_from_slice(value);
                output.extend_from_slice(b"\x1b\\");
            }
        }
    }
}

enum Reply<'a> {
    Partial,
    Other,
    Color {
        slot: usize,
        value: &'a [u8],
        len: usize,
    },
    GraphemeMode {
        enabled: Option<bool>,
        len: usize,
    },
    Version {
        len: usize,
    },
    /// The device attributes.
    Last {
        len: usize,
    },
}

fn reply<'a>(
    bytes: &'a [u8],
    unanswered: &[bool; QUERIES.len()],
    version_pending: bool,
    grapheme_mode_pending: bool,
) -> Reply<'a> {
    const MODE_REPORT: &[u8] = b"\x1b[?2027;";
    if version_pending {
        if VERSION_REPORT.starts_with(bytes) {
            return Reply::Partial;
        }
        if let Some(text) = bytes.strip_prefix(VERSION_REPORT) {
            return string_reply(text, |_, len| Reply::Version {
                len: VERSION_REPORT.len() + len,
            });
        }
    }
    if grapheme_mode_pending {
        if MODE_REPORT.starts_with(bytes) {
            return Reply::Partial;
        }
        if let Some(status) = bytes.strip_prefix(MODE_REPORT) {
            match status {
                [b'0'..=b'4'] | [b'0'..=b'4', b'$'] => return Reply::Partial,
                [value @ b'0'..=b'4', b'$', b'y', ..] => {
                    return Reply::GraphemeMode {
                        enabled: match value {
                            b'1' => Some(true),
                            b'2' => Some(false),
                            _ => None,
                        },
                        len: MODE_REPORT.len() + 3,
                    };
                }
                _ => {}
            }
        }
    }
    if let Some(attributes) = bytes.strip_prefix(b"\x1b[?") {
        return match attributes
            .iter()
            .take(MAX_VALUE_LEN)
            .position(|byte| !(byte.is_ascii_digit() || *byte == b';'))
        {
            Some(end) if attributes[end] == b'c' => Reply::Last { len: 3 + end + 1 },
            None if attributes.len() < MAX_VALUE_LEN => Reply::Partial,
            _ => Reply::Other,
        };
    }
    let Some(tail) = bytes.strip_prefix(b"\x1b]") else {
        return if b"\x1b[?".starts_with(bytes) {
            Reply::Partial
        } else {
            Reply::Other
        };
    };
    for (slot, (query, &waiting)) in QUERIES.iter().zip(unanswered).enumerate() {
        if !waiting {
            continue;
        }
        let prefix = query.as_bytes();
        if let Some(value) = tail.strip_prefix(prefix) {
            let prefix_len = bytes.len() - value.len();
            return string_reply(value, |value, len| Reply::Color {
                slot,
                value,
                len: prefix_len + len,
            });
        }
        if prefix.starts_with(tail) {
            return Reply::Partial;
        }
    }
    Reply::Other
}

/// A reply that ends with a printable value and BEL or ST. `done` makes it from the value and the
/// length through the terminator.
fn string_reply<'a>(value: &'a [u8], done: impl FnOnce(&'a [u8], usize) -> Reply<'a>) -> Reply<'a> {
    let Some(end) = value
        .iter()
        .take(MAX_VALUE_LEN + 1)
        .position(|byte| !(b' '..=b'~').contains(byte))
    else {
        return if value.len() <= MAX_VALUE_LEN {
            Reply::Partial
        } else {
            Reply::Other
        };
    };
    let terminator = match &value[end..] {
        [0x1b] => return Reply::Partial,
        [0x07, ..] => 1,
        [0x1b, b'\\', ..] => 2,
        _ => return Reply::Other,
    };
    done(&value[..end], end + terminator)
}

fn rgb_color(value: &[u8]) -> Option<[u8; 3]> {
    let rgb = std::str::from_utf8(value.strip_prefix(b"rgb:")?).ok()?;
    let mut components = rgb.split('/');
    let color = [
        component(components.next()?)?,
        component(components.next()?)?,
        component(components.next()?)?,
    ];
    components.next().is_none().then_some(color)
}

fn component(digits: &str) -> Option<u8> {
    if digits.is_empty() || digits.len() > 4 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    let max = (1 << (digits.len() * 4)) - 1;
    Some(((value * 255 + max / 2) / max) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_split_grapheme_mode_report_preserves_other_keys() {
        for (status, expected) in [
            (b'0', None),
            (b'1', Some(true)),
            (b'2', Some(false)),
            (b'3', None),
            (b'4', None),
        ] {
            let mut replies = Replies::awaiting_queries(NAMED_COLORS, true);
            let mut keys = Vec::new();
            replies.take_replies(b"\x1bP>|test(1)\x1b\\\x1b[?1;2c", &mut keys, None);
            assert!(replies.ask_grapheme_mode());
            replies.take_replies(b"a\x1b[?2027;", &mut keys, None);
            replies.take_replies(&[status, b'$'], &mut keys, None);
            replies.take_replies(b"y\x1b[?1;2cb", &mut keys, None);
            assert_eq!(replies.grapheme_mode, expected);
            assert!(!replies.grapheme_mode_pending);
            assert!(!replies.awaiting);
            assert_eq!(keys, b"ab");
        }
    }

    /// TERM-43: macOS Terminal prints the last character of the mode query and reports no version,
    /// so the mode is asked only after a version report that came before the device attributes.
    #[test]
    fn the_grapheme_mode_is_asked_only_after_a_version_reply() {
        let contains = |bytes: &[u8], part: &[u8]| bytes.windows(part.len()).any(|w| w == part);
        let first = first_queries(NAMED_COLORS, true);
        assert!(first.ends_with(&[VERSION_QUERY, LAST_QUERY].concat()));
        assert!(!contains(&first, GRAPHEME_MODE_QUERY));
        let colors_only = first_queries(QUERIES.len(), false);
        assert!(!contains(&colors_only, VERSION_QUERY));
        assert!(!contains(&colors_only, GRAPHEME_MODE_QUERY));

        // macOS Terminal answers the colors and the device attributes, and no version.
        let mut replies = Replies::awaiting_queries(NAMED_COLORS, true);
        let mut keys = Vec::new();
        replies.take_replies(b"\x1b]10;rgb:0000/0000/0000\x07\x1b[?1;2c", &mut keys, None);
        assert!(!replies.awaiting);
        assert!(!replies.ask_grapheme_mode());

        // VS Code reports its version before them, here in pieces between keys.
        let mut replies = Replies::awaiting_queries(NAMED_COLORS, true);
        replies.take_replies(b"a\x1bP>|xterm.js(6.1", &mut keys, None);
        assert!(!replies.ask_grapheme_mode());
        replies.take_replies(b".0)\x1b", &mut keys, None);
        replies.take_replies(b"\\b\x1b[?1;2c", &mut keys, None);
        assert!(replies.ask_grapheme_mode());
        assert!(!replies.ask_grapheme_mode());
        replies.take_replies(b"\x1b[?2027;2$y\x1b[?1;2cc", &mut keys, None);
        assert_eq!(replies.grapheme_mode, Some(false));
        assert!(!replies.awaiting);
        assert!(!replies.ask_grapheme_mode());
        assert_eq!(keys, b"abc");
    }

    #[test]
    fn color_replies_can_arrive_in_pieces_between_keys() {
        let mut colors = TerminalColors::default();
        let mut replies = Replies::awaiting_queries(QUERIES.len(), false);
        let mut keys = Vec::new();
        replies.take_replies(
            b"first\x1b]11;rgb:ffff/f54f/eeee\x1b",
            &mut keys,
            Some(&mut colors),
        );
        assert_eq!(colors.background, None);
        replies.take_replies(
            b"\\second\x1b]10;rgb:1/2/3\x07\x1b[A\x1b]12;rgb:00/11/22\x07last",
            &mut keys,
            Some(&mut colors),
        );
        assert_eq!(colors.background, Some([0xff, 0xf4, 0xee]));
        assert_eq!(
            replies.named[1].as_deref(),
            Some(&b"rgb:ffff/f54f/eeee"[..])
        );
        assert_eq!(colors.foreground, Some([0x11, 0x22, 0x33]));
        assert_eq!(colors.cursor, Some([0x00, 0x11, 0x22]));
        assert_eq!(keys, b"firstsecond\x1b[Alast");
    }

    #[test]
    fn the_device_attributes_end_the_wait() {
        let mut colors = TerminalColors::default();
        let mut replies = Replies::awaiting_queries(QUERIES.len(), false);
        let mut keys = Vec::new();
        replies.take_replies(
            b"ls\x1b]11;rgb:ffff/ffff/ffff\x07\x1b[?1",
            &mut keys,
            Some(&mut colors),
        );
        assert!(replies.awaiting);
        replies.take_replies(b";2c\x1b[?x", &mut keys, Some(&mut colors));
        assert!(!replies.awaiting);
        assert_eq!(colors.background, Some([0xff; 3]));
        assert_eq!(colors.foreground, None);
        assert_eq!(keys, b"ls\x1b[?x");
    }
}
