//! Facade Framework's way into each CLI: what a run's CLI is given to have Facade Framework's tools and report its
//! session, and the formats of Facade Framework's hooks. Each CLI takes them its own way, chosen by rule
//! name. The legacy integration module also describes the entries the old commands wrote.
//!
//! A run's CLI gets `facade-mcp`, Facade Framework's MCP server, in its own configuration for the run alone,
//! for Antigravity in a plugin in the run's private folder; with its tools approved in advance
//! where the CLI can approve one server's. A managed relay entry carries
//! the run credential in its server arguments and uses `FACADE_HOME` to find the daemon. Two
//! entries hold no identity: Antigravity's plugin, which each run loads from its own private
//! folder, and Devin's project entry on Windows, which the runs in a folder share and so is not for
//! the run alone. Their launcher takes the run's credential from `FACADE_RUN_TOKEN` in the CLI's
//! environment. A relay without a credential can prove its session to the daemon where the CLI
//! supplies that evidence.

mod config_files;
mod conflicts;
mod copilot;
mod cursor;
mod devin;
mod grok;
pub mod hook;
pub mod integration;
mod muse;

pub use muse::MuseEffort;
mod kiro;
mod omp;
mod plugin;
mod qoder;
mod run_tools;
pub(crate) use run_tools::is_wiring_env_value;
mod servers;
mod session_report;
mod settings;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{ManagedServer, RUN_CREDENTIAL_ARG, Rule};

pub use devin::ProjectEntry;
pub use plugin::{
    AGY_PLUGIN_ROOT, PLUGIN_FOLDER, PLUGIN_MEMBERS, isolate_agy_plugin, plugin_files,
    uses_folder_plugin,
};
pub use session_report::SessionReport;
pub(crate) use session_report::{Hooked, install_hook};

/// The `facade` server of `program` that the runs of `cli` in a folder share in a project MCP
/// file: Devin's on Windows and Grok Build's. None for any other.
pub fn project_entry(cli: &str, program: &str) -> Option<ProjectEntry> {
    match cli {
        "devin" => devin::project_entry(facade_base::system::SYSTEM, program),
        "grok" => grok::project_entry(program),
        _ => None,
    }
}

/// A managed CLI that can run its project's relay under a separate Guest identity.
pub fn managed_cli_for_project_guest(guest_cli: &str) -> Option<&'static str> {
    match guest_cli {
        "omp-coding-agent" => Some("omp"),
        _ => None,
    }
}

/// Explains a project Guest that a managed run started beside its own server.
pub fn project_guest_reply(cli: &str, cwd: &Path, home: &Path) -> Option<String> {
    match cli {
        "omp" => omp::project_guest_reply(cwd, home),
        _ => None,
    }
}

/// The old skill path, still recognized in Antigravity plugins and inherited OpenCode settings.
pub const SKILL_FILE: &str = "skills/facade/SKILL.md";
/// Where a run's own folder holds its instructions, for a CLI that takes them from a hook: Muse
/// Code's and Antigravity's.
pub const INSTRUCTIONS_FILE: &str = "instructions.md";
/// OpenCode's inline configuration, which a start may carry.
const OPENCODE_CONFIG: &str = "OPENCODE_CONFIG_CONTENT";

/// Facade Framework's MCP server as a run's CLI is given it.
#[derive(Clone, Copy, Debug)]
pub struct Server<'a> {
    /// The `facade-mcp` program.
    pub program: &'a str,
    /// The run's `FACADE_AGENT` and `FACADE_HOME`.
    pub env: &'a [(String, String)],
    /// The run's own folder, where its files go.
    pub folder: &'a Path,
    /// What the model is told of Facade Framework's tools, for a CLI that shows its model no server's
    /// instructions.
    pub instructions: &'a str,
    /// The folder the run's CLI starts in, whose project files it reads.
    pub cwd: &'a Path,
    /// `facade`, whose `hook instructions` gives the instructions to a CLI that shows its model no
    /// server's instructions and has no other place for them.
    pub facade: &'a str,
}

impl Server<'_> {
    fn hook_variables(&self) -> impl Iterator<Item = (&str, &str)> {
        self.env
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
    }
}

/// How a run's CLI was given Facade Framework's tools.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tools {
    /// Not given: the CLI's rule does not give them.
    NotInjected,
    /// Given: the CLI starts the server.
    Injected,
    /// Its rule gives them, but Facade Framework could not, for this reason.
    NotGiven(String),
}

