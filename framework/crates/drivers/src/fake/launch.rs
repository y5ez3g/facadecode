//! What a run of the test CLI adds: an MCP config of the same stdio entry shape as an actual MCP
//! client's, and the session hook, a command in a variable.

use facade_base::model::error::ErrorBody;
use facade_base::programs::{encoded_powershell, powershell_word, shell_word};
use facade_base::system::{SYSTEM, System};
use facade_kernel::interface::launch::{FilePart, Launch, LaunchPlan, Run};
use facade_kernel::interface::mcp::{RUN_CREDENTIAL_ARG, SERVER};
use serde_json::json;

use super::Driver;

const HOOK: &str = "FAKECLI_SESSION_HOOK";

/// The name of the file this run passes to `--mcp-config`.
const MCP_CONFIG: &str = "mcp.json";

impl Launch for Driver {
    fn prepare(&self, run: &Run, plan: &mut LaunchPlan) -> Result<(), ErrorBody> {
        let config = plan.give_tools(run, |relay| {
            let server = json!({
                "command": relay.program,
                "args": [RUN_CREDENTIAL_ARG, relay.credential],
                "env": { "FACADE_HOME": relay.home },
            });
            let config = json!({ "mcpServers": { SERVER: server } });
            Ok((MCP_CONFIG.into(), format!("{config:#}\n")))
        });
        if let Some(config) = config {
            let file = run.folder.join(MCP_CONFIG);
            plan.args.tools = vec!["--mcp-config".into(), file.to_string_lossy().into_owned()];
            plan.files.push((FilePart::Tools, config));
        }
        if let Some(file) = run.session_file {
            let hook = session_hook(run, &file.to_string_lossy());
            plan.env.own.insert(HOOK.into(), hook);
            plan.captures = true;
        }
        Ok(())
    }
}

/// Builds the command that reports the run's session to `file`. The command names the CLI and the
/// Facade home.
fn session_hook(run: &Run, file: &str) -> String {
    let cli = &run.profile().catalog.cli;
    match SYSTEM {
        System::Unix => format!(
            "{} hook session-start {} --cli {cli} --home {}",
            shell_word(run.facade),
            shell_word(file),
            shell_word(run.home),
        ),
        System::Windows => encoded_powershell(&format!(
            "& {} 'hook' 'session-start' {} '--cli' '{cli}' '--home' {}; exit $LASTEXITCODE",
            powershell_word(run.facade),
            powershell_word(file),
            powershell_word(run.home),
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use facade_kernel::interface::launch::GivenTools;
    use facade_kernel::interface::mcp::RUN_CREDENTIAL_ARG;
    use serde_json::{Value, json};

    use crate::test_support::{
        ID, PERSON, RUN_TOKEN, adds_to_environment, after, built_in, facade_server, given_tools,
        hook, in_run, launch, report, reports_its_session, resumes_with, start, words,
    };

    /// START-18. The tools are part of its start.
    #[test]
    fn a_start_is_given_the_tools() {
        let tools = given_tools("fake");
        assert!(tools.given(), "{tools:?}");
    }

    /// START-16. `FAKECLI_SESSION_HOOK` contains the command that reports the run's session.
    #[test]
    fn start_16_a_start_reports_its_session() {
        reports_its_session("fake", |launch| {
            let hook = hook("fake");
            launch.env.own.get("FAKECLI_SESSION_HOOK") == Some(&hook)
        });
    }

    #[test]
    fn the_test_cli_runs_the_server_itself() {
        let fake = launch("fake", &[], &[]);
        assert_eq!(fake.tools, facade_server());
        assert!(fake.uses_run_credential);
        assert_eq!(after(&fake, "--mcp-config"), in_run("mcp.json"));
        let (name, text) = &fake.files[0];
        assert_eq!(name, "mcp.json");
        let config: Value = serde_json::from_str(text).unwrap();
        assert_eq!(
            config["mcpServers"]["facade"],
            json!({
                "command": "/opt/facade-mcp",
                "args": [RUN_CREDENTIAL_ARG, RUN_TOKEN],
                "env": { "FACADE_HOME": "/home/.facade" },
            })
        );
        let without = start(
            built_in("claude"),
            &[],
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        );
        assert!(
            without.tools == GivenTools::NotInjected
                && without.files.is_empty()
                && !without.command.contains(&"--mcp-config".to_string())
        );
    }

    /// What a launch added to its CLI's environment comes out again, and what the person set
    /// stays.
    #[test]
    fn what_a_launch_added_to_the_environment_comes_out_again() {
        assert!(adds_to_environment("fake", &[("PATH", "/bin")]));
    }

    #[test]
    fn a_start_runs_the_program_the_rule_s_arguments_the_hook_then_the_person_s_words() {
        let launch = start(
            built_in("fake"),
            &words(&["--resume-like"]),
            Some(&report()),
            None,
            &BTreeMap::new(),
            PERSON,
        );
        assert_eq!(launch.command, words(&["facade-fakecli", "--resume-like"]));
        assert_eq!(
            (launch.env.own, launch.captures),
            (
                [("FAKECLI_SESSION_HOOK".to_string(), hook("fake"))].into(),
                true
            )
        );
    }

    #[test]
    fn a_resume_names_the_session_once() {
        resumes_with("fake", &["--resume", ID]);
    }
}
