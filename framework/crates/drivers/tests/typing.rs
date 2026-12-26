//! MSG-33, MSG-34, TERM-15. What the encoder writes for each CLI's own typing data, on Windows and
//! elsewhere, byte for byte as `typing.txt` records it: the waits of each text, then every write of
//! each way of typing, with the most bytes counted for it. The file need not name every CLI: what holds
//! for any of them is checked for all.

#[path = "../../../tests/support/catalog.rs"]
mod catalog;

use std::fmt::Write as _;

use facade_base::key_input::{Key, NAMED_KEYS};
use facade_kernel::typing::{
    self, Modes, TypedInput, console_time, encode, most_bytes, settle_time,
};

const RECORDED: &str = include_str!("typing.txt");
const TEXTS: [&str; 8] = [
    "",
    "plain",
    "one\ntwo\r\nthree\rfour\tend",
    "\n\r\n\r\r\n",
    "\u{1F4E8} Message m1\nhello ",
    "a\u{1F600}\r\n\n\u{1F600}b\r\u{1F600}\u{ffff}\u{10ffff}\r\n",
    "e\u{301}\u{754C} \u{2764}\u{fe0f}",
    "\u{1F514}",
];
const PLAIN: Modes = Modes {
    bracketed_paste: false,
    application_cursor_keys: false,
};
const MODES: [(&str, Modes); 3] = [
    ("plain", PLAIN),
    (
        "bracketed",
        Modes {
            bracketed_paste: true,
            ..PLAIN
        },
    ),
    (
        "application",
        Modes {
            application_cursor_keys: true,
            ..PLAIN
        },
    ),
];

#[test]
fn each_cli_is_typed_into_with_the_recorded_bytes_and_waits() {
    let mut out = String::new();
    let mut kinds = Vec::new();
    for cli in facade_drivers::catalog().clis() {
        if !RECORDED.contains(&format!("cli {} ", cli.name())) {
            continue;
        }
        for (system, windows) in [("windows", true), ("elsewhere", false)] {
            let console = typing::console(cli, windows);
            let typing = console.or_else(|| typing::key_records(cli, windows));
            let kind = kinds
                .iter()
                .position(|kind| *kind == typing)
                .unwrap_or_else(|| {
                    kinds.push(typing);
                    kinds.len() - 1
                });
            let waits = TEXTS.map(|text| {
                (settle_time(typing::rule(cli), text) + console_time(console, text)).as_millis()
            });
            writeln!(
                out,
                "cli {} {system}: typing {kind}, waits {waits:?}",
                cli.name()
            )
            .unwrap();
        }
    }
    for (kind, typing) in kinds.into_iter().enumerate() {
        let mut row = |what: &str, text: &str, (mode, modes): (&str, Modes), input| {
            let mut bytes = Vec::new();
            encode(typing, input, modes, &mut bytes);
            let most = most_bytes(typing, input);
            assert!(bytes.len() <= most, "{what} {text:?} {mode}");
            writeln!(
                out,
                "typing {kind} {what} {text:?} {mode}: \"{}\" of {most}",
                bytes.escape_ascii()
            )
            .unwrap();
        };
        for text in TEXTS {
            for mode in &MODES[..2] {
                row("paste", text, *mode, TypedInput::Paste(text));
                row("symbol", text, *mode, TypedInput::Symbol(text));
                row("body", text, *mode, TypedInput::Body(text));
            }
        }
        for name in NAMED_KEYS
            .into_iter()
            .chain(["Ctrl+C", "x", "\u{754C}", "\u{1F600}"])
        {
            for mode in MODES {
                row(
                    "key",
                    name,
                    mode,
                    TypedInput::Key(Key::named(name).unwrap()),
                );
            }
        }
        for mode in MODES {
            row("retract", "", mode, TypedInput::Retract);
            row("submit", "", mode, TypedInput::Submit);
            row("close", "", mode, TypedInput::PasteEnd);
        }
    }
    // A release has no CLI for tests.
    let tests = catalog::names(|rule| rule["catalog"]["test_only"] == true);
    let built = |cli: &str| facade_drivers::catalog().get(cli).unwrap().is_some();
    let left_out: Vec<_> = (tests.iter().filter(|cli| !built(cli)))
        .map(|cli| format!("cli {cli} "))
        .collect();
    let recorded = RECORDED.lines();
    let recorded: Vec<_> = recorded
        .filter(|line| !left_out.iter().any(|cli| line.starts_with(cli)))
        .collect();
    for (at, (now, recorded)) in out.lines().zip(&recorded).enumerate() {
        assert_eq!(now, *recorded, "line {}", at + 1);
    }
    assert_eq!(out.lines().count(), recorded.len());
}

/// Whatever a CLI's rule says of typing, only Windows needs more than the terminal's bytes, one way
/// of typing is chosen there, and no write is longer than what is counted for it.
#[test]
fn msg_33_every_cli_is_typed_into_one_way_within_the_counted_bytes() {
    for cli in facade_drivers::catalog().clis() {
        let name = cli.name();
        assert_eq!(typing::console(cli, false), None, "{name}");
        assert_eq!(typing::key_records(cli, false), None, "{name}");
        let ways = [typing::console(cli, true), typing::key_records(cli, true)];
        assert!(ways.iter().flatten().count() < 2, "{name}");
        let typing = ways.into_iter().flatten().next();
        for (text, (mode, modes)) in TEXTS.iter().flat_map(|text| MODES.map(|mode| (text, mode))) {
            for input in [
                TypedInput::Paste(text),
                TypedInput::Symbol(text),
                TypedInput::Body(text),
                TypedInput::Retract,
                TypedInput::Submit,
                TypedInput::PasteEnd,
            ] {
                let mut bytes = Vec::new();
                encode(typing, input, modes, &mut bytes);
                assert!(
                    bytes.len() <= most_bytes(typing, input),
                    "{name} {input:?} {mode}"
                );
            }
        }
    }
}
