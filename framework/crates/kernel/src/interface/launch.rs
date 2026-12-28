//! Builds the command line, environment changes, file contents and launch notes for a start or
//! resume. The kernel combines the CLI's `launch` rules, session arguments, the driver's additions
//! and the person's arguments. The daemon writes the files.
//!
//! The kernel parses the CLI's options and their values. The driver identifies what each option
//! sets, such as the model in `-c model=…`, and which options a managed run cannot use.
//!
//! If the plan includes tools but the relay program is missing, the kernel rebuilds the plan
//! without the relay so that no settings or permissions for those tools remain.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use facade_base::model::error::{ErrorBody, Reason};
use facade_base::system::env_var;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::interface::arguments::{Added, ArgsGrammar, Choices, Found, Written, chooses_session};
use crate::interface::environment::{EnvironmentRule, RunVariables, Variable};
use crate::interface::mcp::{Relay, SERVER};
use crate::interface::rule_text::{Wrong, given, is_literal};
use crate::interface::session;
use crate::interface::tools::ProjectEntries;
use crate::interface::{Catalog, Cli, Env, Profile};

/// Where a hook reads the instructions for its run.
pub const INSTRUCTIONS_FILE: &str = "instructions.md";

/// How the CLI starts: its arguments, its environment and what the launch notes say.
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
    /// What the launch notes say of this CLI.
    #[serde(default)]
    pub(crate) notes: Descriptions,
}

/// What YOLO adds to a launch.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct YoloRule {
    /// Arguments for a run with YOLO off, for a CLI that needs an explicit approval mode.
    #[serde(default)]
    pub(crate) off_args: Vec<String>,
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

/// What the launch notes say of this CLI.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Descriptions {
    /// How many of the last settings arguments the notes describe. All without it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "usize")]
    pub(crate) argument_tail: Option<usize>,
    /// What an argument does, by the argument.
    #[serde(default)]
    pub(crate) arguments: BTreeMap<String, String>,
    /// The values that the notes show, by option. Any other value is left out.
    #[serde(default)]
    pub(crate) values: BTreeMap<String, Vec<String>>,
    /// The configuration keys that the notes show, besides the reserved ones.
    #[serde(default)]
    pub(crate) keys: Vec<String>,
    /// What the CLI does where the person configures the same server.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub(crate) precedence: Option<String>,
    /// Said when the run gets the tools.
    #[serde(default)]
    pub(crate) tools: Vec<String>,
    /// Said when the run gets the tools through merged settings.
    #[serde(default)]
    pub(crate) tools_settings: Vec<String>,
    /// Said when the run reports its session, in place of the general sentence.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Vec<String>")]
    pub(crate) capture: Option<Vec<String>>,
    /// Said when Facade Framework picks the new session's ID.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub(crate) new_session: Option<String>,
    /// When the notes say that Facade Framework's tools need no approval.
    #[serde(default)]
    pub(crate) permission: Permission,
    /// Said when merged settings give the run its tools.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub(crate) configured_tools: Option<String>,
    /// Said for an unattended run with merged settings.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub(crate) unattended: Option<String>,
    /// Said when the run trusts its starting folder.
    #[serde(default)]
    pub(crate) trust: Vec<String>,
    /// Said when merged settings trust the starting folder.
    #[serde(default)]
    pub(crate) trust_settings: Vec<String>,
}

/// When the notes say that Facade Framework's tools need no approval.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    /// Never.
    #[default]
    None,
    /// When the run gets the tools.
    Tools,
    /// When merged settings give the run its tools.
    Settings,
    /// When a project entry gives the run its tools.
    Entry,
    /// For an attended run that gets the tools.
    Attended,
}

