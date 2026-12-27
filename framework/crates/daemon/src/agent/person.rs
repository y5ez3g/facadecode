//! The person's keys from an attached terminal. Their Enter may submit what the CLI's input holds,
//! which the agent's state says once the CLI takes it. Keys go into the terminal as they come, but
//! an Enter that may submit waits, with the keys after it, until the CLI drew what came before it,
//! so that the input can be read first. What a terminal reports by itself, such as its mouse, is
//! told from keys that can change the input, independently of redraws.

use std::borrow::Cow;
use std::ops::Range;
use std::time::Duration;

use super::reading::Reading;
use facade_base::model::terminal::InputState;
use tokio::time::Instant;

use super::{ESCAPE_DELAY, MAX_INPUT_BYTES, PASTE_END, PASTE_START, SLOWEST_DRAW};

/// How long the screen stays quiet after the CLI drew the keys before a held Enter.
pub(super) const ENTER_DRAWN_AFTER: Duration = Duration::from_millis(30);
/// The longest an Enter is held.
const MAX_ENTER_HELD: Duration = Duration::from_millis(150);
/// How soon a held Enter looks again while the CLI keeps drawing.
pub(super) const ENTER_READ_AGAIN: Duration = Duration::from_millis(10);
/// How long the CLI may take to take what an Enter submitted.
const SUBMISSION_TAKEN_TIMEOUT: Duration = Duration::from_secs(4);
/// The longest escape sequence read as one; a longer one is keys.
const MAX_SEQUENCE_BYTES: usize = 64;

fn max_enter_held() -> Duration {
    // Scenario tests slow the hold down to see what it holds.
    if cfg!(debug_assertions)
        && let Some(ms) = std::env::var("FACADE_TEST_ENTER_HELD_MS")
            .ok()
            .and_then(|ms| ms.parse().ok())
    {
        return Duration::from_millis(ms);
    }
    MAX_ENTER_HELD
}

/// What some of the person's keys hold, up to their first Enter.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct PersonInput {
    /// More than reports of their terminal's own: the input may change.
    pub(super) edits: bool,
    /// The start of the first complete editing key that can go now.
    pub(super) first_edit: Option<KeyOffset>,
    /// The final byte of the last key that can change the text of a delivery draft, so its entire
    /// sequence has to reach the CLI.
    pub(super) last_draft_edit: Option<KeyOffset>,
    /// Whether there are several such keys, counting each byte of a character.
    pub(super) several_draft_edits: bool,
    /// A sequence that still needs to be classified.
    pub(super) partial_start: Option<KeyOffset>,
    /// The Enter they end with.
    pub(super) enter: Option<Enter>,
    /// Composer changes in the order in which the packet writes them.
    pub(super) composer: Vec<ComposerKey>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KeyOffset {
    Carried,
    Packet(usize),
}

impl KeyOffset {
    fn from_index(index: usize, carried: usize) -> Self {
        index
            .checked_sub(carried)
            .map_or(Self::Carried, Self::Packet)
    }
}

impl PersonInput {
    fn edited_at(&mut self, bytes: Range<usize>, carried: usize, changes_draft: bool) {
        let offset = KeyOffset::from_index(bytes.start, carried);
        self.edits = true;
        self.first_edit.get_or_insert(offset);
        if changes_draft {
            self.several_draft_edits = self.last_draft_edit.is_some();
            self.last_draft_edit = Some(KeyOffset::from_index(bytes.end - 1, carried));
        }
    }

    fn follow_edit(&mut self, key: ComposerKey) {
        ComposerKey::append(&mut self.composer, key);
    }

    fn follow_text(&mut self, bytes: &[u8]) {
        ComposerKey::append_text(&mut self.composer, bytes);
    }

    fn partial_at(&mut self, index: usize, carried: usize) {
        self.edits = true;
        self.partial_start = Some(KeyOffset::from_index(index, carried));
    }
}

/// Up and Down in either cursor mode, with at most one Enter at the end.
pub(super) fn menu_keys(mut bytes: &[u8]) -> bool {
    while let [b'\x1b', b'[' | b'O', b'A' | b'B', rest @ ..] = bytes {
        bytes = rest;
    }
    matches!(bytes, [] | [b'\r'])
}

/// An Enter in the person's keys that may submit the input.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Enter {
    /// Where it is in the keys just given.
    pub(super) at: usize,
}

enum PacketKey {
    None,
    Partial,
    Complete,
}

/// Follows the person's keys through bracketed pastes: a carriage return outside a paste, and not
/// right after Escape (that is Alt+Enter), is an Enter.
#[derive(Default)]
pub(super) struct PersonKeys {
    pub(super) text: KeyText,
    /// Inside a paste.
    pasting: bool,
    /// The first bytes of an escape sequence the last keys ended in.
    partial: Vec<u8>,
    /// When their last key that can change the input came, and when it went on.
    last: Option<(Instant, Instant)>,
    /// When the last of any of their keys went on to the CLI.
    key_went: Option<Instant>,
}

