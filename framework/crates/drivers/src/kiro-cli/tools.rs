//! The `facade` agent shared by Kiro runs in the same project folder. Facade Framework supplies the
//! entire file, which defines the MCP server and the session hook. The file identifies no
//! individual run. Kiro's environment supplies the run credential and the run folder.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use facade_base::files::replace_file;
use facade_base::programs::{encoded_powershell, powershell_word, shell_word};
use facade_base::system::{SYSTEM, System};
use facade_kernel::interface::launch::Project;
use facade_kernel::interface::mcp::launcher;
use serde_json::{Value, json};

/// The name of the shared agent.
pub(super) const AGENT: &str = "facade";

/// The project file that holds the shared agent.
pub(super) const PROJECT_FILE: &str = ".kiro/agents/facade.json";

/// Builds the project's shared Kiro agent. When `named` is false, uses the format from 0.1.0 and
/// 0.1.1, which named neither the CLI nor the Facade home.
fn agent(project: &Project<'_>, named: bool) -> Value {
    let (command, args) = launcher(project.facade_mcp);
    let mut server = json!({ "command": command, "args": args });
    if named {
        server["env"] = json!({ "FACADE_HOME": project.home });
    }
    let hook = session_hook(project.facade, named.then_some(project.home));
    json!({
        "name": AGENT,
        "description": "Facade",
        "tools": ["@builtin", "@mcp"],
        "includeMcpJson": true,
        "includePowers": true,
        "mcpServers": { "facade": server },
        "permissions": { "rules": [
            { "capability": "mcp", "match": ["facade/*"], "effect": "allow" },
        ] },
        "hooks": [{
            "name": "facade-session",
            "trigger": "SessionStart",
            "action": { "type": "command", "command": hook },
        }],
    })
}

/// Builds the command that reports a session. If `home` is `None`, builds the command used by
/// earlier versions. It names neither the CLI nor the Facade home, so the hook looks up the CLI in
/// the agent's record.
fn session_hook(facade: &str, home: Option<&str>) -> String {
    match SYSTEM {
        System::Unix => {
            let named = home.map(shell_word);
            let named = named.map(|home| format!(" --cli kiro-cli --home {home}"));
            let (facade, named) = (shell_word(facade), named.unwrap_or_default());
            format!("{facade} hook session-start{named}")
        }
        System::Windows => {
            let named = home.map(powershell_word);
            let named = named.map(|home| format!(" '--cli' 'kiro-cli' '--home' {home}"));
            let (facade, named) = (powershell_word(facade), named.unwrap_or_default());
            let script = format!("& {facade} 'hook' 'session-start'{named}; exit $LASTEXITCODE");
            encoded_powershell(&script)
        }
    }
}

/// Whether `bytes` matches the shared Kiro agent by JSON value. Also accepts the earlier format
/// because runs started by 0.1.0 or 0.1.1 may still use it (SEC-42, START-67).
fn is_agent(bytes: &[u8], project: &Project<'_>) -> bool {
    serde_json::from_slice::<Value>(bytes).is_ok_and(|theirs| {
        [true, false]
            .iter()
            .any(|named| theirs == agent(project, *named))
    })
}

/// Creates the shared agent file if it is missing. On failure, returns `Err` explaining why the run
/// cannot use the shared agent.
pub(super) fn add(project: &Project<'_>) -> Result<(), String> {
    let file = project.folder.join(PROJECT_FILE);
    if let Some(link) = link_to(&file) {
        return Err(format!(
            "{} is a symbolic link. The link was left unchanged. Facade Framework tools are unavailable for this run",
            link.display()
        ));
    }
    match fs::read(&file) {
        Ok(bytes) if is_agent(&bytes, project) => Ok(()),
        Ok(_) => Err(format!(
            "{} is an existing Kiro agent profile that does not match this Facade Framework installation. The configuration was left unchanged. Facade Framework tools are unavailable for this run",
            file.display()
        )),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let text = format!("{:#}\n", agent(project, true));
            file.parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| replace_file(&file, text.as_bytes()))
                .map_err(|error| format!("{} could not be written: {error}", file.display()))
        }
        Err(error) => Err(format!("Could not read {}: {error}", file.display())),
    }
}

