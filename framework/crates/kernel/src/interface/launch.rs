//! Builds the command line, environment changes, file contents and launch notes for a start or
//! resume. The kernel combines the CLI's `launch` rules, YOLO settings, session arguments, the
//! driver's additions and the person's arguments. The daemon writes the files.
//!
//! If the plan includes tools but the relay program is missing, the kernel rebuilds the plan
//! without the relay so that no settings or permissions for those tools remain.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use facade_base::launch::LaunchCommand;
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::system::{SYSTEM, System, env_var};
use regex::{Captures, Regex};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::interface::arguments::{Added, ArgsGrammar, Choices, chooses_session, named_session};
use crate::interface::catalog::{Catalog, Cli, Env, Profile, given, is_literal};
use crate::interface::config::{merge_settings, toml_string};
use crate::interface::environment::{EnvironmentRule, RunVariables, Variable};
use crate::interface::hooks::{HookArg, HookHost, hook_command};
use crate::interface::mcp::{Relay, SERVER};
use crate::interface::project::ProjectEntries;
use crate::interface::rule_text::Wrong;
use crate::interface::session::{self, Capture};

/// Where a hook reads the instructions for its run.
pub const INSTRUCTIONS_FILE: &str = "instructions.md";

/// Where the start's folder goes: `${folder}` as given, `${folder_toml}` quoted for TOML.
static FOLDER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$\{folder(_toml)?\}").expect("the folder pattern is valid"));

/// How the CLI starts: its arguments, its environment and what the launch notes say.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LaunchRule {
    /// Arguments right after the program.
    #[serde(default)]
    pub args: Vec<String>,
    /// Arguments of an unattended run, after the other launch arguments.
    #[serde(default)]
    pub(crate) unattended_args: Vec<String>,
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
    /// What differs on Windows.
    #[serde(default)]
    pub windows: LaunchWindows,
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

/// Arguments and settings added to a run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunOptions {
    /// Arguments, with the folder as `${folder}`, or as `${folder_toml}` quoted for TOML.
    #[serde(default)]
    pub(crate) args: Vec<String>,
    /// An object merged over the person's settings, in the CLI's own format, with `${folder}`
    /// in its strings.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Map<String, Value>")]
    pub(crate) settings: Option<Map<String, Value>>,
}

/// What differs on Windows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LaunchWindows {
    /// How the CLI spells a folder that is a TOML key.
    #[serde(default)]
    pub folder_case: FolderCase,
}

/// How a CLI spells a folder on Windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FolderCase {
    /// As it is.
    #[default]
    AsIs,
    /// With its ASCII letters in lower case.
    AsciiLower,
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
            ("unattended_args", &self.unattended_args),
            ("yolo.off_args", &self.yolo.off_args),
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
        self.yolo.work.check("work")?;
        self.yolo.startup.check("startup")?;
        self.env.check()
    }
}

impl RunOptions {
    /// The extra arguments for a start in `folder`, which a TOML key spells as `case` says.
    fn args(&self, folder: &Path, case: FolderCase) -> Vec<String> {
        let path = folder.to_string_lossy();
        let resolved = if self.args.iter().any(|arg| arg.contains("${folder_toml}")) {
            facade_base::files::real_path(folder).ok()
        } else {
            None
        };
        let resolved = resolved.as_deref().unwrap_or(folder).to_string_lossy();
        let quoted = toml_string(&toml_folder(&resolved, case));
        let fill = |arg: &String| with_folder(arg, &path, &quoted);
        self.args.iter().map(fill).collect()
    }

    /// The extra run settings for a start in `folder`, if the rule has any.
    fn settings(&self, folder: &Path) -> Option<Value> {
        let path = folder.to_string_lossy();
        let mut settings = Value::Object(self.settings.clone()?);
        for_each_string(&mut settings, &mut |text| {
            *text = with_folder(text, &path, &path)
        });
        Some(settings)
    }

