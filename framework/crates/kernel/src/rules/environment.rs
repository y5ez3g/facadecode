//! Builds the environment for a run and restores settings for child runs. A new run gets its own
//! identity and terminal settings. It keeps `TERM_PROGRAM` and `TERM_PROGRAM_VERSION` because a
//! CLI may adapt its display to the terminal in use.
//!
//! The CLI's `launch.env` rules assign roles to variables so that launch code, hooks and relays
//! can look them up by role.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use facade_base::system::{env_var, remove_env_var, same_variable, set_env_var};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::rules::catalog::{Catalog, Cli, Env, given};
use crate::rules::rule_text::Wrong;

/// Travels with a run's environment so a Shell command inside the run can restore its inputs.
pub const LAUNCH_ENV: &str = "FACADE_LAUNCH_ENV";

/// Travels with a run whose CLI entry's `env` sets or removes variables, so a launch that reuses
/// the run's environment takes them back (SET-10, START-57): each name, with the fingerprint of
/// the value the entry set, or null where the entry removed the variable. It holds no value.
pub const ENTRY_ENV: &str = "FACADE_ENTRY_ENV";

/// The file in a run's folder that keeps the value its wiring replaced.
pub const WIRING_INPUT: &str = "wiring-input.json";

/// START-36: the variable that names the run's folder to a session hook that the runs in a project
/// share, where its driver sets it.
pub const RUN_FOLDER: &str = "FACADE_RUN";

/// A run never inherits these variables because they identify an enclosing run or describe the
/// terminal or program that started Facade Framework.
const FACADE_VARIABLES: &[&str] = &[
    "FACADE_AGENT",
    "FACADE_CODE_SESSION_FILE",
    "FACADE_CODE_TITLE_COMMAND",
    RUN_FOLDER,
    "FACADE_RUN_TOKEN",
    "FACADE_PTYD",
    facade_base::launch::LAUNCH_CONTEXT,
    "FACADE_ELECTRON_RUN_AS_NODE",
    "ELECTRON_RUN_AS_NODE",
    "SNAP",
    "TERM",
    "COLORTERM",
    "PWD",
    "STY",
    "TERMINAL_EMULATOR",
    "WT_SESSION",
    "TERM_SESSION_ID",
    "__CFBundleIdentifier",
];

/// Prefixes of terminal and application variables to drop, except those in [`KEPT_VARIABLES`].
const DROPPED_PREFIXES: &[&str] = &[
    "ELECTRON_",
    "VSCODE_",
    "SNAP_",
    "GDK_PIXBUF_",
    "ITERM_",
    "LC_TERMINAL",
    "KITTY_",
    "GHOSTTY_",
    "WEZTERM_",
    "ALACRITTY_",
    "TMUX",
];

/// Variables of VS Code's terminals that a run keeps, though [`DROPPED_PREFIXES`] has their prefix.
const KEPT_VARIABLES: &[&str] = &[
    "VSCODE_IPC_HOOK_CLI",
    "VSCODE_PORTABLE",
    "VSCODE_SHELL_LOGIN",
    "VSCODE_ENV_REPLACE",
    "VSCODE_ENV_APPEND",
    "VSCODE_ENV_PREPEND",
];

/// The environment variables the CLI reads or a run sets.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentRule {
    /// The variables, each named once. The first with the `session` role names the current
    /// session.
    #[serde(default)]
    pub variables: Vec<Variable>,
}

impl EnvironmentRule {
    /// The variables with the requested role, in file order.
    pub fn with_role(&self, role: Role) -> impl Iterator<Item = &Variable> {
        self.variables
            .iter()
            .filter(move |variable| variable.roles.contains(&role))
    }

    /// The name of the first variable with `role`.
    pub(crate) fn name_of(&self, role: Role) -> Option<&str> {
        let variable = self.with_role(role).next()?;
        Some(&variable.name)
    }

