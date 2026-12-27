//! START-64: a start chooses its session with the CLI's own words. The CLI gets them unchanged, the
//! agent saves its words without that choice, and `facade resume` names the session the agent
//! recorded once, with the rule's resume arguments, for each built-in CLI. A record that holds the
//! choice, as an earlier version saved it, resumes the same way. A start prompt goes to the CLI at
//! the start and not at a resume.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use facade_scenarios::resume::KEEPS_WRITING;
use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

/// The session the start's words choose.
const CHOSEN: &str = "86da4482-2bae-4a45-b193-a5664c19826a";
/// The session the CLI reports, as after a fork or `--continue`.
const REPORTED: &str = "96da4482-2bae-4a45-b193-a5664c19826b";
/// A start prompt.
const PROMPT: &str = "Fix the bug";

/// A home whose entry for one CLI runs the test CLI, which writes each launch's arguments to a file.
struct Run {
    home: TestHome,
    args: PathBuf,
}

impl Run {
    /// Has `cli` run `program`, the test CLI, in `home`.
    fn of(home: TestHome, cli: &str, program: &Path) -> Run {
        let entry = json!({ "clis": { cli: { "type": cli, "program": program } } });
        std::fs::write(home.path.join("facade.json"), entry.to_string()).unwrap();
        Run {
            args: home.folder().join("launch.args"),
            home,
        }
    }

    /// Starts `cli` as `worker` with `words`; the CLI got them unchanged, among its arguments.
    fn start(cli: &str, words: &[&str]) -> (Run, Vec<String>) {
        let home = TestHome::new(&format!("own-{cli}"));
        let run = Run::of(home, cli, &test_binaries().fakecli);
        let started = run.starts(cli, words);
        (run, started)
    }

    fn starts(&self, cli: &str, words: &[&str]) -> Vec<String> {
        let mut start = vec!["start", "-d", "--name", "worker", cli];
        start.extend_from_slice(words);
        self.facade(&start);
        let started = self.launched();
        assert!(
            words.is_empty() || started.windows(words.len()).any(|at| at == words),
            "{started:?}"
        );
        started
    }

    fn facade(&self, args: &[&str]) {
        let output = self.output(args);
        assert!(
            output.status.success(),
            "facade {args:?}: {}{}",
            stdout(&output),
            stderr(&output)
        );
    }

    fn output(&self, args: &[&str]) -> Output {
        self.home
            .command(&test_binaries().facade)
            .env("FAKECLI_ARGS", &self.args)
            .envs([KEEPS_WRITING])
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    /// The arguments of the latest launch; the file goes, for the next one. OpenCode's version
    /// probe runs the program with `--version` before a start: those are not a launch's. The file
    /// is renamed before it is read, so that a launch that writes it meanwhile keeps its own.
    fn launched(&self) -> Vec<String> {
        let taken = self.args.with_extension("taken");
        let mut args: Option<Vec<String>> = None;
        assert!(
            wait_until(LOADED_TIMEOUT, || {
                if std::fs::rename(&self.args, &taken).is_err() {
                    return false;
                }
                args = std::fs::read_to_string(&taken)
                    .ok()
                    .and_then(|text| facade_scenarios::serde_json::from_str(&text).ok())
                    .filter(|args: &Vec<String>| !args.starts_with(&["--version".into()]));
                args.is_some()
            }),
            "the test CLI did not start: {}",
            self.home.daemon_log()
        );
        args.unwrap()
    }

    /// Reports `session` as the CLI's session-start hook does, into the run's session file.
    fn report(&self, session: &str) {
        self.hook(session, None);
        self.records(session);
    }

    /// Runs the session-start hook with `session`, which the CLI keeps in `saved_in` if given.
    fn hook(&self, session: &str, saved_in: Option<&std::path::Path>) {
        let runs = self.home.path.join("framework/runs/a1");
        let run = std::fs::read_dir(&runs).unwrap().next().unwrap().unwrap();
        let mut hook = self
            .home
            .command(&test_binaries().facade)
            .args(["hook", "session-start"])
            .arg(run.path().join("session"))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let input = json!({
            "hook_event_name": "SessionStart", "session_id": session, "transcript_path": saved_in,
        });
        hook.stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes())
            .unwrap();
        assert!(hook.wait().unwrap().success());
    }

