//! Draws the agent's screen in the host terminal. Handles local mouse input and text selection,
//! forwarding other input to the agent. Restores the terminal and prints the result when the
//! attachment ends.

use std::borrow::Cow;
use std::io::{IsTerminal, Write};
use std::sync::{Arc, OnceLock};

use facade_base::console::{self, PointerAction};
use facade_base::{base64, clipboard, system};
use facade_screen::{ParsedOutput, Screen, SelectionView};
use unicode_width::UnicodeWidthChar;

use super::input::AgentInput;
use super::keys::{
    CopyKey, KittyCEvent, Win32Key, has_typing, kitty_c_key_prefix, win32_key_prefix,
};
use super::mouse::{LocalMouseInput, MouseInput, Take, without_reports};
use super::{AttachEnd, ConsoleModes, result_line, unsent_line, write_terminal};
use crate::errors::agent_label;
use crate::output::console_size;

pub(super) const SAVE_HOST_TITLE: &[u8] = b"\x1b[22;0t";
const RESTORE_HOST_TITLE: &[u8] = b"\x1b[23;0t";
const CLEAR_TITLE: &[u8] = b"\x1b]2;\x1b\\";
const ENTER_ALTERNATE: &[u8] = b"\x1b[?1049h";
const LEAVE_ALTERNATE: &[u8] = b"\x1b[?6l\x1b[?1049l";
const RESET_MOUSE_REPORTING: &[u8] = b"\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1005l\x1b[?1006l";
/// Reports button presses, drags and wheel events in SGR. The active mode of each group comes last,
/// because a terminal can take a reset as turning the whole group off.
const LOCAL_MOUSE: &[u8] = b"\x1b[?1000l\x1b[?1003l\x1b[?1002h\x1b[?1005l\x1b[?1006h";
const APPLICATION_CURSOR_KEYS: &[u8] = b"\x1b[?1h";
/// The default of the Windows terminals, which a program before can have turned off.
const ALTERNATE_SCROLL: &[u8] = b"\x1b[?1007h";
const ORDINARY_CURSOR_KEYS: &[u8] = b"\x1b[?1l";

/// Who takes the person's mouse.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MouseOwner {
    /// The terminal app, where it sends the wheel as keys that Attach tells apart, before the
    /// agent's screen shows, and while the connection is lost.
    Host,
    /// Attach, for a CLI that leaves the mouse alone where the terminal app cannot keep it.
    Local,
    /// The CLI, which asked for mouse reports.
    Cli,
}

impl MouseOwner {
    fn for_screen(grid_fits: bool, screen: &Screen) -> Self {
        if grid_fits && screen.reports_mouse() {
            Self::Cli
        } else if host_tells_the_wheel() {
            Self::Host
        } else {
            Self::Local
        }
    }
}

/// Whether the wheel reaches Attach while the terminal app has the mouse, with its own selection,
/// copying and right click: on the alternate screen it sends the wheel as Up and Down, and the
/// keyboard tells those from the person's.
pub(super) fn host_tells_the_wheel() -> bool {
    static TELLS: OnceLock<bool> = OnceLock::new();
    *TELLS.get_or_init(|| {
        let sends_the_wheel = system::SYSTEM == system::System::Windows
            || program_is(MACOS_TERMINAL)
            || program_is(VS_CODE);
        sends_the_wheel && console::sees_keys()
    })
}

const MACOS_TERMINAL: &str = "Apple_Terminal";
const VS_CODE: &str = "vscode";

/// Whether the terminal app calls itself `name`.
fn program_is(name: &str) -> bool {
    std::env::var_os("TERM_PROGRAM").is_some_and(|program| program == name)
}

/// The terminal drawing for the current watch, held under the same lock as its writes.
pub(super) struct Display {
    pub(super) console: Option<ConsoleModes>,
    /// Registration outlives an unsuccessful palette probe.
    pub(super) signal_worker_started: bool,
    pub(super) shared: Option<SharedScreen>,
    /// Whether Attach has entered the host's alternate screen for this attachment.
    pub(super) host_alternate: bool,
    /// Whether the attachment has written a CLI title, including an explicit empty title.
    cli_title_shown: bool,
    mouse: MouseOwner,
    /// Whether Attach last took the mouse of a Windows console or gave it back.
    captured: Option<bool>,
    /// The mouse and cursor key modes last written to the host.
    input_modes: Vec<u8>,
    pub(super) held: Option<HeldView>,
    /// A failed host write stops presentation until handback reports the error.
    pub(super) write_error: Option<std::io::Error>,
}

/// The viewport currently on display, which can outlive the rows it came from.
pub(super) struct HeldView {
    view: SelectionView,
    /// The top row's index within the Screen's history. None is a capture of the live rows.
    history_top: Option<usize>,
    selection: Option<DragSelection>,
}

