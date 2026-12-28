//! Reads keystrokes and mouse input from the person's terminal and recognizes the shortcuts for
//! detaching and copying text. On Windows, it also reads window size changes.

use std::borrow::Cow;
use std::time::{Duration, Instant};

use facade_base::console::{self, ConsoleRead, ConsoleReader};

use super::display::host_tells_the_wheel;
use super::input::AgentInput;
#[cfg(feature = "perf")]
use super::key_echo;
use super::mouse::LocalMouseInput;
use super::palette::Replies;
use super::{READ_BYTES, attached_terminal};

/// Ctrl-] in plain input, Kitty keyboard encoding, and xterm modifyOtherKeys.
/// In win32-input-mode, [`is_detach_record`] recognizes a key-down record of its character.
const DETACH_KEYS: [&[u8]; 3] = [b"\x1d", b"\x1b[93;5u", b"\x1b[27;5;93~"];

/// How long the rest of a cut-off mouse report may take.
const REPORT_REST: Duration = Duration::from_millis(50);

/// The one reader of the person's keys and, where the console reports them with its keys, its size
/// changes. Routes mouse input to its owner. Ctrl-] or the end of input ends the attachment once the
/// keys before it are sent.
pub(super) fn read_keys(
    input: &AgentInput,
    reader: Option<ConsoleReader>,
    keys: Vec<u8>,
    mut replies: Replies,
) {
    let mut buffer = [0u8; READ_BYTES];
    let mut mouse = LocalMouseInput::default();
    let mut copy_key = None;
    let mut initial = (!keys.is_empty()).then_some(keys);
    if let Some(mut console) = reader.or_else(|| ConsoleReader::new().ok()) {
        loop {
            let first = initial.take();
            let keys = match first.as_deref() {
                Some(keys) => Cow::Borrowed(keys),
                None => match read_console(&mut console, &mut buffer, mouse.unfinished()) {
                    Ok(None) => {
                        let held = mouse.give_up();
                        if let Some(mut terminal) = attached_terminal() {
                            terminal.present(input, |terminal| {
                                terminal.forward_keys(input, &held, &mut copy_key)
                            });
                        }
                        continue;
                    }
                    Ok(Some(ConsoleRead::Resized)) => {
                        input.resized();
                        continue;
                    }
                    Ok(Some(ConsoleRead::Wheel {
                        col,
                        row,
                        delta,
                        modifiers,
                    })) => {
                        if let Some(mut terminal) = attached_terminal() {
                            terminal.present(input, |terminal| {
                                terminal.native_wheel(input, col, row, delta, modifiers)
                            });
                        }
                        continue;
                    }
                    Ok(Some(ConsoleRead::Pointer { col, row, action })) => {
                        if let Some(mut terminal) = attached_terminal() {
                            terminal.present(input, |terminal| terminal.pointer(col, row, action));
                        }
                        continue;
                    }
                    Ok(Some(ConsoleRead::Keys(read @ 1..))) => {
                        #[cfg(feature = "perf")]
                        key_echo::read();
                        replies.filter(&buffer[..read])
                    }
                    Ok(Some(ConsoleRead::Keys(0))) | Err(_) => break,
                },
            };
            // Before anything can wait: a key can be up again soon.
            let arrows = if host_tells_the_wheel() {
                console::arrows()
            } else {
                console::Arrows::default()
            };
            if keys.is_empty() {
                continue;
            }
            let detach_at = detach_position(&keys);
            // Queue keys before Ctrl-] while the attachment still owns the terminal.
            if let Some(mut terminal) = attached_terminal() {
                let keys = &keys[..detach_at.unwrap_or(keys.len())];
                terminal.present(input, |terminal| {
                    terminal.route(input, keys, arrows, &mut mouse, &mut copy_key)
                });
            }
            if let Some(at) = detach_at {
                finish_detach_release(&mut console, &keys[at..]);
                break;
            }
        }
    }
    if let Some(mut terminal) = attached_terminal() {
        let held = mouse.give_up();
        terminal.present(input, |terminal| {
            terminal.forward_keys(input, &held, &mut copy_key)
        });
    }
    input.detach_after_sending();
}

