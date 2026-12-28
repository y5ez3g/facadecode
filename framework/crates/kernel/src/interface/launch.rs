//! Builds the command line, environment changes, file contents and warnings for a start or resume.
//! The kernel combines the CLI's `launch` rules, session arguments, the driver's additions and the
//! person's arguments. The daemon writes the files.
//!
//! The kernel parses the CLI's options and their values. The driver identifies what each option
//! sets, such as the model in `-c model=…`, and which options a managed run cannot use.
//!
//! If the plan includes tools but the relay program is missing, the kernel rebuilds the plan
//! without the relay so that no settings or permissions for those tools remain.

use std::fmt;
use std::path::Path;

use facade_base::model::error::{ErrorBody, Reason};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::interface::arguments::{ArgsGrammar, Choices, Found, chooses_session};
use crate::interface::environment::{EnvironmentRule, RunVariables, Variable};
use crate::interface::mcp::{RUN_TOKEN, Relay};
use crate::interface::rule_text::{Wrong, is_literal};
use crate::interface::session;
use crate::interface::{Catalog, Cli, Env, Profile};

/// Where a hook reads the instructions for its run.
pub const INSTRUCTIONS_FILE: &str = "instructions.md";

/// The arguments and environment settings used to start the CLI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LaunchRule {
    /// Arguments right after the program.
    #[serde(default)]
    pub args: Vec<String>,
    /// How the CLI reads its arguments (SET-11).
    pub(crate) arguments: ArgsGrammar,
    /// The arguments that give the CLI a model and an effort (SET-12).
    #[serde(default)]
    pub(crate) choices: Choices,
    /// What YOLO adds to a launch.
    #[serde(default)]
    pub(crate) yolo: YoloRule,
    /// The environment variables the CLI reads or a run sets.
    #[serde(default)]
    pub(crate) env: EnvironmentRule,
}

/// What YOLO adds to a launch.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct YoloRule {
    /// For every run with YOLO on.
    #[serde(default)]
    pub(crate) work: RunOptions,
    /// For an unattended start with YOLO on.
    #[serde(default)]
    pub(crate) startup: RunOptions,
}

/// Arguments that a YOLO control adds to a launch.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunOptions {
    /// The arguments to add.
    #[serde(default)]
    pub(crate) args: Vec<String>,
}

impl LaunchRule {
    pub(crate) fn check(&self) -> Result<(), Wrong> {
        for (field, args) in [
            ("args", &self.args),
            ("yolo.work.args", &self.yolo.work.args),
            ("yolo.startup.args", &self.yolo.startup.args),
        ] {
            if let Some(index) = args.iter().position(|arg| !is_literal(arg)) {
                let problem = format!(
                    "launch.{field} contains {:?}. Use literal text without NUL characters or \
                     placeholders",
                    args[index]
                );
                return Err(Wrong::value(format!("launch.{field}[{index}]"), problem));
            }
        }
        self.choices.check()?;
        self.env.check()
    }
}

/// What a CLI's driver does to a launch.
pub trait Launch {
    /// Adds to `plan` what the CLI needs in its own configuration for the run: the tools
    /// ([`LaunchPlan::give_tools`]), the session report, the settings merged with the person's and
    /// YOLO's, an effort kept to this run. An error refuses the launch, before anything of it is
    /// written.
    ///
    /// Where the driver cannot add the session report, as with settings it cannot read, it leaves
    /// [`LaunchPlan::captures`] false and the person's words as they are.
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody>;

    /// Returns the setting or restriction for this option, including the selected value when
    /// available.
    fn setting(&self, _option: &str, _value: Option<&str>) -> Option<Setting> {
        None
    }

    /// Undoes changes inherited from a managed run of this CLI. `runs` contains this daemon's run
    /// folders. Because `env` can come from any source, undo only changes that can be traced to a
    /// run of this CLI.
    fn leave_run(&self, _env: &mut Env, _runs: &Path) {}