impl HeldView {
    fn new(view: SelectionView, history_top: Option<usize>) -> Self {
        Self {
            view,
            history_top,
            selection: None,
        }
    }

    fn paint(&self) -> std::io::Result<()> {
        let selected = self
            .selection
            .as_ref()
            .and_then(|selection| selection.shown().then_some(selection.points));
        write_terminal(&self.view.redraw(selected))
    }
}

struct DragSelection {
    points: [(u16, u16); 2],
    complete: bool,
}

impl DragSelection {
    /// Whether it highlights anything: a press that has not moved does not.
    fn shown(&self) -> bool {
        self.complete || self.points[0] != self.points[1]
    }
}

impl Display {
    pub(super) const fn new() -> Self {
        Self {
            console: None,
            signal_worker_started: false,
            shared: None,
            host_alternate: false,
            cli_title_shown: false,
            mouse: MouseOwner::Host,
            captured: None,
            input_modes: Vec::new(),
            held: None,
            write_error: None,
        }
    }

    pub(super) fn active_input(&self) -> Option<&Arc<AgentInput>> {
        self.console.as_ref()?.input.as_ref()
    }

    /// A failed write may already have reached the terminal. Stop the watch before another draw.
    pub(super) fn present(
        &mut self,
        input: &AgentInput,
        write: impl FnOnce(&mut Self) -> std::io::Result<()>,
    ) -> bool {
        if let Err(error) = write(self) {
            self.write_error = Some(error);
            input.detach();
            return false;
        }
        true
    }

    /// The screen this watch replays into, counting columns as the daemon's screen does before
    /// anything reaches it (TERM-45).
    pub(super) fn watch_screen(
        &mut self,
        grid: (u16, u16),
        capacity: Option<(u16, u16)>,
        narrow_selector: bool,
    ) -> &mut SharedScreen {
        let shared = self.shared.get_or_insert_with(|| SharedScreen {
            screen: Screen::for_viewer(grid.0, grid.1),
            capacity,
        });
        shared.screen.set_narrow_selector(narrow_selector);
        shared
    }

    /// Seeds a new watch or replaces the visible frame while keeping this watch's history.
    pub(super) fn draw_frame(
        &mut self,
        data: &str,
        grid: (u16, u16),
        capacity: Option<(u16, u16)>,
    ) -> std::io::Result<()> {
        let Ok(bytes) = base64::decode(data) else {
            return Ok(());
        };
        let shared = self.shared.get_or_insert_with(|| SharedScreen {
            screen: Screen::for_viewer(grid.0, grid.1),
            capacity,
        });
        shared.capacity = capacity;
        shared.screen.resize(grid.0, grid.1);
        let output = shared.screen.feed(&bytes);
        self.cli_title_shown |= output.title_change.is_some();
        self.draw(Some(&output))
    }

    pub(super) fn write_output(&mut self, data: &str) -> std::io::Result<()> {
        let Some(shared) = &mut self.shared else {
            return Ok(());
        };
        let Ok(bytes) = base64::decode(data) else {
            return Ok(());
        };
        let output = shared.screen.feed(&bytes);
        let had_cli_title = self.cli_title_shown;
        self.cli_title_shown |= output.title_change.is_some();
        let grid_fits = fits(shared.grid(), shared.capacity);
        let mouse = MouseOwner::for_screen(grid_fits, &shared.screen);
        let switches_screen = !self.host_alternate || switches_screen_or_resets(&bytes);
        let held = self.held.is_some();
        if !switches_screen && !held && grid_fits && !shared.uses_viewport() {
            if let Some(console) = &mut self.console {
                console.forward_output(&bytes)?;
            } else {
                write_frame(&bytes)?;
            }
            return self.set_mouse(mouse);
        }

        // Output continues to change the terminal's input encoding while the view is held.
        if held {
            let modes = input_mode_changes(&bytes);
            if !modes.is_empty() {
                write_terminal(&modes)?;
            }
        }
        if held
            && had_cli_title
            && output.title_change.is_some()
            && shared.screen.title_output().is_empty()
        {
            write_terminal(CLEAR_TITLE)?;
        }
        let clears_history = held
            && escapes(&bytes)
                .filter_map(csi)
                .any(|(params, end)| erases_saved_lines(params, end));
        if switches_screen || clears_history || (held && mouse != self.mouse) {
            return self.draw(Some(&output));
        }
        write_activity(&output)?;
        if held || !grid_fits {
            shared.write_title_change(&output)?;
        } else {
            write_frame(&shared.screen.redraw_visible_rows())?;
        }
        self.set_mouse(mouse)
    }