impl LaunchRule {
    pub(crate) fn check(&self) -> Result<(), Wrong> {
        for (field, args) in [
            ("args", &self.args),
            ("yolo.off_args", &self.yolo.off_args),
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

    /// Whether a run of this CLI can have given the variable `name` this `value`, in which the
    /// person's own configuration is merged. The run then keeps the value it replaced in its folder
    /// for a launch from inside it (START-57). A run sets one such variable at most.
    fn owns_wiring_value(&self, _profile: &Profile, _name: &str, _value: &str) -> bool {
        false
    }

    /// Takes out of `env` what a run of this CLI added to variables that also hold the person's
    /// values, and puts back the configuration paths it redirected (START-57). `own_run` says that
    /// `env` comes from a run of this CLI. Without it, `env` may come from anywhere, and only what
    /// is a run's beyond doubt may go.
    fn leave_run(&self, _profile: &Profile, _env: &mut Env, _own_run: bool) {}

    /// Removes what an ended run of this CLI left outside its folder `run`, whose files say what
    /// that is. Every driver is asked about every run, and most have nothing to remove. The folder's
    /// own files are the caller's to delete once this is done.
    fn end_run(&self, _run: &Path) -> Result<(), String> {
        Ok(())
    }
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
        let mut problems = grammar.problems(args);
        let managed = |option: Found| {
            let key = self.managed_key(&option.name, option.value.as_deref()?)?;
            let problem =
                format!("sets {key}, which Facade Framework manages. Remove this argument");
            Some((option.index, problem))
        };
        let options = grammar.options(args);
        problems.extend(
            options
                .filter(|option| option.written != Written::Run)
                .filter_map(managed),
        );
        problems.sort_by_key(|(index, _)| *index);
        let at = |(index, problem)| (index, format!("{setting}[{index}] {problem}"));
        problems.into_iter().map(at).collect()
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

    /// Refuses an option of the rule's `launch.arguments.standalone` among the words of a start,
    /// its entry's and its own, or the saved words a resume replays: a managed run needs what the
    /// option turns off, such as the extension that gives it Facade Framework's tools or reports
    /// its session.
    pub fn check_managed_options(&self, args: &[String]) -> Result<(), String> {
        let grammar = self.profile().arguments();
        let Some(standalone) = &grammar.standalone else {
            return Ok(());
        };
        let mut options = standalone.options.iter();
        match options.find(|option| !grammar.found(args, option).is_empty()) {
            Some(option) => Err(format!(
                "{option} is for a standalone launch. A managed {} run requires {}. Run {} \
                 directly with this option.",
                self.display_name(),
                standalone.needs,
                self.profile().program.name
            )),
            None => Ok(()),
        }
    }

    /// Returns the driver's reason for rejecting the first option in `words` that a managed run
    /// cannot use.
    pub(crate) fn refused_option(&self, words: &[String]) -> Option<String> {
        let options = self.profile().arguments().options(words);
        (options.filter(Found::stands_alone)).find_map(|option| match self.setting(&option) {
            Some(Setting::Refused(why)) => Some(why),
            _ => None,
        })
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

    /// Returns the driver's interpretation of `option`. Skips the driver for a group of short
    /// options.
    fn setting(&self, option: &Found) -> Option<Setting> {
        if option.written == Written::Run {
            return None;
        }
        self.driver().setting(&option.name, option.value.as_deref())
    }
}

/// Who requested a launch, including one that reopens a native session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchOrigin {
    /// A person using Shell or VS Code.
    Person,
    /// An agent using an MCP tool.
    Agent,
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
    /// Who requested the start or resume.
    pub origin: LaunchOrigin,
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

    /// Where files of the run's settings go: its folder, for a run that has the relay or reports
    /// its session. None for one that has neither, which writes no settings.
    pub fn settings_folder(&self) -> Option<&'a Path> {
        (self.relay.is_some() || self.session_file.is_some()).then_some(self.folder)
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
    /// Files in the run's folder.
    pub files: Vec<RunFile>,
    /// The entries shared by runs in the same project. They contain no run identity. For the same
    /// programs, these entries must match those that
    /// [`Tools::recover`](crate::interface::tools::Tools::recover) reconstructs after a restart.
    pub entries: ProjectEntries,
    /// Whether the plan has the CLI report its session to the run's session file. A driver sets it
    /// only once the arguments, files, variables or entry that do so are in the plan.
    pub captures: bool,
    /// The session ID known before launch, either chosen by Facade Framework for a new session or
    /// supplied in the launch arguments. `None` means the CLI reports the ID.
    pub session: Option<String>,
    /// How the CLI is given the tools. [`give_tools`](Self::give_tools) sets it, and a driver then
    /// adds the server's name or the person's configuration file where the run has them.
    pub tools: GivenTools,
    /// What the launch notes say beyond what the kernel can tell from the rest of the plan, each
    /// with its place among them.
    pub notes: Vec<(NoteAt, String)>,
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
            Ok(_) => GivenTools::Injected {
                server: RunServer::Default,
                config: None,
            },
            Err(why) => GivenTools::NotGiven(why.clone()),
        };
        built.ok()
    }

