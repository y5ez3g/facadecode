//! What each piece of a CLI's output means here: whether viewers get it, and what it changes.
//!
//! Only the agent's screen answers terminal queries. A viewer's terminal that saw a query would
//! answer it too, and its answer would reach the CLI as typed input, so viewers never get one. Nor
//! do they get the CLI's status sequences (OSC 7501), which are the daemon's.

use crate::kept_modes::{ActiveCharset, KeptModes, KeyboardChange, ModifyOtherKeys};
use crate::program_status::{self, StatusEvent};
use crate::units::{Piece, Splitter};

/// A restart clears title negotiation through the same output stream that set it.
pub(crate) const TITLE_NEGOTIATION_RESET: &[u8] = b"\x1b]7501;facade-title-reset\x1b\\";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TitleNegotiation {
    #[default]
    Unasked,
    /// Any current title predates the question.
    Asked,
    /// The current nonblank title followed the question.
    Eligible,
}

/// A place in the output where the screen must look at its state, just after the piece.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    /// The start of a synchronized frame.
    BeginSync,
    /// The end of a synchronized frame, where a reader can inspect the applied screen.
    EndSync,
    /// The CLI placed and showed its cursor immediately after a synchronized update.
    CursorRestored,
    /// Output after a synchronized update did not restore its cursor.
    DiscardCursorRestore,
    /// The CLI switched between the main and the alternate screen.
    SwitchScreen,
    /// `ESC c`: a full reset.
    Reset,
    /// `ESC H`: a tab stop at the cursor.
    SetTabStop,
    /// `CSI g`, `CSI 0 g`: no tab stop at the cursor.
    ClearTabStop,
    /// `CSI 3 g`: no tab stops.
    ClearAllTabStops,
    /// The CLI said something of its status (a full reset is [`Mark::Reset`]).
    Status(StatusEvent),
}

/// Recognizes a cursor position and optional reveal just after closing a frame.
#[derive(Default)]
pub(crate) struct CursorRestore {
    next: Option<(CursorRestoreStep, i64)>,
}

enum CursorRestoreStep {
    Position,
    Reveal,
}

impl CursorRestore {
    fn take_piece(&mut self, end: usize, piece: &Piece<'_>, marks: &mut Vec<OutputMark>) {
        if let Some((step, start)) = self.next.take() {
            match (step, piece) {
                (CursorRestoreStep::Position, Piece::Csi(sequence))
                    if end as i64 - sequence.len() as i64 == start
                        && absolute_cursor_position(sequence) =>
                {
                    self.next = Some((CursorRestoreStep::Reveal, end as i64));
                }
                (CursorRestoreStep::Reveal, Piece::Csi(sequence))
                    if end as i64 - sequence.len() as i64 == start && *sequence == b"\x1b[?25h" =>
                {
                    marks.push((end, None, Mark::CursorRestored));
                }
                _ => marks.push((start.max(0) as usize, None, Mark::DiscardCursorRestore)),
            }
        }
        if matches!(piece, Piece::Csi(sequence) if *sequence == b"\x1b[?2026l") {
            self.next = Some((CursorRestoreStep::Position, end as i64));
        }
    }

    fn finish_read(&mut self, end: usize, splitter: &Splitter, marks: &mut Vec<OutputMark>) {
        let Some((step, start)) = self.next.take() else {
            return;
        };
        let pending = end as i64 - start;
        if pending == 0 || splitter.holds_escape_prefix(pending as usize) {
            self.next = Some((step, -pending));
        } else {
            marks.push((start.max(0) as usize, None, Mark::DiscardCursorRestore));
        }
    }
}

fn absolute_cursor_position(sequence: &[u8]) -> bool {
    let [b'\x1b', b'[', coordinates @ .., b'H'] = sequence else {
        return false;
    };
    let mut coordinates = coordinates.split(|&byte| byte == b';');
    let decimal =
        |digits: &[u8]| (1..=5).contains(&digits.len()) && digits.iter().all(u8::is_ascii_digit);
    coordinates.next().is_some_and(decimal)
        && coordinates.next().is_some_and(decimal)
        && coordinates.next().is_none()
}

