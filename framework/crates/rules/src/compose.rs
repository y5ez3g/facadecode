//! The command line that starts or resumes a run's CLI, put together in order from the rule's own
//! arguments, YOLO's, what gives the CLI Facade Framework's tools and has it report its session, and the
//! person's words.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use facade_base::model::error::ErrorBody;
use facade_base::start::StartCommand;
use serde_json::json;

use crate::formats::merge_settings;
use crate::wiring::{self, Hooked, MergedSettings, MuseEffort, SessionReport, Tools, Wiring};
use crate::{ManagedServer, Rule};

mod launch_notes;
use launch_notes::Notes;

/// Who requested this launch, including a launch that reopens a native session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchOrigin {
    Person,
    Agent,
}

/// The initiating origin and the destination's YOLO setting for this run.
#[derive(Clone, Copy, Debug)]
pub struct LaunchPolicy<'a> {
    pub origin: LaunchOrigin,
    /// An MCP start or a detached Shell start or resume.
    pub unattended: bool,
    /// The launch folder when YOLO is enabled.
    pub yolo: Option<&'a Path>,
}

impl<'a> LaunchPolicy<'a> {
    /// The folder when Facade Framework may handle startup trust for this run.
    pub fn startup_folder(self) -> Option<&'a Path> {
        self.yolo.filter(|_| self.unattended)
    }
}

/// The command line of a run's CLI.
#[derive(PartialEq, Eq)]
pub struct CommandLine {
    /// The program, then its arguments.
    pub command: Vec<String>,
    /// Variables for session reporting and Facade Framework's tools.
    pub env: Vec<(String, String)>,
    /// Run-local updater and startup settings. Their changes are undone on inheritance.
    pub launch_env: BTreeMap<String, String>,
    /// The CLI reports its session to the run's session file.
    pub captures: bool,
    /// The session a CLI whose session is captured at launch starts in: the ID Facade Framework
    /// picked and gave it, or the one the person's words name. The run's session file records it
    /// from the start.
    pub new_session: Option<String>,
    /// The files the run's folder holds for the CLI: each name and its text.
    pub files: Vec<(String, String)>,
    /// Antigravity's plugin files, each name and its text, which [`crate::isolate_agy_plugin`] puts
    /// in the run's private folder.
    pub plugin: Vec<(String, String)>,
    /// The `facade` server the runs in the folder the CLI starts in share in a project file,
    /// which holds no run's identity.
    pub project_entry: Option<wiring::ProjectEntry>,
    /// A shared native session hook, independent of whether the MCP entry could be supplied.
    pub session_entry: Option<wiring::ProjectEntry>,
    /// How the CLI was given Facade Framework's tools.
    pub tools: Tools,
    /// A configuration file that names a Facade server, for connection diagnostics.
    pub tools_config: Option<PathBuf>,
    /// Visible descriptions of the changes the rule made for this launch.
    pub launch_notes: Vec<String>,
    /// Configuration warnings also written to the daemon log.
    pub launch_warnings: Vec<String>,
    /// Whether the requested Muse effort can be used before starting the CLI.
    pub muse_effort: MuseEffort,
    /// The run's credential is present in the relay configuration this command will load.
    pub uses_run_credential: bool,
}

/// Rule-specific launch validation after resolving the executable and its final arguments.
pub struct LaunchChecks {
    #[cfg(windows)]
    muse_effort: MuseEffort,
    #[cfg(windows)]
    origin: LaunchOrigin,
}

impl CommandLine {
    /// Checks the composed settings before the daemon stages any launch files.
    pub fn launch_checks(&self, origin: LaunchOrigin) -> Result<LaunchChecks, ErrorBody> {
        if !matches!(
            self.muse_effort,
            MuseEffort::Unchanged | MuseEffort::Applied
        ) {
            return Err(wiring::muse_effort_error(self.muse_effort, origin));
        }
        Ok(LaunchChecks {
            #[cfg(windows)]
            muse_effort: self.muse_effort,
            #[cfg(windows)]
            origin,
        })
    }