    pub(crate) fn check(&self) -> Result<(), Wrong> {
        let mut names = HashSet::new();
        for (index, variable) in self.variables.iter().enumerate() {
            let name = &variable.name;
            let problem = |what: &str| {
                let key = format!("launch.env.variables[{index}]");
                Err(Wrong::value(
                    key,
                    format!("launch.env.variables: {name:?} {what}"),
                ))
            };
            if name.is_empty() || name.contains(['=', '\0']) {
                return problem("is not a valid variable name");
            }
            if !names.insert(name) {
                return problem("is listed twice");
            }
            let roles = &variable.roles;
            if (1..roles.len()).any(|at| roles[..at].contains(&roles[at])) {
                return problem("lists the same role more than once");
            }
            // The CLI's own code sets a variable that has only a note.
            let unused = variable.values().next().is_none() && variable.note.is_none();
            if roles.is_empty() && unused {
                return problem("needs a role, a value or a note");
            }
            if roles.contains(&Role::RelaySession) && !roles.contains(&Role::Session) {
                return problem("needs the session role when it has the relay_session role");
            }
        }
        if self.with_role(Role::RelaySession).count() > 1 {
            return Err(Wrong::value(
                "launch.env.variables",
                "only one variable in launch.env.variables can have the relay_session role",
            ));
        }
        Ok(())
    }
}

/// One environment variable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Variable {
    /// The variable's name.
    pub name: String,
    /// What the variable is for.
    #[serde(default)]
    pub(crate) roles: Vec<Role>,
    /// The value every start and resume sets for the run alone.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub(crate) set: Option<String>,
    /// The value an unattended run sets.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub(crate) unattended: Option<String>,
    /// The value a run with YOLO on sets.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub(crate) work: Option<String>,
    /// The value an unattended start with YOLO on sets.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub(crate) startup: Option<String>,
    /// The value a run sets where giving it Facade Framework's tools needs it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub conditional: Option<String>,
    /// What the launch notes say of the value.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub(crate) note: Option<String>,
}

impl Variable {
    /// Every value a launch can give it.
    fn values(&self) -> impl Iterator<Item = &str> {
        [
            &self.set,
            &self.unattended,
            &self.work,
            &self.startup,
            &self.conditional,
        ]
        .into_iter()
        .flatten()
        .map(String::as_str)
    }
}

/// What an environment variable is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Names the CLI's session or thread. A new agent never inherits it.
    Session,
    /// Marks a run of the CLI. A new agent never inherits it.
    Run,
    /// Names, to each MCP server the CLI starts, that server's session.
    RelaySession,
    /// Set for one run, and removed before another program starts.
    RemoveOnChild,
    /// Marks a background job of the CLI.
    BackgroundJob,
    /// Names the MCP server whose tools the run's hook approves.
    ApprovalServer,
}

/// The variables a run sets in its CLI's environment.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct RunVariables {
    /// Variables of the run's own.
    pub own: Env,
    /// Settings for this launch alone, which a launch from inside the run undoes (START-57). A
    /// driver's take the place of those its CLI's JSON sets for every run or for one without a
    /// person, and give way to YOLO's.
    pub settings: Env,
}

/// Drops an enclosing agent's identity and launch settings before starting another process.
pub fn clean_inherited(inherited: &mut Env, catalog: &Catalog) {
    leave_runs(catalog, inherited);
    inherited.retain(|name, _| keep(name, catalog));
    remove_env_var(inherited, LAUNCH_ENV);
    remove_env_var(inherited, ENTRY_ENV);
}

/// The environment of run `id` in `cwd`, from what its start `inherited`, with a note of each
/// change. `replace_logon` gives the run the daemon's own logon variables (NET-57).
pub fn build(
    mut inherited: Env,
    cwd: &str,
    home: &Path,
    id: &str,
    catalog: &Catalog,
    replace_logon: impl FnOnce(&mut Env),
) -> (Env, Vec<String>) {
    let inherited_count = inherited.len();
    clean_inherited(&mut inherited, catalog);
    replace_logon(&mut inherited);
    let mut notes = Vec::new();
    if inherited.len() < inherited_count {
        notes.push("Removed inherited terminal and agent variables for this run.".into());
    }
    for (name, value, description) in [
        (
            "TERM",
            "xterm-256color",
            "to xterm-256color for the virtual terminal",
        ),
        (
            "COLORTERM",
            "truecolor",
            "to truecolor for the virtual terminal",
        ),
        ("PWD", cwd, "to the run's working directory"),
        (
            "FACADE_HOME",
            &home.to_string_lossy(),
            "to connect to this Facade Framework installation",
        ),
        (
            "FACADE_AGENT",
            id,
            "to identify the agent to Facade Framework",
        ),
    ] {
        set_env_var(&mut inherited, name, value.to_owned());
        notes.push(format!("Set {name} {description}."));
    }
    (inherited, notes)
}