impl PersonKeys {
    /// Reads `keys`, which go into the input now, up to their first Enter, or to their end.
    pub(super) fn read(&mut self, keys: &[u8]) -> PersonInput {
        let mut found = PersonInput::default();
        let carried = std::mem::take(&mut self.partial);
        let bytes = following(&carried, keys);
        let mut i = 0;
        while i < bytes.len() {
            let rest = &bytes[i..];
            if let Some(opens) = bracket(rest) {
                self.pasting = opens;
                found.follow_edit(if opens {
                    ComposerKey::Paste
                } else {
                    ComposerKey::PasteEnd
                });
                found.edited_at(i..i + PASTE_START.len(), carried.len(), true);
                i += PASTE_START.len();
                continue;
            }
            if partial_bracket(rest) {
                found.partial_at(i, carried.len());
                self.partial = rest.to_vec();
                break;
            }
            if rest[0] == 0x1b && !self.pasting {
                let Some(length) = sequence(rest) else {
                    found.partial_at(i, carried.len());
                    self.partial = rest.to_vec();
                    break;
                };
                let key = &rest[..length];
                if !is_report(key) {
                    let leaves = sequence_leaves(key);
                    // Alt+Enter is a line break of the draft's.
                    let line_break = key == b"\x1b" && rest.get(1) == Some(&b'\r');
                    let edits_draft = leaves != Leaves::AsItWas || sequence_changes_text(key);
                    found.edited_at(i..i + length, carried.len(), edits_draft);
                    found.follow_edit(if line_break {
                        ComposerKey::Continue
                    } else {
                        ComposerKey::sequence(key, leaves, edits_draft)
                    });
                }
                i += length;
                continue;
            }
            let byte = rest[0];
            let leaves = if self.pasting {
                Leaves::Draft
            } else {
                character_leaves(byte.into())
            };
            let after_escape = i > 0 && bytes[i - 1] == 0x1b;
            if byte == b'\r' && !self.pasting && !after_escape {
                found.edits = true;
                found.enter = Some(Enter {
                    at: i - carried.len(),
                });
                break;
            }
            let line_break = byte == b'\r' && after_escape && !self.pasting;
            let edits_draft = leaves != Leaves::AsItWas || changes_character(byte.into());
            found.edited_at(i..i + 1, carried.len(), edits_draft);
            if self.pasting || (leaves == Leaves::Draft && byte >= 0x20) {
                if self.pasting && matches!(byte, b'\r' | b'\n' | b'\t') {
                    found.follow_edit(ComposerKey::Text(Some(vec![byte])));
                } else {
                    found.follow_text(&[byte]);
                }
            } else {
                found.follow_edit(if line_break {
                    ComposerKey::LineBreak
                } else {
                    ComposerKey::character(u32::from(byte), leaves)
                });
            }
            i += 1;
        }
        found
    }

    /// A structured key uses the same classification as Attach, with its known stroke end.
    pub(super) fn written_key(bytes: &[u8]) -> Vec<ComposerKey> {
        let mut person = Self::default();
        let mut input = person.read(bytes);
        if input.enter.is_some() {
            input.follow_edit(ComposerKey::Enter);
        } else if person.lone_escape() {
            input.follow_edit(ComposerKey::Escape);
        }
        input.composer
    }

    /// Whether `keys`, the person's next, hold more than reports of their terminal's own.
    pub(super) fn edits(&self, keys: &[u8]) -> bool {
        !matches!(self.packet_key(keys), PacketKey::None)
    }

    fn packet_key(&self, keys: &[u8]) -> PacketKey {
        if self.pasting {
            return PacketKey::Complete;
        }
        let bytes = following(&self.partial, keys);
        let mut rest = bytes.as_ref();
        while rest.first() == Some(&0x1b) {
            let Some(length) = sequence(rest) else {
                return PacketKey::Partial;
            };
            if !is_report(&rest[..length]) {
                return PacketKey::Complete;
            }
            rest = &rest[length..];
        }
        if rest.is_empty() {
            PacketKey::None
        } else {
            PacketKey::Complete
        }
    }

    /// The classification deadline for a raw escape outside a paste, even once due.
    pub(super) fn pending_escape_deadline(&self) -> Option<Instant> {
        self.partial_deadline().filter(|_| !self.pasting)
    }

    /// Finishes an incomplete escape sequence, as the key it was, once its following bytes are due.
    pub(super) fn finish_escape(&mut self, now: Instant) -> Option<ComposerKey> {
        self.pending_escape_deadline().filter(|&due| due <= now)?;
        match std::mem::take(&mut self.partial)[..] {
            [0x1b] => Some(ComposerKey::Escape),
            _ => Some(ComposerKey::Edit),
        }
    }

    /// Whether an Escape already sent to the CLI could still be its own key.
    pub(super) fn lone_escape(&self) -> bool {
        self.partial == b"\x1b" && !self.pasting
    }

    /// Whether a paste of the person's goes on.
    pub(super) fn is_pasting(&self) -> bool {
        self.pasting
    }

    /// Whether the person is in the middle of something the CLI has part of: a paste, until its
    /// end, or an escape sequence or paste bracket, until its rest is due.
    pub(super) fn is_writing(&self, now: Instant) -> bool {
        self.is_pasting() || self.partial_until(now).is_some()
    }

    /// Until when the rest of an escape sequence or paste bracket the person's keys ended in may
    /// still come: an Escape alone is a key of its own after the pause that tells it from one,
    /// and the rest of anything else may take as long as their keys take to show.
    pub(super) fn partial_until(&self, now: Instant) -> Option<Instant> {
        self.partial_deadline().filter(|until| now < *until)
    }

    fn partial_deadline(&self) -> Option<Instant> {
        let (_, went) = self.last?;
        Some(match self.partial.as_slice() {
            [] => return None,
            b"\x1b" => went + ESCAPE_DELAY,
            _ => went + SLOWEST_DRAW,
        })
    }

    /// When a key that came at `came` may go on. One that came while the key before it waited goes
    /// as long after that one as it came, but at most the pause after an Escape, so that they stay
    /// keys of their own.
    pub(super) fn due(&self, came: Instant) -> Instant {
        match self.last {
            Some((before, went)) if came < went => {
                went + came.saturating_duration_since(before).min(ESCAPE_DELAY)
            }
            _ => came,
        }
    }

    /// A key that can change the input and came at `came` goes on now.
    pub(super) fn goes_on(&mut self, came: Instant) {
        self.last = Some((came, Instant::now()));
    }

    /// Any key of the person's, such as one that answers a menu, goes on to the CLI now. A
    /// report of their terminal is no key.
    pub(super) fn key_goes_on(&mut self) {
        self.key_went = Some(Instant::now());
    }

    /// When the person's last key went on to the CLI, which draws it at most `SLOWEST_DRAW`
    /// later (MSG-29): a key held while a message was typed goes on after it (MSG-39).
    pub(super) fn last_key(&self) -> Option<Instant> {
        self.key_went
    }
}