    fn records(&self, session: &str) {
        assert!(
            wait_until(secs(30), || self.agent()["session"] == session),
            "{}",
            self.agent()
        );
    }

    fn agent(&self) -> Value {
        self.home.agent_from_watch("worker").unwrap_or_default()
    }

    /// Stops the agent and resumes it. It saved `kept` of its words, and the resume runs the rule's
    /// `resume` arguments, which name `session` once, then `kept`, with nothing of the choice.
    /// Returns the resume's arguments.
    fn resumes(&self, kept: &[&str], session: &str, resume: &[&str]) -> Vec<String> {
        assert_eq!(self.agent()["args"], json!(kept), "{}", self.agent());
        let resumed = self.stopped_and_resumed();
        let at = resumed
            .windows(resume.len())
            .position(|at| at == resume)
            .unwrap_or_else(|| panic!("{resume:?} in {resumed:?}"));
        assert_eq!(
            resumed.iter().filter(|word| word.contains(session)).count(),
            1,
            "{resumed:?}"
        );
        if session != CHOSEN {
            assert!(
                !resumed.iter().any(|word| word.contains(CHOSEN)),
                "{resumed:?}"
            );
        }
        assert!(
            kept.is_empty() || resumed[at..].windows(kept.len()).any(|words| words == kept),
            "{kept:?} after {resume:?} in {resumed:?}"
        );
        resumed
    }

    /// Saves `session` with a first message, as `cli` does. Qoder keeps its sessions as Claude Code
    /// does, in a folder of its own.
    fn saves_session(&self, cli: &str, session: &str) {
        if cli == "copilot" {
            return self.saves_copilot_session(session);
        }
        self.home.save_claude_session(session, PROMPT);
        if cli == "qoder" {
            let user = self.home.user_home();
            let _ = std::fs::remove_dir_all(user.join(".qoder/projects"));
            std::fs::create_dir_all(user.join(".qoder")).unwrap();
            std::fs::rename(user.join(".claude/projects"), user.join(".qoder/projects")).unwrap();
        }
    }

    /// Saves `session` as Copilot does, which resumes only a session it saved (START-51).
    fn saves_copilot_session(&self, session: &str) {
        let saved = self
            .home
            .user_home()
            .join(".copilot/session-state")
            .join(session);
        std::fs::create_dir_all(&saved).unwrap();
        let cwd = facade_base::files::real_path(&self.home.project).unwrap();
        let workspace = format!("id: {session}\ncwd: {}\n", cwd.display());
        std::fs::write(saved.join("workspace.yaml"), workspace).unwrap();
        let message = json!({
            "type": "user.message", "id": "e1", "timestamp": "2026-12-04T00:00:00Z", "parentId": null,
            "data": { "content": "Hello" },
        });
        std::fs::write(saved.join("events.jsonl"), format!("{message}\n")).unwrap();
    }

    fn stopped_and_resumed(&self) -> Vec<String> {
        self.facade(&["stop", "worker"]);
        self.home.wait_for_agent_end("worker");
        self.facade(&["resume", "-d", "worker"]);
        self.launched()
    }
}

/// The session ID that `args` give a new session, in either way of writing an option's value.
fn given_session(args: &[String]) -> String {
    let glued = args
        .iter()
        .find_map(|word| word.strip_prefix("--session-id="));
    glued
        .or_else(|| option_value(args, "--session-id"))
        .unwrap_or_else(|| panic!("no session ID in {args:?}"))
        .to_owned()
}

/// LIFE-48: a start that chooses no session records the ID Facade Framework gives the CLI, and a
/// resume uses it though no hook ever reported one. A report during the run, as after `/clear`,
/// takes its place.
#[test]
fn life_48_a_new_session_resumes_without_a_report_from_its_cli() {
    for cli in ["claude", "copilot", "qoder"] {
        // Copilot takes both options with the value glued on.
        let resume = |session: &str| match cli {
            "copilot" => vec![format!("--resume={session}")],
            _ => vec!["--resume".to_owned(), session.to_owned()],
        };
        let resumes = |run: &Run, session: &str| {
            let words = resume(session);
            let words: Vec<_> = words.iter().map(String::as_str).collect();
            run.resumes(&[], session, &words);
        };
        let (run, started) = Run::start(cli, &[]);
        let session = given_session(&started);
        run.records(&session);
        run.saves_session(cli, &session);
        resumes(&run, &session);
        run.report(REPORTED);
        run.saves_session(cli, REPORTED);
        resumes(&run, REPORTED);
    }
}

