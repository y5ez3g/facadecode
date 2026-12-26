//! What every CLI's launch says of the tools and the session report it gives, and does without the
//! tools.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::composed::{Asked, SessionReport, start};
use crate::launches::{
    PERSON, PERSON_OPTION, RUN_TOKEN, after, cli, described_launches, in_run, report, scratch,
    test_server,
};
use facade_kernel::launch::{CommandLine, GivenTools};
use facade_kernel::session::{Capture, HookArg, hook_command};

/// The launch notes of every CLI that ships name its MCP server, the run's files and the variables
/// it sets, and hold neither the run's credential nor the person's words. Each CLI's own tests say
/// what else its notes describe.
#[test]
fn every_builtin_describes_the_launch_it_composes() {
    for cli in crate::catalog().shipping() {
        for launch in described_launches(crate::launches::cli(cli)) {
            let notes = launch.notes.join("\n");
            let GivenTools::Injected { server, .. } = &launch.tools else {
                panic!("{cli}: {:?}: {notes}", launch.tools);
            };
            let mcp = server.name().expect("a server of the run's own");
            assert!(launch.captures, "{cli}: {notes}");
            assert!(launch.command.contains(&PERSON_OPTION.into()), "{cli}");
            assert!(
                notes.contains(&format!("Configured the {mcp} MCP server")),
                "{cli}: {notes}"
            );
            for (name, _) in &launch.files {
                assert!(notes.contains(&format!("Wrote {name} ")), "{cli}: {notes}");
            }
            for name in launch.env.own.keys().chain(launch.env.settings.keys()) {
                assert!(notes.contains(&format!("Set {name} ")), "{cli}: {notes}");
            }
            assert!(!notes.contains(RUN_TOKEN), "{cli}: {notes}");
            assert!(!notes.contains("person-secret"), "{cli}: {notes}");
            assert!(!notes.contains("--person-option"), "{cli}: {notes}");
        }
    }
}

/// Whether the launch reports its session: what its CLI reads names this run's session file.
type Reports = fn(&CommandLine) -> bool;

/// Each CLI that reports its session at the start, with the place it reads the report from.
const SESSION_REPORTS: [(&str, Reports); 12] = [
    ("agy", |launch| {
        given_file(launch, "--settings", "settings.json").is_some_and(|text| {
            json_of(text)["title"]["command"] == reporting("agy", "title", &[SESSION], &[])
        })
    }),
    ("claude", |launch| {
        let settings = json_of(after(launch, "--settings"));
        starts_with_report(&settings["hooks"], "claude", &[])
    }),
    ("codex", |launch| {
        let hooks = hooks_word(launch).and_then(|word| word.parse::<toml::Table>().ok());
        hooks.is_some_and(|table| starts_with_report(&json!(table)["hooks"], "codex", &[]))
    }),
    ("copilot", |launch| {
        let folder = format!("--plugin-dir={}", in_run("copilot-session"));
        let hooks = json_of(file_of(launch, "copilot-session/hooks/hooks.json").unwrap_or("null"));
        let hook = &hooks["hooks"]["SessionStart"][0];
        let names = |shell: &str| (hook[shell].as_str()).is_some_and(|text| text.contains(SESSION));
        launch.command.contains(&folder) && names("bash") && names("powershell")
    }),
    ("devin", |launch| {
        given_file(launch, "--config", "devin-settings.json")
            .is_some_and(|text| starts_with_report(&json_of(text)["hooks"], "devin", &[]))
    }),
    ("fake", |launch| {
        let hook = reporting("fake", "session-start", &[SESSION], &[]);
        launch.env.own.get("FAKECLI_SESSION_HOOK") == Some(&hook)
    }),
    ("kiro-cli", |launch| {
        // The runs in a project share the agent, so its hook finds the session file by the run's
        // agent.
        let hook = launch
            .entries
            .tools
            .as_ref()
            .map(|entry| &entry.value()["hooks"][0]);
        launch
            .command
            .windows(2)
            .any(|words| words == ["--agent", "facade"])
            && hook.is_some_and(|hook| {
                hook["trigger"] == "SessionStart"
                    && hook["action"]["command"] == reporting("kiro-cli", "session-start", &[], &[])
            })
    }),
    ("muse", |launch| {
        let run = [("FACADE_AGENT", "a3"), ("FACADE_HOME", "/home/.facade")];
        let hooks = hooks_word(launch).and_then(|word| word.strip_prefix("hooks="));
        hooks.is_some_and(|hooks| starts_with_report(&json_of(hooks), "muse", &run))
    }),
    ("omp", |launch| {
        given_file(launch, "--extension", "facade-omp.mjs").is_some_and(writes_session)
    }),
    ("opencode", |launch| {
        let config = launch.env.own.get("OPENCODE_CLI_CONFIG_CONTENT");
        let plugins = config.map(|text| json_of(text)["plugins"].clone());
        plugins == Some(json!([in_run("facade-session")]))
            && file_of(launch, "facade-session/tui.mjs").is_some_and(writes_session)
    }),
    ("pi", |launch| {
        given_file(launch, "-e", "facade-session.mjs").is_some_and(writes_session)
    }),
    ("qoder", |launch| {
        given_file(launch, "--settings", "settings.json").is_some_and(|text| {
            let hook = &json_of(text)["hooks"]["SessionStart"][0]["hooks"][0];
            hook["command"] == "/opt/facade"
                && hook["args"] == json!(["hook", "session-start", SESSION])
        })
    }),
];