type OutputMark = (usize, Option<i64>, Mark);

/// A CLI's output split for viewers and the screen.
#[derive(Debug, Default)]
pub(crate) struct Filtered {
    /// Whole pieces for viewers, without queries.
    pub(crate) viewer_output: Vec<u8>,
    /// Complete OSC 9;4 activity sequences kept in the viewer output.
    pub(crate) native_activity: Vec<u8>,
    /// Each mark with its end offset, and for OSC status reports the offset of their opening ESC.
    pub(crate) marks: Vec<OutputMark>,
    /// Where the first complete ESU ended, including one begun in a previous call.
    pub(crate) sync_ended_at: Option<usize>,
    /// Where a carried character or control sequence ended.
    pub(crate) carried_unit_ended_at: Option<usize>,
    /// Whether a new run starts in this output.
    pub(crate) restarted: bool,
}

/// Splits `bytes` into what viewers get and where the screen must look, and follows the modes in
/// `modes`. Adds the glyph to eligible titles and omits a blank title over no title.
/// `rows` bounds the scrolling region.
#[allow(
    clippy::too_many_arguments,
    reason = "The filter borrows `Screen` fields separately"
)]
pub(crate) fn filter(
    splitter: &mut Splitter,
    modes: &mut KeptModes,
    bytes: &[u8],
    rows: u16,
    mut cli_has_title: bool,
    title_negotiation: &mut TitleNegotiation,
    status_glyph: Option<&str>,
    watch_frames: bool,
    cursor_restore: &mut CursorRestore,
) -> Filtered {
    let mut filtered = Filtered {
        viewer_output: Vec::with_capacity(bytes.len()),
        ..Filtered::default()
    };
    let carried_unit_ended_at = splitter.split(bytes, |offset, piece| {
        if watch_frames {
            cursor_restore.take_piece(offset, &piece, &mut filtered.marks);
        }
        if watch_frames && matches!(piece, Piece::Csi(sequence) if sequence == b"\x1b[?2026h") {
            filtered.marks.push((offset, None, Mark::BeginSync));
        }
        if matches!(piece, Piece::Csi(sequence) if sequence == b"\x1b[?2026l") {
            filtered.sync_ended_at.get_or_insert(offset);
            if watch_frames {
                filtered.marks.push((offset, None, Mark::EndSync));
            }
        }
        if matches!(piece, Piece::String(bytes) if bytes == TITLE_NEGOTIATION_RESET) {
            modes.used_paste = false;
            *title_negotiation = TitleNegotiation::Unasked;
            filtered.restarted = true;
            return;
        }
        let (mut bytes, mark) = read_piece(&piece, modes, rows);
        if mark == Some(Mark::Status(StatusEvent::Asked))
            && *title_negotiation == TitleNegotiation::Unasked
        {
            *title_negotiation = TitleNegotiation::Asked;
        }
        if matches!(piece, Piece::String(_)) {
            if bytes.starts_with(b"\x1b]9;4;") {
                filtered.native_activity.extend_from_slice(bytes);
            }
            if let [b'\x1b', b']', b'0' | b'2', b';', body @ ..] = bytes
                && let Some(title) = body
                    .strip_suffix(b"\x07")
                    .or_else(|| body.strip_suffix(b"\x1b\\"))
            {
                let has_text = title_has_text(&String::from_utf8_lossy(title));
                if *title_negotiation != TitleNegotiation::Unasked {
                    *title_negotiation = if has_text {
                        TitleNegotiation::Eligible
                    } else {
                        TitleNegotiation::Asked
                    };
                }
                if !has_text && !cli_has_title {
                    return;
                }
                cli_has_title = has_text;
                if *title_negotiation == TitleNegotiation::Eligible
                    && let Some(glyph) = status_glyph
                {
                    filtered.viewer_output.extend_from_slice(&bytes[..4]);
                    write_title_body(&mut filtered.viewer_output, title, Some(glyph));
                    bytes = &body[title.len()..];
                }
            }
        }
        filtered.viewer_output.extend_from_slice(bytes);
        if let Some(mark) = mark {
            let start = match (&mark, piece) {
                (Mark::Status(_), Piece::String(raw)) => Some(offset as i64 - raw.len() as i64),
                _ => None,
            };
            filtered.marks.push((offset, start, mark));
        }
    });
    filtered.carried_unit_ended_at = carried_unit_ended_at;
    if watch_frames {
        cursor_restore.finish_read(bytes.len(), splitter, &mut filtered.marks);
    }
    filtered
}