/// Sets `added` in `env` and records what this run actually changed. The value that the run's
/// wiring replaced joins `contents`, the files of the run's folder, `run`.
pub fn apply(
    env: &mut Env,
    added: RunVariables,
    run: &Path,
    contents: &mut Vec<(String, String)>,
    catalog: &Catalog,
) -> Option<String> {
    let mut changed = BTreeMap::new();
    for (name, value) in added.own {
        if owns_wiring_value(catalog, &name, &value) {
            let fingerprint = fingerprint(&value);
            let input = WiringInput {
                name: name.clone(),
                fingerprint: fingerprint.clone(),
                previous: env_var(env, &name).map(str::to_owned),
            };
            let input = serde_json::to_string(&input);
            contents.push((
                WIRING_INPUT.into(),
                input.expect("the original configuration is text"),
            ));
            let run = run.to_owned();
            let reference = WiringReference { run, fingerprint };
            changed.insert(name.clone(), LaunchValue::Wiring(reference));
        }
        set_env_var(env, &name, value);
    }
    for (name, generated) in added.settings {
        let previous = env_var(env, &name).map(str::to_owned);
        if previous.as_ref() != Some(&generated) {
            set_env_var(env, &name, generated.clone());
            let setting = LaunchSetting {
                generated,
                previous,
            };
            changed.insert(name, LaunchValue::Setting(setting));
        }
    }
    if changed.is_empty() {
        return None;
    }
    let changes = serde_json::to_string(&changed).expect("launch environment values are JSON");
    set_env_var(env, LAUNCH_ENV, changes);
    Some(format!(
        "Set {LAUNCH_ENV} so a child launch can restore its inherited settings."
    ))
}

/// Records in `env`, a run's environment, the variables its CLI entry's `env` sets or removes:
/// `names`, as `given`, the environment the entry gave the CLI, has them (SET-10, START-57).
pub fn entry_changes(env: &mut Env, given: &Env, names: &[String]) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let changes: BTreeMap<&str, Option<String>> = names
        .iter()
        .map(|name| (name.as_str(), env_var(given, name).map(fingerprint)))
        .collect();
    let changes = serde_json::to_string(&changes).expect("names and fingerprints are JSON");
    set_env_var(env, ENTRY_ENV, changes);
    Some(format!(
        "Set {ENTRY_ENV} so a child launch leaves out this CLI entry's env."
    ))
}

/// Restores the inputs that the source run's wiring and launch settings replaced. `saved` reads
/// [`WIRING_INPUT`] in a run's folder, and `clean_source` removes the source's own wiring. A later
/// change from the invoking shell, including unsetting a variable, takes precedence. Returns a
/// warning for each saved value that could not be read.
pub fn restore_from(
    env: &mut Env,
    saved: impl Fn(&Path) -> Option<Vec<u8>>,
    clean_source: impl FnOnce(&mut Env),
    catalog: &Catalog,
) -> Vec<String> {
    let mut warnings = Vec::new();
    let changed = env_var(env, LAUNCH_ENV)
        .and_then(|text| serde_json::from_str::<BTreeMap<String, LaunchValue>>(text).ok())
        .unwrap_or_default();
    remove_env_var(env, LAUNCH_ENV);
    // Hold tracked wiring aside so a legacy cleanup cannot strip the restored user's entry.
    let (mut settings, mut wiring) = (Vec::new(), Vec::new());
    for (name, value) in changed {
        match value {
            LaunchValue::Setting(setting) => settings.push((name, setting)),
            LaunchValue::Wiring(reference) => wiring.extend(restore_wiring(
                env,
                &saved,
                name,
                reference,
                catalog,
                &mut warnings,
            )),
        }
    }
    clean_source(env);
    for (name, setting) in settings {
        if env_var(env, &name) == Some(&setting.generated)
            && is_launch_value(catalog, &name, &setting.generated)
        {
            remove_env_var(env, &name);
            if let Some(previous) = setting.previous {
                env.insert(name, previous);
            }
        }
    }
    for (name, value) in wiring {
        set_env_var(env, &name, value);
    }
    warnings
}

/// Gives a variable that the source run's entry set or removed, as [`ENTRY_ENV`] lists, its `own`
/// value, or none, where the variable still is as the entry left it (SET-10, START-57). The entry
/// applied before the rule's settings and wiring, so this runs after those are restored.
pub fn take_back_entry(env: &mut Env, own: impl Fn(&str) -> Option<String>) {
    let changes = env_var(env, ENTRY_ENV)
        .and_then(|text| serde_json::from_str::<BTreeMap<String, Option<String>>>(text).ok())
        .unwrap_or_default();
    remove_env_var(env, ENTRY_ENV);
    for (name, set) in changes {
        if env_var(env, &name).map(fingerprint) != set {
            continue;
        }
        remove_env_var(env, &name);
        if let Some(value) = own(&name) {
            env.insert(name, value);
        }
    }
}

