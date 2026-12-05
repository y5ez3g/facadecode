//! Kiro V3 selects an agent by name. Managed runs share the project's `facade` agent.

use std::collections::BTreeMap;
use std::path::Path;

use facade_base::system::{env_var, home_folder_in};
use serde_json::{Value, json};

use crate::Rule;
use crate::config_dirs::kiro_config_root;
use crate::formats::{facade_hook, parse_jsonc};

use super::project_entry::{EntryFormat, ProjectEntry};
use super::servers::{RUN_TOKEN, SERVER};
use super::{Server, Wiring};

const PROFILE: &str = "facade";
const PROJECT_ENTRY_FILE: &str = ".kiro/agents/facade.json";

/// The native profile governs the conversation. Preserve a profile selected by the person
/// or recorded by Kiro rather than replacing it just to insert the relay. A resume has the
/// profile Kiro saved with the session, which `saved` reads from its history, only where the
/// person chose none.
pub(super) fn selected_profile(
    rule: &Rule,
    words: &[String],
    cwd: &Path,
    environment: &BTreeMap<String, String>,
    resume: Option<&str>,
    saved: &dyn Fn() -> Option<String>,
) -> Result<&'static str, String> {
    if rule.arguments.holds(
        words,
        &["--agent".into(), "--profile".into(), "--mode".into()],
        None,
    ) {
        return Err("Kiro is using the agent or mode selected in its launch options".into());
    }
    if resume.is_some() {
        // START-60: Kiro can resume an old Facade session under the shared agent name.
        return saved()
            .filter(|name| managed_profile(name))
            .map(|_| PROFILE)
            .ok_or_else(|| "Kiro resumes with its saved agent profile".into());
    }
    if env_var(environment, "KIRO_MODE").is_some_and(|mode| !mode.is_empty()) {
        return Err("Kiro is using the agent selected by KIRO_MODE".into());
    }
    let home = home_folder_in(environment).map(|home| cwd.join(home));
    let workspace = cwd.join(".kiro/settings/cli.json");
    let user =
        kiro_config_root(home.as_deref(), environment).map(|root| root.join("settings/cli.json"));
    for file in std::iter::once(workspace).chain(user) {
        if let Some(agent) = configured_agent(&file)? {
            if agent.as_str().is_some_and(|name| !name.is_empty()) {
                return Err("Kiro is using its configured default agent".into());
            }
            // An explicit empty setting overrides the less specific setting.
            break;
        }
    }
    Ok(PROFILE)
}