    /// Adds a file to the run's folder, by its name and text.
    pub fn add_file(&mut self, part: FilePart, (name, text): (String, String)) {
        self.files.push(RunFile { part, name, text });
    }

    /// Adds a launch note.
    pub fn note(&mut self, at: NoteAt, text: impl Into<String>) {
        self.notes.push((at, text.into()));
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
    /// They give the CLI the tools.
    pub tools: Vec<String>,
    /// The option among `tools` whose last value wins: where the person gives it too, ours goes
    /// after theirs.
    pub last_wins: Option<&'static str>,
    /// They carry the run's settings merged with the person's.
    pub settings: Vec<String>,
    /// They have the CLI report its session.
    pub report: Vec<String>,
    /// They go at the end of the person's options, before their `--`.
    pub late: Vec<String>,
    /// Whether a note of the driver's describes `late`, which then gets no general one.
    pub late_noted: bool,
}

/// A file in a run's folder.
#[derive(Clone, PartialEq, Eq)]
pub struct RunFile {
    /// What the file is for. The launch notes list the files in this order.
    pub part: FilePart,
    /// The file's path in the run's folder.
    pub name: String,
    /// The file's contents.
    pub text: String,
}

/// What a file in a run's folder is for. It goes when the run ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FilePart {
    /// It gives the CLI the tools.
    Tools,
    /// It has the CLI report its session.
    Report,
    /// It holds the run's settings.
    Settings,
    /// A note of the driver's describes it, so it gets no general one.
    Noted,
}

/// The place of a driver's note among the launch notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteAt {
    /// After what the kernel says of the session report.
    Report,
    /// After what the kernel says of the CLI's configuration.
    Settings,
    /// After the notes on the settings. The daemon log holds it too.
    Warning,
    /// After every other note.
    End,
}

/// How a run's CLI was given Facade Framework's tools.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GivenTools {
    /// Not given: the run has no relay, or the CLI's driver does not give them.
    #[default]
    NotInjected,
    /// Given: the CLI starts the server.
    Injected {
        /// Which server gives the run its tools.
        server: RunServer,
        /// A configuration file of the person's that names a Facade server. Only connection
        /// diagnostics use it.
        config: Option<PathBuf>,
    },
    /// The driver gives them, but this run cannot have them, for this reason.
    NotGiven(String),
}

impl GivenTools {
    /// Whether the CLI starts the server.
    pub fn given(&self) -> bool {
        matches!(self, Self::Injected { .. })
    }
}

/// The server that gives a run its tools.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RunServer {
    /// The run's own, named [`SERVER`].
    #[default]
    Default,
    /// The run's own, by the name it has in the CLI.
    Named(String),
    /// The server of the person's configuration. The run adds none, so none holds its credential.
    Reused,
}