/// What giving a run's CLI the tools adds to its command line.
#[derive(Default, PartialEq, Eq)]
pub(crate) struct Wiring {
    pub(crate) unattended: bool,
    pub(crate) args: Vec<String>,
    pub(crate) env: Vec<(String, String)>,
    /// Variables set for the run alone, which a child launch gets back as they were, as the
    /// switches that keep Grok Build from importing a `facade` server of another CLI's.
    pub(crate) launch_env: BTreeMap<String, String>,
    pub(crate) tools_config: Option<PathBuf>,
    /// A configuration warning shown with the run's launch notes.
    pub(crate) launch_notes: Vec<String>,
    pub(crate) muse_effort: MuseEffort,
    /// The native name used to register the server for this run.
    pub(crate) mcp_server: Option<String>,
    /// Files in the run's folder: each name and its text.
    pub(crate) files: Vec<(String, String)>,
    /// A relative alias and the existing user configuration entry it points to.
    pub(crate) config_links: Vec<(PathBuf, PathBuf)>,
    /// The CLI settings the run supplies as an overlay or a run-scoped replacement.
    pub(crate) settings: Option<Value>,
    /// Its options take every value up to the next option, as Claude Code's `--mcp-config` and
    /// `--allowedTools` do, so the person's words never come right after them.
    pub(crate) takes_values_to_next_option: bool,
    /// An option of its that the CLI also takes from the person, the last one winning for the same
    /// server, as Claude Code's `--mcp-config` does: where the person's words give it, the run's
    /// goes after theirs.
    pub(crate) last_wins: Option<&'static str>,
    /// The run's own hook commands, keyed by event.
    pub(crate) hooks: Vec<(String, String)>,
    /// The files of the plugin the CLI reads from a workspace root in the run's private folder:
    /// each name and its text. Antigravity's.
    pub(crate) plugin: Vec<(String, String)>,
    /// The Facade Framework program and session file for Antigravity's title command.
    pub(crate) title: Option<(String, PathBuf)>,
    /// The CLI reads a session reporter from a configuration supplied through `args`.
    pub(crate) captures: bool,
    /// A managed native profile has a name that a resumed session can retain.
    pub(crate) profile_name: Option<String>,
    /// One native configuration file read from the workspace, named relative to its root.
    pub(crate) workspace_file: Option<(PathBuf, String)>,
    /// The `facade` server the runs in the folder the CLI starts in share in a project MCP file.
    /// It holds no run's identity. Devin's on Windows.
    pub(crate) project_entry: Option<ProjectEntry>,
}

/// The managed run's wiring and how it gets Facade Framework's tools.
pub(crate) struct ManagedWiring {
    pub(crate) wiring: Wiring,
    pub(crate) tools: Tools,
    /// This wiring puts the current run's credential in a relay entry.
    pub(crate) uses_run_credential: bool,
}

/// The arguments that carry the run's additions to the CLI's settings, merged with the person's
/// own, the files in the run's folder they name, and the person's words without their own such
/// arguments.
#[derive(Default)]
pub(crate) struct MergedSettings {
    pub(crate) args: Vec<String>,
    /// Added to the end of the person's options, ahead of any `--`.
    pub(crate) late_args: Vec<String>,
    /// Files in the run's folder: each name and its text.
    pub(crate) files: Vec<(String, String)>,
    pub(crate) rest: Vec<String>,
    /// What the merged settings set that the launch notes say, beyond their arguments.
    pub(crate) notes: Vec<String>,
}

