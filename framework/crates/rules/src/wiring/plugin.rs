//! Antigravity's plugin of Facade Framework's tools, which each run reads from a workspace root in
//! its own private folder. Antigravity reads MCP servers only from plugins and its global
//! configuration, and names a plugin's server `<plugin>_<server>`, so the run's is `facade_facade`.

use std::path::Path;

use serde_json::{Value, json};

use facade_base::system::{SYSTEM, System};

use super::servers::{Entry, SERVER, agy_entry};
use crate::formats::{HookArg, encoded_powershell, facade_hook, powershell_word};
use crate::{CommandLine, RUN_CREDENTIAL_ARG, Rule};

/// Where Antigravity reads a plugin named `facade` in a workspace root: the run's own in its
/// private root, or a project's, such as the one Facade Framework 0.0.1 placed or the Facade
/// Extension's.
pub const PLUGIN_FOLDER: &str = ".agents/plugins/facade";

/// The dedicated Antigravity workspace root inside one run's private folder.
pub const AGY_PLUGIN_ROOT: &str = "agy-plugin";
const PRIVATE_PLUGIN_NAME: &str = "facaderun";
const PRIVATE_PLUGIN_FOLDER: &str = ".agents/plugins/facaderun";

/// The files Facade writes into its Antigravity plugin.
pub const PLUGIN_MEMBERS: &[&str] = &["plugin.json", "mcp_config.json", "hooks.json"];

/// The permission rule that lets every tool of the run's plugin's server run without asking:
/// Antigravity names a plugin's server `<plugin>_<server>`.
pub(super) const ALLOW_TOOLS: &str = "mcp(facade_facade/*)";

/// The managed CLI's launcher reads this variable and removes it from the relay environment.
pub(super) const AGY_RUN_TOKEN: &str = "FACADE_RUN_TOKEN";

/// Whether a run of `cli` is given Facade Framework's tools by a plugin, which Facade Framework
/// 0.0.1 placed in the folder the run starts in: Antigravity's.
pub fn uses_folder_plugin(cli: &str) -> bool {
    cli == "agy"
}

/// Puts the run's plugin in an additional workspace root in the run's private folder, `run`, and
/// nothing in `project`. Where `project` holds a `facade` plugin of its own, the run's plugin takes
/// another name, so that Antigravity loads it while a discovery manifest in that root skips the
/// project's.
pub fn isolate_agy_plugin(rule: &Rule, launch: &mut CommandLine, project: &Path, run: &Path) {
    let root = run.join(AGY_PLUGIN_ROOT);
    let at = 1 + rule.arguments.end_of_options(&launch.command[1..]);
    launch.command.splice(
        at..at,
        ["--add-dir".into(), root.to_string_lossy().into_owned()],
    );
    launch.launch_notes.push(format!(
        "Added --add-dir {} so Antigravity loads this run's Facade plugin from the run's private folder.",
        root.display()
    ));
    launch
        .launch_notes
        .push("Added a PreInvocation hook to give the model Facade's instructions.".into());
    let theirs = project.join(PLUGIN_FOLDER);
    let (name, folder) = if theirs.exists() {
        let filter = format!("{AGY_PLUGIN_ROOT}/.agents/plugins.json");
        launch.launch_notes.push(format!(
            "Wrote {filter} in the run's private folder to skip the facade plugin at {}, which stays as it is. Facade removes it when the run ends.",
            theirs.display()
        ));
        launch
            .files
            .push((filter, pretty(json!({ "exclude": [SERVER] }))));
        (PRIVATE_PLUGIN_NAME, PRIVATE_PLUGIN_FOLDER)
    } else {
        (SERVER, PLUGIN_FOLDER)
    };
    for (file, mut text) in std::mem::take(&mut launch.plugin) {
        if file == "plugin.json" && name != SERVER {
            let mut manifest: Value =
                serde_json::from_str(&text).expect("Facade's plugin manifest");
            manifest["name"] = json!(name);
            text = pretty(manifest);
        }
        let relative = format!("{AGY_PLUGIN_ROOT}/{folder}/{file}");
        launch.launch_notes.push(format!(
            "Wrote {relative} in the run's private folder to supply this run's plugin. Facade removes it when the run ends."
        ));
        launch.files.push((relative, text));
    }
    if name != SERVER
        && let Some((_, settings)) = launch
            .files
            .iter_mut()
            .find(|(file, _)| file == "settings.json")
    {
        let mut document: Value =
            serde_json::from_str(settings).expect("Facade's Antigravity settings");
        if let Some(permissions) = document
            .get_mut("permissions")
            .and_then(Value::as_object_mut)
        {
            let mut applied = false;
            for rules in permissions.values_mut().filter_map(Value::as_array_mut) {
                let aliases: Vec<_> = rules
                    .iter()
                    .filter_map(Value::as_str)
                    .filter_map(|rule| rule.strip_prefix("mcp(facade_facade/"))
                    .map(|pattern| json!(format!("mcp({name}_facade/{pattern}")))
                    .collect();
                for alias in aliases {
                    if !rules.contains(&alias) {
                        rules.push(alias);
                        applied = true;
                    }
                }
            }
            if applied {
                launch.launch_notes.push(format!("Applied this launch's Facade MCP permission rules to the {name}_facade server in its private settings."));
            }
        }
        *settings = pretty(document);
    }
    launch.launch_notes.push(format!(
        "Added the {name}_facade MCP server for this run's Facade tools: Antigravity reads MCP servers only from plugins and its global configuration, and names a plugin's server after the plugin."
    ));
}