    /// Directory links the run's folder holds before its overlay files are written, as
    /// `(path relative to the run folder, target folder)` (START-67, SEC-48). `environment` is the
    /// environment before this command's variables were applied.
    pub fn links(&self, environment: &BTreeMap<String, String>) -> Vec<(String, PathBuf)> {
        if self.env.iter().any(|(name, _)| name == "KIMI_CODE_HOME") {
            wiring::kimi_directory_links(environment)
        } else {
            Vec::new()
        }
    }
}

impl LaunchChecks {
    /// ARCH-6. Applies CLI constraints to the resolved command using Base's platform checks.
    pub fn check_program(
        self,
        rule: &Rule,
        launch: &StartCommand<String>,
        env: &BTreeMap<String, String>,
    ) -> Result<(), ErrorBody> {
        #[cfg(windows)]
        if rule.cli == "muse" {
            return wiring::check_muse_launch(launch, env, self.muse_effort, self.origin);
        }
        #[cfg(not(windows))]
        let _ = (rule, launch, env);
        Ok(())
    }
}

impl fmt::Debug for CommandLine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The run's credential can be in its arguments, environment, or file contents.
        formatter
            .debug_struct("CommandLine")
            .field("captures", &self.captures)
            .field("uses_run_credential", &self.uses_run_credential)
            .finish_non_exhaustive()
    }
}

/// The command line that starts `rule`'s CLI, in order: the program, the rule's arguments, YOLO's,
/// the arguments that give Facade Framework's tools, those that carry what the tools and YOLO add to the
/// CLI's own settings, those that have the CLI report its session, then the person's `words`.
///
/// An option of the tools' that takes every value up to the next option never comes right before
/// the person's words, which it would take as its own: options that take one value each follow it,
/// or else it goes after the person's words, before a `--` of theirs.
///
/// `session` is where the CLI reports its session. `None` skips session reporting.
/// `server` is the managed MCP server for the run. `None` starts without the tools.
/// `policy` gives the launch origin and whether the destination has YOLO on.
/// `environment` is the CLI's own environment.
pub fn start_managed_launch_command(
    rule: &Rule,
    words: &[String],
    session: Option<&SessionReport<'_>>,
    server: Option<&ManagedServer<'_>>,
    environment: &BTreeMap<String, String>,
    policy: LaunchPolicy<'_>,
) -> CommandLine {
    let mut notes = Notes::new(rule, environment, policy);
    let (mut wiring, launch_env, tools, uses_run_credential) =
        wire(rule, words, server, environment, policy, None);
    let reports = wiring::report_session(&rule.cli, &mut wiring, session, server);
    let hooked = hook(rule, words, session, &wiring, environment);
    let mut command = rule_args(rule, policy.yolo);
    let new_session = session.and_then(|_| new_session(rule, words));
    if let Some((_, args)) = &new_session {
        command.extend(args.iter().cloned());
    }
    let (hook_args, rest) = (hooked.args, hooked.rest);
    notes.arguments(&command[1..]);
    notes.arguments(&hook_args);
    let hook_settings = !hook_args.is_empty();
    let MergedSettings {
        args: merged,
        late_args,
        files: settings_files,
        mut rest,
        notes: settings_notes,
    } = merge(
        rule,
        &mut wiring,
        rest,
        server,
        session,
        policy.yolo,
        environment,
    );
    // A CLI that reports its session through its settings reports it only where they merged.
    let captures = wiring.captures
        || hooked.reported
        || (reports && !merged.is_empty())
        || new_session.is_some();
    let after_words = wiring.takes_values_to_next_option && hook_args.is_empty();
    notes.arguments(&wiring.args);
    notes.settings_arguments(&merged);
    notes.settings(settings_notes);
    notes.arguments(&late_args);
    if !late_args.is_empty() {
        let end = rule.arguments.end_of_options(&rest);
        rest.splice(end..end, late_args);
    }
    let settings_applied =
        !merged.is_empty() || (hook_settings && matches!(rule.cli.as_str(), "claude" | "qoder"));
    place_tool_args(
        rule,
        &mut command,
        &mut rest,
        &mut wiring,
        after_words && merged.is_empty(),
    );
    command.extend(merged);
    command.extend(hook_args);
    notes.arguments(&place_overrides(rule, &mut rest, policy));
    command.extend(rest);
    let output = CommandLine {
        command,
        env: [hooked.env, wiring.env].concat(),
        launch_env,
        captures,
        new_session: new_session.map(|(id, _)| id),
        files: [wiring.files, hooked.files, settings_files].concat(),
        plugin: wiring.plugin,
        project_entry: wiring.project_entry,
        session_entry: wiring.session_entry,
        tools,
        tools_config: wiring.tools_config,
        launch_notes: Vec::new(),
        launch_warnings: wiring.launch_notes,
        muse_effort: wiring.muse_effort,
        uses_run_credential,
    };
    notes.finish(
        output,
        wiring.mcp_server,
        settings_applied,
        session.is_some(),
    )
}

