//! What the tests in several CLIs' folders check alike, each of its own CLI.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use facade_base::model::error::Reason;
use facade_base::terminal::KeyRecord;
use facade_base::test_folder::TestFolder;
use facade_kernel::arguments::replayable;
use facade_kernel::catalog::{Catalog, Cli, Registration};
use facade_kernel::config::merge_settings;
use facade_kernel::entries::select;
use facade_kernel::environment::remove_run_environment;
use facade_kernel::launch::{CommandLine, GivenTools, LaunchOrigin, Run, plan};
use facade_kernel::mcp::{Relay, session_evidence};
use facade_kernel::session::resume_args;
use facade_kernel::typing::{self, LineBreakKey};
use serde_json::{Value, json};

use crate::composed::{LaunchPolicy, SessionReport, resume, start};
use crate::entries::entries;
use crate::launches::{
    PERSON, RUN_TOKEN, YOLO_FOLDER, cli as find, described_launches, home_environment, launch,
    launch_in, passed_settings, report, run_variables, scratch, words, write,
};

/// A session ID.
pub const ID: &str = "86da4482-2bae-4a45-b193-a5664c19826a";

/// START-64: that a resume of `cli` replays, of each start's words, the second of the pair.
pub fn replays(cli: &str, cases: &[(&[&str], &[&str])]) {
    for (given, kept) in cases {
        assert_eq!(replayable(find(cli), &words(given)), *kept, "{given:?}");
    }
}

/// Whether a launch of `cli` adds to an environment that holds `person`. What it adds comes out
/// again, and what the person set stays.
pub fn adds_to_environment(cli: &str, person: &[(&str, &str)]) -> bool {
    let mut set: BTreeMap<String, String> = person
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    set.extend(run_variables());
    let mut started = set.clone();
    started.extend(launch(cli, &[], person).env.own);
    let adds = started != set;
    remove_run_environment(find(cli), &mut started);
    assert_eq!(started, set);
    adds
}

/// That a child launch from the environment of a run of `cli` does not carry the run's credential.
pub fn a_child_has_no_run_token(cli: &str) {
    let mut env: BTreeMap<String, String> = run_variables().into_iter().collect();
    let kept = env.clone();
    env.insert("FACADE_RUN_TOKEN".into(), RUN_TOKEN.into());
    remove_run_environment(find(cli), &mut env);
    assert_eq!(env, kept);
}

/// That a person's start or resume of `cli` with YOLO adds `added` to its arguments and `settings`
/// to its settings, and nothing else.
pub fn yolo_adds(cli: &str, added: &[&str], settings: Option<Value>) {
    let rule = find(cli);
    let session = "019a2b3c-4d5e-4f60-8172-839405a6b7c8";
    let environment = BTreeMap::new();
    let yolo = LaunchPolicy {
        yolo: Some(Path::new(YOLO_FOLDER)),
        ..PERSON
    };
    let args = 1 + rule.profile().launch.args.len();
    let started = |policy| start(rule, &[], Some(&report()), None, &environment, policy);
    let off = started(PERSON);
    let on = without_yolo(started(yolo), args, &off, added, settings.as_ref());
    assert!(on == off, "{:?}", on.command);
    let at = args + resume_args(rule.profile(), session).unwrap().len();
    let resumed = |policy| {
        let report = report();
        resume(
            rule,
            session,
            &[],
            Some(&report),
            None,
            &environment,
            policy,
        )
        .unwrap()
    };
    let off = resumed(PERSON);
    let on = without_yolo(resumed(yolo), at, &off, added, settings.as_ref());
    assert!(on == off, "resumed: {:?}", on.command);
}

/// `on`, a launch with YOLO on, less what YOLO added at `at`: its arguments, which must be
/// `added`, and the settings it added to `off`'s, which must be `settings`.
fn without_yolo(
    mut on: CommandLine,
    at: usize,
    off: &CommandLine,
    added: &[&str],
    settings: Option<&Value>,
) -> CommandLine {
    assert_eq!(
        on.command.drain(at..at + added.len()).collect::<Vec<_>>(),
        added,
        "{:?}",
        on.command
    );
    if let Some(settings) = settings {
        let mut expected = passed_settings(off);
        merge_settings(&mut expected, settings);
        assert_eq!(passed_settings(&on), expected);
        let place = on
            .command
            .iter()
            .position(|word| word == "--settings")
            .unwrap();
        on.command[place + 1] = off.command[place + 1].clone();
        on.files = off.files.clone();
    }
    on.notes.clone_from(&off.notes);
    on
}