/// What viewers get of `piece` (nothing for a query), and the mark it makes.
fn read_piece<'a>(piece: &Piece<'a>, modes: &mut KeptModes, rows: u16) -> (&'a [u8], Option<Mark>) {
    const NOTHING: &[u8] = &[];
    match *piece {
        // ENQ asks for an answerback message, and gets none.
        Piece::Byte(0x05) => (NOTHING, None),
        Piece::Byte(byte) | Piece::Control(byte) => {
            match byte {
                0x0e => modes.active_charset = ActiveCharset::G1,
                0x0f => modes.active_charset = ActiveCharset::G0,
                _ => {}
            }
            (std::slice::from_ref(byte_ref(byte)), None)
        }
        Piece::Char(bytes) | Piece::CutString(bytes) => (bytes, None),
        Piece::Escape(bytes) => match bytes {
            // DECID asks for the device attributes.
            [_, b'Z'] => (NOTHING, None),
            [_, b'c'] => {
                modes.reset();
                (bytes, Some(Mark::Reset))
            }
            [_, b'H'] => (bytes, Some(Mark::SetTabStop)),
            _ => (bytes, None),
        },
        Piece::Csi(bytes) => {
            let csi = Csi::new(bytes);
            if csi.is_query() {
                (NOTHING, None)
            } else {
                (bytes, csi.apply(modes, rows))
            }
        }
        Piece::String(bytes) => read_string(bytes),
    }
}

/// A static copy of `byte`, so that a lone byte can be passed on as a slice.
fn byte_ref(byte: u8) -> &'static u8 {
    static BYTES: [u8; 256] = {
        let mut all = [0; 256];
        let mut n = 0;
        while n < 256 {
            all[n] = n as u8;
            n += 1;
        }
        all
    };
    &BYTES[usize::from(byte)]
}

/// A complete CSI sequence: `ESC [`, a private marker, parameters, intermediates, a final byte.
struct Csi {
    /// `<`, `=`, `>` or `?` right after `ESC [`.
    marker: Option<u8>,
    params: Vec<u8>,
    intermediates: Vec<u8>,
    last: u8,
}

impl Csi {
    fn new(sequence: &[u8]) -> Self {
        let (&last, mut body) = sequence[2..].split_last().expect("a final byte");
        let marker = match body.first() {
            Some(&byte @ 0x3c..=0x3f) => {
                body = &body[1..];
                Some(byte)
            }
            _ => None,
        };
        let pick = |range: std::ops::RangeInclusive<u8>| -> Vec<u8> {
            body.iter()
                .copied()
                .filter(|byte| range.contains(byte))
                .collect()
        };
        Csi {
            marker,
            params: pick(0x30..=0x3b),
            intermediates: pick(0x20..=0x2f),
            last,
        }
    }

