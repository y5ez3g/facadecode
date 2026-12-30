//! The `clis` table of `facade.json`, read with every built-in CLI.

use facade_base::test_support::TestFolder;
use facade_drivers::catalog;
use facade_drivers::test_support::{
    SETTINGS_FILE, entries, entry, entry_problems, names, problem_at,
};

use std::collections::BTreeMap;

#[cfg(any(debug_assertions, feature = "perf"))]
use facade_base::model::error::ProgramNotOnPath;
use facade_base::model::error::Reason;
#[cfg(any(debug_assertions, feature = "perf"))]
use facade_base::system::LoginPath;
use facade_kernel::interface::entries::{LaunchOptions, ROBOTS, select, setting_of};

#[test]
fn a_configured_entry_can_keep_its_type_when_a_new_rule_takes_its_name() {
    let config = r#"{"grok":{"type":"custom","program":"my-grok","args":["--keep"]},
                    "Kiro":{"type":"claude","program":"my-kiro"},
                    "my-grok-native":{"type":"grok"}}"#;
    let grok = entry("grok", config);
    assert_eq!(grok.kind.map(|kind| kind.id()), Some("custom"));
    assert_eq!(grok.program.as_deref(), Some("my-grok"));
    assert_eq!(grok.args, ["--keep"]);
    assert!(grok.problems.is_empty());

    let kiro = entry("Kiro", config);
    assert_eq!(kiro.kind.map(|kind| kind.id()), Some("claude"));
    assert_eq!(kiro.program.as_deref(), Some("my-kiro"));
    assert!(kiro.problems.is_empty());

    let native = entry("my-grok-native", config);
    assert_eq!(native.kind.map(|kind| kind.id()), Some("grok"));
    assert!(native.problems.is_empty());
}

#[test]
fn selection_respects_named_entries_and_the_built_in_enabled_setting() {
    let configured = entries(
        r#"{"clis": {
            "grok": {"type": "custom", "command": "local-grok"},
            "grok-build": {"type": "grok", "program": "grok-build"},
            "kiro-cli": {"type": "custom", "program": "local-kiro"},
            "qodercli": {"type": "qoder", "program": "qodercli"}
        }}"#,
    );
    let env = BTreeMap::new();
    for (name, program) in [
        ("grok", "local-grok"),
        ("grok-build", "grok-build"),
        ("kiro-cli", "local-kiro"),
        ("qodercli", "qodercli"),
    ] {
        let exact = select(&configured, name, &env).unwrap();
        assert_eq!(exact.name, name);
        assert_eq!(exact.program.as_deref(), Some(program));
    }
    let without_override = entries(r#"{"clis":{"grok":{"enabled":false}}}"#);
    let disabled = select(&without_override, "grok", &env).unwrap_err();
    assert_eq!(disabled.data.reason, Reason::Unavailable);
    assert_eq!(disabled.data.entry.as_deref(), Some("grok"));
}

/// START-35: the names that an earlier version had for a CLI it no longer has name nothing.
#[test]
fn a_former_built_in_s_name_names_no_entry() {
    let defaults = entries("{}");
    for name in ["cursor", "cursor-agent"] {
        let missing = select(&defaults, name, &BTreeMap::new()).unwrap_err();
        assert_eq!(missing.data.reason, Reason::NotFound, "{name}");
    }
}

/// A missing working folder and a path to a file produce different errors.
#[test]
fn a_program_needs_a_folder_to_start_in() {
    let folder = TestFolder::new("no-start-folder");
    let file = folder.join("notes.txt");
    std::fs::write(&file, "").unwrap();
    let gone = folder.join("gone");
    let read = entries("{}");
    let env = BTreeMap::new();
    let codex = select(&read, "codex", &env).unwrap();
    for (start, why) in [
        (
            &gone,
            format!("The folder {} does not exist.", gone.display()),
        ),
        (&file, format!("{} is not a folder.", file.display())),
    ] {
        let error = codex.find_program(start, &env, None).unwrap_err();
        assert_eq!(
            (error.data.reason, error.message),
            (Reason::Unavailable, why)
        );
    }
}