/// The notes on the fixed values, the configuration keys and the subcommand of a launch of `cli`
/// with no person present (SEC-23).
pub fn noted_values(cli: &str, yolo: bool, resumed: bool) -> Vec<String> {
    let policy = LaunchPolicy {
        unattended: true,
        yolo: yolo.then_some(Path::new(YOLO_FOLDER)),
        ..PERSON
    };
    let environment = BTreeMap::new();
    let report = report();
    let report = Some(&report);
    let launch = if resumed {
        let id = "0199c0de-0000-7000-8000-000000000001";
        resume(find(cli), id, &[], report, None, &environment, policy).unwrap()
    } else {
        start(find(cli), &[], report, None, &environment, policy)
    };
    let named = |note: &String| {
        note.starts_with("Set --") || note.contains(" with -c.") || note.contains("subcommand")
    };
    launch.notes.into_iter().filter(named).collect()
}

/// That a start and a resume of `cli` each note `fragment` once where `expected`, of whether the run
/// is unattended and whether YOLO is on, says so, and never elsewhere.
pub fn notes_native_effect(cli: &str, fragment: &str, expected: impl Fn(bool, bool) -> bool) {
    let home = TestFolder::new(&format!("launch-notes-native-effects-{cli}"));
    let report = SessionReport {
        cwd: &home,
        ..report()
    };
    let environment = home_environment(&home, &[]);
    for (origin, unattended, yolo) in [
        (LaunchOrigin::Person, false, Some(&*home)),
        (LaunchOrigin::Person, true, None),
        (LaunchOrigin::Person, true, Some(&*home)),
        (LaunchOrigin::Agent, true, Some(&*home)),
    ] {
        let policy = LaunchPolicy {
            origin,
            unattended,
            yolo,
        };
        let rule = find(cli);
        let id = "019a2b3c-4d5e-4f60-8172-839405a6b7c8";
        let started = start(rule, &[], Some(&report), None, &environment, policy);
        let resumed = resume(rule, id, &[], Some(&report), None, &environment, policy).unwrap();
        for launch in [started, resumed] {
            let count = (launch.notes.iter())
                .filter(|line| line.contains(fragment))
                .count();
            let expected = usize::from(expected(unattended, yolo.is_some()));
            assert_eq!(count, expected, "{:?}", launch.notes);
        }
    }
}

/// START-64: that a resume of `cli` leaves out of `saved`, an earlier start's words, the session they
/// chose, keeps `kept`, and names the recorded session once, with `resumed` and its ID.
pub fn resumes_the_recorded_session(cli: &str, saved: &[&str], resumed: &str, kept: &[&str]) {
    let session = "96da4482-2bae-4a45-b193-a5664c19826b";
    let saved = words(saved);
    let environment = BTreeMap::new();
    let report = report();
    let launch = resume(
        find(cli),
        session,
        &saved,
        Some(&report),
        None,
        &environment,
        PERSON,
    );
    let command = launch.unwrap().command;
    assert_eq!(command[1..3], [resumed, session], "{command:?}");
    assert_eq!(
        command.iter().filter(|word| *word == resumed).count(),
        1,
        "{command:?}"
    );
    assert!(!command.iter().any(|word| word == ID), "{command:?}");
    assert!(
        kept.is_empty() || command.windows(kept.len()).any(|at| at == kept),
        "{command:?}"
    );
}

/// The launches of [`described_launches`], each with `flag` among its arguments, the run's `file`
/// where one is named, and `notes` among what it says.
pub fn describes(cli: &str, flag: &str, file: Option<&str>, notes: &[&str]) -> Vec<CommandLine> {
    let launches = described_launches(find(cli));
    for launch in &launches {
        let said = launch.notes.join("\n");
        assert!(
            launch.command.iter().any(|arg| arg == flag
                || arg
                    .strip_prefix(flag)
                    .is_some_and(|tail| tail.starts_with('='))),
            "{flag}"
        );
        for note in notes {
            assert!(said.contains(note), "{note}: {said}");
        }
        if let Some(file) = file {
            assert!(launch.files.iter().any(|(name, _)| name == file), "{file}");
        }
    }
    launches
}