impl RunServer {
    /// The name of the run's own server.
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Default => Some(SERVER),
            Self::Named(name) => Some(name),
            Self::Reused => None,
        }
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
    /// The entries shared by runs in the same project.
    pub entries: ProjectEntries,
    /// Whether the CLI reports its session to the run's session file, or starts in `new_session`.
    pub captures: bool,
    /// The initial session ID, if known at launch ([`LaunchPlan::session`]). The run's session file
    /// records it at launch.
    pub new_session: Option<String>,
    /// How the CLI gets Facade Framework's tools or why it runs without them.
    pub tools: GivenTools,
    /// Whether the relay configuration that the command loads holds the run's credential.
    pub uses_run_credential: bool,
    /// Visible descriptions of the changes made for this launch.
    pub notes: Vec<String>,
    /// Those of `notes` that the daemon log holds too.
    pub warnings: Vec<String>,
}

impl fmt::Debug for CommandLine {
    /// Leaves out the command, variables and files, which can hold the run's credential.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CommandLine")
            .field("captures", &self.captures)
            .field("uses_run_credential", &self.uses_run_credential)
            .finish_non_exhaustive()
    }
}

/// Composes the launch of `run`. An error refuses it, before anything of it is written.
///
/// `installed` says whether the relay's program exists. The kernel calls `installed` at most once,
/// and only if the launch would provide tools or the driver refuses the launch. If the program is
/// missing, the kernel discards the first result and prepares the launch again without the relay.
/// No tool arguments, files, permissions, environment variables, notes or refusals carry over from
/// the first attempt (START-18).
pub fn plan(run: &Run, installed: impl FnOnce() -> bool) -> Result<CommandLine, ErrorBody> {
    let launch = compose(run);
    let relay = match &launch {
        Ok(launch) if !launch.tools.given() => None,
        _ => run.relay,
    };
    let Some(relay) = relay.filter(|_| !installed()) else {
        return launch;
    };
    let without_tools = Run {
        relay: None,
        ..*run
    };
    Ok(CommandLine {
        tools: GivenTools::NotGiven(format!("there is no facade-mcp at {}", relay.program)),
        ..compose(&without_tools)?
    })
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
    plan.files.sort_by_key(|file| file.part);
    let command = plan.command(&run);
    let uses_run_credential = holds_credential(&run, &plan.tools);
    let notes = launch_notes(&run, &plan);
    let files = plan.files.into_iter().map(|file| (file.name, file.text));
    let warnings = (plan.notes.into_iter()).filter(|(at, _)| *at == NoteAt::Warning);
    Ok(CommandLine {
        command,
        env: plan.env,
        files: files.collect(),
        entries: plan.entries,
        captures: plan.captures || plan.session.is_some(),
        new_session: plan.session,
        tools: plan.tools,
        uses_run_credential,
        notes,
        warnings: warnings.map(|(_, note)| note).collect(),
    })
}

/// The CLI's own arguments, and the selected approval mode's.
fn rule_args(run: &Run) -> Vec<String> {
    let launch = &run.profile().launch;
    let mode = match run.yolo {
        true => &launch.yolo.work.args,
        false => &launch.yolo.off_args,
    };
    [&launch.args[..], mode].concat()
}

/// Whether the run's own server gives it `tools` and holds its credential.
fn holds_credential(run: &Run, tools: &GivenTools) -> bool {
    let own = matches!(tools, GivenTools::Injected { server, .. } if *server != RunServer::Reused);
    own && run.relay.is_some_and(|relay| !relay.credential.is_empty())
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
    } else if let Some(option) = args.last_wins
        && !grammar.found(&args.words, option).is_empty()
        && let Some(ours) = grammar.found(&tools, option).first()
    {
        let ours: Vec<_> = (tools.drain(ours.index..ours.index + ours.span)).collect();
        add_late(&ours);
    }
    add_late(startup_args(run));
    [before, &tools, &args.settings, after, &words].concat()
}