fn configured_agent(file: &Path) -> Result<Option<Value>, String> {
    let unreadable = || {
        format!(
            "Kiro's CLI settings could not be read at {}",
            file.display()
        )
    };
    match std::fs::read_to_string(file) {
        Ok(text) if text.trim().is_empty() => Ok(None),
        Ok(text) => parse_jsonc(&text)
            .map(|mut config| {
                config
                    .as_object_mut()
                    .and_then(|settings| settings.remove("chat.defaultAgent"))
            })
            .map_err(|_| unreadable()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(unreadable()),
    }
}

/// SEC-42, SEC-43: the project agent is the same for every run in this folder. The launcher
/// reads the run's credential from its environment. Kiro gives the model the relay's instructions.
pub(super) fn project_entry(program: &str, facade: &str) -> ProjectEntry {
    let hook = facade_hook("kiro-cli", facade, "session-start", &[], []);
    ProjectEntry::shared(PROJECT_ENTRY_FILE, EntryFormat::Whole, program, |server| {
        json!({
            "name": PROFILE,
            "description": "Facade",
            "tools": ["@builtin", "@mcp"],
            "includeMcpJson": true,
            "includePowers": true,
            "mcpServers": { SERVER: server },
            "permissions": { "rules": [
                { "capability": "mcp", "match": ["facade/*"], "effect": "allow" },
            ] },
            "hooks": [{
                "name": "facade-session",
                "trigger": "SessionStart",
                "action": { "type": "command", "command": hook },
            }],
        })
    })
}

/// START-36: Kiro reads the entry in its project, including when the starting folder is home.
pub(super) fn tools(
    profile: &str,
    server: &Server<'_>,
    credential: Option<&str>,
) -> Result<Wiring, String> {
    let entry = project_entry(server.program, server.facade).checked_in(server.cwd)?;
    Ok(Wiring {
        args: vec!["--agent".into(), profile.into()],
        env: credential
            .map(|value| vec![(RUN_TOKEN.into(), value.into())])
            .unwrap_or_default(),
        project_entry: Some(entry),
        captures: true,
        ..Wiring::default()
    })
}

/// A session saved with today's or an earlier Facade agent name can use the shared entry.
fn managed_profile(name: &str) -> bool {
    name == PROFILE
        || name.strip_prefix("facade-").is_some_and(|hash| {
            hash.len() == 16
                && hash
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_folder::TestFolder;

    /// START-36, START-39, SEC-42, SEC-43: two runs share the entry and carry separate credentials.
    #[test]
    fn kiro_runs_share_an_agent_file_without_run_identity() {
        let project = TestFolder::new("rules-kiro-entry");
        let first_run = Path::new("/runs/a81/first");
        let second_run = Path::new("/runs/a82/second");
        let server = Server {
            program: "/opt/facade/bin/facade-mcp",
            facade: "/opt/facade/bin/facade",
            env: &[("FACADE_AGENT".into(), "a81".into())],
            folder: first_run,
            instructions: "private relay instructions",
            cwd: &project,
        };
        let first = tools(PROFILE, &server, Some("first-run-token")).unwrap();
        let second = tools(
            PROFILE,
            &Server {
                folder: second_run,
                env: &[("FACADE_AGENT".into(), "a82".into())],
                ..server
            },
            Some("second-run-token"),
        )
        .unwrap();
        for (wiring, token) in [(&first, "first-run-token"), (&second, "second-run-token")] {
            assert_eq!(wiring.args, ["--agent", "facade"]);
            assert_eq!(wiring.env, [(RUN_TOKEN.to_string(), token.to_string())]);
            assert!(wiring.captures && wiring.files.is_empty());
            let mut env = BTreeMap::from_iter(wiring.env.iter().cloned());
            super::super::run_tools::unwire("kiro-cli", &mut env);
            assert!(!env.contains_key(RUN_TOKEN));
        }
        let entry = first.project_entry.unwrap();
        assert_eq!(second.project_entry, Some(entry.clone()));
        assert_eq!(entry.file, Path::new(PROJECT_ENTRY_FILE));
        let file = project.join(&entry.file);
        let text = entry.add(&file, None).unwrap().unwrap();
        let agent: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(agent["name"], "facade");
        assert!(agent.get("prompt").is_none());
        assert!(agent["mcpServers"]["facade"].is_object());
        for private in [
            "first-run-token",
            "second-run-token",
            "/runs/",
            "a81",
            "a82",
        ] {
            assert!(!text.contains(private), "{private}");
        }
        let hook = agent["hooks"][0]["action"]["command"].as_str().unwrap();
        let words = if cfg!(windows) {
            crate::formats::encoded_powershell_words(hook)
        } else {
            crate::formats::shell_words(hook)
        };
        assert_eq!(words.unwrap(), [server.facade, "hook", "session-start"]);
    }

    /// START-60: a resume reads the saved profile only where the person chose none.
    #[test]
    fn a_resume_reads_the_saved_profile_only_without_the_person_s_choice() {
        let rule = crate::find("kiro-cli").unwrap().unwrap();
        let cwd = Path::new("/nowhere/project");
        let read = std::cell::Cell::new(0);
        let history = || {
            read.set(read.get() + 1);
            Some("facade-0123456789abcdef".into())
        };
        for choice in ["--agent", "--profile", "--mode"] {
            let words = [choice.to_string(), "mine".into()];
            let why = selected_profile(
                rule,
                &words,
                cwd,
                &BTreeMap::new(),
                Some("session"),
                &history,
            )
            .unwrap_err();
            assert!(why.contains("selected in its launch options"), "{why}");
        }
        assert_eq!(read.get(), 0, "an explicit choice reads no history");
        let profile = selected_profile(rule, &[], cwd, &BTreeMap::new(), Some("session"), &history);
        assert_eq!(profile, Ok(PROFILE));
        assert_eq!(read.get(), 1);
        assert!(managed_profile(PROFILE));
        assert!(!managed_profile("facade-0123456789abcdeF"));
        assert!(!managed_profile("facade-review"));
    }
}
