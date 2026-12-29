//! MSG-33, MSG-34, TERM-15. What the encoder writes for each CLI's own typing data, on Windows and
//! elsewhere, byte for byte. The shared `tests/typing.txt` records the expected writes for CLIs that
//! use the standard typing method. A CLI's `cases/typing.txt` records the waits for each text and the
//! writes for that CLI's typing method. Each write includes the maximum number of bytes counted for it.
//! A CLI's own file is optional. What holds for any of them is checked for all.

use std::fmt::Write as _;

use facade_base::key_input::{Key, NAMED_KEYS};
use facade_drivers::test_support::{built_in, recorded};
use facade_kernel::interface::typing::{
    self, ConsoleTyping, Modes, TypedInput, console_time, encode, most_bytes, settle_time,
};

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
    same(
        "tests/typing.txt",
        &writes(None),
        include_str!("typing.txt"),
    );
    for (name, cases) in recorded::cases() {
        let file = cases.join("typing.txt");
        let recorded = match std::fs::read_to_string(&file) {
            Ok(recorded) => recorded,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => panic!("{}: {err}", file.display()),
        };
        let cli = built_in(&name);
        let mut now = String::new();
        for (system, windows) in [("windows", true), ("elsewhere", false)] {
            let console = typing::console(cli, windows);
            let waits = TEXTS.map(|text| {
                (settle_time(typing::rule(cli), text) + console_time(console, text)).as_millis()
            });
            writeln!(now, "{system} waits {waits:?}").unwrap();
            let own = console.or_else(|| typing::key_records(cli, windows));
            if own.is_some() {
                now += &writes(own);
            }
        }
        same(&name, &now, &recorded);
    }
}

fn same(file: &str, now: &str, recorded: &str) {
    for (at, (now, recorded)) in now.lines().zip(recorded.lines()).enumerate() {
        assert_eq!(now, recorded, "{file}, line {}", at + 1);
    }
    assert_eq!(now.lines().count(), recorded.lines().count(), "{file}");
}

/// The writes for each text and key under one typing method, including the maximum number of bytes
/// counted for each write.
fn writes(typing: Option<ConsoleTyping>) -> String {
    let mut out = String::new();
    let mut row = |what: &str, text: &str, (mode, modes): (&str, Modes), input| {
        let mut bytes = Vec::new();
        encode(typing, input, modes, &mut bytes);
        let most = most_bytes(typing, input);
        assert!(bytes.len() <= most, "{what} {text:?} {mode}");
        writeln!(
            out,
            "{what} {text:?} {mode}: \"{}\" of {most}",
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
    out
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