/// What a key of the person's leaves in the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leaves {
    /// A draft: it is text.
    Draft,
    /// Nothing, or anything: it is an Enter, or may clear the input or bring an older draft back.
    Nothing,
    /// What was there: it moves along the draft or takes a character from it.
    AsItWas,
}

/// MSG-39. Keep the literal keys once. An uncertain edit can change any part of the line, so stop
/// inferring its length.
#[derive(Default)]
pub(super) struct KeyText {
    bytes: Vec<u8>,
    paste_edge: usize,
    line: Line,
}

#[derive(Default, PartialEq, Eq)]
enum Line {
    #[default]
    Exact,
    Command,
    /// Text the keys cannot spell, with the number of characters known to remain.
    Text(usize),
    /// MSG-39. From Ctrl+R to Enter, Esc or Ctrl+C. The search takes every other key.
    Search,
    Unknown,
    AfterCancel,
}

impl KeyText {
    /// MSG-39. The keys leave text in the input: exact text, a command or text they cannot spell.
    pub(super) fn has_text(&self) -> bool {
        match self.line {
            Line::Exact | Line::AfterCancel => !self.bytes.is_empty(),
            Line::Command | Line::Text(_) | Line::Search => true,
            Line::Unknown => false,
        }
    }

    pub(super) fn blocked(&self) -> bool {
        matches!(self.line, Line::Command | Line::Search)
            || self.line == Line::Exact
                && (matches!(self.bytes.first(), Some(b'!' | b'/'))
                    || self.bytes.starts_with(b"$ "))
    }

    pub(super) fn line(&self) -> Option<&str> {
        std::str::from_utf8(&self.bytes)
            .ok()
            .filter(|s| matches!(self.line, Line::Exact | Line::AfterCancel) && !s.is_empty())
    }

    pub(super) fn follow(&mut self, key: ComposerKey) {
        match key {
            // MSG-39. An empty Enter does not start a wait for the next redraw.
            ComposerKey::Enter => *self = Self::default(),
            ComposerKey::Cancel => {
                // Only the card starts a new line at Ctrl+C.
                self.bytes.clear();
                self.line = Line::AfterCancel;
            }
            _ if self.line == Line::Search && key != ComposerKey::Escape => {}
            ComposerKey::Search => (self.bytes, self.line) = (Vec::new(), Line::Search),
            ComposerKey::LineBreak => {
                self.bytes.push(b'\n');
                self.keep_prefix();
            }
            ComposerKey::Text(Some(bytes)) if self.bytes.len() + bytes.len() <= MAX_INPUT_BYTES => {
                // MSG-39. Text typed into an uncertain line is there, whatever else is.
                if let Line::Unknown | Line::Text(_) = self.line {
                    let known = if let Line::Text(known) = self.line {
                        known
                    } else {
                        0
                    };
                    self.line = Line::Text(known.saturating_add(characters(&bytes)));
                }
                self.bytes.extend(bytes);
            }
            ComposerKey::Paste | ComposerKey::PasteEnd => self.paste_edge = self.bytes.len(),
            ComposerKey::Backspace => {
                let command = self.blocked() && self.bytes.len() != self.paste_edge;
                if let Ok(text) = std::str::from_utf8(&self.bytes) {
                    // MSG-39. The CLI can erase a joined character with one key.
                    let joined = text.chars().rev().take(2).any(joins);
                    if let Some((i, _)) = text.char_indices().next_back() {
                        self.bytes.truncate(i);
                    }
                    // After a completion or a paste, zero only means the prefix could be gone.
                    if self.paste_edge > 0 || self.line != Line::Exact || joined {
                        self.line = match self.line {
                            _ if command && !self.bytes.is_empty() => Line::Command,
                            _ if self.paste_edge > 0 || joined => Line::Unknown,
                            Line::Text(known) if known > 1 => Line::Text(known - 1),
                            Line::AfterCancel if !self.bytes.is_empty() => {
                                Line::Text(characters(&self.bytes))
                            }
                            _ => Line::Unknown,
                        };
                    }
                } else {
                    self.line = Line::Unknown;
                }
            }
            ComposerKey::Continue | ComposerKey::Move | ComposerKey::Text(_) => self.keep_prefix(),
            _ => self.line = Line::Unknown,
        }
    }

    /// Follows a key that a question took. A search ends as elsewhere, also if it looks like one.
    pub(super) fn answer(&mut self, key: ComposerKey) {
        use ComposerKey::{Cancel, ClearToStart, Edit, Escape, Recall};
        match key {
            _ if self.line == Line::Search => self.follow(key),
            _ if !self.blocked() => {}
            // A menu can take Escape without clearing a leading command.
            Edit | Escape | ClearToStart | Cancel | Recall => self.follow(Edit),
            _ => {}
        }
    }

    // MSG-39. Keys that cannot remove text keep it known.
    fn keep_prefix(&mut self) {
        self.line = match self.line {
            _ if self.blocked() => Line::Command,
            Line::Text(known) => Line::Text(known),
            Line::Exact | Line::AfterCancel if !self.bytes.is_empty() => {
                Line::Text(characters(&self.bytes))
            }
            _ => Line::Unknown,
        };
    }
}

fn characters(bytes: &[u8]) -> usize {
    String::from_utf8_lossy(bytes).chars().count()
}

/// A character that can join the one before it: a combining mark, a variation selector, a
/// joiner, a skin tone, half of a flag or a tag.
fn joins(c: char) -> bool {
    matches!(
        c as u32,
        0x300..=0x36F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x200C..=0x200D
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0x1F1E6..=0x1F1FF
            | 0x1F3FB..=0x1F3FF
            | 0xE0020..=0xE007F
            | 0xE0100..=0xE01EF
    )
}

/// A composer change classified by the same input reader for Attach and structured keys.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ComposerKey {
    /// The bytes that may have entered the composer, or an opaque insertion.
    Text(Option<Vec<u8>>),
    Backspace,
    Paste,
    PasteEnd,
    Enter,
    /// Delete to the start of the line, which can leave text on the other side of the caret.
    ClearToStart,
    Cancel,
    /// Tab preserves a known command prefix, as a line break does.
    Continue,
    LineBreak,
    /// A key that can replace the current line with an older one.
    Recall,
    Search,
    Escape,
    Edit,
    Move,
}