/// LIFE-24: a run of these CLIs that ended before its first message has no conversation to resume,
/// so a resume starts a new session with an ID of its own: where no hook reported the session, and
/// where one named the file the CLI had yet to write.
#[test]
fn life_24_a_resume_of_a_conversation_that_never_began_starts_a_new_session() {
    for cli in ["claude", "copilot", "qoder"] {
        let (run, started) = Run::start(cli, &[]);
        let mut session = given_session(&started);
        run.records(&session);
        let file = run.home.folder().join("not-written.jsonl");
        for report in [false, true] {
            if report {
                run.hook(&session, Some(&file));
                assert!(
                    wait_until(secs(30), || run.agent()["session"].is_null()),
                    "{}",
                    run.agent()
                );
            }
            let resumed = run.stopped_and_resumed();
            assert!(
                !resumed
                    .iter()
                    .any(|word| word.contains("--resume") || word.contains(&session)),
                "{cli}: {resumed:?}"
            );
            session = given_session(&resumed);
            run.records(&session);
        }
    }
}

#[test]
fn claude_resumes_after_its_own_resume_and_fork() {
    let (run, _) = Run::start(
        "claude",
        &["--resume", CHOSEN, "--fork-session", "--model", "opus"],
    );
    run.report(REPORTED);
    run.resumes(&["--model", "opus"], REPORTED, &["--resume", REPORTED]);
}

#[test]
fn codex_resumes_after_its_own_resume_subcommand() {
    let (run, _) = Run::start("codex", &["-m", "gpt-5", "resume", CHOSEN]);
    run.report(REPORTED);
    run.resumes(&["-m", "gpt-5"], REPORTED, &["resume", REPORTED]);
}

/// An option that takes no value before the subcommand stays, and the subcommand and its session
/// go: one the rule lists, and one it does not, as a later version of the CLI may add.
#[test]
fn codex_resumes_after_its_own_resume_subcommand_behind_an_option_without_a_value() {
    let (run, _) = Run::start("codex", &["--no-alt-screen", "resume", CHOSEN]);
    run.report(REPORTED);
    run.resumes(&["--no-alt-screen"], REPORTED, &["resume", REPORTED]);
}

#[test]
fn muse_resumes_after_its_own_resume_subcommand_behind_an_option_it_does_not_list() {
    let (run, _) = Run::start("muse", &["--a-later-flag", "resume", CHOSEN]);
    run.report(REPORTED);
    run.resumes(&["--a-later-flag"], REPORTED, &["resume", REPORTED]);
}

/// A start prompt as the words that are no option's, as Codex takes it, reaches the CLI at the
/// start and not at the resume.
#[test]
fn codex_gets_its_start_prompt_at_the_start_only() {
    let (run, _) = Run::start("codex", &["-m", "gpt-5", PROMPT]);
    run.report(REPORTED);
    let resumed = run.resumes(&["-m", "gpt-5"], REPORTED, &["resume", REPORTED]);
    assert!(
        !resumed.iter().any(|word| word.contains(PROMPT)),
        "{resumed:?}"
    );
}

/// A start prompt as an option's value, as OpenCode takes it, reaches the CLI at the start and not
/// at the resume.
#[test]
fn opencode_gets_its_start_prompt_at_the_start_only() {
    let (run, _) = Run::start("opencode", &["--prompt", PROMPT]);
    run.report(REPORTED);
    let resumed = run.resumes(&[], REPORTED, &["--session", REPORTED]);
    assert!(
        !resumed.iter().any(|word| word.contains(PROMPT)),
        "{resumed:?}"
    );
}

#[test]
fn antigravity_resumes_after_its_own_resume_option() {
    let (run, _) = Run::start("agy", &["--resume", CHOSEN]);
    run.report(REPORTED);
    run.resumes(&[], REPORTED, &["--conversation", REPORTED]);
}

#[test]
fn muse_resumes_after_its_own_resume_subcommand() {
    let (run, _) = Run::start("muse", &["resume", "--last"]);
    run.report(REPORTED);
    run.resumes(&[], REPORTED, &["resume", REPORTED]);
}