/// Reads the console. While the rest of a mouse report is to come, only briefly: none where it does
/// not come, so that a held Escape key still goes through.
fn read_console(
    console: &mut ConsoleReader,
    buffer: &mut [u8],
    unfinished: bool,
) -> std::io::Result<Option<ConsoleRead>> {
    if unfinished {
        console.read_until(buffer, Instant::now() + REPORT_REST)
    } else {
        console.read(buffer).map(Some)
    }
}

/// Removes the queued releases of the ConPTY Ctrl-] chord, including a record split by the read.
fn finish_detach_release(console: &mut ConsoleReader, keys: &[u8]) {
    let Some(mut rest) = keys.strip_prefix(b"\x1b[221;27;29;1;8;1_") else {
        return;
    };
    // The bracket key-up may carry either zero or the character from its key-down event.
    for release in [b"\x1b[221;27;0;0;8;1_".as_slice(), b"\x1b[221;27;29;0;8;1_"] {
        if let Some(tail) = rest.strip_prefix(release) {
            rest = tail;
            break;
        }
        if let Some(missing) = release.strip_prefix(rest)
            && console.discard_key_prefix(missing).unwrap_or(false)
        {
            rest = &[];
            break;
        }
    }
    if let Some(missing) = b"\x1b[17;29;0;0;0;1_".strip_prefix(rest)
        && !missing.is_empty()
    {
        let _ = console.discard_key_prefix(missing);
    }
}

/// Where the first Ctrl-] begins in `keys`, in any of its forms.
fn detach_position(keys: &[u8]) -> Option<usize> {
    let encoded = DETACH_KEYS
        .iter()
        .filter_map(|key| keys.windows(key.len()).position(|window| window == *key));
    let records = (0..keys.len()).filter(|&at| is_detach_record(&keys[at..]));
    encoded.chain(records).min()
}

/// Whether `keys` begins with Ctrl-] going down in win32-input-mode, which the person's console
/// uses once the agent's console host has asked for it: `CSI <vk>;<sc>;29;1;<cs>;<rc>_`, a key-down
/// record of the character 0x1D, whatever the key, scan code and modifier state.
fn is_detach_record(keys: &[u8]) -> bool {
    win32_key_prefix(keys).is_some_and(|(key, _)| key.character == b"29" && key.key_down == b"1")
}

pub(super) struct Win32Key<'a> {
    pub(super) virtual_key: &'a [u8],
    scan_code: &'a [u8],
    character: &'a [u8],
    pub(super) key_down: &'a [u8],
    control_state: &'a [u8],
}

impl Win32Key<'_> {
    fn number(field: &[u8]) -> Option<u16> {
        if field.is_empty() {
            Some(0)
        } else {
            std::str::from_utf8(field).ok()?.parse().ok()
        }
    }

    pub(super) fn code(&self) -> Option<(u16, u16)> {
        Some((
            Self::number(self.virtual_key)?,
            Self::number(self.scan_code)?,
        ))
    }

    pub(super) fn is_release(&self) -> bool {
        matches!(self.key_down, b"0" | b"")
    }

    pub(super) fn has_modifiers(&self) -> bool {
        const ALT_CONTROL_OR_SHIFT: u16 = 0x001f;
        Self::number(self.control_state).is_none_or(|state| state & ALT_CONTROL_OR_SHIFT != 0)
    }

    /// Whether the keyboard sent it as one of its arrow keys. The console that turns a terminal's
    /// bytes into keys does not say so of the arrow keys it makes.
    pub(super) fn is_enhanced(&self) -> bool {
        const ENHANCED_KEY: u16 = 0x0100;
        Self::number(self.control_state).is_some_and(|state| state & ENHANCED_KEY != 0)
    }

    pub(super) fn is_copy_press(&self) -> bool {
        const CONTROL: u16 = 0x000c;
        const ALT_OR_SHIFT: u16 = 0x0013;
        self.virtual_key == b"67"
            && self.character == b"3"
            && self.key_down == b"1"
            && Self::number(self.control_state)
                .is_some_and(|state| state & CONTROL != 0 && state & ALT_OR_SHIFT == 0)
    }
}

