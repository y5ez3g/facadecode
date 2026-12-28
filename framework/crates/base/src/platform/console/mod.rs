//! Handles console input and settings that raw mode in `crossterm` does not cover. Attach calls
//! these functions from its own threads. This module starts no threads. Commands that only print
//! output also use [`default_broken_pipe`].

mod arrows;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

use std::io;
use std::time::Instant;

#[cfg(unix)]
use unix as imp;
#[cfg(windows)]
use windows as imp;

pub use arrows::{Arrows, arrows, sees_keys};

/// The console modes that make keys travel as bytes. Enter before crossterm's optional raw mode
/// so Windows saves the original console modes. Windows enables virtual terminal input and output
/// processing and disables line, echo and processed input. Unix changes nothing. Dropping it
/// restores the original modes.
pub struct VtModes(imp::VtModes);

impl VtModes {
    /// Enables virtual terminal input and output on Windows and leaves Unix terminals unchanged. On
    /// Windows, returns an error if either standard input or standard output is not a console.
    pub fn enter() -> io::Result<VtModes> {
        imp::VtModes::enter().map(VtModes)
    }

    /// Toggles native mouse capture on Windows, giving scrolling back to the host when disabled.
    /// Call while the modes are active, serialized with other mode changes and restoration.
    /// Unix terminals report mouse input as bytes.
    pub fn set_mouse_capture(&self, enabled: bool) -> io::Result<()> {
        self.0.set_mouse_capture(enabled)
    }
}

impl Drop for VtModes {
    fn drop(&mut self) {
        self.0.restore();
    }
}

/// A native mouse button action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerAction {
    /// The left button was pressed.
    LeftDown,
    /// The pointer moved while the left button was held down.
    LeftDrag,
    /// The left button was released.
    LeftUp,
    /// The right button was pressed.
    RightDown,
}

/// What one read of the console brought.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsoleRead {
    /// This many bytes of keys, at the start of the buffer; 0 at the end of the input.
    Keys(usize),
    /// The console changed size.
    Resized,
    /// A native vertical wheel event.
    Wheel {
        /// The column in the visible viewport, starting at 1.
        col: u16,
        /// The row in the visible viewport, starting at 1.
        row: u16,
        /// The distance scrolled, with 120 units per wheel notch. Positive values indicate upward
        /// scrolling.
        delta: i16,
        /// A bit mask of the modifier keys held down. Shift is 4, Alt is 8 and Control is 16.
        modifiers: u8,
    },
    /// A native pointer action.
    Pointer {
        /// The column in the visible viewport, starting at 1.
        col: u16,
        /// The row in the visible viewport, starting at 1.
        row: u16,
        /// The pointer action at this position.
        action: PointerAction,
    },
}

/// Reads standard input bytes on Unix. On Windows, reads console input records, yielding
/// key-down characters (including host VT sequences) as bytes, size changes, and native wheel
/// and pointer events.
pub struct ConsoleReader(imp::ConsoleReader);

impl ConsoleReader {
    /// Creates a reader for standard input.
    pub fn new() -> io::Result<ConsoleReader> {
        imp::ConsoleReader::new().map(ConsoleReader)
    }

    /// Waits for keys, a size change or a native mouse event.
    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<ConsoleRead> {
        self.0.read(buf)
    }

    /// Reads one event by the deadline, or returns None if no event is available in time.
    /// The caller must own console input.
    pub fn read_until(
        &mut self,
        buf: &mut [u8],
        deadline: Instant,
    ) -> io::Result<Option<ConsoleRead>> {
        self.0.read_until(buf, deadline)
    }

    /// Discards an exact ASCII key-down prefix of the native input queue without waiting for input.
    /// Returns `false` if the prefix is absent or on Unix. The reader must own console input.
    pub fn discard_key_prefix(&mut self, keys: &[u8]) -> io::Result<bool> {
        self.0.discard_key_prefix(keys)
    }
}

/// Whether this program may read the console now: a Unix shell's background job may not.
pub fn owns_input() -> bool {
    imp::owns_input()
}

/// Gives input a program took from the console back to the next reader. Does nothing on Windows and
/// on a Unix system that forbids it.
pub fn return_input(bytes: &[u8]) {
    imp::return_input(bytes);
}

/// What the system told the console's program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsoleSignal {
    /// The console changed size.
    Resized,
    /// A signal requesting that the program exit. Attach exits with a status of 128 plus the signal
    /// number.
    Ended {
        /// The signal's name, such as `SIGTERM`.
        name: &'static str,
        /// The signal number on this system.
        number: i32,
    },
}

/// On Unix, SIGWINCH reports a resize, and SIGTERM, SIGHUP, SIGINT, SIGQUIT and SIGPIPE report
/// that the program should end. On Windows, [`ConsoleSignals::next`] returns `None` immediately.
pub struct ConsoleSignals(imp::ConsoleSignals);

impl ConsoleSignals {
    /// Starts listening for console signals on Unix. On Windows, returns an empty iterator.
    pub fn new() -> io::Result<ConsoleSignals> {
        imp::ConsoleSignals::new().map(ConsoleSignals)
    }
}

impl Iterator for ConsoleSignals {
    type Item = ConsoleSignal;

    /// Waits for the next signal; None once none can come.
    fn next(&mut self) -> Option<ConsoleSignal> {
        self.0.next()
    }
}

/// Lets a write to output that closed early end this command, as a Unix command's does: Unix puts
/// SIGPIPE's action back to its default; Windows does nothing. Call it before any thread starts.
pub fn default_broken_pipe() {
    #[cfg(unix)]
    // SAFETY: called before any thread starts; it only puts SIGPIPE's default action back.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
}