    /// Adds shared entries to the project's files just before a run starts. `prepare` only builds
    /// the launch plan. `shared_tools` is `true` when the plan calls for a shared entry to provide
    /// Facade Framework's tools ([`GivenTools::Shared`]). Returns warnings for the launch notes. If
    /// `on_start` returns `Err` while `shared_tools` is `true`, the kernel records the reason,
    /// rebuilds the plan without the tools and calls `on_start` again with `shared_tools` set to
    /// `false`. If that call also returns `Err`, the run still starts and the launch notes explain
    /// what failed.
    fn on_start(&self, _project: &Project<'_>, _shared_tools: bool) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    /// Handles cleanup after a run ends or fails to start. `other_runs` is the number of other runs
    /// of this CLI still in the project folder. At startup, the daemon also calls `on_end` once for
    /// each project folder it can resolve from its records for this CLI. Repeated calls must be
    /// safe. `Err` explains what the driver could not undo.
    fn on_end(&self, _project: &Project<'_>, _other_runs: usize) -> Result<(), String> {
        Ok(())
    }

    /// Removes what an ended run of this CLI left outside its folder `run`, whose files say what
    /// that is. Every driver is asked about every run, and most have nothing to remove. The folder's
    /// own files are the caller's to delete once this is done.
    fn end_run(&self, _run: &Path) -> Result<(), String> {
        Ok(())
    }
}

/// The project folder and the paths a driver needs to write shared entries there. Nothing here
/// identifies an individual run. The driver writes entries directly to project files, and its
/// warnings go unchanged into launch notes and logs.
pub struct Project<'a> {
    /// The real path of the project folder.
    pub folder: &'a Path,
    /// The path to the Facade home.
    pub home: &'a str,
    /// The path to `facade` in this home.
    pub facade: &'a str,
    /// The path to `facade-mcp` in this home.
    pub facade_mcp: &'a str,
}

/// The setting an option controls or the reason a managed run cannot use the option.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Setting {
    /// The selected model, or `None` if the value cannot be read.
    Model(Option<String>),
    /// The selected reasoning effort, or `None` if the value cannot be read.
    Effort(Option<String>),
    /// A configuration key managed by Facade Framework.
    Managed(String),
    /// A complete sentence explaining why a managed run cannot use this option.
    Refused(String),
}

impl Cli {
    /// Reports problems in the `args` of the entry at `setting` (SET-11, SET-5, SET-9, SET-13,
    /// SET-17, SEC-45). Each problem includes the argument index, location and option or key. It
    /// omits the value because it may contain a secret.
    pub fn problems_at(&self, args: &[String], setting: &str) -> Vec<(usize, String)> {
        let grammar = self.profile().arguments();
        let found = grammar.problems(args).into_iter();
        let mut problems: Vec<_> = found
            .map(|(index, problem)| (index, format!("{setting}[{index}] {problem}")))
            .collect();
        for option in grammar.options(args) {
            let index = option.index;
            if problems.iter().any(|(other, _)| *other == index) {
                continue;
            }
            let value = option.value.as_deref();
            let key = value.and_then(|value| self.managed_key(&option.name, value));
            if let Some(why) = self.refusal(&option) {
                let why = why.trim_end_matches('.');
                problems.push((index, format!("{setting}[{index}]: {why}")));
            } else if let Some(key) = key {
                let problem = format!(
                    "{setting}[{index}] sets {key}, which Facade Framework manages. Remove this \
                     argument"
                );
                problems.push((index, problem));
            }
        }
        problems.sort_by_key(|(index, _)| *index);
        problems
    }

    /// Returns the key that `option` sets through `value` if Facade Framework manages that key.
    fn managed_key(&self, option: &str, value: &str) -> Option<String> {
        match self.driver().setting(option, Some(value))? {
            Setting::Managed(key) => Some(key),
            // The driver identifies the choice. The key precedes the `=` in the option's value.
            Setting::Model(_) | Setting::Effort(_) => {
                let (key, _) = value.split_once('=').unwrap_or((value, ""));
                Some(key.trim().to_owned())
            }
            Setting::Refused(_) => None,
        }
    }

    /// Returns the driver's reason for rejecting the first option in `words` that a managed run
    /// cannot use.
    pub fn refused_option(&self, words: &[String]) -> Option<String> {
        let mut options = self.profile().arguments().options(words);
        options.find_map(|option| self.refusal(&option))
    }

    /// Returns the driver's reason for rejecting `option` if a managed run cannot use it.
    fn refusal(&self, option: &Found) -> Option<String> {
        match self.setting(option) {
            Some(Setting::Refused(why)) if option.stands_alone() => Some(why),
            _ => None,
        }
    }

    /// Whether `words` select a model and whether they select a reasoning effort (SET-12). Each
    /// choice takes precedence over the corresponding default in the entry.
    pub fn chosen_in(&self, words: &[String]) -> (bool, bool) {
        let [model, effort] = self.choices_in(words);
        (model.is_some(), effort.is_some())
    }

    /// Returns the model and reasoning effort selected by the CLI arguments before Facade Framework
    /// adds options for the managed run.
    pub fn values_in(&self, words: &[String]) -> [Option<String>; 2] {
        let known = |value: &String| !value.trim().is_empty();
        self.choices_in(words)
            .map(|choice| choice.flatten().filter(known))
    }