/// The first win32-input-mode key record, followed by any other input in the same read.
pub(super) fn win32_key_prefix(keys: &[u8]) -> Option<(Win32Key<'_>, &[u8])> {
    let record = keys.strip_prefix(b"\x1b[")?;
    let length = record
        .iter()
        .take_while(|&&byte| byte.is_ascii_digit() || byte == b';')
        .count();
    if record.get(length) != Some(&b'_') {
        return None;
    }
    let fields: Vec<&[u8]> = record[..length].split(|&byte| byte == b';').collect();
    let &[
        virtual_key,
        scan_code,
        character,
        key_down,
        control_state,
        _,
    ] = fields.as_slice()
    else {
        return None;
    };
    Some((
        Win32Key {
            virtual_key,
            scan_code,
            character,
            key_down,
            control_state,
        },
        &record[length + 1..],
    ))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CopyKey {
    Win32((u16, u16)),
    KittyC,
}

pub(super) enum KittyCEvent {
    Press { control_only: bool },
    Repeat { control_only: bool },
    Release,
}

/// A complete Kitty report for C, followed by the remaining input.
pub(super) fn kitty_c_key_prefix(keys: &[u8]) -> Option<(KittyCEvent, &[u8])> {
    let record = keys.strip_prefix(b"\x1b[99")?;
    if let Some(remaining) = record.strip_prefix(b"u") {
        return Some((
            KittyCEvent::Press {
                control_only: false,
            },
            remaining,
        ));
    }

    // Windows Terminal can include the alternate uppercase code when Shift is held.
    let shifted = record.strip_prefix(b":67");
    let fields = shifted.unwrap_or(record).strip_prefix(b";")?;
    let modifier_len = fields
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let (modifier, suffix) = fields.split_at(modifier_len);
    if !matches!(modifier.first(), Some(b'1'..=b'9')) {
        return None;
    }
    let control_only = shifted.is_none() && modifier == b"5";
    match suffix {
        [b'u', remaining @ ..] | [b':', b'1', b'u', remaining @ ..] => {
            Some((KittyCEvent::Press { control_only }, remaining))
        }
        [b':', b'2', b'u', remaining @ ..] => {
            Some((KittyCEvent::Repeat { control_only }, remaining))
        }
        [b':', b'3', b'u', remaining @ ..] => Some((KittyCEvent::Release, remaining)),
        _ => None,
    }
}

/// Modifier-only presses, key releases and focus changes travel to the CLI without ending scrollback
/// browsing.
pub(super) fn has_typing(mut keys: &[u8]) -> bool {
    loop {
        if let Some(remaining) = [b"\x1b[I", b"\x1b[O"]
            .iter()
            .find_map(|focus| keys.strip_prefix(focus.as_slice()))
        {
            keys = remaining;
            continue;
        }
        let Some((key, remaining)) = win32_key_prefix(keys) else {
            return !keys.is_empty();
        };
        // Shift, Ctrl, Alt, the Windows keys and the lock keys change only keyboard state
        // when the record carries no character.
        let modifier = matches!(
            key.virtual_key,
            b"16"
                | b"17"
                | b"18"
                | b"20"
                | b"91"
                | b"92"
                | b"144"
                | b"145"
                | b"160"
                | b"161"
                | b"162"
                | b"163"
                | b"164"
                | b"165"
        );
        let modifier_press =
            key.key_down == b"1" && modifier && matches!(key.character, b"0" | b"");
        if !key.is_release() && !modifier_press {
            return true;
        }
        keys = remaining;
    }
}