/// A `facade` entry of the person's own, for another server.
pub const MINE: &str = r#"{ "command": "mine", "args": [] }"#;

/// A `facade` entry that runs `facade-mcp`, which is Facade Framework's.
pub const FACADE_MCP: &str = r#"{ "command": "/usr/local/bin/facade-mcp", "args": [] }"#;

/// A configuration whose servers, under `key`, are `entry` as `facade`.
pub fn servers(key: &str, entry: &str) -> String {
    format!("{{ \"{key}\": {{ \"facade\": {entry} }} }}")
}

/// A person's home and a repository, with a launch folder in it, where a test writes configurations
/// with a `facade` server of the person's own.
pub struct OwnServer {
    cli: &'static str,
    pub root: TestFolder,
    pub home: PathBuf,
    pub repository: PathBuf,
    pub cwd: PathBuf,
}

impl OwnServer {
    pub fn new(cli: &'static str) -> Self {
        let root = scratch(&format!("ownserver-{cli}"));
        let (home, repository) = (root.join("home"), root.join("repository"));
        let cwd = repository.join("app");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(repository.join(".git")).unwrap();
        OwnServer {
            cli,
            root,
            home,
            repository,
            cwd,
        }
    }

    fn launch(&self, more: &[(&str, &str)]) -> CommandLine {
        let home = [("HOME", self.home.to_str().unwrap())];
        launch_in(&self.cwd, self.cli, &[], &[&home, more].concat())
    }

    /// That a run with `more` set is without the tools, and says `expected` is why.
    pub fn refused(&self, more: &[(&str, &str)], expected: &str) {
        let launch = self.launch(more);
        match &launch.tools {
            GivenTools::NotGiven(why) => assert!(
                why.replace('\\', "/")
                    .contains(&expected.replace('\\', "/"))
                    && why.ends_with("Facade Framework tools are unavailable for this run"),
                "{why}"
            ),
            other => panic!("given the tools beside {expected}: {other:?}"),
        }
        let tools = |word: &String| {
            word.contains("facade-mcp") || word.ends_with("facade-pi.mjs") || word == "--mcp-config"
        };
        assert!(!launch.command.iter().any(tools), "{:?}", launch.command);
        assert!(
            !launch.env.own.contains_key("OPENCODE_CONFIG_CONTENT"),
            "{:?}",
            launch.env.own.keys()
        );
    }

    /// That a run with `more` set is given the tools.
    pub fn given(&self, more: &[(&str, &str)]) {
        let tools = self.launch(more).tools;
        assert!(tools.given(), "{tools:?}");
    }

    /// Writes `text` to `file` in the home folder.
    pub fn write_home(&self, file: &str, text: &str) {
        write(self.home.join(file), text);
    }
}

/// That the native MCP client of `cli` proves session `id` by `key` in what it sends, whatever a
/// variable of another CLI's says.
pub fn native_mcp_evidence(cli: &str, key: &str, id: &str) {
    let env = BTreeMap::from([("CODEX_SESSION_ID".into(), ID.into())]);
    let native = find(cli);
    let matching = json!({ key: id });
    let other = json!({ key: "96da4482-2bae-4a45-b193-a5664c19826a" });
    assert!(session_evidence(native, id, &env, Some(&matching)));
    assert!(!session_evidence(native, id, &env, Some(&other)));
    assert!(!session_evidence(native, id, &env, None));
}