    /// The arguments that pass a resumed agent's saved `model` and `effort`. Its saved `words`
    /// carry a choice they already make (SET-12).
    pub fn replay_choices(
        &self,
        model: Option<&str>,
        effort: Option<&str>,
        words: &[String],
    ) -> Vec<String> {
        let (has_model, has_effort) = self.chosen_in(words);
        let choices = self.profile().choices();
        choices.args(model.filter(|_| !has_model), effort.filter(|_| !has_effort))
    }

    /// Returns the model and reasoning effort chosen by `words`, distinguishing an unknown value
    /// from no choice. For each choice, the last occurrence of an option listed in
    /// `launch.choices.spelling` wins. If no listed option appears, the last option recognized by
    /// the driver wins.
    fn choices_in(&self, words: &[String]) -> [Option<Option<String>>; 2] {
        let profile = self.profile();
        let (grammar, spelling) = (profile.arguments(), &profile.choices().spelling);
        let (mut model, mut effort) = (None, None);
        let (mut set_model, mut set_effort) = (None, None);
        for option in grammar.options(words) {
            match self.setting(&option) {
                Some(Setting::Model(value)) => set_model = Some(value),
                Some(Setting::Effort(value)) => set_effort = Some(value),
                Some(Setting::Managed(_) | Setting::Refused(_)) | None => {}
            }
            if grammar.is_one_of(&option.name, &spelling.model) {
                model = Some(option.value);
            } else if grammar.is_one_of(&option.name, &spelling.effort) {
                effort = Some(option.value);
            }
        }
        [model.or(set_model), effort.or(set_effort)]
    }

    /// Returns the driver's interpretation of `option`.
    fn setting(&self, option: &Found) -> Option<Setting> {
        self.driver().setting(&option.name, option.value.as_deref())
    }
}

/// One run of a CLI, as it is asked for.
#[derive(Clone, Copy)]
pub struct Run<'a> {
    /// The CLI to run.
    pub cli: &'a Cli,
    /// The program and initial arguments used to start the CLI, either directly or as specified
    /// by its wrapper.
    pub program: &'a [String],
    /// The person's words. A resume composes its launch without the choice of a session among them
    /// (START-64).
    pub words: &'a [String],
    /// The session to resume. None for a new one.
    pub resume: Option<&'a str>,
    /// Whether the run starts without a person present: an MCP start, or a detached Shell start or
    /// resume.
    pub unattended: bool,
    /// Whether the destination has YOLO on for this run.
    pub yolo: bool,
    /// The folder the CLI starts in, whose project files it reads.
    pub cwd: &'a Path,
    /// The run's own folder, where its files go.
    pub folder: &'a Path,
    /// The CLI's own environment.
    pub env: &'a Env,
    /// The `facade` program, which the CLI's hooks run.
    pub facade: &'a str,
    /// The Facade home of the run, which its hooks and tool entries name (START-67).
    pub home: &'a str,
    /// The run's session file, to which the CLI reports the session it selects: `facade` writes it
    /// for the CLI's hooks, and a plugin or extension of the run's writes it itself. None for a run
    /// that reports none.
    pub session_file: Option<&'a Path>,
    /// Facade Framework's MCP server for the run. None starts it without the tools.
    pub relay: Option<Relay<'a>>,
}

impl<'a> Run<'a> {
    /// The CLI's own data.
    pub fn profile(&self) -> &'a Profile {
        self.cli.profile()
    }

    /// Whether the run may trust its folder at startup. This requires an unattended launch with
    /// YOLO on.
    fn trusts_folder(&self) -> bool {
        self.yolo && self.unattended
    }
}

impl fmt::Debug for Run<'_> {
    /// Leaves out the environment and the person's words, which can hold secrets.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Run")
            .field("cli", &self.cli.name())
            .field("folder", &self.folder)
            .field("relay", &self.relay)
            .finish_non_exhaustive()
    }
}

/// The driver's [`Launch::prepare`] method fills in this plan. The kernel uses it to build
/// the [`CommandLine`] returned by [`plan`].
#[derive(Clone, Default, PartialEq, Eq)]
pub struct LaunchPlan {
    /// The arguments that the driver adds.
    pub args: Arguments,
    /// The environment variables that the driver sets.
    pub env: RunVariables,
    /// The relative path and contents of each file in the run's folder.
    pub files: Vec<(String, String)>,
    /// Whether the CLI reports its session to the run's session file. The driver sets this flag
    /// only after adding the required arguments, files or variables to the plan or when a shared
    /// project hook reports the session.
    pub captures: bool,
    /// The session ID known before launch, either chosen by Facade Framework for a new session or
    /// supplied in the launch arguments. `None` means the CLI reports the ID.
    pub session: Option<String>,
    /// How the CLI gets Facade Framework's tools or why it runs without them.
    /// [`give_tools`](Self::give_tools) and [`share_tools`](Self::share_tools) set this field.
    pub tools: GivenTools,
    /// Warnings to include in this run's launch notes.
    pub warnings: Vec<String>,
    /// The arguments immediately after the program, including the rule's arguments and any that
    /// resume a session or start a new one.
    first: Vec<String>,
}