    fn check(&self, section: &str) -> Result<(), Wrong> {
        let open = |arg: &String| !is_literal(&FOLDER.replace_all(arg, ""));
        match self.args.iter().position(open) {
            Some(index) => Err(Wrong::value(
                format!("launch.yolo.{section}.args[{index}]"),
                format!(
                    "launch.yolo.{section}.args contains {:?}. Remove any NUL characters and use \
                     only ${{folder}} or ${{folder_toml}} as placeholders",
                    self.args[index]
                ),
            )),
            None => Ok(()),
        }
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
    fn prepare(&self, _run: &Run, _plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        Ok(())
    }

    /// Checks the resolved command on Windows, before anything of the launch is written.
    /// `scoped_effort` is the plan's ([`LaunchPlan::scoped_effort`]).
    fn check_windows_command(
        &self,
        _command: &LaunchCommand,
        _env: &Env,
        _scoped_effort: bool,
        _origin: LaunchOrigin,
    ) -> Result<(), ErrorBody> {
        Ok(())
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

    /// The folder the run may trust as it starts: YOLO is on and no person is there to ask.
    pub fn startup_folder(&self) -> Option<&'a Path> {
        (self.yolo && self.unattended).then_some(self.cwd)
    }

    /// Where files of the run's settings go: its folder, for a run that has the relay or reports
    /// its session. None for one that has neither, which writes no settings.
    pub fn settings_folder(&self) -> Option<&'a Path> {
        (self.relay.is_some() || self.session_file.is_some()).then_some(self.folder)
    }

    /// What YOLO, and trust at startup, add to the CLI's settings. None where they add nothing.
    pub fn yolo_settings(&self) -> Option<Value> {
        let yolo = &self.profile().launch.yolo;
        let work = self.yolo.then(|| yolo.work.settings(self.cwd)).flatten();
        let startup = (self.startup_folder()).and_then(|folder| yolo.startup.settings(folder));
        let mut settings = None;
        for added in work.into_iter().chain(startup) {
            merge_settings(settings.get_or_insert_with(|| json!({})), &added);
        }
        settings
    }