/// Gives the run's CLI the managed relay entry, or keeps an existing entry where the CLI uses it.
/// Reads the CLI's configuration using its environment. Returns None for a CLI whose rule does
/// not give the tools, or an error explaining why the tools could not be given.
pub(crate) fn wire_managed(
    rule: &Rule,
    words: &[String],
    managed: &ManagedServer<'_>,
    environment: &BTreeMap<String, String>,
    profile: Option<&str>,
    startup_folder: Option<&Path>,
) -> Result<Option<ManagedWiring>, String> {
    let cli = rule.cli.as_str();
    let server = &managed.server;
    let pi_configured = cli == "pi" && conflicts::pi_has_server(server.cwd, environment)?;
    let conflict = match cli {
        "codex" => conflicts::codex_conflict(rule, words, server.cwd, environment, startup_folder),
        _ if !pi_configured => conflicts::persons_server(cli, server.cwd, environment),
        _ => None,
    };
    if let Some(why) = conflict {
        return Err(why);
    }
    let env: Vec<_> = server
        .env
        .iter()
        .filter(|(name, _)| name == "FACADE_HOME")
        .cloned()
        .collect();
    let entry = servers::Entry {
        program: server.program,
        args: managed.args.to_vec(),
        env: &env,
    };
    let credential = match managed.args {
        [flag, value] if flag == RUN_CREDENTIAL_ARG && !value.is_empty() => Some(value.as_str()),
        _ => None,
    };
    let uses_credential = credential.is_some();
    let (mut wiring, uses_run_credential) = match cli {
        "claude" => (run_tools::claude_run(server, &entry), uses_credential),
        "codex" => (run_tools::codex_run(&entry)?, uses_credential),
        "opencode" => (
            run_tools::opencode_run(&entry, environment)?,
            uses_credential,
        ),
        "pi" => {
            let name = if pi_configured {
                conflicts::PI_MANAGED_SERVER
            } else {
                servers::SERVER
            };
            let mut wiring = run_tools::pi_run(server, &entry, name);
            wiring.mcp_server = Some(name.into());
            (wiring, uses_credential)
        }
        "muse" => {
            let wiring = muse::tools(&rule.arguments, words, server, &entry, environment)?;
            let uses_run_credential = uses_credential && wiring.tools_config.is_none();
            (wiring, uses_run_credential)
        }
        "agy" => (run_tools::agy_managed(server, credential), uses_credential),
        "copilot" => (
            copilot::tools(rule, words, server.cwd, &entry, environment),
            uses_credential,
        ),
        "devin" => (
            devin::tools(server, &entry, credential, environment)?,
            uses_credential,
        ),
        "agent" => (cursor::tools(server, &entry), uses_credential),
        "grok" => (
            grok::tools(server, credential, environment)?,
            uses_credential,
        ),
        "kiro-cli" => {
            let name = profile.ok_or("Kiro's managed profile could not be selected")?;
            (kiro::tools(name, server, &entry), uses_credential)
        }
        "qoder" => (
            qoder::tools(rule, words, server, &entry, environment)?,
            uses_credential,
        ),
        "omp" => (omp::tools(server, &entry), uses_credential),
        #[cfg(debug_assertions)]
        "fake" => (run_tools::fake_run(server, &entry), uses_credential),
        _ => return Ok(None),
    };
    let reuses_server = cli == "muse" && wiring.tools_config.is_some();
    if wiring.mcp_server.is_none() && !reuses_server {
        wiring.mcp_server = Some(servers::SERVER.into());
    }
    Ok(Some(ManagedWiring {
        wiring,
        tools: Tools::Injected,
        uses_run_credential,
    }))
}

/// The native profile a run of `rule`'s CLI uses, for a CLI that keeps one: Kiro's. A resume of
/// session `resume` has the profile the CLI saved with it, which `saved` reads from the CLI's
/// history where the profile is not the person's own choice.
pub(crate) fn native_profile(
    rule: &Rule,
    words: &[String],
    session: Option<&SessionReport<'_>>,
    server: Option<&ManagedServer<'_>>,
    environment: &BTreeMap<String, String>,
    resume: Option<&str>,
    saved: &dyn Fn() -> Option<String>,
) -> Result<Option<String>, String> {
    if rule.cli != "kiro-cli" {
        return Ok(None);
    }
    let location = server
        .map(|managed| (managed.server.folder, managed.server.cwd))
        .or_else(|| session.map(|session| (session.folder(), session.cwd)));
    location
        .map(|(folder, cwd)| {
            kiro::selected_profile(rule, words, folder, cwd, environment, resume, saved)
        })
        .transpose()
}

/// Adds a session reporter to the CLI's native configuration. Returns whether the rule uses this
/// route. The configuration must be supplied in the launch before the reporter can run.
pub(crate) fn report_session(
    cli: &str,
    wiring: &mut Wiring,
    session: Option<&SessionReport<'_>>,
    server: Option<&ManagedServer<'_>>,
) -> bool {
    if cli == "kiro-cli"
        && let Some(name) = wiring.profile_name.take()
    {
        let native_server = server.map(|managed| &managed.server);
        let folder = session
            .map(SessionReport::folder)
            .or_else(|| native_server.map(|server| server.folder));
        if let Some(folder) = folder {
            kiro::profile(wiring, folder, name, session, native_server);
        }
        return false;
    }
    let Some(session) = session else {
        return false;
    };
    match cli {
        "muse" => {
            let variables = server
                .into_iter()
                .flat_map(|managed| managed.server.hook_variables());
            let command = session.hook(cli, variables);
            wiring.hooks.push(("SessionStart".into(), command));
        }
        "agy" => wiring.title = Some((session.facade.into(), session.file.into())),
        "devin" => {
            let command = session.hook("devin", []);
            wiring.hooks.push(("SessionStart".into(), command));
        }
        "agent" => cursor::report(wiring, session, server.map(|server| &server.server)),
        "copilot" => copilot::report(wiring, session),
        _ => return false,
    }
    true
}

