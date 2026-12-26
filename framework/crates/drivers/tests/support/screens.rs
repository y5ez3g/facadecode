//! What the tests in the CLIs' folders ask of their screens, recorded or made.

use facade_base::model::agent::WaitKind;
use facade_kernel::catalog::Cli;
use facade_kernel::reading::{Frame, control_row, read_wait};
use facade_screen::Screen;
use serde_json::Value;

use crate::recorded;
use crate::states::{read_state, written};

/// The built-in CLI `name`.
pub fn find(name: &str) -> &'static Cli {
    crate::catalog().get(name).unwrap().unwrap()
}

/// What the state screens recorded for `cli` expect, each once and in order, with an error's words
/// left out.
pub fn expected(cli: &str) -> Vec<String> {
    let mut expected: Vec<String> = (recorded::screens(cli, "state", cli).iter())
        .map(|screen| screen["expect"].as_str().unwrap())
        .map(|expect| {
            expect
                .split_once(':')
                .map_or(expect, |(kind, _)| match kind {
                    "error" => kind,
                    _ => expect,
                })
        })
        .map(str::to_owned)
        .collect();
    expected.sort();
    expected.dedup();
    expected
}

/// The screen in `cases/<folder>/<file>.json` of `cli` with `label`.
pub fn labeled(cli: &str, folder: &str, file: &str, label: &str) -> Value {
    recorded::screens(cli, folder, file)
        .into_iter()
        .find(|screen| screen["label"] == label)
        .unwrap_or_else(|| panic!("no screen {label}"))
}

/// The reading after each output record of the daemon screen log `log` from `cases/state`,
/// recorded at `cols` by `rows`, with the screen's top row.
pub fn replay_states(cli: &str, log: &str, (cols, rows): (u16, u16)) -> Vec<(String, String)> {
    let data = std::fs::read(recorded::case(cli, &format!("state/{log}"))).unwrap();
    let cli = find(cli);
    let mut rest = data
        .strip_prefix(b"facade screen log\n".as_slice())
        .unwrap();
    let mut screen = facade_screen::Screen::new(cols, rows, 0);
    let mut readings = Vec::new();
    while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
        let length = std::str::from_utf8(&rest[..end]).unwrap();
        let length = length.strip_prefix("output ").unwrap().parse().unwrap();
        let (bytes, after) = rest[end + 1..].split_at(length);
        screen.feed(bytes);
        rest = &after[1..];
        let view = Frame::from(screen.view());
        let top = view.rows[0].iter().map(|cell| cell.text()).collect();
        readings.push((written(read_state(cli, &view)), top));
    }
    readings
}

/// Returns the index of the lowest row in `rows` where a dialog control or notice for `cli` starts.
/// The cursor is hidden.
pub fn control(cli: &str, rows: &[&str]) -> Option<usize> {
    let mut screen = Screen::new(120, 24, 0);
    screen.feed(format!("\x1b[?25l{}", rows.join("\r\n")).as_bytes());
    control_row(find(cli).profile(), &screen.view().into())
}

/// MSG-59. How many rows from the screen's last a control of `cli` counts, 1 for the last row
/// alone, looked for up to 20.
pub fn reach(cli: &str, row: &str) -> usize {
    let mut rows = vec![row];
    while control(cli, &rows) == Some(0) && rows.len() < 20 {
        rows.push("history");
    }
    match control(cli, &rows) {
        Some(0) => rows.len(),
        _ => rows.len() - 1,
    }
}

/// MSG-30. What the status patterns of `cli` read as blocked is a wait of `kind`, on a screen that
/// shows `rows` and neither the rule's own waits nor its dialog controls, also while the next frame
/// is drawn. The same words over `composer` are conversation.
pub fn waits_without_its_composer(cli: &str, rows: &str, kind: WaitKind, composer: &str) {
    let cli = find(cli);
    let mut screen = Screen::new(80, 24, 0);
    let read = |screen: &Screen| read_wait(cli, &screen.view().into());
    screen.feed(rows.as_bytes());
    assert_eq!(read(&screen), Some(kind), "{rows}");
    let frame = Frame::from(screen.view());
    let control = control_row(cli.profile(), &frame);
    assert_eq!(control, None, "no dialog control: {rows}");
    screen.feed(b"\x1b[?2026h\x1b[2J");
    assert_eq!(
        read(&screen),
        Some(kind),
        "while the next frame is drawn: {rows}"
    );
    screen.feed(format!("\x1b[?2026l\x1b[H{rows}\r\n\r\n{composer}").as_bytes());
    assert_eq!(read(&screen), None, "over the composer: {rows}");
}
