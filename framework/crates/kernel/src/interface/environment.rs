//! Builds the environment for a run and restores settings for child runs. A new run gets its own
//! identity and terminal settings. It keeps `TERM_PROGRAM` and `TERM_PROGRAM_VERSION` because a
//! CLI may adapt its display to the terminal in use.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use facade_base::system::{SYSTEM, System, env_var, remove_env_var, same_variable, set_env_var};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::interface::rule_text::{Wrong, given};
use crate::interface::{Catalog, Env};

/// Travels with a run's environment so a Shell command inside the run can restore its inputs.
pub const LAUNCH_ENV: &str = "FACADE_LAUNCH_ENV";

/// Travels with a run whose CLI entry's `env` sets or removes variables, so a launch that reuses
/// the run's environment takes them back (SET-10, START-57): each name, with the fingerprint of
/// the value the entry set, or null where the entry removed the variable. It holds no value.
pub const ENTRY_ENV: &str = "FACADE_ENTRY_ENV";

/// Environment variables used at startup to find programs and the person's home folder.
const NEEDED_VARIABLES: &[&str] = match SYSTEM {
    System::Unix => &["PATH", "HOME"],
    System::Windows => &["PATH", "USERPROFILE"],
};

/// START-36: the variable that names the run's folder to a session hook that the runs in a project
/// share, where its driver sets it.
pub(crate) const RUN_FOLDER: &str = "FACADE_RUN";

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
    /// The variables, each named once.
    #[serde(default)]
    pub variables: Vec<Variable>,
}

impl EnvironmentRule {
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
            // The CLI's own code sets a variable that has only a note.
            let unused = variable.values().next().is_none() && variable.note.is_none();
            if !variable.per_run && unused {
                return problem("needs a value, a note or per_run set to true");
            }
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
    /// Whether Facade Framework prevents new agents from inheriting this environment variable.
    #[serde(default)]
    pub(crate) per_run: bool,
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
        [&self.set, &self.unattended, &self.conditional]
            .into_iter()
            .flatten()
            .map(String::as_str)
    }
}

/// The variables a run sets in its CLI's environment.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct RunVariables {
    /// Variables of the run's own.
    pub own: Env,
    /// Environment settings for this run only. A launch from inside the run undoes them (START-57).
    /// The driver's values override those the CLI's rule file sets for all launches or for
    /// unattended launches.
    pub settings: Env,
    /// The driver's records in [`LAUNCH_ENV`], keyed by variable name. Every program in the run can
    /// read this variable. Never include credentials in these records.
    pub records: BTreeMap<String, Value>,
}