impl ComposerKey {
    pub(super) fn append(keys: &mut Vec<Self>, key: Self) {
        if let (Some(Self::Text(before)), Self::Text(more)) = (keys.last_mut(), &key) {
            if let (Some(before), Some(more)) = (before.as_mut(), more)
                && before.len() + more.len() <= MAX_INPUT_BYTES
            {
                before.extend_from_slice(more);
            } else {
                *before = None;
            }
        } else {
            keys.push(key);
        }
    }

    pub(super) fn append_text(keys: &mut Vec<Self>, bytes: &[u8]) {
        let known = bytes.len() <= MAX_INPUT_BYTES
            && bytes
                .iter()
                .all(|byte| matches!(byte, 0x20..=0x7e | 0x80..=0xf4));
        if let Some(Self::Text(before)) = keys.last_mut() {
            if let Some(before) = before.as_mut()
                && known
                && before.len() + bytes.len() <= MAX_INPUT_BYTES
            {
                before.extend_from_slice(bytes);
            } else {
                *before = None;
            }
        } else {
            keys.push(Self::Text(known.then(|| bytes.to_vec())));
        }
    }

    fn character(value: u32, leaves: Leaves) -> Self {
        match value {
            8 | 127 => return Self::Backspace,
            13 => return Self::Enter,
            3 => return Self::Cancel,
            0x15 => return Self::ClearToStart,
            9 => return Self::Continue,
            10 => return Self::LineBreak,
            14 | 16 => return Self::Recall,
            18 => return Self::Search,
            27 => return Self::Escape,
            4 | 7 | 11 | 12 | 15 | 20 | 23 => return Self::Edit,
            _ => {}
        }
        match leaves {
            Leaves::Draft if value >= 0x20 => Self::Text(
                char::from_u32(value).map(|ch| ch.encode_utf8(&mut [0; 4]).as_bytes().to_vec()),
            ),
            Leaves::Draft => Self::Text(None),
            Leaves::Nothing => Self::Edit,
            Leaves::AsItWas if changes_character(value) => Self::Edit,
            Leaves::AsItWas => Self::Move,
        }
    }

    fn sequence(bytes: &[u8], leaves: Leaves, edits_draft: bool) -> Self {
        if matches!(bytes, b"\x1bOA" | b"\x1bOB") {
            return Self::Recall;
        }
        // MSG-58. Enter on the keypad in application keypad mode.
        if bytes == b"\x1bOM" {
            return Self::Enter;
        }
        if let Some((last, parameters)) = control_sequence(bytes) {
            let value = parameter(parameters, 0, 0);
            match last {
                b'A' | b'B' => return Self::Recall,
                b'Z' => return Self::Edit,
                b'~' if parameters == b"27;5;114" => return Self::Search,
                b'~' if parameters == b"27;2;13" => return Self::LineBreak,
                b'_' => {
                    let character = parameter(parameters, 2, 0);
                    if character == 13 && parameter(parameters, 4, 0) & 0x1f != 0 {
                        return Self::LineBreak;
                    }
                    if character != 0 {
                        return Self::character(character, leaves);
                    }
                    return match value {
                        8 => Self::Backspace,
                        38 | 40 => Self::Recall,
                        35..=37 | 39 => Self::Move,
                        _ => Self::Edit,
                    };
                }
                b'u' => {
                    let modifiers = parameter(parameters, 1, 0).saturating_sub(1) & 0b11_1111;
                    return match (value, modifiers) {
                        (key @ (65..=90 | 97..=122), 4) => {
                            let control = key & 31;
                            Self::character(control, character_leaves(control))
                        }
                        (13, 1 | 2) => Self::LineBreak,
                        // MSG-58. Enter on the keypad, which the kitty keyboard protocol tells
                        // apart from the main one.
                        (57414, 0) => Self::Enter,
                        (8 | 9 | 10 | 13 | 27 | 127, 0) => Self::character(value, leaves),
                        (key, 0 | 1) if (0x20..57344).contains(&key) && key != 127 => {
                            Self::character(key, leaves)
                        }
                        _ => Self::Edit,
                    };
                }
                _ => {}
            }
        }
        match leaves {
            Leaves::Draft => Self::Text(None),
            Leaves::Nothing => Self::Edit,
            Leaves::AsItWas if edits_draft => Self::Edit,
            Leaves::AsItWas => Self::Move,
        }
    }
}

/// `keys` after the bytes `carried` over from the last ones.
fn following<'a>(carried: &[u8], keys: &'a [u8]) -> Cow<'a, [u8]> {
    if carried.is_empty() {
        Cow::Borrowed(keys)
    } else {
        Cow::Owned([carried, keys].concat())
    }
}

/// Whether `bytes` begin with a paste bracket: Some(true) for its start, Some(false) for its end.
fn bracket(bytes: &[u8]) -> Option<bool> {
    if bytes.starts_with(PASTE_START) {
        Some(true)
    } else if bytes.starts_with(PASTE_END) {
        Some(false)
    } else {
        None
    }
}

/// Whether `bytes` are the first bytes of a paste bracket.
fn partial_bracket(bytes: &[u8]) -> bool {
    PASTE_START.starts_with(bytes) || PASTE_END.starts_with(bytes)
}

/// The length of the escape sequence `bytes` begin with; None while its end has not come.
fn sequence(bytes: &[u8]) -> Option<usize> {
    match bytes.get(1)? {
        // The older mouse report: three bytes of any value follow.
        b'[' if bytes.get(2) == Some(&b'M') => (bytes.len() >= 6).then_some(6),
        b'[' => {
            let end = bytes[2..]
                .iter()
                .position(|byte| !matches!(byte, 0x20..=0x3f));
            match end.map(|end| end + 2) {
                Some(end) if matches!(bytes[end], 0x40..=0x7e) => Some(end + 1),
                Some(end) => Some(end),
                None => (bytes.len() > MAX_SEQUENCE_BYTES).then_some(MAX_SEQUENCE_BYTES),
            }
        }
        b'O' => {
            let last = bytes.get(2)?;
            Some(if matches!(last, 0x40..=0x7e) { 3 } else { 2 })
        }
        _ => Some(1),
    }
}