/// Removes the shared agent file if its JSON value still matches the shared agent, then removes any
/// empty parent folders inside the project.
pub(super) fn take_out(project: &Project<'_>) -> Result<(), String> {
    let file = project.folder.join(PROJECT_FILE);
    if link_to(&file).is_some() {
        return Ok(());
    }
    let failed = |error| {
        format!(
            "could not take the facade server out of {}: {error}",
            file.display()
        )
    };
    match fs::read(&file) {
        Ok(bytes) if is_agent(&bytes, project) => fs::remove_file(&file).map_err(failed)?,
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "could not read {} to take the facade server out of it: {error}",
                file.display()
            ));
        }
    }
    // Another file keeps its folder.
    let _ = [".kiro/agents", ".kiro"]
        .iter()
        .try_for_each(|folder| fs::remove_dir(project.folder.join(folder)));
    Ok(())
}

/// Returns the first symbolic link found when checking `file` and then its parent folders up to but
/// excluding the project root.
fn link_to(file: &Path) -> Option<&Path> {
    let levels = Path::new(PROJECT_FILE).components().count();
    file.ancestors().take(levels).find(|path| path.is_symlink())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        built_in, by_system, clean_project, link_folder, project, reporting, scratch,
        start_project, write,
    };

    /// START-36, START-39, SEC-43. Kiro runs in the same folder share one agent file, which
    /// identifies no individual run. After the last run ends, cleanup removes the file and any
    /// parent folders left empty inside the project.
    #[test]
    fn the_shared_agent_goes_in_and_comes_out() {
        let kiro = built_in("kiro-cli");
        for theirs in ["", ".kiro/settings/cli.json", ".kiro/agents/own.json"] {
            let folder = scratch("kiro-in-and-out");
            let (project, file) = (project(&folder), folder.join(PROJECT_FILE));
            assert_eq!(start_project(kiro, &project, false), Ok(Vec::new()));
            assert!(!folder.join(".kiro").exists(), "a run without the tools");
            if !theirs.is_empty() {
                write(folder.join(theirs), "{}");
            }
            assert_eq!(start_project(kiro, &project, true), Ok(Vec::new()));
            let text = fs::read_to_string(&file).unwrap();
            let agent: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(agent["name"], "facade");
            assert!(agent.get("prompt").is_none(), "{text}");
            let server = &agent["mcpServers"]["facade"];
            assert_eq!(server["env"], json!({ "FACADE_HOME": "/home/.facade" }));
            let hook = &agent["hooks"][0];
            assert_eq!(hook["trigger"], "SessionStart");
            let command = reporting("kiro-cli", "session-start", &[]);
            assert_eq!(hook["action"]["command"], command);

            // The driver recognizes the same shared agent even if the JSON has been reformatted
            // (SEC-42).
            let text = agent.to_string();
            fs::write(&file, &text).unwrap();
            assert_eq!(start_project(kiro, &project, true), Ok(Vec::new()));
            assert_eq!(fs::read_to_string(&file).unwrap(), text);
            assert_eq!(clean_project(kiro, &project), Ok(()));
            assert!(!file.exists());
            let left = [".kiro", ".kiro/agents"].map(|at| folder.join(at).exists());
            assert_eq!(
                left,
                [".kiro/", ".kiro/agents/"].map(|at| theirs.starts_with(at))
            );
            assert_eq!(
                clean_project(kiro, &project),
                Ok(()),
                "nothing is left to take out"
            );
        }
    }

    /// SEC-42, START-67. A new run reuses the shared agent file that 0.1.1 wrote without naming the
    /// CLI or the Facade home. The driver removes the file after the last run ends.
    #[test]
    fn start_67_a_new_run_shares_the_agent_that_0_1_1_wrote() {
        let server = by_system(
            r#"{"command":"/bin/sh","args":["-c","token=$FACADE_RUN_TOKEN\nunset FACADE_RUN_TOKEN\ncase $token in *[!0-9a-f]*) exit 1;; ????????????????????????????????????????????????????????????????) ;; *) exit 1;; esac\nif [ -n \"$token\" ]; then exec \"$1\" --run-credential \"$token\"; fi\nexec \"$1\"","facade-mcp","/opt/facade-mcp"]}"#,
            r#"{"command":"/opt/facade-mcp","args":["--run-credential-from-env"]}"#,
        );
        let hook = by_system(
            "'/opt/facade' hook session-start",
            &encoded_powershell("& '/opt/facade' 'hook' 'session-start'; exit $LASTEXITCODE"),
        );
        let before = json!({
            "name": "facade", "description": "Facade", "tools": ["@builtin", "@mcp"],
            "includeMcpJson": true, "includePowers": true,
            "mcpServers": { "facade": serde_json::from_str::<Value>(&server).unwrap() },
            "permissions": { "rules": [
                { "capability": "mcp", "match": ["facade/*"], "effect": "allow" },
            ] },
            "hooks": [{
                "name": "facade-session", "trigger": "SessionStart",
                "action": { "type": "command", "command": hook },
            }],
        });
        let before = format!("{before:#}\n");
        let folder = scratch("kiro-0-1-1");
        let (project, file) = (project(&folder), folder.join(PROJECT_FILE));
        write(file.clone(), &before);
        assert_eq!(
            start_project(built_in("kiro-cli"), &project, true),
            Ok(Vec::new())
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), before);
        assert_eq!(clean_project(built_in("kiro-cli"), &project), Ok(()));
        assert!(!folder.join(".kiro").exists());
    }

    /// SEC-42, START-69. The driver leaves the person's own `facade` agent or an edited shared
    /// agent intact and explains why the run cannot use the tools.
    #[test]
    fn an_agent_that_is_not_the_shared_one_stays_as_it_is() {
        let kiro = built_in("kiro-cli");
        let folder = scratch("kiro-refused");
        let (project, file) = (project(&folder), folder.join(PROJECT_FILE));
        let mut changed = agent(&project, true);
        changed["description"] = "Mine".into();
        for theirs in [
            "{ \"name\": \"facade\", \"prompt\": \"Check the build\" }\n",
            &changed.to_string(),
            "{ // a comment\n}",
        ] {
            write(file.clone(), theirs);
            let why = format!(
                "{} is an existing Kiro agent profile that does not match this Facade Framework installation. The configuration was left unchanged. Facade Framework tools are unavailable for this run",
                file.display()
            );
            assert_eq!(start_project(kiro, &project, true), Err(why));
            assert_eq!(clean_project(kiro, &project), Ok(()));
            assert_eq!(fs::read_to_string(&file).unwrap(), theirs);
        }
    }

    /// START-69. A symbolic link in the path to the agent file could lead outside the project. The
    /// driver leaves the link intact and the run gets no tools.
    #[test]
    fn a_link_on_the_way_to_the_file_stays() {
        for linked in [".kiro", ".kiro/agents", PROJECT_FILE] {
            let folder = scratch("kiro-link");
            let (project, link) = (project(&folder), folder.join(linked));
            let theirs = folder.join("theirs");
            fs::create_dir(&theirs).unwrap();
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            link_folder(&theirs, &link);
            // The driver must still recognize the link after its target folder is deleted.
            fs::remove_dir(&theirs).unwrap();
            let why = format!(
                "{} is a symbolic link. The link was left unchanged. Facade Framework tools are unavailable for this run",
                link.display()
            );
            assert_eq!(
                start_project(built_in("kiro-cli"), &project, true),
                Err(why)
            );
            assert_eq!(clean_project(built_in("kiro-cli"), &project), Ok(()));
            assert!(link.is_symlink());
            assert!(!theirs.exists());
        }
    }

    /// START-69. If a linked folder points into another project, cleanup leaves that project's
    /// shared agent file intact.
    #[test]
    fn an_agent_behind_a_link_stays() {
        let kiro = built_in("kiro-cli");
        for linked in [".kiro", ".kiro/agents"] {
            let (ours, theirs) = (scratch("kiro-ours"), scratch("kiro-theirs"));
            assert_eq!(start_project(kiro, &project(&theirs), true), Ok(Vec::new()));
            let link = ours.join(linked);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            link_folder(&theirs.join(linked), &link);
            let ended = clean_project(kiro, &project(&ours));
            assert!(
                theirs.join(PROJECT_FILE).is_file(),
                "cleanup deleted the file reached through {linked}"
            );
            assert!(link.is_symlink(), "cleanup deleted the link {linked}");
            assert_eq!(ended, Ok(()));
        }
    }

    #[cfg(unix)]
    #[test]
    fn sec_43_the_server_starts_only_with_a_run_s_credential() {
        crate::test_support::starts_only_a_run_s_relay(
            "kiro-cli",
            PROJECT_FILE,
            "/mcpServers/facade",
        );
    }
}