    /// Sends keys to the agent and mouse input to its owner.
    pub(super) fn route(
        &mut self,
        input: &AgentInput,
        keys: &[u8],
        arrows: console::Arrows,
        mouse: &mut LocalMouseInput,
        copy_key: &mut Option<CopyKey>,
    ) -> std::io::Result<()> {
        let mut routed = Ok(());
        // Reports that arrive together move the view once.
        let mut ticks = 0i16;
        let take = match self.mouse {
            MouseOwner::Local => Take::Reports,
            MouseOwner::Host if self.wheel_is_cursor_keys() => Take::CursorKeys {
                down: arrows,
                application: self.cli_asks_for_application_cursor_keys(),
            },
            MouseOwner::Cli | MouseOwner::Host => Take::Nothing,
        };
        mouse.read(keys, take, |event| {
            if routed.is_err() {
                return;
            }
            if let MouseInput::Wheel(more) = event {
                ticks = ticks.saturating_add(more);
                return;
            }
            if matches!(event, MouseInput::Keys([])) {
                return;
            }
            routed = self.scroll(input, std::mem::take(&mut ticks));
            if routed.is_err() {
                return;
            }
            routed = match event {
                MouseInput::Keys(keys) => self.forward_keys(input, keys, copy_key),
                MouseInput::Pointer { col, row, action } => self.pointer(col, row, action),
                MouseInput::Wheel(_) => Ok(()),
            };
        });
        routed?;
        self.scroll(input, ticks)
    }

    pub(super) fn forward_keys(
        &mut self,
        input: &AgentInput,
        mut keys: &[u8],
        copy_key: &mut Option<CopyKey>,
    ) -> std::io::Result<()> {
        while !keys.is_empty() && (copy_key.is_some() || self.completed_selection().is_some()) {
            let (consumed, remaining) = if let Some((key, remaining)) = win32_key_prefix(keys) {
                (self.consume_win32_copy(&key, copy_key)?, remaining)
            } else if let Some((key, remaining)) = kitty_c_key_prefix(keys) {
                (self.consume_kitty_copy(key, copy_key)?, remaining)
            } else if let Some(remaining) = keys.strip_prefix(b"\x03")
                && self.copy_selection()?
            {
                (true, remaining)
            } else {
                // Ordinary input ends the selection. An owned release can still follow it.
                let end = keys[1..]
                    .iter()
                    .position(|&byte| byte == 0x1b)
                    .map_or(keys.len(), |at| at + 1);
                (false, &keys[end..])
            };
            if !consumed {
                self.forward_ordinary_keys(input, &keys[..keys.len() - remaining.len()])?;
            }
            keys = remaining;
        }
        self.forward_ordinary_keys(input, keys)
    }

    fn forward_ordinary_keys(&mut self, input: &AgentInput, keys: &[u8]) -> std::io::Result<()> {
        if self.held.is_some() && has_typing(&without_reports(keys)) {
            self.draw(None)?;
        }
        input.push_keys(keys);
        Ok(())
    }

    fn consume_win32_copy(
        &self,
        key: &Win32Key<'_>,
        copy_key: &mut Option<CopyKey>,
    ) -> std::io::Result<bool> {
        let Some(code) = key.code().map(CopyKey::Win32) else {
            return Ok(false);
        };
        if *copy_key == Some(code) {
            if key.is_release() {
                *copy_key = None;
            } else if key.key_down != b"1" {
                return Ok(false);
            } else if key.is_copy_press() {
                self.copy_selection()?;
            }
            return Ok(true);
        }
        if key.is_copy_press() && self.copy_selection()? {
            *copy_key = Some(code);
            return Ok(true);
        }
        Ok(false)
    }

    fn consume_kitty_copy(
        &self,
        event: KittyCEvent,
        copy_key: &mut Option<CopyKey>,
    ) -> std::io::Result<bool> {
        let owned = *copy_key == Some(CopyKey::KittyC);
        Ok(match event {
            KittyCEvent::Press { control_only } => {
                if owned {
                    *copy_key = None;
                }
                if control_only && self.copy_selection()? {
                    *copy_key = Some(CopyKey::KittyC);
                    return Ok(true);
                }
                false
            }
            KittyCEvent::Repeat { control_only } if owned => {
                if control_only {
                    self.copy_selection()?;
                }
                true
            }
            KittyCEvent::Release if owned => {
                *copy_key = None;
                true
            }
            _ => false,
        })
    }

    fn completed_selection(&self) -> Option<(&SelectionView, [(u16, u16); 2])> {
        let held = self.held.as_ref()?;
        let selection = held.selection.as_ref()?;
        selection.complete.then_some((&held.view, selection.points))
    }

