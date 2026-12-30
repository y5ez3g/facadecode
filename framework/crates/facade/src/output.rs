//! Prints command results and formats tables, agent addresses and exit information.

use std::borrow::Cow;
use std::fmt::{self, Write as _};
use std::io::{IsTerminal, Write};

use facade_base::address::{format_agent_address, full_machine_id};
use facade_base::api_v1::daemon::AgentRef;
use facade_base::process::{EndReason, ProcessExit};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Prints to standard output as `print!` does; a reader that went away ends the command quietly.
macro_rules! print_or_end {
    ($($arg:tt)*) => {
        $crate::output::write_or_end(format_args!($($arg)*))
    };
}

/// Prints a line to standard output as `println!` does; a reader that went away ends the command
/// quietly.
macro_rules! println_or_end {
    ($($arg:tt)*) => {
        $crate::output::write_or_end(format_args!("{}\n", format_args!($($arg)*)))
    };
}

pub(crate) use {print_or_end, println_or_end};

/// Writes `text` to standard output, for [`print_or_end`] and [`println_or_end`]. Where the reader
/// went away, the command ends quietly with code 0: it did what it was asked, and nobody reads more.
/// Any other failure panics, as `print!` does.
pub(crate) fn write_or_end(text: fmt::Arguments<'_>) {
    let mut stdout = std::io::stdout().lock();
    match stdout.write_fmt(text).and_then(|()| stdout.flush()) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => std::process::exit(0),
        Err(error) => panic!("failed printing to stdout: {error}"),
    }
}

/// An agent's exit as a person reads it: `code 3`, the signal's name, or what is known of an exit
/// with neither. A code outside 0–255, such as a Windows status, shows its 32 bits in hex:
/// `code 0xC000013A`.
pub(crate) struct ExitText<'a>(pub(crate) &'a ProcessExit);

impl fmt::Display for ExitText<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.0.code, &self.0.signal, self.0.reason) {
            (Some(code @ 0..=255), _, _) => write!(f, "code {code}"),
            (Some(code), _, _) => write!(f, "code {:#X}", code as u32),
            (None, Some(signal), _) => f.write_str(signal),
            (None, None, Some(EndReason::TerminalClosed)) => {
                f.write_str("the terminal closed; the CLI may still be running")
            }
            (None, None, _) => f.write_str("exit status is unavailable"),
        }
    }
}

pub(crate) fn agent_address(reference: &AgentRef, machine: Option<&str>) -> String {
    let selector = machine.map_or_else(
        || Cow::Owned(full_machine_id(&reference.machine_id)),
        Cow::Borrowed,
    );
    format_agent_address(&reference.agent_id, &selector)
}

pub(crate) fn single_line(text: &str) -> String {
    text.replace(
        |ch: char| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'),
        " ",
    )
}

/// The person's terminal size, when both dimensions are nonzero.
pub(crate) fn console_size() -> Option<(u16, u16)> {
    let (cols, rows) = crossterm::terminal::size().ok()?;
    (cols > 0 && rows > 0).then_some((cols, rows))
}

enum TableLayout {
    Full,
    Roster(Option<usize>),
}

/// Align columns by the width of their headers and cells.
pub(crate) fn table(headers: &[&str], rows: &[Vec<String>]) -> String {
    render_table(headers, rows, TableLayout::Full)
}

/// Fit roster titles and working directories to the viewer, keeping agent and session refs whole.
pub(crate) fn roster_table(headers: &[&str; 8], rows: &[Vec<String>]) -> String {
    let columns = if std::io::stdout().is_terminal() {
        // Leave the rightmost cell free so writing the newline cannot wrap first.
        console_size().map(|(cols, _)| usize::from(cols) - 1)
    } else {
        None
    };
    render_table(headers, rows, TableLayout::Roster(columns))
}

const COLUMN_GAP: &str = "   ";