/// Applies Muse's known choice with temporary overrides that preserve its saved defaults.
pub(crate) fn scope_effort(
    rule: &Rule,
    wiring: &mut Wiring,
    words: &mut Vec<String>,
    cwd: Option<&Path>,
    environment: &BTreeMap<String, String>,
) -> Vec<String> {
    if rule.cli == "muse" {
        return muse::scope_effort(rule, wiring, words, cwd, environment);
    }
    Vec::new()
}

/// The arguments that carry what `wiring` adds to the CLI's own settings, merged with the
/// person's, and the person's `words` left. Antigravity's `--settings` replaces the person's
/// settings key by key for the session, so the permission rules they keep go in it beside
/// Facade Framework's; Muse Code's `-c hooks=` replaces the hooks of its settings, so their own hooks go in
/// it before Facade Framework's. `cwd` is the folder the CLI starts in, `folder` the run's own, without
/// which Antigravity's are not merged. Settings Facade Framework cannot read are left
/// as they are, for the CLI to say what is wrong with them, and nothing is added to them.
pub(crate) fn merged_settings(
    rule: &Rule,
    wiring: &Wiring,
    words: Vec<String>,
    cwd: &Path,
    folder: Option<&Path>,
    environment: &BTreeMap<String, String>,
) -> MergedSettings {
    let grammar = &rule.arguments;
    if rule.cli == "copilot"
        && let Some(folder) = folder
    {
        return copilot::settings(wiring, words, folder);
    }
    let merged = match rule.cli.as_str() {
        "agy" if wiring.settings.is_some() || wiring.title.is_some() => folder.and_then(|folder| {
            settings::agy_settings(grammar, wiring, &words, cwd, folder, environment)
        }),
        "muse" if !wiring.hooks.is_empty() => {
            settings::muse_hooks(grammar, &wiring.hooks, &words, environment)
        }
        "devin" if wiring.settings.is_some() || !wiring.hooks.is_empty() => {
            folder.and_then(|folder| devin::settings(wiring, &words, cwd, folder, environment))
        }
        "omp" => folder.map(|folder| omp::settings(rule, wiring, &words, cwd, folder)),
        _ => None,
    };
    merged.unwrap_or(MergedSettings {
        rest: words,
        ..MergedSettings::default()
    })
}

/// Takes out of `env`, the environment a run of `cli` started with, everything the run added to
/// give it Facade Framework's tools and have it report its session, so that a CLI started with what is left
/// is no part of the run.
pub(crate) fn remove_wiring_environment(cli: &str, env: &mut BTreeMap<String, String>) {
    session_report::unhook(cli, env);
    run_tools::unwire(cli, env);
    if cli == "devin" {
        restore_config_environment(env);
    }
}

/// Restores the caller's configuration directory before another client uses its environment.
pub fn restore_config_environment(env: &mut BTreeMap<String, String>) {
    devin::restore_config_home(env);
}

/// Whether wiring can set this exact variable and value for a run alone ([`Wiring::launch_env`]),
/// which a child launch then gets back as it was.
pub(crate) fn is_launch_switch(name: &str, value: &str) -> bool {
    value == "0" && [grok::CLAUDE_IMPORT, grok::CURSOR_IMPORT].contains(&name)
}

/// Whether Facade Framework can have `cli` report its session.
pub(crate) fn reports_sessions(cli: &str) -> bool {
    [
        "claude", "codex", "agy", "muse", "opencode", "pi", "devin", "agent", "kiro-cli", "qoder",
        "omp", "copilot", "fake",
    ]
    .contains(&cli)
}

/// Whether a Facade Framework run of `cli` can start Facade Framework's guest entry, the server the person's
/// configuration names, for its own session. Muse Code's and Antigravity's runs can. Every other
/// CLI's run has a server of its own in the guest entry's place, or its guest extension steps aside
/// in the run's own session, so a guest entry of theirs serves only sessions that are no run's,
/// those nested in a run included.
pub fn runs_start_guest_entry(cli: &str) -> bool {
    cli == "muse" || cli == "agy"
}

/// Whether Facade Framework's guest entry of `cli` can serve a Facade Framework run's own session. Muse Code can reuse
/// the configured guest entry when it points to this installation. Antigravity's guest entry
/// steps aside beside its plugin's server.
pub fn guest_entry_serves_run(cli: &str) -> bool {
    cli == "muse"
}

/// Whether a guest's session of `cli` ends with the CLI's process that ran its hooks, for a CLI
/// with no hook for a session's end: Antigravity. The session is still known by its own ID.
pub fn session_ends_with_process(cli: &str) -> bool {
    cli == "agy"
}