    /// The parameter fields between semicolons, each as a number where it is one.
    fn fields(&self) -> impl Iterator<Item = Option<u16>> + '_ {
        self.params
            .split(|&byte| byte == b';')
            .map(|field| std::str::from_utf8(field).ok()?.parse().ok())
    }

    fn field(&self, index: usize) -> Option<u16> {
        self.fields().nth(index).flatten()
    }

    /// The first parameter, up to a semicolon or a colon.
    fn first(&self) -> Option<u16> {
        let digits = self
            .params
            .split(|&byte| matches!(byte, b';' | b':'))
            .next()?;
        std::str::from_utf8(digits).ok()?.parse().ok()
    }

    /// Whether the sequence asks the terminal to report something.
    fn is_query(&self) -> bool {
        let plain = self.intermediates.is_empty();
        match (self.marker, self.last) {
            // Device status and the cursor position; `CSI > 4 n` sets modifyOtherKeys.
            (None | Some(b'?'), b'n') => true,
            // Primary, secondary and tertiary device attributes.
            (_, b'c') => true,
            // A mode's state, and presentation state.
            (_, b'p' | b'w') => self.intermediates == b"$",
            // Kitty keyboard flags, modifyOtherKeys and graphics attributes; the version.
            (Some(b'?'), b'u' | b'm' | b'S') | (Some(b'>'), b'q') => plain,
            // Terminal parameters; area checksums.
            (None, b'x') if plain => true,
            (_, b'y') => self.intermediates == b"*",
            // Window state, place, size and title.
            (None, b't') if plain => {
                matches!(self.first(), Some(11 | 13..=16 | 18..=21))
            }
            _ => false,
        }
    }

    /// Applies what the sequence changes to `modes`, and returns the mark it makes.
    fn apply(&self, modes: &mut KeptModes, rows: u16) -> Option<Mark> {
        if !self.intermediates.is_empty() {
            return None;
        }
        match (self.marker, self.last) {
            (Some(b'?'), b'h' | b'l') => {
                let mut switches = false;
                for mode in self.fields().flatten() {
                    switches |= matches!(mode, 47 | 1047 | 1049);
                    modes.used_paste |= mode == 2004 && self.last == b'h';
                }
                if !switches {
                    return None;
                }
                modes.switch_screen(self.last == b'h');
                Some(Mark::SwitchScreen)
            }
            (Some(marker @ (b'>' | b'<' | b'=')), b'u') => {
                let flags = (self.field(0).unwrap_or(0) & 0x1f) as u8;
                modes.change_keyboard(match marker {
                    b'>' => KeyboardChange::Push(flags),
                    b'<' => KeyboardChange::Pop(usize::from(self.field(0).unwrap_or(1).max(1))),
                    _ => KeyboardChange::Change {
                        flags,
                        how: self.field(1).unwrap_or(1),
                    },
                });
                None
            }
            (Some(b'>'), b'm' | b'n') => {
                let setting = match (self.last, self.params.is_empty(), self.first()) {
                    (b'm', true, _) => ModifyOtherKeys::Initial,
                    (b'm', false, Some(4)) => self
                        .field(1)
                        .map_or(ModifyOtherKeys::Initial, ModifyOtherKeys::Level),
                    (b'n', false, Some(4)) => ModifyOtherKeys::Disabled,
                    _ => return None,
                };
                modes.modify_other_keys = setting;
                None
            }
            (None, b'g') => match self.first() {
                None | Some(0) => Some(Mark::ClearTabStop),
                Some(3) => Some(Mark::ClearAllTabStops),
                _ => None,
            },
            (None, b'r') => {
                if let Some(region) = self.scroll_region(rows) {
                    modes.scroll_region = region;
                }
                None
            }
            _ => None,
        }
    }

    /// `CSI top ; bottom r` as alacritty reads it: None when the bounds are invalid and the region
    /// stays, `Some(None)` for the whole screen.
    fn scroll_region(&self, rows: u16) -> Option<Option<(u16, u16)>> {
        let mut bounds = self.fields().map(|bound| bound.filter(|&n| n != 0));
        let top = bounds.next().flatten().unwrap_or(1);
        let bottom = bounds.next().flatten().unwrap_or(rows);
        (top < bottom).then(|| {
            let (top, bottom) = (top.min(rows), bottom.min(rows));
            (top != 1 || bottom != rows).then_some((top, bottom))
        })
    }
}