/// START-57: puts back the configuration that a run of any CLI redirected, before a launch uses
/// its environment.
pub fn leave_runs(catalog: &Catalog, env: &mut Env) {
    for cli in catalog.clis() {
        cli.driver().leave_run(cli.profile(), env, false);
    }
}

/// Takes out of `env`, the environment a run of `cli` started with, what the run added to it, so
/// that a CLI started with what is left is no part of the run.
pub fn remove_run_environment(cli: &Cli, env: &mut Env) {
    for variable in cli.profile().variables().with_role(Role::RemoveOnChild) {
        remove_env_var(env, &variable.name);
    }
    cli.driver().leave_run(cli.profile(), env, true);
}

/// Whether a run of some CLI can have given `name` this value, with the person's configuration
/// merged in it ([`Launch::owns_wiring_value`](crate::rules::launch::Launch::owns_wiring_value)).
pub fn owns_wiring_value(catalog: &Catalog, name: &str, value: &str) -> bool {
    (catalog.clis().iter()).any(|cli| cli.driver().owns_wiring_value(cli.profile(), name, value))
}

/// The variable that names the CLI's current session, where it provides one.
pub fn own_session_variable(cli: &Cli) -> Option<&str> {
    cli.profile().variables().name_of(Role::Session)
}

/// The variable that names the run's MCP server to `facade hook approve`.
pub fn approval_server_variable(cli: &Cli) -> Option<&str> {
    cli.profile().variables().name_of(Role::ApprovalServer)
}

/// The variables that mark a background job of the CLI's session.
pub fn background_job_variables(cli: &Cli) -> impl Iterator<Item = &str> {
    (cli.profile().variables().with_role(Role::BackgroundJob))
        .map(|variable| variable.name.as_str())
}

/// The record for one environment variable in [`LAUNCH_ENV`].
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum LaunchValue {
    Setting(LaunchSetting),
    Wiring(WiringReference),
}

/// The value the run set and the previous value, if any.
#[derive(Serialize, Deserialize)]
struct LaunchSetting {
    generated: String,
    previous: Option<String>,
}

/// Identifies the run folder and the generated value so the kernel can verify the [`WIRING_INPUT`]
/// record.
#[derive(Serialize, Deserialize)]
struct WiringReference {
    run: PathBuf,
    fingerprint: String,
}

/// The record in [`WIRING_INPUT`] includes the variable name, a fingerprint of the generated value
/// and the previous value, if any.
#[derive(Serialize, Deserialize)]
struct WiringInput {
    name: String,
    fingerprint: String,
    previous: Option<String>,
}

/// Whether a run keeps the variable `name` that it inherits. Names compare as the system compares
/// them, so a run on Windows also drops `Facade_Run_Token`.
fn keep(name: &str, catalog: &Catalog) -> bool {
    let is_one_of = |names: &[&str]| names.iter().any(|known| same_variable(known, name));
    let has_dropped_prefix = || {
        DROPPED_PREFIXES.iter().any(|prefix| {
            let start = name.get(..prefix.len());
            start.is_some_and(|start| same_variable(start, prefix))
        })
    };
    is_one_of(KEPT_VARIABLES)
        || !(is_one_of(FACADE_VARIABLES)
            || is_session_variable(catalog, name)
            || has_dropped_prefix())
}

/// Whether `name` marks some CLI's session, thread or run, which a new agent never inherits.
fn is_session_variable(catalog: &Catalog, name: &str) -> bool {
    variables(catalog)
        .filter(|known| same_variable(&known.name, name))
        .any(|known| (known.roles.iter()).any(|role| matches!(role, Role::Session | Role::Run)))
}

/// Whether a launch setting of some CLI can set this exact variable and value.
fn is_launch_value(catalog: &Catalog, name: &str, value: &str) -> bool {
    variables(catalog)
        .filter(|known| same_variable(&known.name, name))
        .any(|known| known.values().any(|generated| generated == value))
}

/// Yields the variables declared by CLI rules that passed validation.
fn variables(catalog: &Catalog) -> impl Iterator<Item = &Variable> {
    (catalog.clis().iter()).flat_map(|cli| &cli.profile().variables().variables)
}