/// Drops an enclosing agent's identity and launch settings before starting another process.
pub fn clean_inherited(inherited: &mut Env, catalog: &Catalog) {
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

/// Applies `added` to `env`. For each setting that changes, [`LAUNCH_ENV`] records the new value
/// and the previous value, if any.
pub fn apply(env: &mut Env, added: RunVariables) -> Option<String> {
    for (name, value) in added.own {
        set_env_var(env, &name, value);
    }
    let mut changed = added.records;
    for (name, generated) in added.settings {
        let previous = env_var(env, &name).map(str::to_owned);
        if previous.as_ref() != Some(&generated) {
            set_env_var(env, &name, generated.clone());
            let setting = LaunchSetting {
                generated,
                previous,
            };
            let setting = serde_json::to_value(setting).expect("a launch setting is JSON");
            changed.insert(name, setting);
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

/// Restores the previous settings recorded in [`LAUNCH_ENV`], skipping the driver's own records. If
/// the invoking shell later changed or unset a variable, that change takes precedence.
pub fn restore_settings(env: &mut Env, catalog: &Catalog) {
    let changed = env_var(env, LAUNCH_ENV)
        .and_then(|text| serde_json::from_str::<BTreeMap<String, Value>>(text).ok())
        .unwrap_or_default();
    remove_env_var(env, LAUNCH_ENV);
    for (name, value) in changed {
        let Ok(setting) = serde_json::from_value::<LaunchSetting>(value) else {
            continue;
        };
        if env_var(env, &name) == Some(&setting.generated)
            && is_launch_value(catalog, &name, &setting.generated)
        {
            remove_env_var(env, &name);
            if let Some(previous) = setting.previous {
                env.insert(name, previous);
            }
        }
    }
}

/// Gives a variable that the source run's entry set or removed, as [`ENTRY_ENV`] lists, its `own`
/// value, or none, where the variable still is as the entry left it (SET-10, START-57). `own` is a
/// copy of the daemon's environment. If the daemon started inside a run, the function discards
/// values in `own` that still match what that run's CLI entry set. If `own` has no value for a
/// variable in [`NEEDED_VARIABLES`], the function leaves that variable unchanged in `env`. The
/// entry applied before the rule's settings and wiring, so this runs after those are restored.
pub fn take_back_entry(env: &mut Env, mut own: Env) {
    for name in take_entry_names(&mut own) {
        remove_env_var(&mut own, &name);
    }
    for name in take_entry_names(env) {
        let value = env_var(&own, &name).map(str::to_owned);
        let needed = |known: &&str| same_variable(known, &name);
        if value.is_none() && NEEDED_VARIABLES.iter().any(needed) {
            continue;
        }
        remove_env_var(env, &name);
        if let Some(value) = value {
            env.insert(name, value);
        }
    }
}

/// Removes [`ENTRY_ENV`] from `env`. Returns the names of the listed variables that still have the
/// values the CLI entry set or remain unset after the entry removed them.
fn take_entry_names(env: &mut Env) -> Vec<String> {
    let changes = env_var(env, ENTRY_ENV)
        .and_then(|text| serde_json::from_str::<BTreeMap<String, Option<String>>>(text).ok())
        .unwrap_or_default();
    remove_env_var(env, ENTRY_ENV);
    let unchanged = |(name, set): (String, Option<String>)| {
        (env_var(env, &name).map(fingerprint) == set).then_some(name)
    };
    changes.into_iter().filter_map(unchanged).collect()
}

/// The kernel's record of a setting in [`LAUNCH_ENV`]. It holds the value the run set and the
/// previous value, if any.
#[derive(Serialize, Deserialize)]
struct LaunchSetting {
    generated: String,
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
        || !(is_one_of(FACADE_VARIABLES) || is_per_run(catalog, name) || has_dropped_prefix())
}

/// Whether any CLI's rule prevents new agents from inheriting the variable `name`.
fn is_per_run(catalog: &Catalog, name: &str) -> bool {
    variables(catalog).any(|known| known.per_run && same_variable(&known.name, name))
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

fn fingerprint(value: &str) -> String {
    format!("{:x}", Sha256::digest(value))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::test_support::catalog;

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

    /// Checks that `FACADE_LAUNCH_ENV` stores driver records alongside launch settings in the
    /// format that 0.1.0 and 0.1.1 read. A child launch restores the settings and lets the driver
    /// restore its own variables (START-57).
    #[test]
    fn a_driver_s_record_goes_beside_the_settings_and_its_variable_stays() {
        let variables = json!([{ "name": "IMPORTS", "conditional": "0" }]);
        let more = json!({ "launch": { "env": { "variables": variables } } });
        let catalog = catalog(&[("sample", more)]);
        let env = |name: &str, value: &str| BTreeMap::from([(name.to_owned(), value.to_owned())]);
        let mut run = env("CONFIG", "mine");
        let added = RunVariables {
            own: env("CONFIG", "mine and ours"),
            settings: env("IMPORTS", "0"),
            records: BTreeMap::from([(
                "CONFIG".to_owned(),
                json!({ "run": "/runs/a1/1f", "fingerprint": "ab" }),
            )]),
        };
        assert!(apply(&mut run, added).is_some());
        assert_eq!(
            run[LAUNCH_ENV],
            r#"{"CONFIG":{"run":"/runs/a1/1f","fingerprint":"ab"},"IMPORTS":{"generated":"0","previous":null}}"#
        );
        restore_settings(&mut run, &catalog);
        assert_eq!(run, env("CONFIG", "mine and ours"));

        let own = RunVariables {
            own: env("CONFIG", "ours"),
            ..RunVariables::default()
        };
        assert_eq!(apply(&mut run, own), None);
        assert_eq!(run, env("CONFIG", "ours"));
    }

    /// A launch from inside a run gives each variable the run's entry set or removed the daemon's
    /// own value, or none where the daemon has none. If the daemon has no value of its own for
    /// `PATH`, `HOME` (Unix) or `USERPROFILE` (Windows), the child keeps the inherited value of
    /// that variable. A value the run's shell changed since stays, and what the entry did not touch
    /// is inherited (SET-10, START-57).
    #[test]
    fn what_a_run_s_entry_set_or_removed_takes_the_daemon_s_value_on_a_child_launch() {
        let env = |values: &[(&str, &str)]| -> Env {
            let owned = |&(name, value): &(&str, &str)| (name.to_owned(), value.to_owned());
            values.iter().map(owned).collect()
        };
        let (home, unused_home) = match SYSTEM {
            System::Unix => ("HOME", "USERPROFILE"),
            System::Windows => ("USERPROFILE", "HOME"),
        };
        // The run inherited SHARED. Its CLI entry removed KEPT and set the other variables listed
        // here.
        let given = env(&[
            ("TOOL_HOME", "/test/tool"),
            ("PATH", "/entry/bin"),
            (home, "/entry/home"),
            (unused_home, "/entry/unused"),
            ("PROVIDER_KEY", "sk-entry"),
            ("SHARED", "person"),
        ]);
        let names = [
            "TOOL_HOME",
            "PATH",
            home,
            unused_home,
            "PROVIDER_KEY",
            "KEPT",
        ];
        let names = names.map(String::from);
        let (mut run, mut notes) = built(given.clone(), "a3");
        notes.extend(entry_changes(&mut run, &given, &names));
        let note = "Set FACADE_ENTRY_ENV so a child launch leaves out this CLI entry's env.";
        assert!(notes.iter().any(|written| written == note), "{notes:?}");
        assert!(!run[ENTRY_ENV].contains("sk-entry") && !run[ENTRY_ENV].contains("/test/tool"));

        let mut child = run.clone();
        let daemon = [
            ("PATH", "/daemon/bin"),
            (home, "/daemon/home"),
            ("KEPT", "daemon"),
        ];
        take_back_entry(&mut child, env(&daemon));
        assert_eq!(child["PATH"], "/daemon/bin");
        assert_eq!(child[home], "/daemon/home");
        assert_eq!(child["KEPT"], "daemon");
        assert_eq!(child["SHARED"], "person");
        for gone in ["TOOL_HOME", unused_home, "PROVIDER_KEY", ENTRY_ENV] {
            assert!(!child.contains_key(gone), "{gone}");
        }

        // The second daemon started inside a run whose CLI entry set the variables in `other`. The
        // daemon has its own value for KEPT.
        let other = env(&[
            ("PATH", "/other/bin"),
            (home, "/other/home"),
            (unused_home, "/other/unused"),
            ("PROVIDER_KEY", "sk-other"),
        ]);
        let mut inside = other.clone();
        inside.insert("KEPT".into(), "daemon".into());
        entry_changes(
            &mut inside,
            &other,
            &other.keys().cloned().collect::<Vec<_>>(),
        );
        for (daemon, kept) in [(Env::new(), None), (inside, Some("daemon"))] {
            let mut child = run.clone();
            take_back_entry(&mut child, daemon);
            assert_eq!(child["PATH"], "/entry/bin");
            assert_eq!(child[home], "/entry/home");
            assert_eq!(child.get("KEPT").map(String::as_str), kept);
            for gone in ["TOOL_HOME", unused_home, "PROVIDER_KEY", ENTRY_ENV] {
                assert!(!child.contains_key(gone), "{gone}");
            }
        }

        // Since the run started, its shell changed TOOL_HOME, set KEPT and unset PROVIDER_KEY.
        let mut shell = run.clone();
        shell.insert("TOOL_HOME".into(), "/shell/tool".into());
        shell.insert("KEPT".into(), "shell".into());
        shell.remove("PROVIDER_KEY");
        let daemon = ["TOOL_HOME", "KEPT", "PATH", "PROVIDER_KEY"].map(|name| (name, "daemon"));
        take_back_entry(&mut shell, env(&daemon));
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
            { "name": "RUN_TOKEN", "per_run": true },
            { "name": "IMPORTS", "conditional": "0" },
        ] } } });
        let catalog = catalog(&[("sample", more)]);
        let mut env =
            BTreeMap::from(["RUN_TOKEN", "IMPORTS"].map(|name| (name.into(), "0".into())));
        clean_inherited(&mut env, &catalog);
        assert_eq!(env.keys().collect::<Vec<_>>(), ["IMPORTS"]);
        assert!(is_launch_value(&catalog, "IMPORTS", "0"));
        assert!(!is_launch_value(&catalog, "IMPORTS", "1"));
        assert!(!is_launch_value(&catalog, "RUN_TOKEN", "0"));
    }
}