/// A complete control string: viewers get it unless it is a query or a status sequence.
fn read_string(string: &[u8]) -> (&[u8], Option<Mark>) {
    let introducer = string[1];
    let body = string[2..]
        .strip_suffix(b"\x1b\\")
        .or_else(|| string[2..].strip_suffix(b"\x07"))
        .unwrap_or(&string[2..]);
    let text = String::from_utf8_lossy(body);
    let mut mark = None;
    if introducer == b']' {
        if let Some(status) = text.strip_prefix("7501;") {
            return (&[], program_status::status_event(status).map(Mark::Status));
        }
        if program_status::is_shell_prompt(body) {
            mark = Some(Mark::Status(StatusEvent::ShellPrompt));
        }
    }
    let query = match introducer {
        // Colours (OSC 4, OSC 10 to 19) and the clipboard (OSC 52) asked with `?`.
        b']' => {
            let mut fields = text.split(';');
            match fields.next().and_then(|number| number.parse::<u16>().ok()) {
                Some(4 | 10..=19) => fields.any(|field| field == "?"),
                Some(52) => fields.nth(1) == Some("?"),
                _ => false,
            }
        }
        // Capabilities and settings.
        b'P' => text.starts_with("+q") || text.starts_with("$q"),
        // A kitty graphics query.
        b'_' => {
            text.starts_with('G')
                && text
                    .split([',', ';'])
                    .any(|field| field.trim_start_matches('G') == "a=q")
        }
        _ => false,
    };
    (if query { &[] } else { string }, mark)
}

pub(crate) fn title_has_text(title: &str) -> bool {
    title
        .chars()
        .any(|ch| !ch.is_control() && !ch.is_whitespace())
}

pub(crate) fn write_title_body(out: &mut Vec<u8>, title: &[u8], status_glyph: Option<&str>) {
    if let Some(glyph) = status_glyph
        && !title
            .strip_prefix(glyph.as_bytes())
            .is_some_and(|rest| rest.starts_with(b" "))
    {
        out.extend_from_slice(glyph.as_bytes());
        out.push(b' ');
    }
    out.extend_from_slice(title);
}

#[cfg(test)]
mod tests {

    use crate::kept_modes::ActiveCharset;
    use crate::{RedrawScrollback, Screen};

    fn filtered(chunks: &[&[u8]]) -> Vec<u8> {
        let mut screen = Screen::new(80, 24, 0);
        let mut out = Vec::new();
        for chunk in chunks {
            out.extend(screen.feed(chunk).viewer_output);
        }
        out
    }

    #[test]
    fn queries_are_left_out_and_everything_else_passes_unchanged() {
        let stream: &[u8] =
            b"a\x1b[6nb\x1b[?6nb\x1b[cc\x1b[>cd\x1b[?u\x1b[?2026$pe\x1b]11;?\x07f\x1b]10;?\
              \x1b\\g\x1bP+q544e\x1b\\h\x1b[14ti\x05j\x1bZk";
        assert_eq!(filtered(&[stream]), b"abbcdefghijk");
        let kept: &[u8] =
            b"\x1b[31mred\x1b[0m\x1b[?1049h\x1b]0;title\x07\x1b]8;;http://x\x1b\\link\x1b]8;;\
              \x1b\\\x1b(0q\x1b(B\x1b[2;5r\x1b[8;24;80t\x1b[>4;1m\x1b[>4n";
        assert_eq!(filtered(&[kept]), kept);
    }

