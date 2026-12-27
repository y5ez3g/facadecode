//! Shared tests for start prompts, launch notes, session reporting and how each CLI starts or
//! resumes without Facade Framework's tools.

use facade_drivers::catalog;
use facade_drivers::test_support::{
    Asked, PERSON, PERSON_OPTION, RUN_TOKEN, SessionReport, built_in, described_launches, report,
    resume, scratch, start, start_in_a_project, test_server, words,
};
use facade_kernel::rules::arguments::replayable;
use facade_kernel::rules::launch::{CommandLine, GivenTools};
use facade_kernel::rules::session::Capture;
use std::collections::BTreeMap;

/// START-64: each CLI gets its start prompt at the start, in the form its rule's `session.prompt`
/// says, and a resume leaves it out, also from saved words that still hold it, as an earlier
/// version saved them.
#[test]
fn a_resume_leaves_out_the_start_prompt_the_saved_words_hold() {
    use facade_kernel::rules::session::PromptWords;
    let prompt = "Fix the bug";
    let session = "96da4482-2bae-4a45-b193-a5664c19826b";
    for rule in catalog().clis() {
        if rule.profile().session.resume.is_none() {
            continue;
        }
        let input = &rule.profile().session.prompt;
        let given = match (input.words, input.options.first()) {
            (PromptWords::All, _) => words(&[prompt]),
            (PromptWords::AfterEnd, _) => words(&["--", prompt]),
            (PromptWords::None, Some(option)) => words(&[option, prompt]),
            (PromptWords::None, None) => continue,
        };
        let start = start(
            rule,
            &given,
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        );
        let cli = rule.name();
        assert!(
            start.command.iter().any(|word| word == prompt),
            "{cli}: {:?}",
            start.command
        );
        assert!(replayable(rule, &given).is_empty(), "{cli}");
        let resume = resume(
            rule,
            session,
            &given,
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        )
        .unwrap();
        assert!(
            !resume.command.iter().any(|word| word.contains(prompt)),
            "{cli}: {:?}",
            resume.command
        );
    }
}

/// The launch notes of every CLI that ships name its MCP server, the run's files and the variables
/// it sets, and hold neither the run's credential nor the person's words. Each CLI's own tests say
/// what else its notes describe.
#[test]
fn every_builtin_describes_the_launch_it_composes() {
    for cli in catalog().shipping() {
        for launch in described_launches(built_in(cli)) {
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

/// START-16. For each CLI with `session.capture` set to `session_start`, this test compares two
/// launches in the same project. It varies only the paths to the session file and the `facade`
/// program. The launches must differ in the command, environment, files or project entries. Each
/// driver has its own test for the resulting configuration.
#[test]
fn start_16_each_cli_that_reports_its_session_is_given_what_reports_it() {
    let root = scratch("session-report");
    let file = report().folder().join("other");
    let clis = catalog().clis().iter();
    let reporting: Vec<_> = clis
        .filter(|cli| cli.profile().session.capture == Capture::SessionStart)
        .map(|cli| cli.name())
        .collect();
    assert!(!reporting.is_empty());
    for cli in reporting {
        let other = SessionReport {
            facade: "/opt/other/facade",
            file: &file,
            ..report()
        };
        let [launch, other] =
            [report(), other].map(|report| start_in_a_project(&root, cli, &report));
        assert!(launch.captures, "{cli}: {launch:?}");
        assert!(
            launch.command != other.command
                || launch.env != other.env
                || launch.files != other.files
                || launch.entries != other.entries,
            "{cli} is given nothing for its session report"
        );
    }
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
    for cli in catalog().clis() {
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
                for word in &mut plain.command {
                    *word = word.replace(own, picked);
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
    assert_eq!(starts, catalog().clis().len());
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