    /// Copies a completed selection: through the computer's clipboard where the person sits at it,
    /// and through the terminal with OSC 52, which some terminals ignore.
    fn copy_selection(&self) -> std::io::Result<bool> {
        let Some((view, [anchor, end])) = self.completed_selection() else {
            return Ok(false);
        };
        let text = view.text(anchor, end);
        // Blank cells hold nothing to copy, and leave the clipboard as it is.
        if !text.is_empty() {
            let payload = base64::encode(text.as_bytes());
            write_terminal(format!("\x1b]52;c;{payload}\x1b\\").as_bytes())?;
            clipboard::copy(text);
        }
        Ok(true)
    }

    pub(super) fn pointer(
        &mut self,
        col: u16,
        row: u16,
        action: PointerAction,
    ) -> std::io::Result<()> {
        let Some(shared) = &self.shared else {
            return Ok(());
        };
        let grid = shared.grid();
        if self.mouse != MouseOwner::Local || !fits(grid, shared.capacity) || col == 0 || row == 0 {
            return Ok(());
        }
        match action {
            PointerAction::RightDown => {
                self.copy_selection()?;
            }
            PointerAction::LeftDown => {
                if col > grid.0 || row > grid.1 {
                    return self.clear_selection();
                }
                let held = self
                    .held
                    .get_or_insert_with(|| HeldView::new(shared.screen.selection_view(0), None));
                let point = (col, row);
                let previous = held.selection.replace(DragSelection {
                    points: [point; 2],
                    complete: false,
                });
                if previous.is_some() {
                    held.paint()?;
                }
            }
            PointerAction::LeftDrag | PointerAction::LeftUp => {
                let Some(held) = &mut self.held else {
                    return Ok(());
                };
                let Some(selection) = &mut held.selection else {
                    return Ok(());
                };
                if selection.complete {
                    return Ok(());
                }
                let end = (col.min(grid.0), row.min(grid.1));
                let released = matches!(action, PointerAction::LeftUp);
                if released && end == selection.points[0] {
                    return self.clear_selection();
                }
                let moved = end != selection.points[1];
                selection.points[1] = end;
                selection.complete = released;
                if moved {
                    held.paint()?;
                }
                // Releasing the button copies, as the CLIs that take the mouse themselves do.
                if released {
                    self.copy_selection()?;
                }
            }
        }
        Ok(())
    }

    fn clear_selection(&mut self) -> std::io::Result<()> {
        if let Some(held) = &mut self.held
            && held.selection.take().is_some()
        {
            if held.history_top.is_some() {
                held.paint()?;
            } else {
                self.draw(None)?;
            }
        }
        Ok(())
    }

    pub(super) fn native_wheel(
        &mut self,
        input: &AgentInput,
        col: u16,
        row: u16,
        delta: i16,
        modifiers: u8,
    ) -> std::io::Result<()> {
        match self.mouse {
            MouseOwner::Local => self.scroll(input, delta / 120),
            MouseOwner::Cli => {
                if let Some(shared) = &self.shared
                    && let Some(keys) = shared.screen.encode_wheel(col, row, delta, modifiers)
                {
                    input.push_keys(&keys);
                }
                Ok(())
            }
            MouseOwner::Host => Ok(()),
        }
    }

    /// Scrolls the CLI's own output. The wheel never leaves the agent's screen.
    fn scroll(&mut self, input: &AgentInput, ticks: i16) -> std::io::Result<()> {
        let Some(shared) = &self.shared else {
            return Ok(());
        };
        if self.mouse == MouseOwner::Cli || !fits(shared.grid(), shared.capacity) || ticks == 0 {
            return Ok(());
        }
        if shared.screen.on_alternate_screen() {
            // A full-screen program without mouse reports has no scrollback here. As in the terminal
            // app, the wheel presses its cursor keys: in macOS Terminal once it has asked for
            // application cursor keys, in others always.
            let application = shared.screen.application_cursor_keys();
            if application || !program_is(MACOS_TERMINAL) {
                let introducer = if application { 'O' } else { '[' };
                let key = if ticks > 0 { 'A' } else { 'B' };
                let presses = match self.mouse {
                    MouseOwner::Local => rows_per_tick(),
                    MouseOwner::Host | MouseOwner::Cli => 1,
                };
                let keys = format!("\x1b{introducer}{key}");
                let count = usize::from(ticks.unsigned_abs()) * presses;
                input.push_keys(keys.repeat(count).as_bytes());
            }
            return Ok(());
        }
        let history = shared.screen.scrollback_range();
        let history_top = self.held.as_ref().and_then(|held| held.history_top);
        let rows = -isize::from(ticks) * rows_per_tick() as isize;
        let top = history_top
            .unwrap_or(history.end)
            .clamp(history.start, history.end)
            .saturating_add_signed(rows)
            .clamp(history.start, history.end);
        if top < history.end {
            if history_top != Some(top) {
                let held =
                    HeldView::new(shared.screen.selection_view(history.end - top), Some(top));
                held.paint()?;
                self.held = Some(held);
                Ok(())
            } else {
                self.clear_selection()
            }
        } else if self.held.is_some() {
            self.draw(None)
        } else {
            Ok(())
        }
    }