/// With a valid saved record, removes `name` before `clean_source` runs and returns the name and
/// value to restore afterward. A later change by the invoking shell takes precedence. If the shell
/// has unset the variable, there is nothing to restore.
fn restore_wiring(
    env: &mut Env,
    saved: impl Fn(&Path) -> Option<Vec<u8>>,
    name: String,
    reference: WiringReference,
    catalog: &Catalog,
    warnings: &mut Vec<String>,
) -> Option<(String, String)> {
    let inherited = env_var(env, &name);
    let from_run = inherited.is_some_and(|value| {
        owns_wiring_value(catalog, &name, value) && fingerprint(value) == reference.fingerprint
    });
    let saved = saved(&reference.run)
        .and_then(|bytes| serde_json::from_slice::<WiringInput>(&bytes).ok())
        .filter(|input| input.fingerprint == reference.fingerprint && input.name == name);
    // Without the saved value, the inherited one stays, as for an older run that saved none: the
    // source's legacy cleanup takes out only what the run added, and the person's settings stay.
    let Some(saved) = saved else {
        warnings.push(format!(
            "could not read the original {name} saved in {}; kept the inherited value",
            reference.run.display()
        ));
        return None;
    };
    let original = if from_run {
        saved.previous
    } else {
        inherited.map(str::to_owned)
    };
    remove_env_var(env, &name);
    original.map(|value| (name, value))
}

fn fingerprint(value: &str) -> String {
    format!("{:x}", Sha256::digest(value))
}

#[cfg(test)]
mod tests {
    use facade_base::model::error::ErrorBody;
    use serde_json::json;

    use super::*;
    use crate::rules::catalog::tests::{catalog, profile_json};
    use crate::rules::catalog::{Profile, Program, Registration};
    use crate::rules::launch::{Launch, LaunchPlan, Run};
    use crate::rules::project::Project;
    use crate::rules::reading::Reading;
    use crate::rules::session::Session;

    fn built(inherited: Env, id: &str) -> (Env, Vec<String>) {
        let home = Path::new("/me/.facade");
        build(inherited, "/work", home, id, &Catalog::new(&[]), |_| {})
    }

    /// START-57: names compare as the system compares them. On Windows a run drops an earlier run's
    /// identity whatever the case of its name and has one Facade home; on Unix those are other
    /// variables.
    #[test]
    fn a_run_drops_an_identity_and_a_home_by_the_system_s_rule_for_names() {
        let others = [
            "facade_run_token",
            "Facade_Agent",
            "Facade_Home",
            "vscode_pid",
        ];
        let inherited = others.map(|name| (name.to_owned(), "earlier".to_owned()));
        let (run, _) = built(BTreeMap::from(inherited), "a4");
        for name in others {
            assert_eq!(run.contains_key(name), !same_variable("a", "A"), "{name}");
        }
        assert_eq!(run["FACADE_HOME"], "/me/.facade");
        assert_eq!(run["FACADE_AGENT"], "a4");
        let homes = run.keys().filter(|name| same_variable(name, "FACADE_HOME"));
        assert_eq!(homes.count(), 1);
        assert!(
            built(run, "a5")
                .0
                .keys()
                .all(|name| name != "FACADE_RUN_TOKEN")
        );
    }

    /// START-57: a value takes back what it replaced only where some CLI's driver knows it as a
    /// run's, whatever the record says of it.
    #[test]
    fn a_recorded_value_that_no_driver_owns_stays() {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Merging {}
        impl Program for Merging {}
        impl Project for Merging {}
        impl Session for Merging {}
        impl Reading for Merging {}
        impl Launch for Merging {
            fn prepare(&self, _: &Run, _: &mut LaunchPlan) -> Result<(), ErrorBody> {
                Ok(())
            }

            fn owns_wiring_value(&self, _: &Profile, name: &str, value: &str) -> bool {
                name == "CONFIG" && value.contains("facade")
            }
        }
        let json = profile_json("sample", &json!({}));
        let json: &str = json.to_string().leak();
        let owning = Registration::new::<Merging>("sample", json);
        let owning = Catalog::new(vec![owning].leak());
        let env = |value: &str| BTreeMap::from([("CONFIG".to_owned(), value.to_owned())]);
        let (mut run, mut files) = (env("mine"), Vec::new());
        let added = || RunVariables {
            own: env("mine and facade"),
            ..RunVariables::default()
        };
        let folder = Path::new("/run");
        assert!(apply(&mut run, added(), folder, &mut files, &owning).is_some());
        let [(name, saved)] = files.as_slice() else {
            panic!("{files:?}");
        };
        assert_eq!(name, WIRING_INPUT);
        let none = Catalog::new(&[]);
        for (catalog, left) in [(&owning, "mine"), (&none, "mine and facade")] {
            let mut child = run.clone();
            let read = |_: &Path| Some(saved.clone().into_bytes());
            let warnings = restore_from(&mut child, read, |_| {}, catalog);
            assert_eq!((child, warnings), (env(left), Vec::new()));
        }
        let mut plain = env("mine");
        assert_eq!(
            apply(&mut plain, added(), folder, &mut Vec::new(), &none),
            None
        );
        assert!(!plain.contains_key(LAUNCH_ENV));
    }