/// Whether a terminal sends the escape sequence `keys` by itself: the mouse, the focus, a key let
/// go or a modifier alone, the last two in win32-input-mode or the kitty keyboard encoding.
fn is_report(keys: &[u8]) -> bool {
    let Some((last, parameters)) = control_sequence(keys) else {
        return false;
    };
    let number = |at, part| parameter(parameters, at, part);
    match last {
        _ if keys.starts_with(b"\x1b[M") => true,
        b'M' | b'm' => parameters.starts_with(b"<"),
        b'I' | b'O' => parameters.is_empty(),
        b'_' => {
            let modifier = matches!(number(0, 0), 16..=18 | 20 | 91 | 92 | 144 | 145 | 160..=165);
            number(3, 0) == 0 || (modifier && number(2, 0) == 0)
        }
        _ => {
            let modifier = matches!(number(0, 0), 57358..=57360 | 57441..=57454);
            number(1, 1) == 3 || (last == b'u' && modifier)
        }
    }
}

/// What the key whose character is `character` leaves in the input. Keys the input has no use for
/// leave what was there.
fn character_leaves(character: u32) -> Leaves {
    match character {
        // Backspace, Tab and a line break; Ctrl+A, B, E and F, which move the cursor; and Ctrl+G, L, O
        // and T, which CLIs take for views of theirs.
        0x7f | 0x08..=0x0a | 0x01 | 0x02 | 0x05 | 0x06 | 0x07 | 0x0c | 0x0f | 0x14 => {
            Leaves::AsItWas
        }
        // Ctrl+V and Y paste.
        0x16 | 0x19 | 0x20.. => Leaves::Draft,
        _ => Leaves::Nothing,
    }
}

/// What the key the escape sequence `keys` encodes leaves in the input.
fn sequence_leaves(keys: &[u8]) -> Leaves {
    let Some((last, parameters)) = control_sequence(keys) else {
        // Right, Left, End, Home and F1 to F4.
        return match keys {
            [0x1b, b'O', b'C' | b'D' | b'F' | b'H' | b'P'..=b'S'] => Leaves::AsItWas,
            _ => Leaves::Nothing,
        };
    };
    let number = |at, part| parameter(parameters, at, part);
    match last {
        // Right, Left, End, Home, F1 to F4 and Shift+Tab; then Home, Insert, Delete, End, the pages
        // and the other function keys.
        b'C' | b'D' | b'F' | b'H' | b'P'..=b'S' | b'Z' => Leaves::AsItWas,
        b'~' if matches!(number(0, 0), 1..=8 | 11..=24) => Leaves::AsItWas,
        b'_' => match (number(2, 0), number(0, 0)) {
            (0, 35 | 36 | 37 | 39) => Leaves::AsItWas,
            (0, _) => Leaves::Nothing,
            (character, _) => character_leaves(character),
        },
        // The modifiers count from 1: Shift 1, Alt 2, Ctrl 4, Super 8, Hyper 16, Meta 32.
        b'u' => {
            let modifiers = number(1, 0).saturating_sub(1) & 0b11_1111;
            match number(0, 0) {
                // A line break of the draft's.
                13 if modifiers != 0 => Leaves::AsItWas,
                57344..=63743 => Leaves::Nothing,
                character if modifiers <= 1 => character_leaves(character),
                _ => Leaves::Nothing,
            }
        }
        _ => Leaves::Nothing,
    }
}

fn changes_character(character: u32) -> bool {
    matches!(character, 0x08..=0x0a | 0x7f)
}

/// Some keys edit the text while leaving a draft in the input.
fn sequence_changes_text(keys: &[u8]) -> bool {
    match control_sequence(keys) {
        Some((b'~', parameters)) => parameter(parameters, 0, 0) == 3,
        Some((b'_', parameters)) => matches!(parameter(parameters, 0, 0), 8 | 9 | 46),
        Some((b'u', parameters)) => {
            let character = parameter(parameters, 0, 0);
            changes_character(character) || (character == 13 && parameter(parameters, 1, 0) > 1)
        }
        _ => false,
    }
}

/// The last byte of the control sequence `keys` and its parameters.
fn control_sequence(keys: &[u8]) -> Option<(u8, &[u8])> {
    let (last, parameters) = keys.strip_prefix(b"\x1b[")?.split_last()?;
    Some((*last, parameters))
}

/// Part `part` of parameter `at` of a control sequence, or 0 where it gives none.
fn parameter(parameters: &[u8], at: usize, part: usize) -> u32 {
    let field = parameters.split(|&byte| byte == b';').nth(at);
    let digits = field.and_then(|field| field.split(|&byte| byte == b':').nth(part));
    digits
        .and_then(|digits| std::str::from_utf8(digits).ok()?.parse().ok())
        .unwrap_or(0)
}

/// A person's Enter held until the CLI draws the preceding keys or the hold expires.
pub(super) struct HeldEnter {
    pub(super) came: Instant,
    pub(super) sent_through: u64,
    pub(super) release_at: Instant,
}

impl HeldEnter {
    pub(super) fn new(came: Instant, sent_through: u64) -> Self {
        Self {
            came,
            sent_through,
            release_at: Instant::now() + max_enter_held(),
        }
    }

    pub(super) fn release_now(&mut self) {
        self.release_at = Instant::now();
    }
}

/// What a person's issued Enter submits, while its output frames are still being read.
pub(super) struct Submitting {
    /// Whether a complete draft showed under it.
    pub(super) over_draft: bool,
    pub(super) through: u64,
    pub(super) until: Instant,
    pub(super) cleared_at: Option<u64>,
}