/// That `cli`, with nothing configured, runs the program of its own name on the PATH. Returns the
/// folder that holds the program.
pub fn runs_its_name_on_path(cli: &str) -> TestFolder {
    let folder = TestFolder::new(&format!("vendor-path-{cli}"));
    let path = folder.join(format!("{cli}{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&path, []).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
    }
    assert_eq!(program_on_path(cli, "{}", &folder), Ok(path));
    folder
}

/// The program that `cli` runs with the settings file `settings` and `folder` as the PATH, else why
/// there is none.
pub fn program_on_path(cli: &str, settings: &str, folder: &Path) -> Result<PathBuf, Reason> {
    let env = BTreeMap::from([("PATH".into(), folder.to_str().unwrap().into())]);
    let entries = entries(settings);
    let selected = select(&entries, cli, folder, &env).map_err(|error| error.data.reason)?;
    assert_eq!(selected.name, cli);
    (selected.resolve_program(folder, &env)).map_err(|error| error.data.reason)
}

/// The driver of `known`, for other JSON under the name `cli`.
pub fn registration(known: &str, cli: &'static str, json: &Value) -> Registration {
    let known = crate::REGISTRATIONS
        .iter()
        .find(|one| one.cli() == known)
        .unwrap();
    known.with(cli, json.to_string().leak())
}

/// Sets the field at `path` in the rule for `cli` to `value`, or removes it if `value` is `None`.
/// Returns the CLI built from the edited rule or the validation error.
pub fn edited(cli: &'static str, path: &str, value: Option<Value>) -> Result<&'static Cli, String> {
    let mut json = crate::rule_file(cli);
    let (parent, key) = path.rsplit_once('/').unwrap();
    let parent = json.pointer_mut(parent).unwrap().as_object_mut().unwrap();
    match value {
        Some(value) => parent.insert(key.into(), value),
        None => Some(parent.remove(key).unwrap()),
    };
    let catalog = Catalog::new(vec![registration(cli, cli, &json)].leak());
    catalog.get(cli).map(Option::unwrap).map_err(|error| {
        assert_eq!(error.cli, cli);
        error.problem
    })
}

/// On a Windows console, a line break in what is typed into `cli` goes as `key`, which `record`
/// writes.
pub fn breaks_lines_with(cli: &str, key: LineBreakKey, record: KeyRecord) {
    let known = find(cli);
    let console = &typing::rule(known).windows;
    assert_eq!(console.line_break, Some(key), "{cli}");
    assert!(console.records_above_bmp, "{cli}");
    let typing = typing::console(known, true).unwrap();
    assert_eq!(typing.line_break, Some(record), "{cli}");
    assert!(typing.records_above_bmp, "{cli}");
    assert_eq!(
        typing::console(known, false),
        None,
        "{cli}: elsewhere it reads the terminal's bytes"
    );
}

/// `cli` resumes session [`ID`] with `args`.
pub fn resumes_with(cli: &str, args: &[&str]) {
    assert_eq!(resume_args(find(cli).profile(), ID).unwrap(), args);
}

/// A hook's command names the CLI as it is registered, in the form its own JSON gives: the driver
/// of `known`, registered as `copied`, starts it with a text that holds `named`.
pub fn hooks_name_the_registered_cli(known: &str, named: &str) {
    let folder = TestFolder::new(&format!("rules-copied-driver-{known}"));
    let (run, project) = (folder.join("run"), folder.join("project"));
    std::fs::create_dir_all(&project).unwrap();
    let mut json = crate::rule_file(known);
    json["catalog"]["cli"] = "copied".into();
    json["session"]["windows"]["hook"] = "verbatim".into();
    let copied = Catalog::new(vec![registration(known, "copied", &json)].leak());
    let copied = Box::leak(Box::new(copied)).get("copied").unwrap().unwrap();
    let run = Run {
        cli: copied,
        words: &[],
        resume: None,
        origin: LaunchOrigin::Person,
        unattended: false,
        yolo: false,
        cwd: &project,
        folder: &run,
        env: &Default::default(),
        facade: "/opt/facade",
        session_file: Some(&run.join("session")),
        relay: Some(Relay {
            program: "/opt/facade-mcp",
            credential: "credential",
            agent: "a1",
            home: "/home/.facade",
            instructions: "Instructions",
        }),
    };
    let launch = plan(&run, || true).unwrap();
    let mut texts = launch.command;
    texts.extend(launch.files.into_iter().map(|(_, text)| text));
    if let Some(entry) = launch.entries.session {
        texts.extend(entry.add(&project.join(&entry.file), None).unwrap());
    }
    assert!(
        texts.iter().any(|text| text.contains(named)),
        "{known}: {texts:?}"
    );
}