    #[test]
    fn an_unfinished_unit_waits_for_its_end_wherever_the_stream_is_split() {
        let stream = "x\x1b]9;4;1;25\x1b[31m你\x1b]0;t\x07\x1b]9;40;x\x07\x1b]9;4;1;50\x07\x1b[6n\x1b]9;4;0;0\x1b\\y"
            .as_bytes();
        let whole = filtered(&[stream]);
        for split in 0..=stream.len() {
            let mut screen = Screen::new(80, 24, 0);
            let first = screen.feed(&stream[..split]);
            let complete = whole.starts_with(&first.viewer_output)
                && std::str::from_utf8(&first.viewer_output).is_ok()
                && !first.viewer_output.ends_with(b"\x1b");
            assert!(complete, "split at {split}: {first:?}");
            let rest = screen.feed(&stream[split..]);
            assert_eq!(
                [first.viewer_output, rest.viewer_output].concat(),
                whole,
                "split at {split}"
            );
            assert_eq!(
                [first.native_activity, rest.native_activity].concat(),
                b"\x1b]9;4;1;50\x07\x1b]9;4;0;0\x1b\\",
                "split at {split}"
            );
        }
    }

    #[test]
    fn the_scrolling_region_and_the_character_set_are_noted() {
        let mut screen = Screen::new(80, 24, 0);
        screen.feed(b"\x1b[2;10r\x0e");
        assert_eq!(
            (screen.modes.scroll_region, screen.modes.active_charset),
            (Some((2, 10)), ActiveCharset::G1)
        );
        screen.feed(b"\x1b[r\x0f");
        assert_eq!(
            (screen.modes.scroll_region, screen.modes.active_charset),
            (None, ActiveCharset::G0)
        );
        screen.feed(b"\x1b[5;3r");
        assert_eq!(
            screen.modes.scroll_region, None,
            "an invalid scrolling region leaves the region as it is"
        );
    }

    #[test]
    fn closing_a_synchronized_update_sends_the_glyph_with_the_applied_title() {
        let mut screen = Screen::new(20, 4, 100);
        screen.feed(b"\x1b]7501;?\x07\x1b]2;Old\x07");
        let opening = b"\x1b[?2026h\x1b]2;New\x07";
        let opened = screen.feed(opening);
        assert_eq!(opened.viewer_output, opening);
        assert!(opened.title_change.is_none());

        assert!(screen.set_status_glyph(Some("*".into())).is_empty());
        let closed = screen.feed(b"\x1b[?2026l");
        assert_eq!(closed.viewer_output, b"\x1b[?2026l\x1b]2;* New\x1b\\");
        assert_eq!(closed.title_change.as_deref(), Some("New"));
        assert!(screen.feed(b"").viewer_output.is_empty());
    }

    #[test]
    fn ending_a_synchronized_update_at_its_deadline_sends_the_current_glyph_and_title() {
        let mut screen = Screen::new(20, 4, 100);
        screen.feed(b"\x1b]7501;?\x07\x1b]2;Old\x07");
        screen.feed(b"\x1b[?2026h");
        assert!(screen.set_status_glyph(Some("*".into())).is_empty());
        assert_eq!(screen.feed(b"\x1bH").viewer_output, b"\x1bH");
        assert!(screen.synchronized_update_deadline().is_some());
        let held = screen.feed(b"\x1b]2;New\x07");
        assert_eq!(held.viewer_output, b"\x1b]2;* New\x07");
        assert!(held.title_change.is_none());

        let ended = screen.end_synchronized_update();
        assert_eq!(ended.viewer_output, b"\x1b]2;* New\x1b\\");
        assert_eq!(ended.title_change.as_deref(), Some("New"));
        assert!(screen.synchronized_update_deadline().is_none());
        assert!(screen.end_synchronized_update().viewer_output.is_empty());
    }