/// The session file of the runs of these tests.
const SESSION: &str = "/home/.facade/framework/runs/a3/1f/session";

/// The command by which a hook of `cli` runs `facade hook <event>`.
fn reporting(name: &str, event: &str, args: &[&str], variables: &[(&str, &str)]) -> String {
    let args: Vec<_> = args.iter().copied().map(HookArg::Literal).collect();
    let variables = variables.iter().copied();
    hook_command(cli(name).profile(), "/opt/facade", event, &args, variables)
}

/// Whether a `SessionStart` hook among `hooks` reports the session of a run of `cli`.
fn starts_with_report(hooks: &Value, cli: &str, variables: &[(&str, &str)]) -> bool {
    let command = reporting(cli, "session-start", &[SESSION], variables);
    let groups = hooks["SessionStart"].as_array().into_iter().flatten();
    groups
        .filter_map(|group| group["hooks"].as_array())
        .flatten()
        .any(|hook| hook["type"] == "command" && hook["command"] == *command)
}

/// Whether the text of an extension holds the path of the session file.
fn writes_session(text: &str) -> bool {
    text.contains(&json!(SESSION).to_string())
}

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn file_of<'a>(launch: &'a CommandLine, name: &str) -> Option<&'a str> {
    let mut files = launch.files.iter();
    files.find_map(|(file, text)| (file == name).then_some(text.as_str()))
}

/// The text of the run's file `name`, where `flag` gives the CLI its path.
fn given_file<'a>(launch: &'a CommandLine, flag: &str, name: &str) -> Option<&'a str> {
    let given = [flag.to_owned(), in_run(name)];
    (launch.command.windows(2).any(|words| words == given)).then(|| file_of(launch, name))?
}

/// The word that sets `hooks` in the CLI's configuration.
fn hooks_word(launch: &CommandLine) -> Option<&str> {
    let mut words = launch.command.iter().map(String::as_str);
    words.find(|word| word.starts_with("hooks="))
}

/// START-16. Each CLI whose JSON says that it reports its session at the start is given what makes
/// it do so, for this run's session file.
#[test]
fn start_16_each_cli_that_reports_its_session_is_given_what_reports_it() {
    let root = scratch("session-report");
    let (cwd, home) = (root.join("project"), root.join("home"));
    for folder in [&cwd, &home] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let home = home.to_string_lossy().into_owned();
    let names = ["HOME", "USERPROFILE", "APPDATA", "XDG_CONFIG_HOME"];
    let environment = BTreeMap::from(names.map(|name| (name.to_owned(), home.clone())));
    let report = SessionReport {
        cwd: &cwd,
        ..report()
    };
    let server = test_server(&cwd, report.folder());
    let clis = crate::catalog().clis();
    let mut reporting: Vec<_> = (clis.iter())
        .filter(|cli| cli.profile().session.capture == Capture::SessionStart)
        .map(|cli| cli.name())
        .collect();
    reporting.sort_unstable();
    let test_build = cfg!(any(debug_assertions, feature = "perf"));
    let checked = (SESSION_REPORTS.iter()).filter(|(name, _)| test_build || *name != "fake");
    let names: Vec<_> = checked.clone().map(|(name, _)| *name).collect();
    assert_eq!(names, reporting, "each needs its check in SESSION_REPORTS");
    let mut wrong = Vec::new();
    for (name, reports) in checked {
        let launch = start(
            cli(name),
            &[],
            Some(&report),
            Some(&server),
            &environment,
            PERSON,
        );
        if !(launch.captures && reports(&launch)) {
            wrong.push(format!("{name}: {launch:#?}"));
        }
    }
    assert!(wrong.is_empty(), "no session report:\n{}", wrong.join("\n"));
}