impl LaunchPlan {
    /// What `build` makes of the relay to give the run the tools, for the driver to add to the
    /// plan. None for a run without a relay, and where `build` fails: the launch then goes on
    /// without the tools, and says why (START-18).
    pub fn give_tools<'a, T>(
        &mut self,
        run: &Run<'a>,
        build: impl FnOnce(Relay<'a>) -> Result<T, String>,
    ) -> Option<T> {
        let built = build(run.relay?);
        self.tools = match &built {
            Ok(_) => GivenTools::Injected,
            Err(why) => GivenTools::NotGiven(why.clone()),
        };
        built.ok()
    }

    /// Configures the run to use the shared project entry for Facade Framework's tools. The CLI
    /// passes the run credential to the relay through its environment. The entry contains no
    /// credential.
    pub fn share_tools(&mut self, relay: &Relay<'_>) {
        self.tools = GivenTools::Shared;
        self.env
            .own
            .insert(RUN_TOKEN.into(), relay.credential.into());
    }

    /// Adds a warning to the run's launch notes and the daemon log.
    pub fn warn(&mut self, text: impl Into<String>) {
        self.warnings.push(text.into());
    }

    /// Chooses a new session ID and adds the arguments that pass it to the CLI if the rule
    /// specifies `session.new`.
    pub fn pick_session(&mut self, run: &Run) {
        if let Some(new) = &run.profile().session.new {
            let id = facade_base::system::random_uuid();
            self.first.extend(session::with_id(new, &id));
            self.session = Some(id);
        }
    }

    /// Returns the program and arguments exactly as they will be used to start the CLI.
    pub fn command(&self, run: &Run) -> Vec<String> {
        [run.program, &self.first, &arguments(run, self)].concat()
    }
}

impl fmt::Debug for LaunchPlan {
    /// Leaves out the arguments, variables and files, which can hold the run's credential.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LaunchPlan")
            .field("captures", &self.captures)
            .finish_non_exhaustive()
    }
}

/// The arguments a driver adds, by what they are for, which decides their place in the command.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Arguments {
    /// What is left of the person's words. It starts as all of them, and a driver takes out those
    /// it merges into arguments of its own.
    pub words: Vec<String>,
    /// Arguments that give the CLI its tools and, with YOLO off, set the approval mode if the CLI
    /// requires an explicit choice.
    pub tools: Vec<String>,
    /// They carry the run's settings merged with the person's.
    pub settings: Vec<String>,
    /// They have the CLI report its session.
    pub report: Vec<String>,
    /// They go at the end of the person's options, before their `--`.
    pub late: Vec<String>,
}

/// How a run's CLI was given Facade Framework's tools.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GivenTools {
    /// Not given: the run has no relay, or the CLI's driver does not give them.
    #[default]
    NotInjected,
    /// Given: the CLI starts the server.
    Injected,
    /// Tools provided through a project entry shared by runs of the same CLI
    /// ([`Launch::on_start`]).
    Shared,
    /// The driver gives them, but this run cannot have them, for this reason.
    NotGiven(String),
}

impl GivenTools {
    /// Whether the CLI starts the server.
    pub fn given(&self) -> bool {
        matches!(self, Self::Injected | Self::Shared)
    }
}

/// The launch of a run, complete, as the daemon carries it out.
#[derive(Clone, PartialEq, Eq)]
pub struct CommandLine {
    /// The program, then its arguments.
    pub command: Vec<String>,
    /// The environment variables to set for the run.
    pub env: RunVariables,
    /// The files of the run's folder: each one's path there, and its text.
    pub files: Vec<(String, String)>,
    /// Whether the CLI reports its session to the run's session file, or starts in `new_session`.
    pub captures: bool,
    /// The initial session ID, if known at launch ([`LaunchPlan::session`]). The run's session file
    /// records it at launch.
    pub new_session: Option<String>,
    /// How the CLI gets Facade Framework's tools or why it runs without them.
    pub tools: GivenTools,
    /// Warnings for the run's launch notes and the daemon log.
    pub warnings: Vec<String>,
}

impl fmt::Debug for CommandLine {
    /// Leaves out the command, variables and files, which can hold the run's credential.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CommandLine")
            .field("captures", &self.captures)
            .finish_non_exhaustive()
    }
}