    /// Draws the agent's selected screen in the host's alternate screen.
    pub(super) fn draw(&mut self, output: Option<&ParsedOutput>) -> std::io::Result<()> {
        self.held = None;
        let Some(shared) = &mut self.shared else {
            return Ok(());
        };
        // The part of a frame that an open synchronized update holds back is drawn now: the host
        // then gets only the rest of that frame.
        let held_back = shared.screen.end_synchronized_update();
        let title_changed = held_back.title_change.is_some()
            || output.is_some_and(|output| output.title_change.is_some());
        self.cli_title_shown |= title_changed;
        let waiting_for_view = !self.host_alternate
            && !shared.screen.on_alternate_screen()
            && shared
                .screen
                .view()
                .rows
                .iter()
                .flatten()
                .all(|cell| cell.text().trim().is_empty() && !cell.inverse);
        let grid = shared.grid();
        let grid_fits = fits(grid, shared.capacity);
        if title_changed && (waiting_for_view || !grid_fits) {
            write_terminal(&shared.screen.title_output())?;
        }
        if let Some(output) = output {
            write_activity(output)?;
        }
        if waiting_for_view {
            return Ok(());
        }
        if !self.host_alternate {
            // Handback must leave the alternate buffer even if the enter write is partial.
            self.host_alternate = true;
            write_terminal(ENTER_ALTERNATE)?;
            if program_is(VS_CODE) {
                // Its first alternate buffer keeps the size from before the terminal was resized, and
                // the rows beyond the screen as scrollback. A new one has the terminal's size.
                write_terminal(LEAVE_ALTERNATE)?;
                write_terminal(ENTER_ALTERNATE)?;
            }
        }
        if grid_fits {
            write_frame(&shared.screen.redraw_for_attach(shared.uses_viewport()))?;
        } else {
            show_too_small(grid)?;
        }
        let mouse = MouseOwner::for_screen(grid_fits, &shared.screen);
        self.set_mouse(mouse)
    }

    /// Whether the host sends the wheel as cursor keys now.
    fn wheel_is_cursor_keys(&self) -> bool {
        self.host_alternate && self.mouse == MouseOwner::Host && host_tells_the_wheel()
    }

    fn cli_asks_for_application_cursor_keys(&self) -> bool {
        let shared = self.shared.as_ref();
        shared.is_some_and(|shared| shared.screen.application_cursor_keys())
    }

    /// Gives the mouse to its owner. Only this writes the host's mouse and cursor key modes, and only
    /// when they change: a terminal can drop the drag in progress when its modes are set again.
    pub(super) fn set_mouse(&mut self, owner: MouseOwner) -> std::io::Result<()> {
        self.mouse = owner;
        if !self.host_alternate {
            return Ok(());
        }
        // Native capture serves both local browsing and CLI mouse reporting.
        let capture = owner != MouseOwner::Host;
        if self.captured != Some(capture)
            && let Some(console) = &self.console
        {
            let _ = console.vt.set_mouse_capture(capture);
            self.captured = Some(capture);
        }
        let mut modes = match (owner, &self.shared) {
            (MouseOwner::Local, _) => LOCAL_MOUSE.to_vec(),
            (MouseOwner::Cli, Some(shared)) => shared.screen.mouse_modes(),
            (MouseOwner::Cli, None) | (MouseOwner::Host, _) => RESET_MOUSE_REPORTING.to_vec(),
        };
        // macOS Terminal sends the wheel as application cursor keys alone.
        let wheel = self.wheel_is_cursor_keys();
        if wheel && system::SYSTEM == system::System::Windows {
            modes.extend(ALTERNATE_SCROLL);
        }
        modes.extend(if wheel || self.cli_asks_for_application_cursor_keys() {
            APPLICATION_CURSOR_KEYS
        } else {
            ORDINARY_CURSOR_KEYS
        });
        if modes != self.input_modes {
            write_terminal(&modes)?;
            self.input_modes = modes;
        }
        Ok(())
    }
}

/// The rows one wheel report scrolls, or one arrow key sent for the wheel. macOS Terminal sends one
/// for each row, other terminals one for each step of the wheel.
fn rows_per_tick() -> usize {
    if program_is(MACOS_TERMINAL) { 1 } else { 3 }
}

/// Forwards the CLI's own window activity when rendering replaces the original bytes.
fn write_activity(output: &ParsedOutput) -> std::io::Result<()> {
    if !output.native_activity.is_empty() {
        write_terminal(&output.native_activity)?;
    }
    Ok(())
}