impl Submitting {
    /// The Enter that ends at `through`.
    pub(super) fn sent(over_draft: bool, through: u64) -> Submitting {
        Self {
            over_draft,
            through,
            until: Instant::now() + SUBMISSION_TAKEN_TIMEOUT,
            cleared_at: None,
        }
    }

    /// Whether `reading`, a whole frame the CLI drew after a sent Enter reached it, shows that the
    /// CLI took the draft the Enter went over: the input reads empty. A menu, a question or a row
    /// that may be a hint shows nothing of it by itself.
    pub(super) fn is_taken(reading: &Reading) -> bool {
        reading.info.state == InputState::Usable
    }
}

/// A line awaiting confirmation after the person presses Enter. An empty box confirms it. Another
/// key can end the wait (MSG-58).
pub(super) struct TypedLine {
    /// The draft the input showed when the Enter went, if it showed one.
    pub(super) draft: Option<String>,
    pub(super) since: SinceEnter,
    /// Until when a frame that shows the CLI took the line says it. After that, the line stays for
    /// another Enter only while `drafted` holds.
    pub(super) until: Instant,
    /// Whether the Enter's frame showed the line's draft and every complete frame since showed a
    /// draft.
    pub(super) drafted: bool,
}

/// Whether a frame after Enter can still supply the text of the submitted line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SinceEnter {
    /// The frame at the Enter may not show the person's last keys: a draft the CLI draws after
    /// it, before it takes the line, is the line.
    Drawing,
    /// The frame at the Enter showed the line.
    Shown,
}

impl TypedLine {
    pub(super) fn new(draft: Option<String>, since: SinceEnter) -> TypedLine {
        Self {
            drafted: draft.is_some(),
            draft,
            since,
            until: Instant::now() + SUBMISSION_TAKEN_TIMEOUT,
        }
    }

    /// Whether another Enter can still go on over the line: before its deadline, or while every
    /// frame since its Enter showed a draft.
    pub(super) fn goes_on(&self) -> bool {
        self.drafted || Instant::now() < self.until
    }