/// Composes the launch of `run`. An error refuses it, before anything of it is written.
///
/// `installed` says whether the relay's program exists. The kernel calls `installed` at most once,
/// and only if the launch would provide tools or the driver refuses the launch. If the program is
/// missing, the kernel discards the first result and prepares the launch again without the relay.
/// The second attempt discards all tool arguments, files, permissions, environment variables,
/// warnings and refusals from the first attempt (START-18).
pub fn plan(run: &Run, installed: impl FnOnce() -> bool) -> Result<CommandLine, ErrorBody> {
    let launch = compose(run);
    let relay = match &launch {
        Ok(launch) if !launch.tools.given() => None,
        _ => run.relay,
    };
    match relay.filter(|_| !installed()) {
        Some(relay) => {
            plan_without_tools(run, format!("there is no facade-mcp at {}", relay.program))
        }
        None => launch,
    }
}

/// Builds the command line for `run` without Facade Framework's tools. Records `why` as the reason
/// the tools are unavailable.
pub fn plan_without_tools(run: &Run, why: String) -> Result<CommandLine, ErrorBody> {
    let without_tools = Run {
        relay: None,
        ..*run
    };
    Ok(CommandLine {
        tools: GivenTools::NotGiven(why),
        ..compose(&without_tools)?
    })
}

impl Cli {
    /// See [`Launch::leave_run`].
    pub fn leave_run(&self, env: &mut Env, runs: &Path) {
        self.driver().leave_run(env, runs);
    }

    /// Calls [`Launch::on_start`] on the CLI's driver. This call blocks.
    pub fn on_start(
        &self,
        project: &Project<'_>,
        shared_tools: bool,
    ) -> Result<Vec<String>, String> {
        self.driver().on_start(project, shared_tools)
    }

    /// Calls [`Launch::on_end`] on the CLI's driver. This call blocks.
    pub fn on_end(&self, project: &Project<'_>, other_runs: usize) -> Result<(), String> {
        self.driver().on_end(project, other_runs)
    }
}

/// Has every driver remove what the ended run of the folder `run` left outside it
/// ([`Launch::end_run`]). Returns all failures.
pub fn end_run(catalog: &Catalog, run: &Path) -> Vec<String> {
    let results = catalog.drivers().map(|driver| driver.end_run(run));
    results.filter_map(Result::err).collect()
}

/// SEC-23: `command`, a launch in the platform's command-line syntax, as people see it: without
/// the run's `credential`.
pub fn shown_command(command: String, credential: Option<&str>) -> String {
    match credential {
        Some(credential) => without_credential(&command, credential),
        None => command,
    }
}

/// `why`, a reason the run was not given its tools, on one line and without the run's credential,
/// for its launch notes and the daemon log.
pub fn redacted(why: &str, credential: &str) -> String {
    without_credential(why, credential).replace(['\r', '\n'], " ")
}

/// Replaces every occurrence of `credential` in `text` with `<redacted>`.
fn without_credential(text: &str, credential: &str) -> String {
    text.replace(credential, "<redacted>")
}

/// A start puts the program first, then the rule's arguments, YOLO's and those of a new session
/// that Facade Framework picks (START-7, LIFE-48). A resume puts its own arguments right after the
/// program (START-8), and its words leave out the CLI's own choice of a session and its start
/// prompt, as an earlier version saved them (START-64). What the driver adds and the person's words
/// follow.
fn compose(run: &Run) -> Result<CommandLine, ErrorBody> {
    let profile = run.profile();
    let mut plan = LaunchPlan::default();
    let replayed;
    let mut run = *run;
    if let Some(id) = run.resume {
        plan.first = session::resume_args(profile, id).ok_or_else(|| {
            ErrorBody::new(
                Reason::Unavailable,
                format!("{} sessions cannot be resumed", run.cli.name()),
            )
        })?;
        plan.first.extend(rule_args(&run));
        replayed = run.cli.replayable(run.words);
        run.words = &replayed;
    } else {
        plan.first = rule_args(&run);
        // If the person's arguments already select a session, the kernel adds no session ID
        // (LIFE-48).
        if run.session_file.is_some() && !chooses_session(profile, run.words) {
            plan.pick_session(&run);
        }
    }
    plan.args.words = run.words.to_vec();
    run.cli.driver().prepare(&run, &mut plan)?;
    plan.env.settings = settings_variables(&run, std::mem::take(&mut plan.env.settings));
    if run.session_file.is_some() && !plan.captures {
        plan.warn(
            "Kept the CLI's settings because Facade Framework could not add CLI session reporting.",
        );
    }
    Ok(CommandLine {
        command: plan.command(&run),
        env: plan.env,
        files: plan.files,
        captures: plan.captures || plan.session.is_some(),
        new_session: plan.session,
        tools: plan.tools,
        warnings: plan.warnings,
    })
}

/// Returns `launch.args` with `launch.yolo.work.args` appended only when YOLO is on.
fn rule_args(run: &Run) -> Vec<String> {
    let launch = &run.profile().launch;
    let mut args = launch.args.clone();
    if run.yolo {
        args.extend_from_slice(&launch.yolo.work.args);
    }
    args
}