/// Writes the CLI's output or a drawing of its screen, leaving out what Attach decides itself: the
/// host's mouse and cursor key modes and its saved lines.
pub(super) fn write_frame(bytes: &[u8]) -> std::io::Result<()> {
    write_terminal(&filter_host_output(bytes))
}

/// The daemon's grid, replayed at the confirmed size even when it cannot currently be drawn.
pub(super) struct SharedScreen {
    screen: Screen,
    pub(super) capacity: Option<(u16, u16)>,
}

impl SharedScreen {
    fn grid(&self) -> (u16, u16) {
        (self.screen.cols(), self.screen.rows())
    }

    fn uses_viewport(&self) -> bool {
        self.capacity.is_some_and(|size| size != self.grid())
    }

    /// Forwards a title change while the agent's screen is hidden.
    fn write_title_change(&self, output: &ParsedOutput) -> std::io::Result<()> {
        if output.title_change.is_some() {
            write_terminal(&self.screen.title_output())?;
        }
        Ok(())
    }
}

fn fits((cols, rows): (u16, u16), capacity: Option<(u16, u16)>) -> bool {
    capacity.is_none_or(|(width, height)| width >= cols && height >= rows)
}

fn show_too_small((cols, rows): (u16, u16)) -> std::io::Result<()> {
    show_status(
        &format!(
            "The shared terminal size is {cols}×{rows}. Enlarge this terminal to see the current screen."
        ),
        true,
    )
}

/// Detects output that could switch or reset the host's screen during native passthrough.
/// The daemon forwards whole sequences.
fn switches_screen_or_resets(bytes: &[u8]) -> bool {
    escapes(bytes).any(|sequence| sequence.starts_with(b"c"))
        || changes_private_modes(bytes, |mode| matches!(mode, b"1049" | b"1047" | b"47"))
}

/// The modes that decide what the host does with the mouse and sends for cursor keys.
fn is_attach_mode(mode: &[u8]) -> bool {
    matches!(
        mode,
        b"1" | b"9"
            | b"1000"
            | b"1001"
            | b"1002"
            | b"1003"
            | b"1005"
            | b"1006"
            | b"1007"
            | b"1015"
            | b"1016"
    )
}

fn erases_saved_lines(params: &[u8], end: u8) -> bool {
    end == b'J'
        && params
            .iter()
            .all(|byte| byte.is_ascii_digit() || *byte == b';')
        && params
            .split(|&byte| byte == b';')
            .next()
            .and_then(|field| std::str::from_utf8(field).ok()?.parse().ok())
            == Some(3_u16)
}

/// Keeps the host's saved lines, mouse modes and cursor key mode, and preserves unrelated parameters
/// in combined mode changes.
fn filter_host_output(bytes: &[u8]) -> Cow<'_, [u8]> {
    let needs_filter = |params: &[u8], end| {
        erases_saved_lines(params, end)
            || private_modes(params, end).is_some_and(|mut modes| modes.any(is_attach_mode))
    };
    if !escapes(bytes)
        .filter_map(csi)
        .any(|(params, end)| needs_filter(params, end))
    {
        return Cow::Borrowed(bytes);
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut parts = bytes.split(|&byte| byte == 0x1b);
    out.extend_from_slice(parts.next().unwrap_or_default());
    for part in parts {
        if let Some((params, end)) = csi(part)
            && needs_filter(params, end)
        {
            append_private_modes(&mut out, params, end, |mode| !is_attach_mode(mode));
            out.extend_from_slice(&part[params.len() + 2..]);
        } else {
            out.push(0x1b);
            out.extend_from_slice(part);
        }
    }
    Cow::Owned(out)
}

pub(super) fn escapes(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|&byte| byte == 0x1b).skip(1)
}

pub(super) fn csi(sequence: &[u8]) -> Option<(&[u8], u8)> {
    let body = sequence.strip_prefix(b"[")?;
    let end = body.iter().position(|byte| (0x40..=0x7e).contains(byte))?;
    Some((&body[..end], body[end]))
}

pub(super) fn private_modes(params: &[u8], final_byte: u8) -> Option<impl Iterator<Item = &[u8]>> {
    let numbers = params.strip_prefix(b"?")?;
    (matches!(final_byte, b'h' | b'l')
        && numbers
            .iter()
            .all(|&byte| byte.is_ascii_digit() || byte == b';'))
    .then(|| numbers.split(|&byte| byte == b';'))
}

fn changes_private_modes(bytes: &[u8], is_selected: impl Fn(&[u8]) -> bool) -> bool {
    escapes(bytes).filter_map(csi).any(|(params, end)| {
        private_modes(params, end).is_some_and(|mut modes| modes.any(&is_selected))
    })
}