fn render_table(headers: &[&str], rows: &[Vec<String>], layout: TableLayout) -> String {
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| row.iter().map(|cell| single_line(cell)).collect())
        .collect();
    let mut widths: Vec<usize> = headers.iter().map(|header| header.width()).collect();
    for row in &rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.width());
        }
    }
    if let TableLayout::Roster(columns) = layout {
        const DIRECTORY: usize = 5;
        const TITLE: usize = 7;
        widths[TITLE] = widths[TITLE].min(40);
        if let Some(columns) = columns {
            let width = widths.iter().sum::<usize>() + COLUMN_GAP.len() * (headers.len() - 1);
            let mut excess = width.saturating_sub(columns);
            for column in [DIRECTORY, TITLE] {
                let spare = widths[column] - headers[column].width();
                let shorten = spare.min(excess);
                widths[column] -= shorten;
                excess -= shorten;
            }
        }
    }
    let mut lines = Vec::with_capacity(rows.len() + 1);
    lines.push(table_row(headers.iter().copied(), &widths));
    for row in &rows {
        lines.push(table_row(row.iter().map(String::as_str), &widths));
    }
    lines.join("\n")
}

fn table_row<'a>(cells: impl Iterator<Item = &'a str>, widths: &[usize]) -> String {
    let mut line = String::new();
    for (column, (cell, width)) in cells.zip(widths).enumerate() {
        if column > 0 {
            line.push_str(COLUMN_GAP);
        }
        let cell = clip_cells(cell, *width);
        line.push_str(&cell);
        if column + 1 < widths.len() {
            let _ = write!(line, "{:pad$}", "", pad = width - cell.width());
        }
    }
    line.truncate(line.trim_end_matches(' ').len());
    line
}

/// Fits a label within `width` display columns, keeping each grapheme whole.
fn clip_cells(cell: &str, width: usize) -> Cow<'_, str> {
    if cell.width() <= width {
        return Cow::Borrowed(cell);
    }
    let mut taken = 0;
    for (index, grapheme) in cell.grapheme_indices(true) {
        taken += grapheme.width();
        if taken >= width {
            return Cow::Owned(format!("{}…", &cell[..index]));
        }
    }
    Cow::Borrowed(cell)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::trimmed;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn a_table_pads_each_column_to_its_widest_cell_and_keeps_each_row_on_one_line() {
        let rows = vec![
            vec!["a3".to_string(), "Pixel".to_string(), "working".to_string()],
            vec![
                "a10".to_string(),
                "名前".to_string(),
                "waiting for you: question".to_string(),
            ],
            vec![
                "a4".to_string(),
                "two\nlines".to_string(),
                "idle\u{1b}".to_string(),
            ],
        ];
        assert_eq!(
            trimmed(&table(&["ID", "NAME", "STATE"], &rows)),
            "ID    NAME        STATE\n\
         a3    Pixel       working\n\
         a10   名前        waiting for you: question\n\
         a4    two lines   idle"
        );
    }

    #[test]
    fn a_narrow_resume_table_fits_wide_session_names_and_keeps_the_full_session_ref() {
        let headers = [
            "Name",
            "Reference",
            "State",
            "CLI",
            "Type",
            "Working directory",
            "Updated",
            "Session",
        ];
        let reference = "01234567-1234-4000-8000-000000000001";
        let folder = "/work/a/deep/working/directory/for/the/saved/session";
        let session_name = "会话🚀".repeat(15);
        let row = [
            "-",
            reference,
            "Saved",
            "claude",
            "Session",
            folder,
            "16d ago",
            &session_name,
        ];
        let rows = [row.map(str::to_owned).to_vec()];
        let terminal = render_table(&headers, &rows, TableLayout::Roster(Some(119)));
        assert!(terminal.lines().all(|row| row.width() <= 119), "{terminal}");
        assert!(
            terminal.contains(reference) && terminal.ends_with('…'),
            "{terminal}"
        );
        let pipe = render_table(&headers, &rows, TableLayout::Roster(None));
        assert!(pipe.contains(reference) && pipe.contains(folder), "{pipe}");
        let session_name = pipe.rsplit("   ").next().unwrap();
        assert!(
            session_name.ends_with('…') && session_name.width() <= 40,
            "{session_name}"
        );
    }
}