/// What the manifest of a plugin `version` writes says of it. Facade Extension 0.1.5 takes a
/// `facade` plugin whose description begins "The Facade Code tools" for its own.
fn plugin_description(version: &str) -> String {
    format!(
        "Facade Framework {version}: start agents, send and read messages, and read or type into \
         agent terminals."
    )
}

/// The files of Antigravity's plugin, each its name in the plugin's folder and its text: its
/// manifest, which names this version; the MCP configuration of Facade Framework's server, `program`; a
/// `PreInvocation` hook that has `facade`, this program, give the model the instructions. The server
/// finds the daemon's socket from its Facade home. The launcher takes the current run's relay
/// credential from the CLI's environment, so the files hold no run's identity.
pub fn plugin_files(program: &str, facade: &str) -> Vec<(String, String)> {
    let (launcher, args) = match SYSTEM {
        System::Windows => windows_launcher(program, false),
        _ => {
            let script = format!(
                r#"token=${AGY_RUN_TOKEN}
unset {AGY_RUN_TOKEN}
if [ -n "$token" ]; then exec "$1" {RUN_CREDENTIAL_ARG} "$token"; fi
exec "$1""#,
            );
            (
                "/bin/sh".into(),
                vec!["-c".into(), script, "facade-mcp".into(), program.into()],
            )
        }
    };
    let entry = Entry {
        program: &launcher,
        args,
        env: &[],
    };
    let instructions = facade_hook("agy", facade, "instructions", &[HookArg::Word("agy")], []);
    let manifest =
        json!({ "name": SERVER, "description": plugin_description(&facade_base::version()) });
    let servers = json!({ "mcpServers": { SERVER: agy_entry(&entry) } });
    let hooks = json!({
        SERVER: { "PreInvocation": [{ "type": "command", "command": instructions }] },
    });
    vec![
        ("plugin.json".into(), pretty(manifest)),
        ("mcp_config.json".into(), pretty(servers)),
        ("hooks.json".into(), pretty(hooks)),
    ]
}

fn pretty(value: Value) -> String {
    format!("{value:#}\n")
}