#[test]
fn opencode_resumes_after_its_own_session_option() {
    let (run, _) = Run::start("opencode", &["--session", CHOSEN]);
    run.report(REPORTED);
    run.resumes(&[], REPORTED, &["--session", REPORTED]);
}

/// Pi's `--continue` takes no value: the option after it stays.
#[test]
fn pi_resumes_after_its_own_continue() {
    let (run, _) = Run::start("pi", &["--continue", "--thinking", "high"]);
    run.report(REPORTED);
    run.resumes(&["--thinking", "high"], REPORTED, &["--session", REPORTED]);
}

#[test]
fn oh_my_pi_resumes_after_its_own_resume_option() {
    let (run, _) = Run::start("omp", &["-r", CHOSEN]);
    run.report(REPORTED);
    run.resumes(&[], REPORTED, &["--session", REPORTED]);
}

#[test]
fn copilot_resumes_after_its_own_resume_option() {
    let (run, _) = Run::start("copilot", &[&format!("--resume={CHOSEN}")]);
    run.report(REPORTED);
    run.saves_copilot_session(REPORTED);
    run.resumes(&[], REPORTED, &[&format!("--resume={REPORTED}")]);
}

#[test]
fn devin_resumes_after_its_own_resume_option() {
    let (run, _) = Run::start("devin", &["-r", CHOSEN]);
    run.report(REPORTED);
    run.resumes(&[], REPORTED, &["--resume", REPORTED]);
}

/// LIFE-48: Grok Build's session is the one its words name, given no `-s` of Facade's.
#[test]
fn grok_records_and_resumes_the_session_its_words_name() {
    let (run, started) = Run::start("grok", &["--resume", CHOSEN]);
    assert!(!started.iter().any(|word| word == "-s"), "{started:?}");
    run.records(CHOSEN);
    let cwd = facade_base::files::real_path(&run.home.project).unwrap();
    save_grok_session(&run.home.user_home(), CHOSEN, &cwd, None, true);
    run.resumes(&[], CHOSEN, &["--resume", CHOSEN]);
}