/// Builds the run's environment settings. Applies the rule's `set` values first, then `unattended`
/// values for unattended launches, then the driver's values in `added`.
fn settings_variables(run: &Run, added: Env) -> Env {
    let set = |value: fn(&Variable) -> &Option<String>| {
        let given =
            move |variable: &Variable| Some((variable.name.clone(), value(variable).clone()?));
        run.profile().variables().variables.iter().filter_map(given)
    };
    let mut settings: Env = set(|variable| &variable.set).collect();
    if run.unattended {
        settings.extend(set(|variable| &variable.unattended));
    }
    settings.extend(added);
    settings
}

/// Returns the arguments that let an unattended run trust its folder when YOLO is on. They follow
/// the person's options.
fn startup_args<'a>(run: &Run<'a>) -> &'a [String] {
    match run.trusts_folder() {
        true => &run.profile().launch.yolo.startup.args,
        false => &[],
    }
}

/// What follows the rule's arguments and the choice of a session. A start puts the tools', the
/// merged settings' and the session report's before the person's words. A resume puts the session
/// report's first.
///
/// An option of the tools' that takes every value up to the next option never comes right before
/// the person's words, which it would take as its own: options that take one value each follow it,
/// or else it goes after the person's words, before a `--` of theirs.
fn arguments(run: &Run, plan: &LaunchPlan) -> Vec<String> {
    let grammar = run.profile().arguments();
    let args = &plan.args;
    let mut words = args.words.clone();
    let mut add_late = |added: &[String]| {
        let end = grammar.end_of_options(&words);
        words.splice(end..end, added.iter().cloned());
    };
    add_late(&args.late);
    let (before, after) = match run.resume {
        None => (&[][..], &args.report[..]),
        Some(_) => (&args.report[..], &[][..]),
    };
    let mut tools = args.tools.clone();
    let precede_words = args.settings.is_empty() && after.is_empty();
    if precede_words && grammar.takes_what_follows(&tools) {
        add_late(&std::mem::take(&mut tools));
    }
    add_late(startup_args(run));
    [before, &tools, &args.settings, after, &words].concat()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use serde_json::{Value, json};

    use super::*;
    use crate::interface::history::{History, SavedSession};
    use crate::interface::reading::Reading;
    use crate::interface::session::Session;
    use crate::interface::tools::Tools;
    use crate::interface::{Program, Registration};
    use crate::test_support::{profile_json, rule_only};

    /// Gives the tools and reports its session, or cannot, as its fields say.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Reporting {
        conflict: Option<String>,
        /// Whether the test driver refuses launches that include tools.
        #[serde(default)]
        refuses_tools: bool,
    }

    impl Program for Reporting {}

    impl Tools for Reporting {}

    impl Session for Reporting {
        fn history(&self, _: &History) -> Result<Vec<SavedSession>, ErrorBody> {
            Ok(Vec::new())
        }
    }

    impl Reading for Reporting {}

    impl Launch for Reporting {
        fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
            let tools = plan.give_tools(run, |relay| {
                let arg = format!("--mcp={}", relay.program);
                self.conflict.clone().map_or(Ok(arg), Err)
            });
            if let Some(arg) = tools {
                if self.refuses_tools {
                    return Err(ErrorBody::new(Reason::Unsupported, "refused"));
                }
                plan.args.tools.push(arg);
                plan.env.own.insert("TOOLS".into(), "1".into());
            }
            let report = run.session_file.map(|file| file.display().to_string());
            plan.args.report.extend(report);
            plan.captures = run.session_file.is_some();
            Ok(())
        }
    }

    /// A test driver whose `end_run` method returns an error naming the CLI.
    #[derive(Deserialize)]
    struct Failing {
        name: String,
    }

    impl Program for Failing {}

    impl Tools for Failing {}

    impl Session for Failing {
        fn history(&self, _: &History) -> Result<Vec<SavedSession>, ErrorBody> {
            Ok(Vec::new())
        }
    }

    impl Reading for Failing {}

    impl Launch for Failing {
        fn prepare(&self, _: &Run, _: &mut LaunchPlan) -> Result<(), ErrorBody> {
            Ok(())
        }

        fn end_run(&self, _: &Path) -> Result<(), String> {
            Err(format!("{} end", self.name))
        }
    }

    fn cli(own: &Value) -> &'static Cli {
        let more = json!({
            "own": own,
            "session": { "resume": ["resume", "${session_id}"] },
            "launch": { "args": ["--rule"] },
        });
        let json = profile_json("sample", &more).to_string().leak();
        let registration = Registration::new::<Reporting>("sample", json);
        let catalog: &'static Catalog =
            Box::leak(Box::new(Catalog::new(vec![registration].leak())));
        catalog.get("sample").unwrap().unwrap()
    }

    static NO_VARIABLES: Env = Env::new();

    /// A new run of `cli` that a person starts without arguments, a session file or a relay.
    fn plain_run(cli: &Cli) -> Run<'_> {
        Run {
            cli,
            program: std::slice::from_ref(&cli.profile().program.name),
            words: &[],
            resume: None,
            unattended: false,
            yolo: false,
            cwd: Path::new("/nowhere/project"),
            folder: Path::new("/nowhere/run"),
            env: &NO_VARIABLES,
            facade: "facade",
            home: "/home/.facade",
            session_file: None,
            relay: None,
        }
    }

    /// Builds a launch with session reporting. Checks that the kernel looks for the relay program
    /// only if the initial launch includes the tools.
    fn composed(cli: &Cli, resume: Option<&str>, relay: bool, installed: bool) -> CommandLine {
        let relay = relay.then_some(Relay {
            program: "/bin/facade-mcp",
            credential: "0123abcd",
            agent: "a3",
            home: "/home/.facade",
            instructions: "",
        });
        let run = Run {
            words: &["--mine".into()],
            resume,
            session_file: Some(Path::new("/nowhere/run/session")),
            relay,
            ..plain_run(cli)
        };
        let asked = Cell::new(false);
        let plan = plan(&run, || {
            asked.set(true);
            installed
        });
        let plan = plan.unwrap();
        let had_tools = !installed || plan.tools.given();
        assert_eq!(asked.get(), relay.is_some() && had_tools);
        plan
    }

    /// The catalog lists a CLI defined by a rule file alone and rejects an `own` section. The
    /// launch plan adds no tools or files and does not capture the session.
    #[test]
    fn a_cli_can_be_its_rule_file_alone() {
        let catalog = |more: Value| {
            let json = profile_json("plain", &more).to_string().leak();
            Catalog::new(vec![rule_only("plain", json)].leak())
        };
        let plain = catalog(json!({ "launch": { "args": ["--quiet"] } }));
        assert_eq!(plain.shipping().collect::<Vec<_>>(), ["plain"]);
        let launch = composed(plain.get("plain").unwrap().unwrap(), None, true, true);
        assert_eq!(launch.command, ["plain", "--quiet", "--mine"]);
        assert_eq!(launch.tools, GivenTools::NotInjected);
        assert!(launch.files.is_empty() && !launch.captures);
        let refused = catalog(json!({ "own": { "mark": "m" } }));
        let problem = &refused.broken()[0].problem;
        assert!(problem.contains("unknown field `mark`"), "{problem}");
    }

    /// START-18: only a launch that has the tools is composed again without the relay, and then
    /// equals one without them.
    #[test]
    fn a_launch_without_the_relay_program_is_composed_without_its_tools() {
        let cli = cli(&json!({ "conflict": null }));
        let given = composed(cli, None, true, true);
        assert_eq!(given.tools, GivenTools::Injected);
        let none = composed(cli, None, false, false);
        assert_eq!(none.tools, GivenTools::NotInjected);
        let mut missing = composed(cli, None, true, false);
        let why = "there is no facade-mcp at /bin/facade-mcp";
        assert_eq!(missing.tools, GivenTools::NotGiven(why.into()));
        missing.tools = GivenTools::NotInjected;
        assert_eq!(missing, none);
    }

    /// START-18. The test driver refuses a launch that includes tools. If the relay program is
    /// missing, the kernel can still build the command without tools.
    #[test]
    fn a_refusal_of_the_tools_does_not_count_without_the_relay_program() {
        let cli = cli(&json!({ "conflict": null, "refuses_tools": true }));
        let run = Run {
            relay: Some(Relay {
                program: "/bin/facade-mcp",
                credential: "0123abcd",
                agent: "a3",
                home: "/home/.facade",
                instructions: "",
            }),
            ..plain_run(cli)
        };
        assert!(plan(&run, || true).is_err());
        let started = plan(&run, || false).unwrap();
        assert_eq!(started.command, ["sample", "--rule"]);
        assert!(!started.tools.given());
    }

    #[test]
    fn tools_that_cannot_be_given_leave_nothing_in_the_plan() {
        let cli = cli(&json!({ "conflict": "theirs" }));
        let mut refused = composed(cli, None, true, true);
        assert_eq!(refused.tools, GivenTools::NotGiven("theirs".into()));
        refused.tools = GivenTools::NotInjected;
        assert_eq!(refused, composed(cli, None, false, true));
    }

    /// START-7, START-8.
    #[test]
    fn a_resume_reports_before_the_tools_and_a_start_after_them() {
        let cli = cli(&json!({ "conflict": null }));
        let without_tools = composed(cli, None, false, true).command;
        let (tools, hook) = ("--mcp=/bin/facade-mcp", without_tools[2].as_str());
        assert_eq!(
            composed(cli, None, true, true).command,
            ["sample", "--rule", tools, hook, "--mine"]
        );
        assert_eq!(
            composed(cli, Some("id"), true, true).command,
            ["sample", "resume", "id", "--rule", hook, tools, "--mine"]
        );
    }

    /// LIFE-48: a run that reports no session gets no ID that Facade Framework would have to know.
    #[test]
    fn a_new_session_is_picked_only_for_a_run_that_reports_it() {
        let more = json!({ "session": {
            "new": ["-s", "${session_id}"], "resume": ["-r", "${session_id}"],
        } });
        let json = profile_json("sample", &more).to_string().leak();
        let plain = rule_only("sample", json);
        let catalog = Catalog::new(vec![plain].leak());
        let cli = catalog.get("sample").unwrap().unwrap();
        for file in [None, Some(Path::new("/nowhere/run/session"))] {
            let run = Run {
                session_file: file,
                ..plain_run(cli)
            };
            let launch = plan(&run, || panic!("looks for a relay it does not use")).unwrap();
            assert_eq!(launch.captures, file.is_some());
            match launch.new_session {
                Some(id) => assert_eq!(launch.command, ["sample", "-s", &id]),
                None => assert_eq!(launch.command, ["sample"]),
            }
        }
    }

    /// LIFE-48: a CLI that reports its session gets an ID only at a start that chooses none, and
    /// the run knows that session even where nothing could be added to report later changes.
    #[test]
    fn life_48_a_cli_that_reports_its_session_starts_in_the_one_it_is_given() {
        const ID: &str = "86da4482-2bae-4a45-b193-a5664c19826a";
        let more = json!({ "session": {
            "new": ["--id=${session_id}"], "resume": ["-r", "${session_id}"],
            "options": ["-r", "--continue"],
        } });
        let json = profile_json("sample", &more).to_string().leak();
        let plain = rule_only("sample", json);
        let catalog = Catalog::new(vec![plain].leak());
        let cli = catalog.get("sample").unwrap().unwrap();
        let started = |words: &[&str], resume| {
            let words: Vec<_> = words.iter().map(|word| word.to_string()).collect();
            let run = Run {
                session_file: Some(Path::new("/nowhere/run/session")),
                words: &words,
                resume,
                ..plain_run(cli)
            };
            plan(&run, || panic!("looks for a relay it does not use")).unwrap()
        };
        let launch = started(&["go"], None);
        let id = launch.new_session.expect("a picked session");
        assert_eq!(launch.command, ["sample", &format!("--id={id}"), "go"]);
        assert!(launch.captures);
        for words in [&["-r", ID][..], &["--continue"]] {
            let launch = started(words, None);
            assert_eq!(launch.new_session, None, "{words:?}");
            assert_eq!(launch.command[1..], *words);
            assert!(!launch.captures, "{words:?}");
        }
        let resumed = started(&[], Some(ID));
        assert_eq!(resumed.new_session, None);
        assert_eq!(resumed.command, ["sample", "-r", ID]);
    }

    #[test]
    fn one_cli_that_cannot_end_a_run_leaves_the_others_their_turn() {
        let failing = |name: &'static str, order: u32| {
            let more = json!({ "catalog": { "order": order }, "own": { "name": name } });
            Registration::new::<Failing>(name, profile_json(name, &more).to_string().leak())
        };
        let plain = profile_json("plain", &json!({ "catalog": { "order": 2 } }));
        let registrations = vec![
            failing("one", 1),
            rule_only("plain", plain.to_string().leak()),
            failing("two", 3),
        ];
        let catalog = Catalog::new(registrations.leak());
        assert_eq!(end_run(&catalog, Path::new("run")), ["one end", "two end"]);
    }

    #[test]
    fn a_shown_command_never_holds_the_run_s_credential() {
        let command = || "tool --run-credential 0123abcd".to_owned();
        assert_eq!(
            shown_command(command(), Some("0123abcd")),
            "tool --run-credential <redacted>"
        );
        assert_eq!(shown_command(command(), None), command());
    }

    /// A reason the run has no tools goes into its launch notes and the daemon log on one line,
    /// without the run's credential.
    #[test]
    fn a_reason_without_tools_never_shows_the_run_s_credential() {
        let credential = "0123456789abcdef".repeat(4);
        let why = format!("the relay refused --run-credential {credential}\nin the project file");
        let shown = redacted(&why, &credential);
        assert!(!shown.contains(&credential), "{shown}");
        assert_eq!(
            shown,
            "the relay refused --run-credential <redacted> in the project file"
        );
    }
}