/// START-18: where `facade-mcp` is missing, a start and a resume of each CLI are those without the
/// tools, in arguments, files, permissions, variables and notes, and say why the tools are missing. A
/// launch that is not given the tools keeps what it has, and the relay is not looked for. Every CLI's
/// start is given them.
#[test]
fn each_cli_starts_as_without_the_tools_where_the_relay_program_is_missing() {
    let cwd = scratch("norelay");
    let report = report();
    let environment = BTreeMap::from(
        ["HOME", "USERPROFILE"].map(|name| (name.to_owned(), cwd.to_string_lossy().into_owned())),
    );
    let server = test_server(&cwd, report.folder());
    let why = "there is no facade-mcp at /opt/facade-mcp";
    let id = "dc2e7f8d-c453-43f5-8619-d8d49f7c7478";
    let mut starts = 0;
    for cli in crate::catalog().clis() {
        let name = cli.name();
        for resumed in [false, true] {
            let asked = Asked {
                cli,
                resume: resumed.then_some(id),
                words: &[],
                session: Some(&report),
                server: Some(&server),
                env: &environment,
                policy: PERSON,
            };
            let look = || panic!("{name}: looks for a relay it does not use");
            let without = Asked {
                server: None,
                ..asked
            };
            let Ok(mut plain) = without.compose(look) else {
                assert!(resumed, "{name} starts");
                continue;
            };
            match asked.compose(|| true).unwrap().tools {
                GivenTools::Injected { .. } => starts += usize::from(!resumed),
                refused => {
                    if let GivenTools::NotGiven(why) = &refused {
                        assert!(!why.is_empty(), "{name}, resumed: {resumed}");
                    }
                    let kept = asked.compose(look).unwrap();
                    assert_eq!(kept.tools, refused, "{name}, resumed: {resumed}");
                    holds_no_tools(name, &kept);
                    continue;
                }
            }
            let missing = asked.compose(|| false).unwrap();
            assert_eq!(missing.tools, GivenTools::NotGiven(why.into()), "{name}");
            plain.tools = GivenTools::NotGiven(why.into());
            // Each start picks a session of its own for a CLI that takes one.
            if let (Some(picked), Some(own)) = (&missing.new_session, &plain.new_session) {
                for word in plain.command.iter_mut().filter(|word| *word == own) {
                    word.clone_from(picked);
                }
                plain.new_session = missing.new_session.clone();
            }
            // One by one, so that a failure names what differs. None of it holds the credential.
            assert_eq!(missing.command, plain.command, "{name}");
            assert!(missing.env == plain.env, "{name}");
            assert_eq!(missing.files, plain.files, "{name}");
            assert_eq!(missing.notes, plain.notes, "{name}");
            assert!(missing == plain, "{name}, resumed: {resumed}");
            holds_no_tools(name, &missing);
        }
    }
    assert_eq!(starts, crate::catalog().clis().len());
    std::fs::remove_dir_all(&cwd).unwrap();
}

/// That nothing of Facade Framework's tools is left in `launch`, a launch of the CLI `name`.
fn holds_no_tools(name: &str, launch: &CommandLine) {
    assert!(!launch.uses_run_credential, "{name}");
    assert!(
        launch.entries.tools.is_none() && !launch.tools.given(),
        "{name}"
    );
    let files = launch.files.iter().map(|(_, text)| text);
    let texts = (launch.command.iter().chain(files)).chain(&launch.notes);
    for text in texts {
        for tools in [
            "facade-mcp",
            RUN_TOKEN,
            "facade MCP server",
            "Facade Framework tools",
        ] {
            assert!(!text.contains(tools), "{name} keeps {tools}: {text}");
        }
    }
}