fn append_private_modes(
    out: &mut Vec<u8>,
    params: &[u8],
    end: u8,
    is_selected: impl Fn(&[u8]) -> bool,
) {
    if let Some(modes) = private_modes(params, end) {
        for mode in modes.filter(|mode| is_selected(mode)) {
            out.extend_from_slice(b"\x1b[?");
            out.extend_from_slice(mode);
            out.push(end);
        }
    }
}

/// Pass input encoding changes through without painting live output over the history view.
fn input_mode_changes(bytes: &[u8]) -> Vec<u8> {
    let mut modes = Vec::new();
    for sequence in escapes(bytes) {
        if let Some(&keypad @ (b'=' | b'>')) = sequence.first() {
            modes.extend([0x1b, keypad]);
        } else if let Some((params, end)) = csi(sequence) {
            append_private_modes(&mut modes, params, end, |mode| {
                matches!(mode, b"1004" | b"2004" | b"9001")
            });
            // Kitty keyboard flags can push and pop, so forward each change in order.
            if (end == b'u' && matches!(params.first(), Some(b'>' | b'<' | b'=')))
                || ((end == b'm' && (params == b">4" || params.starts_with(b">4;")))
                    || (end == b'n' && params == b">4"))
            {
                modes.extend_from_slice(b"\x1b[");
                modes.extend_from_slice(params);
                modes.push(end);
            }
        }
    }
    modes
}

/// Writes the notice to stderr. A console overlay needs a page available for Attach to paint.
/// The caller holds [`TERMINAL`].
pub(super) fn show_status(note: &str, overlay: bool) -> std::io::Result<()> {
    let mut stderr = std::io::stderr().lock();
    if !stderr.is_terminal() {
        let _ = writeln!(stderr, "{note}");
        return Ok(());
    }
    if !overlay {
        return Ok(());
    }
    let (cols, rows) = console_size().unwrap_or((80, 24));
    let width = usize::from(cols).saturating_sub(1);
    let lines: Vec<_> = note
        .lines()
        .flat_map(|line| wrap_status(line, width))
        .collect();
    let lines = &lines[lines.len().saturating_sub(usize::from(rows))..];
    let mut output = String::from("\x1b7\x1b[999;1H\x1b[0m");
    if lines.len() > 1 {
        use std::fmt::Write as _;
        let _ = write!(output, "\x1b[{}A", lines.len() - 1);
    }
    output.push_str("\x1b[2K");
    output.push_str(&lines.join("\x1b[1B\r\x1b[2K"));
    output.push_str("\x1b8");
    stderr.write_all(output.as_bytes())?;
    stderr.flush()
}

/// Breaks a console notice at spaces where possible while keeping every word.
fn wrap_status(mut note: &str, width: usize) -> Vec<&str> {
    let mut lines = Vec::new();
    while let Some(first) = note.chars().next() {
        let mut used = 0;
        let end = note
            .char_indices()
            .find_map(|(at, ch)| {
                used += ch.width().unwrap_or(0);
                (used > width).then_some(at)
            })
            .unwrap_or(note.len())
            .max(first.len_utf8());
        let end = if end < note.len() && !note[end..].starts_with(' ') {
            note[..end].rfind(' ').filter(|&at| at > 0).unwrap_or(end)
        } else {
            end
        };
        lines.push(&note[..end]);
        note = note[end..].trim_start_matches(' ');
    }
    lines
}

/// Restores the person's terminal and writes the result and any unsent warning to stderr.
/// Only the first call does anything, so a signal cannot restore a half-restored terminal again.
/// The display sequences go out before the mode lease is released under [`TERMINAL`].
pub(super) fn finish_attachment(terminal: &mut Display, end: anyhow::Result<AttachEnd>) -> i32 {
    let end = terminal.write_error.take().map_or(end, |error| {
        Err(anyhow::Error::new(error).context("Could not write to the host terminal"))
    });
    let code = end.as_ref().map_or(1, AttachEnd::code);
    let Some(console) = terminal.console.as_mut() else {
        return code;
    };
    let Some(input) = console.input.take() else {
        return code;
    };
    let alternate = std::mem::take(&mut terminal.host_alternate);
    let cli_title_shown = std::mem::take(&mut terminal.cli_title_shown);
    let mut restoration = restoration(alternate, cli_title_shown);
    if console.color_scheme_reporting {
        restoration.extend_from_slice(b"\x1b[?2031l");
    }
    if let Some(initial) = console
        .original_grapheme_mode
        .filter(|_| console.grapheme_mode_changed)
    {
        restoration.extend_from_slice(if initial {
            b"\x1b[?2027h"
        } else {
            b"\x1b[?2027l"
        });
    }
    console.colors.restore(&mut restoration);
    let _ = write_terminal(&restoration);
    terminal.shared = None;
    terminal.held = None;
    terminal.mouse = MouseOwner::Host;
    terminal.input_modes.clear();
    drop(terminal.console.take());

    let line = match end {
        Ok(end) => {
            let queue = input.lock();
            let shown = agent_label(queue.agent_name.as_deref(), &queue.address);
            result_line(&end, &shown, &queue.address)
        }
        Err(error) => format!("Error: Could not attach to the terminal: {error:#}"),
    };
    let mut stderr = std::io::stderr().lock();
    let _ = writeln!(stderr, "{line}");
    if let Some(warning) = unsent_line(input.unsent_bytes()) {
        let _ = writeln!(stderr, "{warning}");
    }
    code
}