    /// MSG-58. With no intervening key, another Enter retries a line the CLI has not taken.
    pub(super) fn entered_again(self, since: SinceEnter) -> Self {
        Self::new(self.draft, since)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(state: InputState) -> Reading {
        Reading::sample(state)
    }

    #[test]
    fn the_pastes_before_an_enter_go_with_it_within_the_input_limit() {
        let pasted = |text: &[u8]| [PASTE_START, text, PASTE_END].concat();
        let mut keys = PersonKeys::default();
        let read = keys.read(&[pasted(b"one\rtwo"), b" and ".to_vec(), pasted(b"three")].concat());
        assert_eq!(read.enter, None);
        let enter = keys.read(b"!\r and more").enter.expect("an Enter");
        assert_eq!(enter.at, 1);
        assert_eq!(
            read.composer,
            [
                ComposerKey::Paste,
                ComposerKey::Text(Some(b"one\rtwo".to_vec())),
                ComposerKey::PasteEnd,
                ComposerKey::Text(Some(b" and ".to_vec())),
                ComposerKey::Paste,
                ComposerKey::Text(Some(b"three".to_vec())),
                ComposerKey::PasteEnd
            ]
        );
        // An overlong edit cannot be recorded as a complete line. Brackets
        // split across reads do not become part of the text.
        let big = vec![b'x'; MAX_INPUT_BYTES];
        assert_eq!(
            keys.read(&pasted(&big)).composer,
            [
                ComposerKey::Paste,
                ComposerKey::Text(Some(big.clone())),
                ComposerKey::PasteEnd
            ]
        );
        let mut text = KeyText::default();
        for key in keys
            .read(&[pasted(b"small"), pasted(&big)].concat())
            .composer
        {
            text.follow(key);
        }
        assert!(text.line().is_none() && pending(&text));
        assert_eq!(keys.read(b"\x1b\r").enter, None);
    }

    /// MSG-39. The keys give each paste back where it went, also where its brackets come in two
    /// reads and an Enter follows it.
    #[test]
    fn the_keys_give_each_paste_back_where_it_went() {
        let mut keys = PersonKeys::default();
        let mut composer = KeyText::default();
        for packet in [
            b"\x1b[20".as_slice(),
            b"0~a\rb\x1b[201~\r",
            b" and \x1b[200~c\rd\x1b[20",
            b"1~\r",
        ] {
            for key in keys.read(packet).composer {
                composer.follow(key);
            }
        }
        assert_eq!(composer.line(), Some("a\rb and c\rd"));
    }

    /// What follows an Enter is read once it goes on: a paste it begins is not under way yet.
    #[test]
    fn keys_are_read_up_to_their_first_enter() {
        let mut person = PersonKeys::default();
        let keys = b"a\r\x1b[200~b\rc\x1b[201~\r";
        let first = person.read(keys);
        assert!(!person.is_pasting());
        let rest = &keys[first.enter.expect("the first Enter").at + 1..];
        let second = person.read(rest);
        assert_eq!(second.enter.expect("the second Enter").at + 1, rest.len());
        assert_eq!(
            second.composer,
            [
                ComposerKey::Paste,
                ComposerKey::Text(Some(b"b\rc".to_vec())),
                ComposerKey::PasteEnd
            ]
        );
    }

    /// The mouse, the focus, a key let go and a modifier alone come from the terminal, not from
    /// typing, also where one comes in two pieces.
    #[test]
    fn a_terminal_s_own_reports_are_not_typing() {
        for report in [
            &b"\x1b[<35;120;40M"[..],
            b"\x1b[<64;20;8M\x1b[<65;20;8M",
            b"\x1b[<0;20;8M\x1b[<0;20;8m",
            b"\x1b[M #(",
            b"\x1b[I",
            b"\x1b[O",
            b"\x1b[65;30;97;0;0;1_",
            b"\x1b[13;28;13;0;0;1_",
            b"\x1b[16;42;0;1;16;1_",
            b"\x1b[97;1:3u",
            b"\x1b[57414;1:3u",
            b"\x1b[1;1:3A",
            b"\x1b[57441;2u",
        ] {
            let shown = String::from_utf8_lossy(report);
            let mut person = PersonKeys::default();
            assert!(!person.edits(report), "{shown:?}");
            assert_eq!(person.read(report), PersonInput::default(), "{shown:?}");
            for cut in 1..report.len() {
                let mut person = PersonKeys::default();
                person.read(&report[..cut]);
                let rest = &report[cut..];
                assert!(!person.edits(rest), "{shown:?} cut at {cut}");
                assert!(
                    person.read(rest).composer.is_empty(),
                    "{shown:?} cut at {cut}"
                );
            }
        }
    }

    #[test]
    fn keys_are_told_from_reports_even_in_an_unknown_encoding() {
        for (keys, types_text) in [
            (&b"x"[..], true),
            ("\u{754c}".as_bytes(), true),
            (b"\x1b[200~pasted\x1b[201~", true),
            (b"\x1b[65;30;97;1;0;1_", true),
            (b"\x1b[97u", true),
            (b"\x1b[97:65;2u", true),
            (b"\x1b[I and x", true),
            (b"\x03", false),
            (b"\x1b[A", false),
            (b"\x1bOA", false),
            (b"\x1b[97;5u", false),
            (b"\x1b[13u", false),
            (b"\x1b[57352u", false),
            (b"\x1b[13;28;13;1;0;1_", false),
            (b"\x1b[38;72;0;1;0;1_", false),
            (b"\x15", false),
            (b"\x16", true),
            (b"\x1b[999z", false),
            (b"\r", false),
            (b"\t", false),
            (b"\x7f", false),
            (b"\x1b\r", false),
            (b"\x1b[D", false),
            (b"\x1bOH", false),
            (b"\x1b[1;5C", false),
            (b"\x1b[1~", false),
            (b"\x1b[Z", false),
            (b"\x1b[6~", false),
            (b"\x1b[3~", false),
            (b"\x1bOP", false),
            (b"\x0f", false),
            (b"\x1b[8;14;8;1;0;1_", false),
            (b"\x1b[37;75;0;1;0;1_", false),
            (b"\x1b[127u", false),
            (b"\x1b[13;2u", false),
        ] {
            let shown = String::from_utf8_lossy(keys);
            let mut person = PersonKeys::default();
            assert!(person.edits(keys), "{shown:?}");
            let found = person.read(keys);
            assert!(found.edits, "{shown:?}");
            let mut keys = found.composer.iter();
            let text = keys.any(|key| matches!(key, ComposerKey::Text(_)));
            assert_eq!(text, types_text, "{shown:?}");
        }
    }

    fn typed(bytes: &[u8]) -> KeyText {
        let mut text = KeyText::default();
        for key in PersonKeys::written_key(bytes) {
            text.follow(key)
        }
        text
    }

    /// The keys leave text, or a line they cannot spell.
    fn pending(text: &KeyText) -> bool {
        text.line != Line::Exact || !text.bytes.is_empty()
    }

    #[test]
    fn msg_39_only_reliable_edits_can_empty_a_line() {
        for keys in [
            "",
            "一\x7f",
            "文🙂\x08\x7f",
            "ask@\x7f\r",
            "\x1b[200~hi\rthere\x1b[201~\r",
            "x\r",
            "@\r",
            "ask @a\r",
            "x\x15\r",
            "\x1b[A\r",
            "\t\r",
        ] {
            assert!(!pending(&typed(keys.as_bytes())), "{keys:?}");
        }
        // A line break keeps known text. The others can leave the line empty, which only the
        // screen shows.
        for (keys, text) in [
            ("long\n", true),
            ("\x1b[200~hi\x1b[201~\x7f", false),
            ("e\u{301}\x7f", false),
            ("\u{1f44d}\u{1f3fd}\x7f", false),
            ("\x1b[D", false),
        ] {
            let line = typed(keys.as_bytes());
            assert_eq!(line.has_text(), text, "{keys:?}");
            assert!(pending(&line) && line.line().is_none(), "{keys:?}");
        }
    }

    #[test]
    fn msg_39_only_an_exact_command_blocks_until_enter() {
        for keys in [
            "!ls",
            "/clear",
            "$ run",
            "/model\x1b[D",
            "!ls\t",
            "$ run\x1b[C",
            "!ls\t\x1b[D\x7f",
            "/c\x1b[9u",
            "/goal\x1b[27;2;13~",
            "/\x1b[13;2u\x7f",
        ] {
            let mut text = typed(keys.as_bytes());
            assert!(text.blocked() && text.has_text(), "{keys:?}");
            text.follow(ComposerKey::Enter);
            assert!(!text.blocked(), "{keys:?}");
            assert!(!pending(&text));
        }
        for keys in [
            "/\x15",
            "!\x03",
            "/model\x1b[A",
            "!ls\t\x1b[B",
            "$ run\x1b[D\x15",
            "word\x1b[C",
            "abc\x01",
            "abc\x1b[H",
        ] {
            let mut text = typed(keys.as_bytes());
            assert!(!text.blocked() && pending(&text), "{keys:?}");
            text.follow(ComposerKey::Enter);
            assert!(!text.blocked(), "{keys:?}");
            assert!(!pending(&text));
        }
        for keys in ["yes!", "x/y", "$x", "$", "?", "\x1b[D", "\x1b[H", "/\x7f"] {
            assert!(!typed(keys.as_bytes()).blocked(), "{keys:?}");
        }
    }

    #[test]
    fn msg_39_backspace_at_the_paste_boundary_can_remove_a_whole_command() {
        for prefix in ["/", "!", "$ "] {
            let mut keys = PersonKeys::default();
            for packet in [
                format!("\x1b[200~{prefix}{}", "r".repeat(1300)),
                "\x1b[201~éz".into(),
            ] {
                for key in keys.read(packet.as_bytes()).composer {
                    keys.text.follow(key);
                }
            }
            for _ in 0..2 {
                keys.text.follow(ComposerKey::Backspace);
                assert!(keys.text.blocked());
            }
            keys.text.follow(ComposerKey::Backspace);
            assert!(!keys.text.blocked() && pending(&keys.text));
        }
    }

    #[test]
    fn msg_39_enough_backspaces_release_an_uncertain_command_prefix() {
        for (keys, length) in [
            ("/rev\t", 4),
            ("!\x1b[200~汉🙂\x1b[201~", 1),
            ("$ x\x1b[D", 3),
        ] {
            let mut text = typed(keys.as_bytes());
            for _ in 0..length {
                assert!(text.blocked(), "{keys:?}");
                text.follow(ComposerKey::Backspace);
            }
            assert!(
                !text.blocked() && pending(&text) && !text.has_text(),
                "{keys:?}"
            );
        }
    }

    #[test]
    fn msg_39_a_line_break_preserves_a_command_until_ordinary_enter() {
        for key in [
            "\n",
            "\x1b\r",
            "\x1b[13;2u",
            "\x1b[13;3u",
            "\x1b[13;28;13;1;16;1_",
        ] {
            let mut text = typed(format!("!run{key}").as_bytes());
            assert!(text.blocked(), "{key:?}");
            text.follow(ComposerKey::Enter);
            assert!(!pending(&text), "{key:?}");
        }
    }

    /// An Escape that nothing followed for a while was the key alone: an Enter after it is an Enter,
    /// and a report after it is none of its sequence.
    #[tokio::test(start_paused = true)]
    async fn an_escape_alone_begins_nothing() {
        for waits in [false, true] {
            let mut person = PersonKeys::default();
            assert!(person.read(b"\x1b").edits);
            person.goes_on(Instant::now());
            if waits {
                tokio::time::advance(ESCAPE_DELAY).await;
            }
            assert_eq!(person.finish_escape(Instant::now()).is_some(), waits);
            assert_eq!(person.edits(b"\x1b[I"), !waits);
            assert_eq!(person.read(b"\r").enter.is_some(), waits);
        }
    }

    /// A paste goes on until its end, whatever it holds and however it is cut.
    #[test]
    fn a_paste_is_typing_until_its_end() {
        let mut person = PersonKeys::default();
        assert!(person.read(b"\x1b[200~one\r\x1b[20").edits);
        assert!(person.is_pasting() && person.edits(b"\x1b[I"));
        let read = person.read(b"0~two");
        assert_eq!((read.edits, read.enter), (true, None));
        assert!(person.is_pasting());
        person.read(b"\x1b[201~");
        assert!(!person.is_pasting() && !person.edits(b"\x1b[I"));
    }

    /// Keys that end in part of an escape sequence or paste bracket write until its rest is due: an
    /// Escape alone until it is one, anything else as long as keys take to show. A paste goes on
    /// until its end.
    #[tokio::test(start_paused = true)]
    async fn keys_that_end_in_part_of_a_sequence_write_until_its_rest_is_due() {
        for (begun, lasts) in [
            (&b"\x1b"[..], ESCAPE_DELAY),
            (&b"\x1b[20"[..], SLOWEST_DRAW),
            (&b"\x1b[1;5"[..], SLOWEST_DRAW),
        ] {
            let mut person = PersonKeys::default();
            assert!(person.read(begun).edits);
            person.goes_on(Instant::now());
            tokio::time::advance(lasts - Duration::from_millis(1)).await;
            assert!(person.is_writing(Instant::now()), "{begun:?}");
            tokio::time::advance(Duration::from_millis(1)).await;
            assert!(!person.is_writing(Instant::now()), "{begun:?}");
            assert!(person.finish_escape(Instant::now()).is_some(), "{begun:?}");
        }
        let mut person = PersonKeys::default();
        person.read(b"\x1b[20");
        person.goes_on(Instant::now());
        person.read(b"0~a paste");
        tokio::time::advance(SLOWEST_DRAW).await;
        assert!(
            person.is_writing(Instant::now()),
            "a paste goes on until its end"
        );
    }

    /// MSG-39. The keys that can change a message in the input are counted as none, one or several.
    /// Keys that only move the cursor are not among them, nor is the Enter that ends the keys.
    #[test]
    fn msg_39_the_keys_that_can_change_a_message_are_counted() {
        for (keys, count) in [
            (&b"\r"[..], 0),
            (b"\x1b[C", 0),
            (b"\x1b[<0;20;8M", 0),
            (b"1\r", 1),
            (b"\x1b[A", 1),
            (b"\x1b[C\x7f", 1),
            (b"1x", 2),
            (b"a\x03", 2),
            (b"\x1b[B\x1b[B\x1b[B", 2),
        ] {
            let read = PersonKeys::default().read(keys);
            let several = read.several_draft_edits;
            let told = u8::from(read.last_draft_edit.is_some()) + u8::from(several);
            assert_eq!(told, count, "{keys:?}");
        }
    }

    /// The CLI took a draft once a frame reads the input empty: a menu, a question, another draft, a
    /// frame under way or a row that may be a hint shows nothing of it.
    #[test]
    fn a_draft_is_taken_once_the_input_reads_empty() {
        for (state, taken) in [
            (InputState::Usable, true),
            (InputState::Interaction, false),
            (InputState::Draft, false),
            (InputState::Unknown, false),
        ] {
            let now = reading(state);
            assert_eq!(Submitting::is_taken(&now), taken, "{now:?}");
        }
    }

    /// A key goes on when it comes. One that came while the key before it waited keeps its pace.
    #[tokio::test(start_paused = true)]
    async fn keys_that_waited_keep_their_pace() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let mut person = PersonKeys::default();
        assert_eq!(person.due(start), start);
        person.goes_on(start);
        assert_eq!(person.due(after(1)), after(1));
        // Keys of 10, 30 and 400 ms wait until 500 ms.
        tokio::time::advance(Duration::from_millis(500)).await;
        person.goes_on(after(10));
        assert_eq!(person.due(after(30)), after(520));
        assert_eq!(person.due(after(400)), after(500) + ESCAPE_DELAY);
        assert_eq!(person.due(after(501)), after(501));
    }
}