    /// A launch from inside a run gives each variable the run's entry set or removed the daemon's
    /// own value, or none where the daemon has none. A value the run's shell changed since stays,
    /// and what the entry did not touch is inherited (SET-10, START-57).
    #[test]
    fn what_a_run_s_entry_set_or_removed_takes_the_daemon_s_value_on_a_child_launch() {
        // The entry set TOOL_HOME, PATH and PROVIDER_KEY and removed KEPT; SHARED came with the
        // start.
        let given: Env = [
            ("TOOL_HOME", "/test/tool"),
            ("PATH", "/entry/bin"),
            ("PROVIDER_KEY", "sk-entry"),
            ("SHARED", "person"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
        let names = ["TOOL_HOME", "PATH", "PROVIDER_KEY", "KEPT"].map(String::from);
        let (mut run, mut notes) = built(given.clone(), "a3");
        notes.extend(entry_changes(&mut run, &given, &names));
        let note = "Set FACADE_ENTRY_ENV so a child launch leaves out this CLI entry's env.";
        assert!(notes.iter().any(|written| written == note), "{notes:?}");
        assert!(!run[ENTRY_ENV].contains("sk-entry") && !run[ENTRY_ENV].contains("/test/tool"));
        let daemon = |name: &str| match name {
            "PATH" => Some("/daemon/bin".to_owned()),
            "KEPT" => Some("daemon".to_owned()),
            _ => None,
        };

        let mut child = run.clone();
        take_back_entry(&mut child, daemon);
        assert_eq!(child["PATH"], "/daemon/bin");
        assert_eq!(child["KEPT"], "daemon");
        assert_eq!(child["SHARED"], "person");
        for gone in ["TOOL_HOME", "PROVIDER_KEY", ENTRY_ENV] {
            assert!(!child.contains_key(gone), "{gone}");
        }

        // Since the run started, its shell changed TOOL_HOME, set KEPT and unset PROVIDER_KEY.
        let mut shell = run.clone();
        shell.insert("TOOL_HOME".into(), "/shell/tool".into());
        shell.insert("KEPT".into(), "shell".into());
        shell.remove("PROVIDER_KEY");
        take_back_entry(&mut shell, |_| Some("daemon".to_owned()));
        assert_eq!(shell["TOOL_HOME"], "/shell/tool");
        assert_eq!(shell["KEPT"], "shell");
        assert_eq!(shell["PATH"], "daemon");
        assert!(!shell.contains_key("PROVIDER_KEY"));

        let (next, _) = built(run, "a4");
        assert!(
            !next.contains_key(ENTRY_ENV),
            "a new run never inherits the record"
        );
    }

    #[test]
    fn a_child_gets_no_variable_of_the_run_and_a_generated_value_is_known_by_name_and_value() {
        let more = json!({ "launch": { "env": { "variables": [
            { "name": "RUN_TOKEN", "roles": ["remove_on_child"] },
            { "name": "IMPORTS", "conditional": "0" },
        ] } } });
        let catalog = catalog(&[("sample", more)]);
        let cli = catalog.get("sample").unwrap().unwrap();
        let mut env =
            BTreeMap::from(["RUN_TOKEN", "IMPORTS"].map(|name| (name.into(), "0".into())));
        remove_run_environment(cli, &mut env);
        assert_eq!(env.keys().collect::<Vec<_>>(), ["IMPORTS"]);
        assert!(is_launch_value(&catalog, "IMPORTS", "0"));
        assert!(!is_launch_value(&catalog, "IMPORTS", "1"));
        assert!(!is_launch_value(&catalog, "RUN_TOKEN", "0"));
        assert!(!is_session_variable(&catalog, "IMPORTS"));
        assert!(!owns_wiring_value(&catalog, "IMPORTS", "0"));
    }
}