    #[test]
    fn viewer_output_decorates_each_title_with_the_current_status_glyph() {
        let mut screen = Screen::new(20, 4, 100);
        screen.feed(b"\x1b]7501;?\x07");
        let native = b"a\x1b]0;first\x07b\x1b]2;second;part\x1b\\c";
        let fed = screen.feed(native);
        assert_eq!(fed.viewer_output, native);
        assert_eq!(fed.title_change.as_deref(), Some("second;part"));

        assert_eq!(
            screen.set_status_glyph(Some("◐".into())),
            "\x1b]2;◐ second;part\x1b\\".as_bytes()
        );
        assert!(screen.set_status_glyph(Some("◐".into())).is_empty());
        let fed = screen.feed(native);
        assert_eq!(
            fed.viewer_output,
            "a\x1b]0;◐ first\x07b\x1b]2;◐ second;part\x1b\\c".as_bytes()
        );
        assert_eq!(fed.title_change.as_deref(), Some("second;part"));
        let fed = screen.feed(b"\x1b]2;split\x1b");
        assert!(fed.viewer_output.is_empty());
        assert_eq!(fed.title_change.as_deref(), Some("split"));
        let fed = screen.feed(b"\\");
        assert_eq!(fed.viewer_output, "\x1b]2;◐ split\x1b\\".as_bytes());
        assert!(fed.title_change.is_none());
        assert_eq!(screen.set_status_glyph(None), b"\x1b]2;split\x1b\\");
        assert!(screen.set_status_glyph(None).is_empty());
        assert_eq!(screen.feed(native).viewer_output, native);
    }

    #[test]
    fn viewer_titles_use_one_status_glyph_when_the_cli_already_supplies_it() {
        let mut screen = Screen::new(20, 4, 100);
        screen.feed(b"\x1b]7501;?\x07");
        let native = "\x1b]2;✳ Claude Code\x1b\\".as_bytes();
        assert_eq!(screen.feed(native).viewer_output, native);
        assert_eq!(screen.set_status_glyph(Some("✳".into())), native);
        assert_eq!(screen.title_output(), native);
        for redraw in [
            screen.redraw(RedrawScrollback::INCLUDE),
            screen.redraw_for_attach(false),
            screen.redraw_visible_rows(),
        ] {
            assert!(redraw.ends_with(native));
        }

        let matching = "\x1b]0;✳ Claude Code\x07\x1b]2;✳ Claude Code\x1b\\".as_bytes();
        assert_eq!(screen.feed(matching).viewer_output, matching);
        assert_eq!(screen.set_status_glyph(None), native);
        assert_eq!(screen.set_status_glyph(Some("✳".into())), native);

        let titles = "\x1b]0;◐ Claude Code\x07\x1b]2;✳Claude Code\x1b\\".as_bytes();
        assert_eq!(
            screen.feed(titles).viewer_output,
            "\x1b]0;✳ ◐ Claude Code\x07\x1b]2;✳ ✳Claude Code\x1b\\".as_bytes()
        );
        let plain = screen.feed(b"\x1b]2;Claude Code\x1b\\");
        assert_eq!(plain.viewer_output, native);
        assert_eq!(plain.title_change.as_deref(), Some("Claude Code"));
    }

    #[test]
    fn blank_titles_leave_viewers_without_a_cli_title_alone() {
        let mut screen = Screen::new(20, 4, 100);
        assert!(screen.set_status_glyph(Some("✳".into())).is_empty());
        assert!(screen.title_output().is_empty());
        let fed = screen.feed(b"\x1b[22;0t\x1b]0;\x07\x1b]2;\x1b\\");
        assert_eq!(fed.viewer_output, b"\x1b[22;0t");
        assert_eq!(fed.title_change.as_deref(), Some(""));
        assert!(screen.title_output().is_empty());
        assert!(screen.set_status_glyph(Some("◐".into())).is_empty());

        let blank = b"\x1b]2;   \x1b\\";
        assert!(screen.feed(blank).viewer_output.is_empty());
        // Seeding a saved title keeps its spaces, which the OSC parser would trim.
        screen.restore_title("   ");
        assert!(screen.title_output().is_empty());
        for redraw in [
            screen.redraw(RedrawScrollback::default()),
            screen.redraw_for_attach(false),
            screen.redraw_visible_rows(),
            screen.redraw_for_checkpoint(),
        ] {
            assert!(!redraw.windows(4).any(|bytes| bytes == b"\x1b]2;"));
        }
        assert!(screen.set_status_glyph(Some("◑".into())).is_empty());

        screen.feed(b"\x1b]7501;?\x07");
        assert_eq!(
            screen.feed(b"\x1b]2;topic\x07").viewer_output,
            "\x1b]2;◑ topic\x07".as_bytes()
        );
        let reset = screen.feed(b"\x1b[23;0t");
        assert_eq!(reset.viewer_output, b"\x1b[23;0t");
        assert_eq!(reset.title_change.as_deref(), Some(""));
        assert!(screen.title_output().is_empty());
        assert!(screen.set_status_glyph(None).is_empty());
    }

