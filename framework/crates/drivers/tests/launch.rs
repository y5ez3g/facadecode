//! Shared tests for start prompts, launch warnings, session reporting and how each CLI starts or
//! resumes without Facade Framework's tools.

use facade_drivers::catalog;
use facade_drivers::test_support::{
    Asked, ID, LaunchPolicy, PERSON, RUN_TOKEN, SessionReport, built_in, contents, encoded_scripts,
    home_environment, project, report, resume, scratch, shared_texts, start, start_in_a_project,
    test_server, words, write,
};
use facade_kernel::interface::launch::{CommandLine, GivenTools};
use facade_kernel::interface::session::SESSION_FILE;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// START-64: each CLI gets its start prompt at the start, in the form its rule's `session.prompt`
/// says, and a resume leaves it out, also from saved words that still hold it, as an earlier
/// version saved them.
#[test]
fn a_resume_leaves_out_the_start_prompt_the_saved_words_hold() {
    let prompt = "Fix the bug";
    let session = "96da4482-2bae-4a45-b193-a5664c19826b";
    for rule in catalog().clis() {
        if rule.profile().session.resume.is_none() {
            continue;
        }
        let given = match rule.profile().session.prompt.as_deref() {
            None => words(&[prompt]),
            Some([option, ..]) => words(&[option, prompt]),
            Some([]) => continue,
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
        assert!(rule.replayable(&given).is_empty(), "{cli}");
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

/// START-19. When a CLI gets tools and session reporting, it starts and resumes without warnings.
/// The command keeps the person's option. Both checks apply with YOLO on or off and with or without
/// a person present.
#[test]
fn start_19_a_launch_that_gets_all_it_asks_for_has_no_warnings() {
    let root = scratch("no-warnings");
    let (cwd, home) = (root.join("project"), root.join("home"));
    for folder in [&cwd, &home] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let report = SessionReport {
        cwd: &cwd,
        ..report()
    };
    let server = test_server(&cwd, report.folder());
    let environment = home_environment(&home, &[]);
    let option = "--person-option=mine".to_owned();
    for cli in catalog().shipping() {
        for session in [None, Some(ID)] {
            for (unattended, yolo) in [(false, false), (false, true), (true, false), (true, true)] {
                let asked = Asked {
                    cli: built_in(cli),
                    resume: session,
                    words: std::slice::from_ref(&option),
                    session: Some(&report),
                    server: Some(&server),
                    env: &environment,
                    policy: LaunchPolicy {
                        unattended,
                        yolo: yolo.then_some(cwd.as_path()),
                    },
                };
                let launch = asked.compose(|| true).unwrap();
                let case = format!("{cli}, {session:?}, unattended {unattended}, YOLO {yolo}");
                assert!(launch.command.contains(&option), "{case}");
                // A resume can keep the agent profile saved with the session, which gets no tools.
                if session.is_some() && !launch.tools.given() {
                    continue;
                }
                assert!(launch.tools.given(), "{case}: {:?}", launch.tools);
                assert!(launch.captures, "{case}");
                assert_eq!(launch.warnings, [""; 0], "{case}");
            }
        }
    }
}

/// START-10. With YOLO off, an unattended launch gets word for word what an attended one gets:
/// the CLI keeps its own update settings, whoever starts it. Each launch's new session ID, where
/// its driver picks one, is blanked out before the comparison.
#[test]
fn yolo_off_unattended_and_attended_launches_are_the_same_word_for_word() {
    let root = scratch("yolo-off-unattended");
    let (cwd, home) = (root.join("project"), root.join("home"));
    for folder in [&cwd, &home] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let session = SessionReport {
        cwd: &cwd,
        ..report()
    };
    let server = test_server(&cwd, session.folder());
    let environment = home_environment(&home, &[]);
    let clean = |launch: &CommandLine| {
        let id = launch.new_session.as_deref();
        let blank = |text: &str| match id {
            Some(id) => text.replace(id, ""),
            None => text.to_owned(),
        };
        let variables = |env: &BTreeMap<String, String>| {
            env.iter()
                .map(|(name, value)| (blank(name), blank(value)))
                .collect::<BTreeMap<_, _>>()
        };
        (
            launch
                .command
                .iter()
                .map(|word| blank(word))
                .collect::<Vec<_>>(),
            (variables(&launch.env.own), variables(&launch.env.settings)),
            launch
                .files
                .iter()
                .map(|(path, text)| (blank(path), blank(text)))
                .collect::<Vec<_>>(),
        )
    };
    for cli in catalog().shipping() {
        let compose = |unattended: bool| {
            Asked {
                cli: built_in(cli),
                resume: None,
                words: &[],
                session: Some(&session),
                server: Some(&server),
                env: &environment,
                policy: LaunchPolicy {
                    unattended,
                    yolo: None,
                },
            }
            .compose(|| true)
            .unwrap()
        };
        assert_eq!(clean(&compose(true)), clean(&compose(false)), "{cli}");
    }
}

/// START-16. Compares two launches of each CLI in the same project, changing only the paths to the
/// session file and the `facade` program. The change must affect the command, the environment, the
/// run's files or the shared project entries. Each driver's own tests check the resulting
/// configuration.
#[test]
fn start_16_each_cli_that_reports_its_session_is_given_what_reports_it() {
    let root = scratch("session-report");
    let file = report().folder().join("other");
    for cli in catalog().clis().iter().map(|cli| cli.name()) {
        let facade = "/opt/other/facade";
        let other = SessionReport {
            facade,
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
                || shared_texts(cli, report().facade) != shared_texts(cli, facade),
            "{cli} is given nothing for its session report"
        );
    }
}

/// START-39. Runs of the same CLI in a project share any entries the first run adds. Starting a
/// second run and ending one of the two runs must leave every project file unchanged, byte for
/// byte. After the last run ends, the project must match its original contents. Calling `on_end`
/// again, as the daemon may do after a restart, must change nothing.
#[test]
fn start_39_each_cli_leaves_a_project_as_it_was_after_its_last_run_there() {
    let root = scratch("last-run");
    let folder = root.join("project");
    write(folder.join("notes.txt"), "mine");
    let (project, original) = (project(&folder), contents(&folder));
    for cli in catalog().clis() {
        for shared_tools in [false, true] {
            let case = format!("{}, shared tools: {shared_tools}", cli.name());
            assert_eq!(cli.on_start(&project, shared_tools), Ok(vec![]), "{case}");
            let shared = contents(&folder);
            cli.on_start(&project, shared_tools).unwrap();
            assert_eq!(contents(&folder), shared, "{case}: another run starts");
            cli.on_end(&project, 1).unwrap();
            assert_eq!(contents(&folder), shared, "{case}: another run remains");
            for _ in 0..2 {
                cli.on_end(&project, 0).unwrap();
                assert_eq!(contents(&folder), original, "{case}: no run remains");
            }
        }
    }
}

/// Checks that each CLI gets Facade Framework's tools and that the relay path appears where the
/// launch plan says it should. For a shared server, the test looks in the files the driver adds to
/// the project. Otherwise, it checks the run's command line, environment and files. The test starts
/// with an empty project and no user settings because a driver can reuse a server defined in the
/// person's own files.
#[test]
fn each_cli_holds_the_relay_s_command_where_its_launch_plan_says() {
    let root = scratch("relay-command");
    for cli in catalog().clis().iter().map(|cli| cli.name()) {
        let launch = start_in_a_project(&root, cli, &report());
        assert!(launch.tools.given(), "{cli}: {:?}", launch.tools);
        let texts = if launch.tools == GivenTools::Shared {
            shared_texts(cli, report().facade)
        } else {
            let variables = [launch.env.own, launch.env.settings].into_iter().flatten();
            let named = launch.files.into_iter().chain(variables);
            let texts = named.map(|(_, text)| text);
            texts.chain(launch.command).collect()
        };
        // On Windows, the relay path may appear inside an encoded PowerShell script.
        let scripts: Vec<_> = texts
            .iter()
            .flat_map(|text| encoded_scripts(text))
            .collect();
        let found = |text: &String| text.contains("/opt/facade-mcp");
        assert!(
            texts.iter().chain(&scripts).any(found),
            "{cli}: {:?}",
            launch.tools
        );
    }
}

/// Returns the name of the environment variable `cli` uses for its folder list and a value that
/// lists one folder for each run in `runs`.
fn listed(cli: &str, runs: &[PathBuf]) -> (String, String) {
    let folders = |name: &str| -> Vec<String> {
        let folders = runs.iter().map(|run| run.join(name));
        folders
            .map(|folder| folder.to_string_lossy().into_owned())
            .collect()
    };
    let (variable, list) = match cli {
        "copilot" => (
            "COPILOT_CUSTOM_INSTRUCTIONS_DIRS",
            folders("copilot-instructions").join(","),
        ),
        "opencode" => (
            "OPENCODE_CLI_CONFIG_CONTENT",
            json!({ "plugins": folders("facade-session") }).to_string(),
        ),
        _ => unreachable!("{cli} adds no folder to a list"),
    };
    (variable.into(), list)
}

/// Checks that both drivers keep exactly the paths built from `kept` when the child inherits the
/// paths built from `places`. Uses `runs` as the root of the daemon's run folders and sets
/// `FACADE_AGENT` to `agent` if supplied.
fn keeps(runs: &Path, agent: Option<&str>, places: &[PathBuf], kept: &[PathBuf]) {
    for cli in ["copilot", "opencode"] {
        let mut child = BTreeMap::from([listed(cli, places)]);
        child.extend(agent.map(|agent| ("FACADE_AGENT".to_owned(), agent.to_owned())));
        built_in(cli).leave_run(&mut child, runs);
        let (variable, list) = listed(cli, kept);
        assert_eq!(child.get(&variable), Some(&list), "{cli} from {agent:?}");
    }
}

/// Checks which folders a child launch removes (START-57). With `FACADE_AGENT` set, it removes only
/// folders for the named agent. Otherwise, it removes folders only for runs with a session file.
/// Paths that merely resemble run paths stay in the list.
#[test]
fn start_57_a_child_launch_drops_only_the_folders_of_the_run_it_comes_from() {
    let folder = scratch("child-folders");
    let runs = folder.join("runs");
    for run in ["a1/1f", "a2/2f", "../mine"] {
        write(runs.join(run).join(SESSION_FILE), "");
    }
    std::fs::create_dir(runs.join("a2/mine")).unwrap();
    let [ours, ended, other] = ["a1/1f", "a1/ended", "a2/2f"].map(|run| runs.join(run));
    let theirs = ["a2/mine", "a1/..", "../mine", "a1", "a1/1f/deeper"].map(|at| runs.join(at));
    let places = [&[ours, ended.clone(), other.clone()][..], &theirs].concat();
    keeps(
        &runs,
        Some("a1"),
        &places,
        &[&[other][..], &theirs].concat(),
    );
    keeps(&runs, None, &places, &[&[ended][..], &theirs].concat());
    keeps(&runs, Some("a3"), &places, &places);
}

/// Checks that a child launch keeps paths through symbolic links to agent or run folders. A
/// symbolic link to the Facade home does not prevent the driver from recognizing and removing a
/// run's path (START-57).
#[cfg(unix)]
#[test]
fn start_57_a_child_launch_follows_a_link_to_the_facade_home_only() {
    use std::os::unix::fs::symlink;
    let folder = scratch("child-links");
    let (home, alias) = (folder.join("home"), folder.join("alias"));
    let runs = home.join("runs");
    write(runs.join("a1/1f").join(SESSION_FILE), "");
    symlink(runs.join("a1"), runs.join("a2")).unwrap();
    symlink(runs.join("a1/1f"), runs.join("a1/2f")).unwrap();
    symlink(&home, &alias).unwrap();
    let links = [runs.join("a2/1f"), runs.join("a1/2f")];
    let places = [&[runs.join("a1/1f"), alias.join("runs/a1/1f")][..], &links].concat();
    for agent in [Some("a1"), None] {
        keeps(&runs, agent, &places, &links);
    }
    keeps(&runs, Some("a2"), &places, &places);
}

/// START-18. If `facade-mcp` is missing, each CLI starts and resumes with the same arguments,
/// files, permissions, environment variables and warnings as a run that did not request tools. The
/// result also explains why the tools are missing. A launch that is not given the tools keeps what
/// it has, and the relay is not looked for. Every CLI's start is given them.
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
                GivenTools::Injected | GivenTools::Shared => starts += usize::from(!resumed),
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
            assert_eq!(missing.warnings, plain.warnings, "{name}");
            assert!(missing == plain, "{name}, resumed: {resumed}");
            holds_no_tools(name, &missing);
        }
    }
    assert_eq!(starts, catalog().clis().len());
    std::fs::remove_dir_all(&cwd).unwrap();
}

/// That nothing of Facade Framework's tools is left in `launch`, a launch of the CLI `name`.
fn holds_no_tools(name: &str, launch: &CommandLine) {
    assert!(!launch.tools.given(), "{name}");
    let files = launch.files.iter().map(|(_, text)| text);
    let texts = (launch.command.iter().chain(files)).chain(&launch.warnings);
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