/// Restores the terminal's display modes and title and returns from the alternate screen when active.
/// The host keeps its alternate scroll setting (1007).
fn restoration(alternate: bool, cli_title_shown: bool) -> Vec<u8> {
    // CAN ends any escape sequence the agent's output left open.
    let mut restoration = b"\x18".to_vec();
    if alternate {
        restoration.extend_from_slice(LEAVE_ALTERNATE);
    }
    // Restore plain text, a visible cursor and normal keyboard and keypad modes.
    // Disable bracketed paste and mouse reporting.
    restoration.extend_from_slice(b"\x1b[0m\x1b[?25h\x1b[?2004l\x1b[?1l\x1b>");
    restoration.extend_from_slice(RESET_MOUSE_REPORTING);
    // Disable the remaining mouse mode, focus reports, win32-input-mode and synchronized
    // updates. Pop Kitty keyboard flags and reset modifyOtherKeys. Restore wrapping, the ASCII
    // character set and full-screen scrolling, preserving the cursor position.
    restoration.extend_from_slice(
        b"\x1b[?1015l\x1b[?1004l\x1b[?9001l\x1b[<u\x1b[>4m\x1b[?2026l\x1b[?7h\x1b(B\x0f\x1b7\x1b[r\x1b8",
    );
    if cli_title_shown {
        // Terminals without a title stack can fall back to the host's default label.
        restoration.extend_from_slice(CLEAR_TITLE);
    }
    restoration.extend_from_slice(RESTORE_HOST_TITLE);
    restoration
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn term_45_attach_counts_columns_as_the_daemon_s_screen_does() {
        for (narrow, after) in [(true, 1), (false, 2)] {
            let mut display = Display::new();
            let shared = display.watch_screen((20, 3), None, narrow);
            shared.screen.feed("\u{2708}\u{fe0f}".as_bytes());
            assert_eq!(shared.screen.cursor().0, after, "{narrow}");
        }
    }

    #[test]
    fn the_host_keeps_its_saved_lines_and_mouse_modes() {
        let output =
            b"a\x1b[?9;1000;1002;2004hbc\x1b[?1003;1005;1006;1007;1016lx\x1b[03J\x1b[2J\x1b[?1004h\x1b[31mz";
        assert_eq!(
            filter_host_output(output).as_ref(),
            b"a\x1b[?2004hbcx\x1b[2J\x1b[?1004h\x1b[31mz"
        );
    }

    #[test]
    fn restores_the_host_title_with_or_without_an_alternate_screen() {
        for alternate in [false, true] {
            for cli_title_shown in [false, true] {
                let mut host = Screen::new(80, 24, 0);
                host.feed(b"\x1b]2;host\x1b\\");
                host.feed(SAVE_HOST_TITLE);
                if alternate {
                    host.feed(b"\x1b[?1049h");
                }
                if cli_title_shown {
                    host.feed(b"\x1b]2;agent\x1b\\");
                }

                let bytes = restoration(alternate, cli_title_shown);
                let before_pop = bytes.strip_suffix(RESTORE_HOST_TITLE).unwrap();
                assert_eq!(before_pop.ends_with(CLEAR_TITLE), cli_title_shown);
                let output = host.feed(&bytes);
                assert_eq!(output.title_change.as_deref(), Some("host"));
                assert!(!host.on_alternate_screen());
            }
        }
    }

    #[test]
    fn detects_screen_switches_and_reset() {
        let cases: [(&[u8], bool); 9] = [
            (b"\x1b[?1049h", true),
            (b"\x1b[?1049l", true),
            (b"text\x1b[?25;1049h more", true),
            (b"\x1b[?1049;25l", true),
            (b"\x1b[?47hx\x1b[?47l", true),
            (b"\x1b[?1047l", true),
            (b"\x1b[?25h\x1bc", true),
            (b"\x1b[?10490h", false),
            (b"text\x1b[?25h", false),
        ];
        for (bytes, expected) in cases {
            assert_eq!(
                switches_screen_or_resets(bytes),
                expected,
                "{}",
                String::from_utf8_lossy(bytes)
            );
        }
    }
}