/// The command line that resumes session `id` of `rule`'s CLI, in order: the program, the resume
/// arguments, the rule's arguments, YOLO's, the arguments that have the CLI report its session,
/// those that give Facade Framework's tools and carry what the tools and YOLO add to its settings, then the
/// person's saved `words`, which join Facade Framework's hooks and settings as a start's do. The
/// saved words leave out the CLI's own choice of a session, as an earlier version saved it
/// (START-64).
/// See [`start_managed_launch_command`] for `session`, `server`, `environment` and `policy`.
/// Returns `None` for a rule that does not resume sessions.
pub fn resume_managed_launch_command(
    rule: &Rule,
    id: &str,
    words: &[String],
    session: Option<&SessionReport<'_>>,
    server: Option<&ManagedServer<'_>>,
    environment: &BTreeMap<String, String>,
    policy: LaunchPolicy<'_>,
) -> Option<CommandLine> {
    let resume = rule.resume_args(id)?;
    let words = &rule.replayable(words);
    let mut notes = Notes::new(rule, environment, policy);
    let (mut wiring, launch_env, tools, uses_run_credential) =
        wire(rule, words, server, environment, policy, Some(id));
    let reports = wiring::report_session(&rule.cli, &mut wiring, session, server);
    let mut command = vec![rule.program.clone()];
    command.extend(resume);
    command.extend(rule_args(rule, policy.yolo).into_iter().skip(1));
    let hooked = hook(rule, words, session, &wiring, environment);
    notes.arguments(&command[1..]);
    notes.arguments(&hooked.args);
    let hook_settings = !hooked.args.is_empty();
    command.extend(hooked.args);
    let MergedSettings {
        args: merged,
        late_args,
        files: settings_files,
        mut rest,
        notes: settings_notes,
    } = merge(
        rule,
        &mut wiring,
        hooked.rest,
        server,
        session,
        policy.yolo,
        environment,
    );
    let captures = wiring.captures || hooked.reported || (reports && !merged.is_empty());
    let after_words = wiring.takes_values_to_next_option && merged.is_empty();
    notes.arguments(&wiring.args);
    notes.settings_arguments(&merged);
    notes.settings(settings_notes);
    notes.arguments(&late_args);
    if !late_args.is_empty() {
        let end = rule.arguments.end_of_options(&rest);
        rest.splice(end..end, late_args);
    }
    let settings_applied =
        !merged.is_empty() || (hook_settings && matches!(rule.cli.as_str(), "claude" | "qoder"));
    place_tool_args(rule, &mut command, &mut rest, &mut wiring, after_words);
    command.extend(merged);
    notes.arguments(&place_overrides(rule, &mut rest, policy));
    command.extend(rest);
    let output = CommandLine {
        command,
        env: [hooked.env, wiring.env].concat(),
        launch_env,
        captures,
        new_session: None,
        files: [wiring.files, hooked.files, settings_files].concat(),
        plugin: wiring.plugin,
        project_entry: wiring.project_entry,
        session_entry: wiring.session_entry,
        tools,
        tools_config: wiring.tools_config,
        launch_notes: Vec::new(),
        launch_warnings: wiring.launch_notes,
        muse_effort: wiring.muse_effort,
        uses_run_credential,
    };
    Some(notes.finish(
        output,
        wiring.mcp_server,
        settings_applied,
        session.is_some(),
    ))
}