/// LIFE-48: a Grok Build start that goes on with a session it does not name is refused before the
/// CLI runs, with what to do instead.
#[test]
fn grok_refuses_a_start_that_does_not_name_its_session() {
    let home = TestHome::new("own-grok-refused");
    let clis: serde_json::Map<_, _> = facade_drivers::catalog()
        .clis()
        .iter()
        .map(|cli| (cli.name().to_owned(), json!({ "enabled": false })))
        .collect();
    let mut entry = json!({ "clis": clis });
    entry["clis"]["grok"] = json!({ "type": "grok", "program": test_binaries().fakecli });
    std::fs::write(home.path.join("facade.json"), entry.to_string()).unwrap();
    let args = home.folder().join("launch.args");
    let output = home
        .command(&test_binaries().facade)
        .env("FAKECLI_ARGS", &args)
        .args(["start", "-d", "--name", "worker", "grok", "--continue"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success(), "{}", stdout(&output));
    assert_eq!(
        stderr(&output),
        "Error: Grok Build does not report which session --continue opens, so Facade Framework \
         could not resume this agent.\n  Tip: Use '--resume <session ID>' to name the session, or \
         run 'facade resume' to choose a saved session.\n"
    );
    assert!(!args.exists());
}

#[test]
fn kiro_resumes_after_its_own_resume_id() {
    let (run, _) = Run::start("kiro-cli", &["--resume-id", CHOSEN]);
    run.report(REPORTED);
    run.resumes(&[], REPORTED, &["--resume-id", REPORTED]);
}

#[test]
fn qoder_resumes_after_its_own_continue_and_fork() {
    let (run, _) = Run::start("qoder", &["--continue", "--fork-session"]);
    run.report(REPORTED);
    run.resumes(&[], REPORTED, &["--resume", REPORTED]);
}

/// A record that holds Codex's own `resume <id>`, as Facade Framework 0.0.4 saved it, resumes the
/// session the agent recorded, once.
#[test]
fn a_record_saved_with_the_choice_resumes_the_recorded_session_once() {
    let (run, _) = Run::start("codex", &["-m", "gpt-5"]);
    run.report(REPORTED);
    run.facade(&["stop", "worker"]);
    run.home.wait_for_agent_end("worker");
    let saved =
        json!({ "args": ["-m", "gpt-5", "resume", CHOSEN], "model": "gpt-5", "effort": null });
    let store = rusqlite::Connection::open(run.home.path.join("framework/facade.db")).unwrap();
    store
        .busy_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    let changed = store
        .execute(
            "UPDATE agents SET launch_options = ?1 WHERE agent_id = 'a1'",
            [saved.to_string()],
        )
        .unwrap();
    assert_eq!(changed, 1);
    run.facade(&["resume", "-d", "worker"]);
    let resumed = run.launched();
    assert!(
        resumed.windows(2).any(|at| at == ["resume", REPORTED]),
        "{resumed:?}"
    );
    assert_eq!(
        resumed.iter().filter(|word| *word == "resume").count(),
        1,
        "{resumed:?}"
    );
    assert!(!resumed.iter().any(|word| word == CHOSEN), "{resumed:?}");
    assert!(
        resumed.windows(2).any(|at| at == ["-m", "gpt-5"]),
        "{resumed:?}"
    );
}

/// LIFE-48: shared native hooks select their own concurrent run, reject a nested CLI and resume B.
#[test]
fn grok_resumes_the_session_selected_by_its_attributed_native_hook() {
    let home = TestHome::new("own-grok-switch");
    let clis: serde_json::Map<_, _> = facade_drivers::catalog()
        .clis()
        .iter()
        .map(|cli| (cli.name().to_owned(), json!({ "enabled": false })))
        .collect();
    let mut settings = json!({ "clis": clis });
    settings["clis"]["grok"] = json!({
        "type": "grok", "program": test_binaries().fakecli,
        "env": { "FAKECLI_LOOK": "grok", "FAKECLI_GROK_START_MS": "0" },
    });
    std::fs::write(home.path.join("facade.json"), settings.to_string()).unwrap();
    let run = Run {
        args: home.folder().join("launch.args"),
        home,
    };
    run.facade(&["start", "-d", "--name", "worker", "grok", "-s", CHOSEN]);
    run.launched();
    run.records(CHOSEN);
    run.facade(&["start", "-d", "--name", "other", "grok"]);
    run.launched();
    // The launch is not the report: its session is read once it is there.
    let session_of_other = || run.home.agent_from_watch("other").unwrap()["session"].clone();
    assert!(wait_until(secs(30), || !session_of_other().is_null()));
    let other_session = session_of_other();
    let hook_file = run.home.project.join(".grok/hooks/facade.json");
    assert!(hook_file.is_file());

    type_raw(
        &mut connect(&run.home),
        "worker",
        &format!("/session {REPORTED}\r"),
    );
    assert!(wait_for_screen_text(
        &run.home,
        "worker",
        &format!("session {REPORTED}")
    ));
    type_raw(&mut connect(&run.home), "worker", "conversation B\r");
    run.records(REPORTED);
    assert_eq!(session_of_other(), other_session);

    // Give the nested report a saved session so rejection cannot be explained by an unsaved ID.
    let nested = "a6da4482-2bae-4a45-b193-a5664c19826c";
    let cwd = facade_base::files::real_path(&run.home.project).unwrap();
    save_grok_session(&run.home.user_home(), nested, &cwd, None, true);
    let session_file = std::fs::read_dir(run.home.path.join("framework/runs/a1"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("session");
    let before = std::fs::read(&session_file).unwrap();
    type_raw(
        &mut connect(&run.home),
        "worker",
        &format!("/fake nested-session {nested}\r"),
    );
    assert!(wait_for_screen_text(
        &run.home,
        "worker",
        "nested session hook finished"
    ));
    assert_eq!(std::fs::read(&session_file).unwrap(), before);
    assert_eq!(run.agent()["session"], REPORTED);

    run.facade(&["stop", "worker"]);
    run.home.wait_for_agent_end("worker");
    assert!(hook_file.is_file(), "the other run still holds the hook");
    run.facade(&["stop", "other"]);
    run.home.wait_for_agent_end("other");
    assert!(wait_until(secs(10), || !hook_file.exists()));
    run.facade(&["resume", "-d", "worker"]);
    let resumed = run.launched();
    assert!(
        resumed
            .windows(2)
            .any(|words| words == ["--resume", REPORTED])
    );
    assert!(wait_for_screen_text(
        &run.home,
        "worker",
        &format!("session {REPORTED}")
    ));
    run.records(REPORTED);
}

/// How a launch refuses the OpenCode that [`install_opencode`] puts in place as version 1.19.6.
const TOO_OLD: &str = "Error: OpenCode 1.19.6 is not supported. Facade Framework requires OpenCode \
                       2.x or later. If installed through npm, please run npm uninstall -g \
                       opencode-ai, then npm install -g @opencode/cli.\n";

/// Puts OpenCode `version` into `home`'s folder as npm installs it, with a `package.json` that says
/// the version. Returns its program, the test CLI.
fn install_opencode(home: &TestHome, version: &str) -> PathBuf {
    let folder = home.folder().join("opencode");
    let program = folder.join(format!("opencode{}", std::env::consts::EXE_SUFFIX));
    if !program.exists() {
        std::fs::create_dir_all(&folder).unwrap();
        copy_executable(&test_binaries().fakecli, &program);
    }
    let package = json!({ "name": "opencode-ai", "version": version });
    std::fs::write(folder.join("package.json"), package.to_string()).unwrap();
    program
}

/// START-68, LIFE-24: a resume refuses a CLI that became too old since the start, and leaves the
/// agent as it ended. With a supported version again, the agent resumes.
#[test]
fn start_68_life_24_a_resume_refuses_a_cli_that_became_too_old() {
    let home = TestHome::new("own-too-old");
    let program = install_opencode(&home, "2.1.4");
    let run = Run::of(home, "opencode", &program);
    run.starts("opencode", &[]);
    run.report(REPORTED);
    run.facade(&["stop", "worker"]);
    run.home.wait_for_agent_end("worker");
    let ended = run.agent();
    install_opencode(&run.home, "1.19.6");
    let refused = run.output(&["resume", "-d", "worker"]);
    assert!(!refused.status.success(), "{}", stdout(&refused));
    assert!(
        stderr(&refused).starts_with(TOO_OLD),
        "{}",
        stderr(&refused)
    );
    assert_eq!(run.agent(), ended);
    install_opencode(&run.home, "2.1.4");
    run.facade(&["resume", "-d", "worker"]);
    let resumed = run.launched();
    let session = ["--session", REPORTED];
    assert!(resumed.windows(2).any(|at| at == session), "{resumed:?}");
}

/// START-68, LIFE-27: a saved session that opens as a new agent needs a supported CLI as any start
/// does, and the refusal comes before the agent has a number.
#[test]
fn start_68_life_27_a_saved_session_is_refused_a_cli_that_is_too_old() {
    const SAVED: &str = "ses_1F2e3D";
    let home = TestHome::new("own-saved-too-old");
    let program = install_opencode(&home, "1.19.6");
    let run = Run::of(home, "opencode", &program);
    let folder = run.home.user_home().join(".local/share/opencode");
    std::fs::create_dir_all(&folder).unwrap();
    let project = facade_base::files::real_path(&run.home.project).unwrap();
    let sessions = rusqlite::Connection::open(folder.join("opencode.db")).unwrap();
    let table = "CREATE TABLE session (id, parent_id, directory, title, time_updated)";
    sessions.execute(table, []).unwrap();
    let row = "INSERT INTO session VALUES (?, NULL, ?, 'Fix the bug', 1)";
    let values = [SAVED, project.to_str().unwrap()];
    sessions.execute(row, values).unwrap();
    drop(sessions);
    let refused = run.output(&["resume", "-d", SAVED]);
    assert!(!refused.status.success(), "{}", stdout(&refused));
    assert!(
        stderr(&refused).starts_with(TOO_OLD),
        "{}",
        stderr(&refused)
    );
    assert!(run.home.agents().is_empty(), "{:?}", run.home.agents());
    install_opencode(&run.home, "2.1.4");
    run.facade(&["resume", "-d", SAVED]);
    let resumed = run.launched();
    let session = ["--session", SAVED];
    assert!(resumed.windows(2).any(|at| at == session), "{resumed:?}");
    let agents = run.home.agents();
    assert_eq!(agents.len(), 1, "{agents:?}");
    assert_eq!(agents[0]["reference"]["agent_id"], "a1", "{agents:?}");
}