/// Builds the launch notes for `plan`.
fn launch_notes(run: &Run, plan: &LaunchPlan) -> Vec<String> {
    let profile = run.profile();
    let rule = &profile.launch;
    let resume = profile.session.resume.iter().flatten();
    // Some overlays keep the person's options first and append their own.
    let settings = &plan.args.settings;
    let described = rule.notes.argument_tail.unwrap_or(settings.len());
    let mut notes = Notes {
        rule,
        run,
        plan,
        subcommands: rule.args.iter().chain(resume).map(String::as_str).collect(),
        settings_applied: !settings.is_empty()
            || (!plan.args.report.is_empty() && profile.session.report.hook_settings),
        lines: Vec::new(),
    };
    notes.arguments(&plan.first);
    notes.arguments(&plan.args.report);
    notes.arguments(&plan.args.tools);
    notes.arguments(&settings[settings.len().saturating_sub(described)..]);
    if !plan.args.late_noted {
        notes.arguments(&plan.args.late);
    }
    notes.arguments(startup_args(run));
    notes.environment_changes();
    notes.server();
    notes.hooks();
    notes.driver(NoteAt::Report);
    notes.report_missing();
    notes.files();
    notes.configuration();
    notes.driver(NoteAt::Warning);
    notes.driver(NoteAt::End);
    notes.lines
}

struct Notes<'a> {
    rule: &'a LaunchRule,
    run: &'a Run<'a>,
    plan: &'a LaunchPlan,
    /// The words that the rule's own arguments start or resume a session with.
    subcommands: Vec<&'a str>,
    settings_applied: bool,
    lines: Vec<String>,
}