    #[test]
    fn a_blank_title_resets_a_live_viewer_after_a_nonblank_title() {
        let mut screen = Screen::new(20, 4, 100);
        let title = screen.feed(b"\x1b]0;\x07\x1b]2;topic\x07");
        assert_eq!(title.viewer_output, b"\x1b]2;topic\x07");

        let reset = screen.feed(b"\x1b]0;\x07\x1b]2;\x1b\\");
        assert_eq!(reset.viewer_output, b"\x1b]0;\x07");
        assert_eq!(reset.title_change.as_deref(), Some(""));
        assert!(screen.title_output().is_empty());

        assert!(screen.set_status_glyph(Some("*".into())).is_empty());
        screen.feed(b"\x1b]7501;?\x07");
        let batch = screen.feed(b"\x1b]0;topic\x07\x1b]2;   \x1b\\\x1b]0;\x07");
        assert_eq!(batch.viewer_output, b"\x1b]0;* topic\x07\x1b]2;   \x1b\\");
        assert_eq!(batch.title_change.as_deref(), Some(""));
    }

    #[test]
    fn trust_title_stays_plain_until_the_cli_sets_a_title_after_negotiating() {
        let mut screen = Screen::new(20, 4, 100);
        let process_title = b"\x1b]0;claude\x07";
        let plain = b"\x1b]2;claude\x1b\\";
        assert_eq!(screen.feed(process_title).viewer_output, process_title);
        let reported = screen.feed(b"\x1b]7501;state=idle\x07");
        assert!(reported.viewer_output.is_empty());
        assert!(screen.set_status_glyph(Some("✳".into())).is_empty());
        let answered = screen.feed(b"\x1b]7501;?\x1b\\");
        assert!(answered.viewer_output.is_empty());
        assert!(!answered.query_replies.is_empty());
        assert_eq!(screen.title_output(), plain);
        let blocked = screen.feed(b"\x1b]7501;state=blocked:kind=permission\x07");
        assert!(blocked.viewer_output.is_empty());
        assert_eq!(screen.title_output(), plain);
        for redraw in [
            screen.redraw(RedrawScrollback::INCLUDE),
            screen.redraw_for_attach(false),
            screen.redraw_for_attach(true),
            screen.redraw_visible_rows(),
        ] {
            assert!(redraw.ends_with(plain));
        }

        let checkpoint = screen.redraw_for_checkpoint();
        let mut restored = Screen::new(20, 4, 100);
        restored.feed(&checkpoint);
        restored.restore_title("claude");
        assert!(restored.set_status_glyph(Some("✳".into())).is_empty());
        assert_eq!(restored.title_output(), plain);
        for screen in [&mut screen, &mut restored] {
            let fed = screen.feed(b"\x1b]0;Claude Code\x07");
            assert_eq!(fed.viewer_output, "\x1b]0;✳ Claude Code\x07".as_bytes());
            assert_eq!(fed.title_change.as_deref(), Some("Claude Code"));
        }
    }

    #[test]
    fn titles_in_one_feed_follow_the_query_in_stream_order() {
        let mut screen = Screen::new(20, 4, 100);
        screen.set_status_glyph(Some("✳".into()));
        let fed = screen.feed(b"\x1b]0;claude\x07\x1b]7501;?\x07\x1b]2;Claude Code\x1b\\");
        assert_eq!(
            fed.viewer_output,
            "\x1b]0;claude\x07\x1b]2;✳ Claude Code\x1b\\".as_bytes()
        );
        assert_eq!(fed.title_change.as_deref(), Some("Claude Code"));
    }
}