/// Facade Framework's tools for the run, as `server` gives them, with what YOLO adds to the run's settings
/// merged into theirs. Without a server, no tools.
fn wire(
    rule: &Rule,
    words: &[String],
    server: Option<&ManagedServer<'_>>,
    environment: &BTreeMap<String, String>,
    policy: LaunchPolicy<'_>,
    resume: Option<&str>,
) -> (Wiring, BTreeMap<String, String>, Tools, bool) {
    // The profile a CLI saved with a session comes from its history, which wiring does not read:
    // compose reads it, where wiring asks for it.
    let given = server.map_or(Ok(None), |server| {
        let saved = || {
            resume.and_then(|id| {
                crate::sessions::saved_profile(rule, server.server.cwd, environment, id)
            })
        };
        wiring::wire_managed(rule, words, server, environment, resume, &saved, policy)
    });
    let (mut wiring, tools, uses_run_credential) = match given {
        Ok(Some(output)) => (output.wiring, output.tools, output.uses_run_credential),
        Err(reason) => (Wiring::default(), Tools::NotGiven(reason), false),
        Ok(None) => (Wiring::default(), Tools::NotInjected, false),
    };
    wiring.unattended = policy.unattended;
    let mut launch_env = rule.launch.env.clone();
    if policy.unattended {
        launch_env.extend(rule.launch.agent_env.clone());
    }
    launch_env.extend(std::mem::take(&mut wiring.launch_env));
    for (change, folder) in [
        (&rule.yolo.work, policy.yolo),
        (&rule.yolo.startup, policy.startup_folder()),
    ] {
        if let Some(folder) = folder {
            launch_env.extend(change.env.clone());
            if let Some(settings) = change.settings(folder) {
                merge_settings(wiring.settings.get_or_insert_with(|| json!({})), &settings);
            }
        }
    }
    (wiring, launch_env, tools, uses_run_credential)
}

/// What having the CLI report its session through a hook, plugin or extension adds, and the
/// person's words that remain. Nothing where it reports none so.
struct SessionHook {
    args: Vec<String>,
    env: Vec<(String, String)>,
    files: Vec<(String, String)>,
    rest: Vec<String>,
    reported: bool,
}

fn hook(
    rule: &Rule,
    words: &[String],
    session: Option<&SessionReport>,
    wiring: &Wiring,
    environment: &BTreeMap<String, String>,
) -> SessionHook {
    let hooked =
        session.and_then(|session| wiring::install_hook(rule, words, session, wiring, environment));
    match hooked {
        Some(Hooked {
            args,
            env,
            files,
            rest,
        }) => SessionHook {
            args,
            env,
            files,
            rest,
            reported: true,
        },
        None => SessionHook {
            args: Vec::new(),
            env: Vec::new(),
            files: Vec::new(),
            rest: words.to_vec(),
            reported: false,
        },
    }
}

/// A new session's ID and the arguments that give it to the CLI, for a CLI whose session is
/// captured at launch: a random UUID, version 4. Where the person's `words` name the session, it
/// is theirs, and nothing is added (LIFE-48).
fn new_session(rule: &Rule, words: &[String]) -> Option<(String, Vec<String>)> {
    if rule.session.capture != crate::Capture::Launch {
        return None;
    }
    if let Some(named) = rule.named_session(words) {
        return Some((named, Vec::new()));
    }
    let new = rule.session.new.as_deref()?;
    let id = random_uuid();
    Some((id.clone(), crate::command_line::resume_args(new, &id)))
}

/// A random UUID, version 4, in lowercase.
fn random_uuid() -> String {
    let high = facade_base::random_u64();
    let low = facade_base::random_u64();
    let high = (high & !0xf000) | 0x4000;
    let low = (low & !(0b11 << 62)) | (0b10 << 62);
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        high >> 32,
        (high >> 16) & 0xffff,
        high & 0xffff,
        low >> 48,
        low & 0xffff_ffff_ffff
    )
}