impl Notes<'_> {
    fn push(&mut self, message: impl Into<String>) {
        self.lines.push(message.into());
    }

    fn driver(&mut self, at: NoteAt) {
        let notes = self.plan.notes.iter().filter(|(place, _)| *place == at);
        self.lines.extend(notes.map(|(_, note)| note.clone()));
    }

    fn arguments(&mut self, added: &[String]) {
        let (grammar, shown) = (self.run.profile().arguments(), &self.rule.notes);
        let key = |option: &str, value: &str| self.key(option, value);
        let added = grammar.describe_added(added, &shown.values, key, &self.subcommands);
        self.lines.extend(added.into_iter().map(|part| match part {
            Added::Option {
                name,
                value: Some(value),
            } => format!("Set {name} to {value}."),
            Added::Option { name, value: None } => format!("Added {name}."),
            Added::Key { name, key } => format!("Set {key} with {name}."),
            Added::Subcommand(word) => format!("Selected the {word} subcommand."),
        }));
    }

    /// Returns the key from the `key=value` pair in `value` if the rule allows the launch notes to
    /// show it or Facade Framework manages the key for `option`. The key may contain only ASCII
    /// letters, digits, dots, hyphens and underscores.
    fn key(&self, option: &str, value: &str) -> Option<String> {
        let (key, _) = value.split_once('=')?;
        let shown = self.rule.notes.keys.iter().any(|shown| shown == key)
            || self.run.cli.managed_key(option, value).is_some();
        let plain = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-');
        (shown && key.bytes().all(plain)).then(|| key.to_owned())
    }

    fn environment_changes(&mut self) {
        let mut variables = self.plan.env.own.clone();
        variables.extend(self.plan.env.settings.clone());
        for (name, value) in &variables {
            if env_var(self.run.env, name) == Some(value) {
                continue;
            }
            let purpose = match name.to_ascii_uppercase().as_str() {
                "FACADE_RUN_TOKEN" => "to authenticate the run's relay with a private credential",
                _ => (self.run.profile().variables().variables.iter())
                    .filter(|variable| variable.name.eq_ignore_ascii_case(name))
                    .find_map(|variable| variable.note.as_deref())
                    .unwrap_or("for the run's CLI configuration"),
            };
            self.push(format!("Set {name} {purpose}."));
        }
    }

    fn server(&mut self) {
        let GivenTools::Injected { server, .. } = &self.plan.tools else {
            return;
        };
        if let Some(server) = server.name() {
            self.push(format!(
                "Configured the {server} MCP server to start and stop agents, send and read \
                 messages, and read or type into their terminals."
            ));
            self.lines.extend(self.rule.notes.precedence.clone());
        } else {
            self.push("Used the existing Facade Framework MCP server from the CLI configuration.");
        }
    }

    fn hooks(&mut self) {
        let notes = &self.rule.notes;
        if self.plan.tools.given() {
            self.lines.extend_from_slice(&notes.tools);
            if self.settings_applied {
                self.lines.extend_from_slice(&notes.tools_settings);
            }
        }
        if !self.plan.captures {
            return;
        }
        if let Some(lines) = &notes.capture {
            self.lines.extend_from_slice(lines);
        } else {
            self.push("Added a SessionStart hook to track the CLI session.");
        }
        if self.plan.session.is_some() {
            self.lines.extend(notes.new_session.clone());
        }
    }

    fn report_missing(&mut self) {
        if self.run.session_file.is_some() && !self.plan.captures {
            self.push(
                "Kept the CLI's settings because Facade Framework could not add CLI session \
                 reporting.",
            );
        }
    }

    fn files(&mut self) {
        let files = self.plan.files.iter();
        for RunFile { name, .. } in files.filter(|file| file.part != FilePart::Noted) {
            self.push(format!(
                "Wrote {name} in this run's private folder. Facade Framework removes this file \
                 when the run ends."
            ));
        }
    }

    fn configuration(&mut self) {
        let notes = &self.rule.notes;
        let entry = self.plan.entries.tools.as_ref();
        if self.plan.tools.given() {
            if self.settings_applied {
                self.lines.extend(notes.configured_tools.clone());
            }
            let permission_applied = match notes.permission {
                Permission::Settings => self.settings_applied,
                Permission::Entry => entry.is_some(),
                Permission::Tools => true,
                Permission::Attended => !self.run.yolo,
                Permission::None => false,
            };
            if permission_applied {
                self.push("Configured the CLI to allow Facade Framework tools for this run.");
            }
        }
        if let Some(note) = entry.and_then(|entry| entry.launch_note()) {
            self.push(note);
        } else if let Some(entry) = entry {
            self.push(format!(
                "Added the facade MCP server to {} where it was missing. Runs of this CLI in this \
                 folder share the entry because the CLI reads MCP servers only from its own and the \
                 project's configuration files. The entry contains no run credentials, so its \
                 server does not start in sessions launched outside Facade Framework. After the \
                 last run using it ends, Facade Framework restores the original file if it is \
                 unchanged, or removes only its own entry from an edited file.",
                entry.file.display()
            ));
        }
        self.driver(NoteAt::Settings);
        if self.settings_applied && self.run.unattended {
            self.lines.extend(notes.unattended.clone());
        }
        for (arg, note) in &notes.arguments {
            if self.rule.args.contains(arg) {
                self.push(note);
            }
        }
        if self.run.trusts_folder() {
            self.lines.extend_from_slice(&notes.trust);
            if self.settings_applied {
                self.lines.extend_from_slice(&notes.trust_settings);
            }
        }
    }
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
            origin: LaunchOrigin::Person,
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
        let server = RunServer::Default;
        let config = None;
        assert_eq!(given.tools, GivenTools::Injected { server, config });
        assert!(given.uses_run_credential);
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
            assert_eq!(run.settings_folder(), file.map(|_| run.folder));
        }
    }

    /// LIFE-48: a CLI that reports its session gets an ID only at a start that chooses none, and
    /// the run knows that session even where nothing could be added to report later changes.
    #[test]
    fn life_48_a_cli_that_reports_its_session_starts_in_the_one_it_is_given() {
        const ID: &str = "86da4482-2bae-4a45-b193-a5664c19826a";
        let more = json!({ "session": {
            "new": ["--id=${session_id}"], "resume": ["-r", "${session_id}"],
            "options": ["-r", "--continue"], "subcommands": ["fork"],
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
        for words in [&["-r", ID][..], &["--continue"], &["fork", ID]] {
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