/// Start the relay with inherited handles so PowerShell never handles its MCP bytes. The relay
/// takes the run's credential from the CLI's environment; where `required`, a CLI without it, such
/// as a session the person starts, gets no relay and so no tools.
pub(super) fn windows_launcher(program: &str, required: bool) -> (String, Vec<String>) {
    let program = powershell_word(program);
    let required = if required {
        "if (-not $token) { exit 1 }\n"
    } else {
        ""
    };
    let script = format!(
        r#"$ErrorActionPreference = 'Stop'
$token = $env:{AGY_RUN_TOKEN}
{required}$start = [System.Diagnostics.ProcessStartInfo]::new()
$start.FileName = {program}
$start.UseShellExecute = $false
$start.EnvironmentVariables.Remove('{AGY_RUN_TOKEN}')
if ($token) {{
    if ($token -cnotmatch '^[0-9a-f]{{64}}$') {{ exit 1 }}
    $start.Arguments = "{RUN_CREDENTIAL_ARG} $token"
}}
$child = [System.Diagnostics.Process]::Start($start)
$child.WaitForExit()
exit $child.ExitCode
"#,
    );
    let command = encoded_powershell(&script);
    let mut words = command.split_ascii_whitespace().map(str::to_owned);
    let launcher = words.next().expect("encoded PowerShell names its program");
    (launcher, words.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The plugin's manifest names Facade Framework and the version that wrote it, never in the
    /// words the Facade Extension takes for its own plugin's.
    #[test]
    fn the_plugin_s_manifest_names_facade_framework_and_its_version() {
        let manifest: Value =
            serde_json::from_str(&plugin_files("/opt/facade-mcp", "/opt/facade")[0].1).unwrap();
        let description = manifest["description"].as_str().unwrap();
        assert!(
            description.starts_with(&format!("Facade Framework {}: ", facade_base::version())),
            "{description}"
        );
        assert!(
            !description.contains("The Facade Code tools"),
            "{description}"
        );
        assert!(
            !description.contains("Facade Code Framework"),
            "{description}"
        );
    }

    #[test]
    fn an_isolated_plugin_uses_its_own_root_without_touching_user_arguments() {
        let rule = crate::rules()
            .unwrap()
            .iter()
            .find(|rule| rule.cli == "agy")
            .unwrap();
        let workspace = crate::test_folder::TestFolder::new("rules-agy-private-plugin");
        let cwd = workspace.join("workspace with spaces");
        std::fs::create_dir_all(&cwd).unwrap();
        let run = Path::new("private run");
        let words = [
            "--settings",
            r#"{"permissions":{"deny":["mcp(facade_facade/send_message)","mcp(other/*)"]}}"#,
            "--add-dir",
            "existing extra",
            "--",
            "literal word",
        ]
        .map(str::to_owned);
        let server = crate::ManagedServer {
            server: super::super::Server {
                program: "my/bin/facade-mcp",
                env: &[],
                folder: run,
                instructions: "Instructions",
                cwd: &cwd,
                facade: "my/bin/facade",
            },
            args: &[RUN_CREDENTIAL_ARG.into(), "test-credential".into()],
        };
        let compose = || {
            let mut launch = crate::start_managed_launch_command(
                rule,
                &words,
                None,
                Some(&server),
                &Default::default(),
                crate::LaunchPolicy {
                    origin: crate::LaunchOrigin::Person,
                    unattended: false,
                    yolo: None,
                },
            );
            let plugin = launch.plugin.clone();
            assert_eq!(plugin.len(), PLUGIN_MEMBERS.len());
            isolate_agy_plugin(rule, &mut launch, &cwd, run);
            (launch, plugin)
        };
        let filter = format!("{AGY_PLUGIN_ROOT}/.agents/plugins.json");
        let project_plugin = cwd.join(PLUGIN_FOLDER);
        let extra = run.join(AGY_PLUGIN_ROOT);
        let deny = [
            "mcp(facade_facade/send_message)",
            "mcp(other/*)",
            "mcp(facaderun_facade/send_message)",
        ];
        for (theirs, name, folder) in [
            (false, SERVER, PLUGIN_FOLDER),
            (true, PRIVATE_PLUGIN_NAME, PRIVATE_PLUGIN_FOLDER),
        ] {
            if theirs {
                // A project's own facade plugin stays as it is, and the run's takes another name.
                std::fs::create_dir_all(&project_plugin).unwrap();
                std::fs::write(project_plugin.join("plugin.json"), r#"{"name":"facade"}"#).unwrap();
            }
            let (launch, plugin) = compose();
            assert!(launch.command.ends_with(&[
                "--add-dir".into(),
                extra.to_string_lossy().into_owned(),
                "--".into(),
                "literal word".into()
            ]));
            assert!(
                launch
                    .command
                    .windows(2)
                    .any(|pair| pair == ["--add-dir", "existing extra"])
            );
            assert!(launch.plugin.is_empty());
            assert!(launch.uses_run_credential);
            let read = |name: &str| {
                serde_json::from_str::<Value>(
                    &launch.files.iter().find(|file| file.0 == name).unwrap().1,
                )
                .unwrap()
            };
            for (file, text) in plugin {
                let relative = format!("{AGY_PLUGIN_ROOT}/{folder}/{file}");
                if file == "plugin.json" {
                    assert_eq!(read(&relative)["name"], name);
                } else {
                    assert!(launch.files.contains(&(relative.clone(), text)));
                }
                assert!(
                    launch
                        .launch_notes
                        .iter()
                        .any(|note| note.contains(&relative) && note.contains("when the run ends"))
                );
            }
            let server = format!("{name}_facade");
            assert!(launch.launch_notes.iter().any(|note| {
                note.contains(&format!("Added the {server} MCP server"))
                    && note.contains("only from plugins and its global configuration")
            }));
            let permissions = &read("settings.json")["permissions"];
            let skips = launch.launch_notes.iter().any(|note| {
                note.contains("to skip the facade plugin")
                    && note.contains(&project_plugin.to_string_lossy().to_string())
            });
            if theirs {
                assert_eq!(read(&filter), json!({"exclude": ["facade"]}));
                assert!(skips);
                assert_eq!(
                    permissions["allow"],
                    json!([ALLOW_TOOLS, "mcp(facaderun_facade/*)"])
                );
                assert_eq!(permissions["deny"], json!(deny));
            } else {
                assert!(launch.files.iter().all(|(file, _)| *file != filter));
                assert!(!skips);
                assert_eq!(permissions["allow"], json!([ALLOW_TOOLS]));
                assert_eq!(permissions["deny"], json!(deny[..2]));
                assert!(
                    !cwd.join(".agents").exists(),
                    "nothing written in the project"
                );
            }
            assert!(
                launch
                    .launch_notes
                    .iter()
                    .all(|note| !note.contains("test-credential"))
            );
        }
        assert_eq!(
            std::fs::read_to_string(project_plugin.join("plugin.json")).unwrap(),
            r#"{"name":"facade"}"#
        );
    }
}