/// A program not on the PATH says where it was looked for and what to do, and names the program in
/// `program_not_on_path`. Where the PATH came from a login shell, it says what that shell reads.
#[cfg(any(debug_assertions, feature = "perf"))]
#[test]
fn a_program_not_on_the_path_says_which_path_and_names_the_program() {
    let folder = TestFolder::new("not-on-path");
    let env = BTreeMap::from([("PATH".into(), folder.to_str().unwrap().into())]);
    let login = LoginPath {
        explanation: "Facade Framework reads PATH from zsh as a login shell without a terminal. \
                      This reads ~/.zprofile but not ~/.zshrc."
            .into(),
        configuration: "~/.zprofile".into(),
    };
    let read = entries(r#"{"clis": {"gone": {"type": "fake", "program": "no-such-cli"}}}"#);
    let gone = select(&read, "gone", &env).unwrap();
    let set =
        format!("{SETTINGS_FILE}:1:47: clis.gone.program is set to \"no-such-cli\", which was not");
    let terminal = gone.find_program(&folder, &env, None).unwrap_err();
    assert_eq!(terminal.data.reason, Reason::NotFound);
    assert_eq!(
        terminal.message,
        format!("{set} found on the terminal's PATH.")
    );
    assert_eq!(
        terminal.data.program_not_on_path,
        Some(ProgramNotOnPath {
            program: "no-such-cli".into(),
            login_shell: None,
        })
    );
    let advice = |program: &str, setting: &str| {
        format!(
            "{}\n  Tip: If {program} is installed, add its folder to PATH in ~/.zprofile or set \
             {setting} in facade.json to the full path of the executable.",
            login.explanation
        )
    };
    let refused = gone.find_program(&folder, &env, Some(&login)).unwrap_err();
    let hint = advice("no-such-cli", "clis.gone.program");
    assert_eq!(refused.message, format!("{set} found on PATH. {hint}"));
    assert_eq!(
        refused.data.program_not_on_path.unwrap().login_shell,
        Some(hint)
    );

    let defaults = entries("{}");
    let codex = select(&defaults, "codex", &env).unwrap();
    let built_in = codex.find_program(&folder, &env, None).unwrap_err();
    assert_eq!(
        built_in.message,
        "codex was not found on the terminal's PATH.\n  Tip: If codex is installed, add its folder \
         to PATH or set clis.codex.program in facade.json to the full path of the executable."
    );
    let built_in = codex.find_program(&folder, &env, Some(&login)).unwrap_err();
    let hint = advice("codex", "clis.codex.program");
    assert_eq!(
        built_in.message,
        format!("codex was not found on PATH. {hint}")
    );
    assert_eq!(built_in.data.program_not_on_path.unwrap().program, "codex");

    // A program that is there but cannot run is not missing from the PATH.
    let unrunnable = entries(&format!(
        r#"{{"clis": {{"bad": {{"type": "fake", "program": "{}/nothing"}}}}}}"#,
        folder.to_str().unwrap().replace('\\', "\\\\")
    ));
    let bad = select(&unrunnable, "bad", &env).unwrap();
    let error = bad.find_program(&folder, &env, Some(&login)).unwrap_err();
    assert!(
        error.message.contains(": clis.bad.program points to ")
            && error.message.ends_with("nothing, which cannot be run."),
        "{}",
        error.message
    );
    assert_eq!(error.data.program_not_on_path, None);
}

/// Every built-in, by its name, its defaults where the file names it not, in the built-ins'
/// order; then the added CLIs in the file's order (main's configuration tests, as all below).
#[test]
fn every_built_in_in_order_then_the_added_clis_in_the_file_s_order() {
    let clis = facade_drivers::catalog().clis();
    let built_ins = clis.len();
    let read = entries(
        r#"{"clis": {"Codex · work": {"type": "codex"}, "pi": {"enabled": false}, "my tool": {"type": "custom", "command": "my-tool"}}}"#,
    );
    let rows: Vec<(&str, &str, &str, bool, bool)> = read
        .iter()
        .map(|entry| {
            (
                entry.name.as_str(),
                entry.setting.as_str(),
                entry.kind.unwrap().id(),
                entry.enabled,
                entry.built_in,
            )
        })
        .collect();
    for (row, cli) in rows[..built_ins].iter().zip(clis) {
        let id = cli.name();
        let setting = format!("clis.{id}");
        assert_eq!(*row, (id, setting.as_str(), id, id != "pi", true));
    }
    assert_eq!(
        rows[built_ins..],
        [
            (
                "Codex · work",
                "clis[\"Codex · work\"]",
                "codex",
                true,
                false
            ),
            ("my tool", "clis[\"my tool\"]", "custom", true, false)
        ]
    );
    let settings: Vec<String> = ["codex", "my-cli", "_x1", "my cli", "2", "a.b", "Ünïcode"]
        .map(setting_of)
        .into();
    assert_eq!(
        settings,
        [
            "clis.codex",
            "clis.my-cli",
            "clis._x1",
            "clis[\"my cli\"]",
            "clis[\"2\"]",
            "clis[\"a.b\"]",
            "clis[\"Ünïcode\"]"
        ]
    );
}

/// An entry's fields as written: its command, literal args in order, env with null removing,
/// model, effort and enabled.
#[test]
fn an_entry_s_fields_as_written() {
    let codex = entry(
        "codex",
        r#"{"codex": {"program": "/opt/codex", "args": ["--search", "-c", "model_provider=\"qwen\""], "env": {"CODEX_HOME": "/q", "OPENAI_API_KEY": null}, "model": "qwen3", "effort": "high", "enabled": false}}"#,
    );
    assert_eq!(codex.program.as_deref(), Some("/opt/codex"));
    assert_eq!(codex.args, ["--search", "-c", "model_provider=\"qwen\""]);
    assert_eq!(
        codex.env,
        [
            ("CODEX_HOME".to_string(), Some("/q".to_string())),
            ("OPENAI_API_KEY".to_string(), None)
        ]
    );
    assert_eq!(
        (
            codex.model.as_deref(),
            codex.effort.as_deref(),
            codex.enabled,
            codex.problems.len()
        ),
        (Some("qwen3"), Some("high"), false, 0)
    );
}

#[test]
fn reads_legacy_programs_and_reports_conflicting_keys() {
    let legacy = entry("tool", r#"{"tool":{"type":"custom","command":"my tool"}}"#);
    assert_eq!(legacy.program.as_deref(), Some("my tool"));
    assert_eq!(legacy.program_setting(), "clis.tool.command");
    assert!(legacy.problems.is_empty());

    for (clis, column) in [
        (
            r#"{"tool":{"type":"custom","command":"same","program":"same"}}"#,
            52,
        ),
        (
            r#"{"tool":{"type":"custom","program":null,"command":"old"}}"#,
            35,
        ),
    ] {
        let conflict = entry("tool", clis);
        assert!(conflict.program.is_none());
        assert_eq!(
            conflict.problems,
            [problem_at(
                column,
                "clis.tool.program and command are both set. Remove command and keep program."
            )]
        );
    }
}

/// An added CLI stands alone: it takes nothing from its type's own entry, which stays as it is.
#[test]
fn an_added_cli_stands_alone() {
    let clis = r#"{"codex": {"command": "/opt/codex", "args": ["--search"], "env": {"A": "1"}, "model": "m", "enabled": false}, "qwen codex": {"type": "codex"}}"#;
    let added = entry("qwen codex", clis);
    assert_eq!(
        (
            added.program.as_deref(),
            added.args.len(),
            added.env.len(),
            added.model.as_deref(),
            added.enabled
        ),
        (None, 0, 0, None, true)
    );
    assert_eq!(
        (added.kind.unwrap().id(), added.display_name()),
        ("codex", "qwen codex")
    );
    assert_eq!(entry("codex", clis).display_name(), "Codex");
}

/// A name cannot be blank, start or end with a space, hold a control character, or be a
/// built-in's ID or name in any letter case.
#[test]
fn a_name_is_seen_has_no_space_at_either_end_no_control_character_and_is_no_built_in_s() {
    let program = r#"{"type": "custom", "command": "x"}"#;
    let cases = [
        (
            "",
            "clis[\"\"]: A CLI name must contain at least one visible character",
        ),
        (
            "\u{200b}",
            "clis[\"\u{200b}\"]: A CLI name must contain at least one visible character",
        ),
        (
            " padded",
            "clis[\" padded\"]: A CLI name cannot start or end with whitespace",
        ),
        (
            "tab\there",
            "clis[\"tab\\there\"]: A CLI name cannot contain control characters",
        ),
    ];
    for (name, said) in cases {
        assert_eq!(
            entry_problems(name, program),
            [problem_at(11, said)],
            "{name:?}"
        );
    }
    for cli in catalog().clis() {
        let (id, shown) = (cli.name(), cli.display_name());
        for name in [id.to_uppercase(), shown.to_owned(), shown.to_lowercase()] {
            // The built-in's own entry keeps its name.
            if name == id {
                continue;
            }
            let setting = setting_of(&name);
            let said = format!(
                "{setting}: This name is reserved for {shown}. Choose a different CLI name"
            );
            // An entry of the person's keeps a name that a later CLI took, as it says its type.
            let said = cli.legacy_entry().then(|| problem_at(11, &said));
            assert_eq!(
                entry_problems(&name, program),
                Vec::from_iter(said),
                "{name:?}"
            );
        }
        assert!(
            entry_problems(&format!("{id}2"), program).is_empty(),
            "{id}"
        );
    }
}

fn built_in_names() -> String {
    names(|rule| rule["catalog"]["test_only"] != true).join(", ")
}

/// An entry's type: a built-in's is its own, which type may repeat but not change; an added one
/// names a built-in or custom, and custom needs a command. A wrong type is said by the types it
/// can be and the value it holds.
#[test]
fn an_entry_s_type_is_its_built_in_s_or_one_it_names() {
    let read = entries(
        r#"{"clis": {"codex": {"type": "codex"}, "claude": {"type": "custom"}, "a": {}, "b": {"type": "sk-live-1"}, "c": {"type": 7}, "d": {"type": "custom"}}}"#,
    );
    let said: Vec<(&str, &[String])> = read
        .iter()
        .filter(|entry| !entry.problems.is_empty())
        .map(|entry| (entry.name.as_str(), &entry.problems[..]))
        .collect();
    let types = format!("{}, custom", built_in_names());
    assert_eq!(
        said,
        [
            (
                "claude",
                &[problem_at(
                    58,
                    r#"clis.claude.type cannot change the built-in claude entry for Claude Code. Set it to "claude" or remove the type setting"#
                ),][..]
            ),
            (
                "a",
                &[problem_at(
                    69,
                    &format!("clis.a.type is missing. Set it to one of: {types}")
                )][..]
            ),
            (
                "b",
                &[problem_at(
                    92,
                    &format!(r#"clis.b.type must be one of {types}; received "sk-live-1""#)
                )][..]
            ),
            (
                "c",
                &[problem_at(
                    120,
                    &format!("clis.c.type must be one of {types}; received 7")
                )][..]
            ),
            (
                "d",
                &[problem_at(
                    124,
                    "clis.d.program is missing. Set it to the executable to run"
                )][..]
            ),
        ]
    );
    for old_type in ["cursor", "kiro"] {
        let configured = entries(&format!(r#"{{"clis":{{"old":{{"type":"{old_type}"}}}}}}"#));
        let invalid = select(&configured, "old", &BTreeMap::new()).unwrap_err();
        assert_eq!(invalid.data.reason, Reason::InvalidSettings);
        assert!(invalid.message.ends_with(&format!(
            r#"clis.old.type must be one of {types}; received "{old_type}""#
        )));
    }
}

/// A value of the wrong kind is said by its setting path and the value received, in the order read,
/// and nothing of it is used or replaced by a default.
#[test]
fn a_value_of_the_wrong_kind_is_said_by_its_place_and_kind_in_the_order_read() {
    let pi = entry(
        "pi",
        r#"{"pi": {"type": "pi", "command": "   ", "args": ["ok", 2, "nul\u0000"], "env": {"GOOD": "x", "BAD": 1, "": "y", "TOKEN=sk-live": "z", "NUL": "a\u0000"}, "model": 7, "effort": "", "enabled": "yes", "trust": true}}"#,
    );
    assert_eq!(
        pi.problems,
        [
            problem_at(
                207,
                "clis.pi.trust is not a supported CLI setting. Supported settings: type, icon, \
             program, args, env, model, effort, enabled"
            ),
            problem_at(
                43,
                "clis.pi.command is empty. Set a value or remove the setting"
            ),
            problem_at(65, "clis.pi.args[1] must be a string; received 2"),
            problem_at(
                68,
                "clis.pi.args[2] contains a NUL character, which is not allowed in arguments"
            ),
            problem_at(110, "clis.pi.env.BAD must be a string or null; received 1"),
            problem_at(113, "clis.pi.env contains an invalid variable name: \"\""),
            problem_at(
                122,
                "clis.pi.env contains an invalid variable name: \"TOKEN=…\""
            ),
            problem_at(
                151,
                "clis.pi.env.NUL contains a NUL character, which is not allowed in environment \
             variables"
            ),
            problem_at(172, "clis.pi.model must be a string; received 7"),
            problem_at(
                185,
                "clis.pi.effort is empty. Set a value or remove the setting"
            ),
            problem_at(
                200,
                r#"clis.pi.enabled must be true or false; received "yes""#
            ),
        ]
    );
    assert_eq!(
        (
            pi.program,
            pi.args.len(),
            pi.env.len(),
            pi.model,
            pi.effort,
            pi.enabled
        ),
        (None, 0, 0, None, None, true)
    );
    assert!(!pi.problems.concat().contains("sk-live"));
    assert_eq!(
        entry_problems("codex", "[]"),
        [problem_at(
            20,
            "clis.codex must be an object with settings such as type, icon, program, args, env, \
             model, effort and enabled; received an array"
        )]
    );
    assert_eq!(
        entry_problems("codex", r#"{"args": "--search", "env": null}"#),
        [
            problem_at(
                29,
                "clis.codex.args must be an array of strings; received a string"
            ),
            problem_at(
                48,
                "clis.codex.env must be an object mapping variable names to strings or null; \
             received null"
            )
        ]
    );
    assert_eq!(
        entry_problems("codex", r#"{"env": ["A=1"]}"#),
        [problem_at(
            28,
            "clis.codex.env must be an object mapping variable names to strings or null; \
             received an array"
        )]
    );
}

/// A string written where a free-form setting takes another kind of value can be a key or a
/// token, and a problem reaches models through `start_agent`: it never shows there. Only a
/// setting whose values are a fixed list, such as `type`, shows the string it received.
#[test]
fn a_problem_never_shows_a_string_of_a_free_form_setting() {
    let secret = "sk-live-0123456789";
    for (cli, entry) in [
        ("codex", format!(r#"{{"args": "--api-key {secret}"}}"#)),
        ("codex", format!(r#"{{"env": "OPENAI_API_KEY={secret}"}}"#)),
        (
            "pi",
            format!(r#"{{"args": [1], "env": {{"A": 2}}, "model": "{secret}"}}"#),
        ),
    ] {
        let problems = entry_problems(cli, &entry).concat();
        assert!(!problems.is_empty(), "{entry}");
        assert!(!problems.contains(secret), "{problems}");
    }
    assert!(entry_problems("codex", r#"{"args": "--search"}"#)[0].ends_with("received a string"));
    let typed = entry_problems("mine", r#"{"type": "cursor"}"#).concat();
    assert!(typed.ends_with(r#"received "cursor""#), "{typed}");
}

/// Model and effort are taken by the built-ins that take them; OpenCode sets both in its own
/// configuration, and a program takes options in args alone.
#[test]
fn model_and_effort_are_taken_by_the_built_ins_that_take_them() {
    let clis = r#"{"opencode": {"model": "x"}, "pi": {"model": "p", "effort": "high"}, "tool": {"type": "custom", "command": "tool", "effort": "high"}, "oc": {"type": "opencode", "effort": "low"}}"#;
    let rows: Vec<(Option<String>, Option<String>, Vec<String>)> = ["opencode", "pi", "tool", "oc"]
        .iter()
        .map(|name| entry(name, clis))
        .map(|entry| (entry.model, entry.effort, entry.problems))
        .collect();
    assert_eq!(
        rows,
        [
            (
                None,
                None,
                vec![problem_at(
                    33,
                    "clis.opencode.model cannot be set through Facade Framework for OpenCode. \
                     Set it in the CLI's own configuration"
                )]
            ),
            (Some("p".into()), Some("high".into()), vec![]),
            (
                None,
                None,
                vec![problem_at(
                    135,
                    "clis.tool.effort is not supported for a custom program. Pass the program's options in args"
                )]
            ),
            (
                None,
                None,
                vec![problem_at(
                    181,
                    "clis.oc.effort cannot be set through Facade Framework for OpenCode. Set it \
                     in the CLI's own configuration"
                )]
            ),
        ]
    );
}

/// An icon is a built-in's own or one of Facade Framework's robots, said by the icons there are and never
/// by what it holds; without one an entry shows its type's, a program the whitest robot.
#[test]
fn an_icon_is_a_built_in_s_or_a_robot() {
    let clis = r#"{"codex": {"icon": "facade-sky"}, "claude": {"icon": "claude"}, "pi": {"icon": "facade-cyan"}, "muse": {"icon": 7}, "mine": {"type": "custom", "command": "mine", "icon": "codex"}, "other": {"type": "codex"}, "tool": {"type": "custom", "command": "tool"}}"#;
    let icons = format!("{}, {}", built_in_names(), ROBOTS.join(", "));
    let rows: Vec<(String, Vec<String>)> = [
        "claude", "codex", "agy", "muse", "pi", "mine", "other", "tool",
    ]
    .iter()
    .map(|name| entry(name, clis))
    .map(|entry| (entry.icon, entry.problems))
    .collect();
    assert_eq!(
        rows,
        [
            ("claude".into(), vec![]),
            ("facade-sky".into(), vec![]),
            ("agy".into(), vec![]),
            (
                "muse".into(),
                vec![problem_at(
                    122,
                    &format!("clis.muse.icon must be one of {icons}; received 7")
                )]
            ),
            (
                "pi".into(),
                vec![problem_at(
                    89,
                    &format!(r#"clis.pi.icon must be one of {icons}; received "facade-cyan""#)
                )]
            ),
            ("codex".into(), vec![]),
            ("codex".into(), vec![]),
            ("facade-pearl".into(), vec![]),
        ]
    );
}

/// One entry wrong leaves it alone unavailable: every other CLI reads as it would without it.
/// An added CLI of a built-in's type has its type's rules for its arguments; a program's are
/// its own, passed unchanged, an empty one too.
#[test]
fn one_entry_wrong_leaves_the_others_and_a_program_s_args_are_its_own() {
    let read = entries(
        r#"{"clis": {
  "codex": { "env": {"LABEL": "🐾"}, "args": [42] },
  "mine": {"type": "custom", "command": "mine"}
}}"#,
    );
    let wrong: Vec<&str> = read
        .iter()
        .filter(|entry| !entry.problems.is_empty())
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(wrong, ["codex"]);
    let env = BTreeMap::new();
    let invalid = select(&read, "codex", &env).unwrap_err();
    assert_eq!(invalid.data.reason, Reason::InvalidSettings);
    assert_eq!(invalid.data.entry.as_deref(), Some("codex"));
    assert_eq!(
        invalid.message,
        format!("{SETTINGS_FILE}:2:47: clis.codex.args[0] must be a string; received 42")
    );
    assert_eq!(select(&read, "mine", &env).unwrap().name, "mine");
    let clis = r#"{"tool": {"type": "custom", "command": "tool", "args": ["run", "--yolo", "--", "x", ""]}, "mine": {"type": "codex", "args": ["--yolo"]}}"#;
    let (tool, mine) = (entry("tool", clis), entry("mine", clis));
    assert_eq!(
        (tool.args, tool.problems),
        (
            ["run", "--yolo", "--", "x", ""].map(String::from).to_vec(),
            vec![]
        )
    );
    assert_eq!(
        mine.problems,
        [problem_at(
            135,
            "clis.mine.args[0] is --yolo, which Facade Framework manages. Remove this argument"
        )]
    );
}

/// An entry's `env` is read from the environment it starts with: each `${env:NAME}` once, a
/// missing one a problem never read as empty, an empty one empty; a null removes its variable;
/// a value it sets does not supply a reference of its own.
#[test]
fn an_entry_s_env_reads_the_environment_it_starts_with() {
    let codex = entry(
        "codex",
        r#"{"codex": {"env": {"API_TOKEN": "${env:WORK_TOKEN}/${env:EMPTY}", "OLD_TOKEN": null, "WORK_TOKEN": "abc", "LOOP": "${env:LOOP}x"}}}"#,
    );
    let start: BTreeMap<String, String> = [
        ("WORK_TOKEN", "t"),
        ("EMPTY", ""),
        ("OLD_TOKEN", "o"),
        ("LOOP", "${env:LOOP}"),
    ]
    .map(|(name, value)| (name.into(), value.into()))
    .into();
    assert!(codex.problems_with(&start).is_empty());
    let started = codex.environment(&start);
    assert_eq!(started.get("API_TOKEN").map(String::as_str), Some("t/"));
    assert_eq!(
        (
            started.get("OLD_TOKEN"),
            started.get("WORK_TOKEN").map(String::as_str)
        ),
        (None, Some("abc"))
    );
    assert_eq!(
        started.get("LOOP").map(String::as_str),
        Some("${env:LOOP}x"),
        "read once"
    );
    // A reference reads the start's own variable, never one an earlier variable of the same
    // `env` set
    let earlier = entry(
        "codex",
        r#"{"codex": {"env": {"A": "entry", "B": "${env:A}"}}}"#,
    );
    let host = BTreeMap::from([("A".to_string(), "host".to_string())]);
    assert_eq!(
        earlier.environment(&host).get("B").map(String::as_str),
        Some("host")
    );
    let bare = BTreeMap::from([("LOOP".to_string(), String::new())]);
    assert_eq!(
        codex.problems_with(&bare),
        [
            problem_at(
                42,
                "clis.codex.env.API_TOKEN references ${env:WORK_TOKEN}, but WORK_TOKEN is not \
             set in the launch environment. Set the environment variable or specify the value \
             directly"
            ),
            problem_at(
                42,
                "clis.codex.env.API_TOKEN references ${env:EMPTY}, but EMPTY is not set in the \
             launch environment. Set the environment variable or specify the value directly"
            ),
        ]
    );
}

/// A start's model and effort win over its entry's, each on its own, and a choice the start's
/// own words make is theirs; a type that takes none refuses a start's choice.
#[test]
fn a_start_s_choice_wins_and_a_type_without_one_refuses_it() {
    let codex = entry(
        "codex",
        r#"{"codex": {"model": "my-model", "effort": "high", "args": ["--search"]}}"#,
    );
    assert_eq!(
        codex.choices(None, Some("low"), &[]),
        [
            "--model",
            "my-model",
            "-c",
            "model_reasoning_effort=\"low\""
        ]
    );
    assert_eq!(codex.choice_refusal(Some("m"), Some("low")), None);
    let grok = entry("grok", r#"{"grok":{"model":"grok-model"}}"#);
    assert_eq!(grok.choices(None, None, &[]), ["--model", "grok-model"]);
    let kiro = entry(
        "kiro-cli",
        r#"{"kiro-cli":{"model":"kiro-model","effort":"high"}}"#,
    );
    assert_eq!(
        kiro.choices(None, Some("low"), &[]),
        ["--model", "kiro-model", "--effort", "low"]
    );
    // The start's own words choose: they carry the choice, and the entry's for it is not added
    let words = |words: &[&str]| {
        words
            .iter()
            .map(|word| word.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        codex.choices(None, None, &words(&["-m", "gpt-b"])),
        ["-c", "model_reasoning_effort=\"high\""]
    );
    assert_eq!(
        codex.choices(None, None, &words(&["-c", "model_reasoning_effort=low"])),
        ["--model", "my-model"]
    );
    assert_eq!(
        codex.choices(None, None, &words(&["--search", "--", "-m", "x"])),
        [
            "--model",
            "my-model",
            "-c",
            "model_reasoning_effort=\"high\""
        ]
    );
    assert_eq!(
        entry("opencode", "{}")
            .choice_refusal(None, Some("low"))
            .as_deref(),
        Some(
            "Facade Framework cannot set the reasoning effort for OpenCode. Omit this setting to \
             use the CLI's default."
        )
    );
    let tool = entry("tool", r#"{"tool": {"type": "custom", "command": "tool"}}"#);
    assert_eq!(
        tool.choice_refusal(Some("m"), None).as_deref(),
        Some(
            "Facade Framework cannot set the model for tool. Omit this setting to use the CLI's \
             default."
        )
    );
    assert_eq!(
        tool.choice_refusal(Some("m"), Some("low")).as_deref(),
        Some(
            "Facade Framework cannot set the model or reasoning effort for tool. Omit both settings \
             to use the CLI's defaults."
        )
    );

    let replay = codex.launch_options(None, Some("low"), &[]).unwrap();
    assert_eq!(
        replay,
        LaunchOptions {
            args: words(&[
                "--model",
                "my-model",
                "-c",
                r#"model_reasoning_effort="low""#,
                "--search"
            ]),
            model: Some("my-model".into()),
            effort: Some("low".into()),
        }
    );
    let cli = [
        "-xmgpt-b",
        "-c",
        r#"model="gpt-c""#,
        "-cmodel_reasoning_effort=high",
    ];
    let replay = codex
        .launch_options(None, Some("low"), &words(&cli))
        .unwrap();
    let configured = ["-c", r#"model_reasoning_effort="low""#, "--search"];
    assert_eq!(replay.args, words(&[configured.as_slice(), &cli].concat()));
    assert_eq!(replay.model.as_deref(), Some("gpt-b"));
    assert_eq!(replay.effort.as_deref(), Some("high"));
    let saved = serde_json::to_value(&replay).unwrap();
    assert_eq!(
        saved,
        serde_json::json!({ "args": replay.args, "model": "gpt-b", "effort": "high" })
    );
    assert_eq!(
        serde_json::from_value::<LaunchOptions>(saved).unwrap(),
        replay
    );
    assert_eq!(
        entry("opencode", "{}")
            .launch_options(None, Some("low"), &[])
            .unwrap_err()
            .data
            .reason,
        Reason::Unsupported
    );
}