    /// What the run's hooks run and the home they name.
    pub fn hook_host(&self) -> HookHost<'a> {
        HookHost {
            facade: self.facade,
            home: Some(self.home),
        }
    }

    /// The command of the CLI's session-start hook, with `variables` set. None for a run that
    /// reports no session.
    pub fn session_hook<'v>(
        &self,
        variables: impl IntoIterator<Item = (&'v str, &'v str)>,
    ) -> Option<String> {
        self.start_hook(variables, false)
    }

    /// The same command, which where `instructs` also gives the model the run's instructions, for a
    /// CLI that takes them from this hook (START-5).
    pub fn start_hook<'v>(
        &self,
        variables: impl IntoIterator<Item = (&'v str, &'v str)>,
        instructs: bool,
    ) -> Option<String> {
        let file = self.session_file?.to_string_lossy();
        let profile = self.profile();
        let args = [
            HookArg::Literal(&file),
            HookArg::Word("--cli"),
            HookArg::Word(&profile.catalog.cli),
            HookArg::Word("--instructions"),
        ];
        let args = &args[..if instructs { 4 } else { 3 }];
        Some(hook_command(
            profile,
            self.hook_host(),
            "session-start",
            args,
            variables,
        ))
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
    /// The entries that the runs in one project share, made as
    /// [`Project::recover`](crate::interface::project::Project::recover) makes them for the same
    /// programs, so that a run found after a restart keeps using those it started with. They hold
    /// no run's identity.
    pub entries: ProjectEntries,
    /// Whether the plan has the CLI report its session to the run's session file. A driver sets it
    /// only once the arguments, files, variables or entry that do so are in the plan.
    pub captures: bool,
    /// Whether arguments of the plan keep the effort the person or agent chose to this run.
    pub scoped_effort: bool,
    /// How the CLI is given the tools. [`give_tools`](Self::give_tools) sets it, and a driver then
    /// adds the server's name or the person's configuration file where the run has them.
    pub tools: GivenTools,
    /// What the launch notes say beyond what the kernel can tell from the rest of the plan, each
    /// with its place among them.
    pub notes: Vec<(NoteAt, String)>,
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
    /// The session the CLI starts in, where it is known from the launch: the ID Facade Framework
    /// picked and gave it, or, for a CLI whose session is captured at launch, the one the person's
    /// words name. The run's session file records it from the start.
    pub new_session: Option<String>,
    /// How the CLI gets Facade Framework's tools or why it runs without them.
    pub tools: GivenTools,
    /// Whether the relay configuration that the command loads holds the run's credential.
    pub uses_run_credential: bool,
    /// Whether the arguments limit the selected effort to this run. [`check`] uses this flag
    /// on Windows.
    pub scoped_effort: bool,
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
/// `installed` says whether the relay's program exists. It is asked only of a launch that has the
/// tools. Without the program the launch is composed again without the relay, so that no argument,
/// file, permission, variable or note of the tools stays (START-18).
pub fn plan(run: &Run, installed: impl FnOnce() -> bool) -> Result<CommandLine, ErrorBody> {
    let launch = compose(run)?;
    let relay = run.relay.filter(|_| launch.tools.given());
    let Some(relay) = relay.filter(|_| !installed()) else {
        return Ok(launch);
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

/// ARCH-6. Checks the resolved command on Windows ([`Launch::check_windows_command`]). Other
/// systems pass each argument to the program as it is.
pub fn check(
    cli: &Cli,
    command: &LaunchCommand,
    env: &Env,
    scoped_effort: bool,
    origin: LaunchOrigin,
) -> Result<(), ErrorBody> {
    match SYSTEM {
        System::Unix => Ok(()),
        System::Windows => cli
            .driver()
            .check_windows_command(command, env, scoped_effort, origin),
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

/// The folder as `${folder_toml}` writes it: on Windows spelled as `case`, the CLI's
/// `launch.windows.folder_case`, says.
pub fn toml_folder(path: &str, case: FolderCase) -> String {
    match (SYSTEM, case) {
        (System::Windows, FolderCase::AsciiLower) => path.to_ascii_lowercase(),
        (System::Windows, FolderCase::AsIs) | (System::Unix, _) => path.to_string(),
    }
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
    let mut command = vec![profile.program.name.clone()];
    let mut new_session = None;
    let replayed;
    let mut run = *run;
    if let Some(id) = run.resume {
        command.extend(session::resume_args(profile, id).ok_or_else(|| {
            ErrorBody::new(
                Reason::Unavailable,
                format!("{} sessions cannot be resumed", run.cli.name()),
            )
        })?);
        command.extend(rule_args(&run));
        replayed = run.cli.replayable(run.words);
        run.words = &replayed;
    } else {
        command.extend(rule_args(&run));
        if run.session_file.is_some()
            && let Some((id, args)) = picked_session(profile, run.words)
        {
            new_session = Some(id);
            command.extend(args);
        }
    }
    let mut plan = LaunchPlan::default();
    plan.args.words = run.words.to_vec();
    run.cli.driver().prepare(&run, &mut plan)?;
    let uses_run_credential = holds_credential(&run, &plan.tools);
    let captures = plan.captures || new_session.is_some();
    if profile.session.capture == Capture::Launch {
        plan.captures = captures;
    }
    plan.env.settings = settings_variables(&run, std::mem::take(&mut plan.env.settings));
    plan.files.sort_by_key(|file| file.part);
    let overrides = overrides(&run);
    let notes = launch_notes(
        &run,
        &plan,
        new_session.is_some(),
        &command[1..],
        &overrides,
    );
    command.extend(arguments(&run, &plan, overrides));
    let files = plan.files.into_iter().map(|file| (file.name, file.text));
    let warnings = (plan.notes.into_iter()).filter(|(at, _)| *at == NoteAt::Warning);
    Ok(CommandLine {
        command,
        env: plan.env,
        files: files.collect(),
        entries: plan.entries,
        captures,
        new_session,
        tools: plan.tools,
        uses_run_credential,
        scoped_effort: plan.scoped_effort,
        notes,
        warnings: warnings.map(|(_, note)| note).collect(),
    })
}

/// The CLI's own arguments, and the selected approval mode's.
fn rule_args(run: &Run) -> Vec<String> {
    let launch = &run.profile().launch;
    let mode = match run.yolo {
        true => launch.yolo.work.args(run.cwd, launch.windows.folder_case),
        false => launch.yolo.off_args.clone(),
    };
    [launch.args.clone(), mode].concat()
}

/// A new session's ID and the arguments that give it to the CLI, for a CLI that takes one: a
/// random UUID, version 4. Where the person's `words` choose the session, nothing is added: it is
/// the one they name for a CLI whose session is captured at launch, and the one the CLI reports
/// for any other (LIFE-48).
fn picked_session(profile: &Profile, words: &[String]) -> Option<(String, Vec<String>)> {
    let new = profile.session.new.as_deref()?;
    if profile.session.capture == Capture::Launch {
        if let Some(named) = named_session(profile, words) {
            return Some((named, Vec::new()));
        }
    } else if chooses_session(profile, words) {
        return None;
    }
    let id = facade_base::system::random_uuid();
    Some((id.clone(), session::with_id(new, &id)))
}

/// Whether the run's own server gives it `tools` and holds its credential.
fn holds_credential(run: &Run, tools: &GivenTools) -> bool {
    let own = matches!(tools, GivenTools::Injected { server, .. } if *server != RunServer::Reused);
    own && run.relay.is_some_and(|relay| !relay.credential.is_empty())
}

/// The settings variables of the run: those that the CLI's JSON sets for every run and for one
/// without a person, then the driver's, `added`, then YOLO's and those of trust at startup.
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
    if run.yolo {
        settings.extend(set(|variable| &variable.work));
    }
    if run.startup_folder().is_some() {
        settings.extend(set(|variable| &variable.startup));
    }
    settings
}

/// What a run without a person adds after the person's options: the rule's overrides and the
/// startup trust controls.
fn overrides(run: &Run) -> Vec<String> {
    if !run.unattended {
        return Vec::new();
    }
    let launch = &run.profile().launch;
    let startup = run
        .startup_folder()
        .map(|folder| launch.yolo.startup.args(folder, launch.windows.folder_case));
    [launch.unattended_args.clone(), startup.unwrap_or_default()].concat()
}

/// What follows the rule's arguments and the choice of a session. A start puts the tools', the
/// merged settings' and the session report's before the person's words. A resume puts the session
/// report's first.
///
/// An option of the tools' that takes every value up to the next option never comes right before
/// the person's words, which it would take as its own: options that take one value each follow it,
/// or else it goes after the person's words, before a `--` of theirs.
fn arguments(run: &Run, plan: &LaunchPlan, overrides: Vec<String>) -> Vec<String> {
    let grammar = run.profile().arguments();
    let args = &plan.args;
    let mut words = args.words.clone();
    let mut add_late = |added: Vec<String>| {
        let end = grammar.end_of_options(&words);
        words.splice(end..end, added);
    };
    add_late(args.late.clone());
    let (before, after) = match run.resume {
        None => (&[][..], &args.report[..]),
        Some(_) => (&args.report[..], &[][..]),
    };
    let mut tools = args.tools.clone();
    let precede_words = args.settings.is_empty() && after.is_empty();
    if precede_words && grammar.takes_what_follows(&tools) {
        add_late(std::mem::take(&mut tools));
    } else if let Some(option) = args.last_wins
        && !grammar.found(&args.words, option).is_empty()
        && let Some(ours) = grammar.found(&tools, option).first()
    {
        add_late(tools.drain(ours.index..ours.index + ours.span).collect());
    }
    add_late(overrides);
    [before, &tools, &args.settings, after, &words].concat()
}

/// What the launch notes say of `plan`, whose command starts with the arguments `first` and gets
/// `overrides` after the person's options. `new_session` says that Facade Framework knows the new
/// session from the launch.
fn launch_notes(
    run: &Run,
    plan: &LaunchPlan,
    new_session: bool,
    first: &[String],
    overrides: &[String],
) -> Vec<String> {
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
        new_session,
        subcommands: rule.args.iter().chain(resume).map(String::as_str).collect(),
        settings_applied: !settings.is_empty()
            || (!plan.args.report.is_empty() && profile.session.report.hook_settings),
        lines: Vec::new(),
    };
    notes.arguments(first);
    notes.arguments(&plan.args.report);
    notes.arguments(&plan.args.tools);
    notes.arguments(&settings[settings.len().saturating_sub(described)..]);
    if !plan.args.late_noted {
        notes.arguments(&plan.args.late);
    }
    notes.arguments(overrides);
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
    new_session: bool,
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
        let added = grammar.describe_added(added, &shown.values, &shown.keys, &self.subcommands);
        self.lines.extend(added.into_iter().map(|part| match part {
            Added::Option {
                name,
                value: Some(value),
            } => format!("Set {name} to {value}."),
            Added::Option { name, value: None } => format!("Added {name}."),
            Added::Override {
                flag,
                key: Some(key),
            } => format!("Set {key} with {flag}."),
            Added::Override { flag, key: None } => format!("Added {flag}."),
            Added::Subcommand(word) => format!("Selected the {word} subcommand."),
        }));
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
        if self.new_session {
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
        if self.run.startup_folder().is_some() {
            self.lines.extend_from_slice(&notes.trust);
            if self.settings_applied {
                self.lines.extend_from_slice(&notes.trust_settings);
            }
        }
    }
}

/// `text` with each `${folder}` replaced by `path` and each `${folder_toml}` by `quoted`. A path
/// that itself holds a placeholder is not filled again.
fn with_folder(text: &str, path: &str, quoted: &str) -> String {
    let pick = |found: &Captures| if found.get(1).is_some() { quoted } else { path }.to_string();
    FOLDER.replace_all(text, pick).into_owned()
}

/// Calls `change` on every string anywhere inside `value`.
fn for_each_string(value: &mut Value, change: &mut impl FnMut(&mut String)) {
    match value {
        Value::String(text) => change(text),
        Value::Array(items) => {
            for item in items {
                for_each_string(item, change);
            }
        }
        Value::Object(members) => {
            for item in members.values_mut() {
                for_each_string(item, change);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::interface::catalog::{Program, Registration};
    use crate::interface::project::Project;
    use crate::interface::reading::Reading;
    use crate::interface::session::Session;
    use crate::test_support::profile_json;

    /// Gives the tools and reports its session, or cannot, as its fields say.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Reporting {
        conflict: Option<String>,
    }

    impl Program for Reporting {}

    impl Project for Reporting {}

    impl Session for Reporting {}

    impl Reading for Reporting {}

    impl Launch for Reporting {
        fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
            let tools = plan.give_tools(run, |relay| {
                let arg = format!("--mcp={}", relay.program);
                self.conflict.clone().map_or(Ok(arg), Err)
            });
            if let Some(arg) = tools {
                plan.args.tools.push(arg);
                plan.env.own.insert("TOOLS".into(), "1".into());
            }
            plan.args.report.extend(run.session_hook([]));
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

    impl Project for Failing {}

    impl Session for Failing {}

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
            "session": { "capture": "session_start", "resume": ["resume", "${session_id}"] },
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
            Catalog::new(vec![Registration::rule_only("plain", json)].leak())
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

    /// A folder with dots, as every `.worktrees` folder has, both quotes, a backslash, a space and
    /// a control character.
    const FOLDER_TEXT: &str = "/work/app.worktrees/it's \"quoted\" \\ here\u{7f}";

    fn rule(text: Value) -> RunOptions {
        serde_json::from_value(text).unwrap()
    }

    /// The folder fills its placeholders whole, as a TOML string where the argument asks for one:
    /// a TOML parser reads the folder itself back as the key of a `projects` table, whatever
    /// dots and quotes it holds.
    #[test]
    fn the_folder_fills_the_arguments_as_it_is_or_as_a_toml_string() {
        let trusting = rule(json!({
            "args": [
                "--bypass", "-c", "projects={ ${folder_toml} = { trust_level = \"trusted\" } }",
                "--at=${folder}",
            ],
        }));
        let args = trusting.args(Path::new(FOLDER_TEXT), FolderCase::AsIs);
        assert_eq!(args[..2], ["--bypass", "-c"]);
        assert_eq!(args[3], format!("--at={FOLDER_TEXT}"));
        let table: toml::Table = toml::from_str(&args[2]).unwrap();
        let projects = table["projects"].as_table().unwrap();
        assert_eq!(
            projects.keys().collect::<Vec<_>>(),
            [FOLDER_TEXT],
            "{}",
            args[2]
        );
        assert_eq!(
            projects[FOLDER_TEXT]["trust_level"].as_str(),
            Some("trusted")
        );
        assert_eq!(
            rule(json!({ "args": ["--folder", "${folder}${folder}"] }))
                .args(Path::new("/a/${folder}"), FolderCase::AsIs),
            ["--folder", "/a/${folder}/a/${folder}"],
            "filled once"
        );
    }

    /// Settings name the folder in their strings and merge into the person's: objects key by key,
    /// lists joined, values replaced, and a setting of the person's of another kind kept.
    #[test]
    fn settings_name_the_folder_and_merge_into_the_person_s() {
        let trusting = rule(json!({ "settings": { "trustedWorkspaces": ["${folder}"] } }));
        assert_eq!(
            trusting.settings(Path::new(FOLDER_TEXT)),
            Some(json!({ "trustedWorkspaces": [FOLDER_TEXT] }))
        );
        let mut own = json!({
            "sandbox": { "enabled": true, "excludedCommands": ["git"] }, "skip": false,
            "list": ["a"], "odd": "text", "keep": 1,
        });
        merge_settings(
            &mut own,
            &json!({
                "sandbox": { "enabled": false }, "skip": true, "list": ["a", "b"], "odd": ["x"],
                "new": { "on": true },
            }),
        );
        assert_eq!(
            own,
            json!({
                "sandbox": { "enabled": false, "excludedCommands": ["git"] }, "skip": true,
                "list": ["a", "b"], "odd": "text", "keep": 1, "new": { "on": true },
            })
        );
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
            "capture": "launch", "new": ["-s", "${session_id}"], "resume": ["-r", "${session_id}"],
        } });
        let json = profile_json("sample", &more).to_string().leak();
        let plain = Registration::rule_only("sample", json);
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
            "capture": "session_start", "new": ["--id=${session_id}"],
            "resume": ["-r", "${session_id}"], "options": ["-r", "--continue"],
            "subcommands": ["fork"],
        } });
        let json = profile_json("sample", &more).to_string().leak();
        let plain = Registration::rule_only("sample", json);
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
            Registration::rule_only("plain", plain.to_string().leak()),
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

    /// A folder that is a TOML key keeps its case, apart from a CLI whose rule lowers it on
    /// Windows.
    #[test]
    fn a_toml_folder_key_is_lowered_only_where_the_rule_lowers_it_on_windows() {
        let folder = r"C:\Work\App";
        assert_eq!(toml_folder(folder, FolderCase::AsIs), folder);
        let lowered = toml_folder(folder, FolderCase::AsciiLower);
        match SYSTEM {
            System::Windows => assert_eq!(lowered, r"c:\work\app"),
            System::Unix => assert_eq!(lowered, folder),
        }
    }
}