/// The program, the rule's own arguments, and the selected approval mode.
fn rule_args(rule: &Rule, yolo: Option<&Path>) -> Vec<String> {
    let mut command = vec![rule.program.clone()];
    command.extend(rule.launch.args.iter().cloned());
    command.extend(yolo.map_or_else(
        || rule.yolo.off_args.clone(),
        |folder| rule.yolo.work.args(folder),
    ));
    command
}

/// The run's overrides and startup trust controls follow the person's options.
fn place_overrides(rule: &Rule, rest: &mut Vec<String>, policy: LaunchPolicy<'_>) -> Vec<String> {
    if !policy.unattended {
        return Vec::new();
    }
    let startup = policy
        .startup_folder()
        .map(|folder| rule.yolo.startup.args(folder))
        .unwrap_or_default();
    let added: Vec<_> = rule
        .launch
        .unattended_args
        .iter()
        .cloned()
        .chain(startup)
        .collect();
    if !added.is_empty() {
        let end = rule.arguments.end_of_options(rest);
        rest.splice(end..end, added.iter().cloned());
    }
    added
}

/// The arguments that carry the tools' and YOLO's settings merged with the person's, the files they
/// name, and the person's words left. The settings are read in the folder the CLI starts in: the
/// server's, else the session's, else YOLO's; their files go in the run's folder, the server's or
/// else the session's.
fn merge(
    rule: &Rule,
    wiring: &mut Wiring,
    mut words: Vec<String>,
    server: Option<&ManagedServer<'_>>,
    session: Option<&SessionReport>,
    yolo: Option<&Path>,
    environment: &BTreeMap<String, String>,
) -> MergedSettings {
    let server = server.map(|managed| &managed.server);
    let cwd = server
        .map(|server| server.cwd)
        .or(session.map(|session| session.cwd))
        .or(yolo);
    let folder = server
        .map(|server| server.folder)
        .or(session.map(|session| session.folder()));
    let effort = wiring::scope_effort(rule, wiring, &mut words, cwd, environment);
    let mut merged = match cwd {
        Some(cwd) => wiring::merged_settings(rule, wiring, words, cwd, folder, environment),
        None => MergedSettings {
            rest: words,
            ..MergedSettings::default()
        },
    };
    merged.late_args.extend(effort);
    merged
}

/// Puts the tools' arguments in `command` or after the person's options, before their `--`.
/// The wiring's option whose last occurrence wins ([`Wiring::last_wins`]) goes after the person's
/// own of it when they give any.
fn place_tool_args(
    rule: &Rule,
    command: &mut Vec<String>,
    rest: &mut Vec<String>,
    wiring: &mut Wiring,
    after_words: bool,
) {
    let mut tool_args = std::mem::take(&mut wiring.args);
    let late = if after_words {
        Some(0..tool_args.len())
    } else if let Some(option) = wiring.last_wins
        && !rule.arguments.found(rest, option).is_empty()
    {
        rule.arguments
            .found(&tool_args, option)
            .into_iter()
            .next()
            .map(|option| option.index..option.index + option.span)
    } else {
        None
    };
    if let Some(late) = late {
        let end = rule.arguments.end_of_options(rest);
        rest.splice(end..end, tool_args.drain(late));
    }
    command.extend(tool_args);
}

/// The settings `launch` passes with `--settings`: the text of the run's file it names, else its
/// JSON.
#[cfg(test)]
fn passed_settings(launch: &CommandLine) -> serde_json::Value {
    let at = launch.command.iter().position(|word| word == "--settings");
    let given = &launch.command[at.expect("a --settings argument") + 1];
    let file = launch
        .files
        .iter()
        .find(|(name, _)| Path::new(given).ends_with(name));
    serde_json::from_str(file.map_or(given.as_str(), |(_, text)| text.as_str())).unwrap()
}

#[cfg(test)]
const PERSON: LaunchPolicy<'static> = LaunchPolicy {
    origin: LaunchOrigin::Person,
    unattended: false,
    yolo: None,
};

#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod tools_tests;
