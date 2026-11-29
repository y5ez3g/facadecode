//! Antigravity's plugin of Facade Code Framework's tools, which it reads in a folder it starts in, and the version
//! of Facade Code Framework that wrote a plugin.

use std::path::Path;

use serde_json::{Value, json};

use facade_base::system::{SYSTEM, System};

use super::servers::{Entry, SERVER, agy_entry};
use crate::formats::{HookArg, encoded_powershell, facade_hook, powershell_word};
use crate::{CommandLine, RUN_CREDENTIAL_ARG, Rule};

/// Where Antigravity reads Facade Code Framework's plugin in a workspace root.
pub const PLUGIN_FOLDER: &str = ".agents/plugins/facade";

/// The dedicated Antigravity workspace root inside one run's private folder.
pub const AGY_PLUGIN_ROOT: &str = "agy-plugin";
const PRIVATE_PLUGIN_NAME: &str = "facaderun";
const PRIVATE_PLUGIN_FOLDER: &str = ".agents/plugins/facaderun";

/// The files Facade writes into its Antigravity plugin.
pub const PLUGIN_MEMBERS: &[&str] = &["plugin.json", "mcp_config.json", "hooks.json"];

/// The permission rule that lets every tool of the plugin's server run without asking: Antigravity
/// names a plugin's server `<plugin>_<server>`.
pub(super) const ALLOW_TOOLS: &str = "mcp(facade_facade/*)";

/// The managed CLI's launcher reads this variable and removes it from the relay environment.
pub(super) const AGY_RUN_TOKEN: &str = "FACADE_RUN_TOKEN";

/// How the description of a plugin Facade Code Framework wrote begins, before the version that wrote it and a
/// colon. The Facade Code Extension marks its own differently, so neither takes the other's plugin
/// for its own.
const PLUGIN_MARKER: &str = "Facade Code Framework ";

/// Whether a run of `cli` is given Facade Code Framework's tools by a plugin in the folder it starts in, which the
/// runs there share: Antigravity's.
pub fn uses_folder_plugin(cli: &str) -> bool {
    cli == "agy"
}

/// Excludes the conflicting plugin through a discovery manifest in an additional workspace root.
/// This run's plugin uses a different name so Antigravity can load it while applying the filter.
pub fn isolate_agy_plugin(rule: &Rule, launch: &mut CommandLine, project: &Path, run: &Path) {
    let root = run.join(AGY_PLUGIN_ROOT);
    let at = 1 + rule.arguments.end_of_options(&launch.command[1..]);
    launch.command.splice(
        at..at,
        ["--add-dir".into(), root.to_string_lossy().into_owned()],
    );
    let plugin = project.join(PLUGIN_FOLDER);
    launch.launch_notes.push(format!(
        "Added --add-dir {} so Antigravity uses this run's Facade plugin while keeping the existing workspace files at {}.",
        root.display(), plugin.display()
    ));
    launch
        .launch_notes
        .push("Added a PreInvocation hook to give the model Facade's instructions.".into());
    let filter = format!("{AGY_PLUGIN_ROOT}/.agents/plugins.json");
    launch.launch_notes.push(format!(
        "Wrote {filter} in the run's private folder to skip the conflicting facade plugin. Facade removes it when the run ends."
    ));
    launch
        .files
        .push((filter, pretty(json!({ "exclude": [SERVER] }))));
    for (name, mut text) in std::mem::take(&mut launch.plugin) {
        if name == "plugin.json" {
            let mut manifest: Value =
                serde_json::from_str(&text).expect("Facade's plugin manifest");
            manifest["name"] = json!(PRIVATE_PLUGIN_NAME);
            text = pretty(manifest);
        }
        let relative = format!("{AGY_PLUGIN_ROOT}/{PRIVATE_PLUGIN_FOLDER}/{name}");
        launch.launch_notes.push(format!(
            "Wrote {relative} in the run's private folder to supply this run's plugin. Facade removes it when the run ends."
        ));
        launch.files.push((relative, text));
    }
    if let Some((_, settings)) = launch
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
                    .map(|pattern| json!(format!("mcp({PRIVATE_PLUGIN_NAME}_facade/{pattern}")))
                    .collect();
                for alias in aliases {
                    if !rules.contains(&alias) {
                        rules.push(alias);
                        applied = true;
                    }
                }
            }
            if applied {
                launch.launch_notes.push("Applied this launch's Facade MCP permission rules to the facaderun_facade server in its private settings.".into());
            }
        }
        *settings = pretty(document);
    }
    launch.launch_notes.push(
        "Added the facaderun_facade MCP server in the private plugin for this run's Facade tools."
            .into(),
    );
    launch.launch_notes.push(
        "Separate Facade installations running Antigravity in this workspace each rely on Antigravity's plugin selection.".into(),
    );
}

/// What the manifest of a plugin `version` writes says of it.
fn plugin_description(version: &str) -> String {
    format!(
        "{PLUGIN_MARKER}{version}: start agents, send and read messages, and read or type into \
         agent terminals."
    )
}

/// The files of Antigravity's plugin, each its path in [`PLUGIN_FOLDER`] and its text: its
/// manifest, which names this version; the MCP configuration of Facade Code Framework's server, `program`; a
/// `PreInvocation` hook that has `facade`, this program, give the model the instructions. The same for
/// every run of this version and Facade home, so that the runs in one folder share it. The server
/// finds the daemon's socket from its Facade home. The launcher takes the current run's relay
/// credential from the CLI's environment, so the files are shared by runs with different credentials.
pub fn plugin_files(program: &str, facade: &str) -> Vec<(String, String)> {
    let (launcher, args) = match SYSTEM {
        System::Windows => windows_launcher(program),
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

/// Start the relay with inherited handles so PowerShell never handles its MCP bytes.
fn windows_launcher(program: &str) -> (String, Vec<String>) {
    let program = powershell_word(program);
    let script = format!(
        r#"$ErrorActionPreference = 'Stop'
$token = $env:{AGY_RUN_TOKEN}
$start = [System.Diagnostics.ProcessStartInfo]::new()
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

/// The version of Facade Code Framework that wrote the plugin whose manifest is `manifest`, each number of
/// it: the manifest names `facade`, and its description begins with framework's marker and a version of
/// numbers and dots. None for any other, such as the person's own plugin or the Facade Code Framework
/// extension's.
pub fn plugin_version(manifest: &str) -> Option<Vec<u64>> {
    let manifest: Value = serde_json::from_str(manifest).ok()?;
    let description = manifest["description"]
        .as_str()
        .filter(|_| manifest["name"] == SERVER)?;
    let (version, _) = description.strip_prefix(PLUGIN_MARKER)?.split_once(':')?;
    version
        .split('.')
        .map(|number| number.parse().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The plugin's manifest names Facade Code Framework and the version that wrote it, which tells framework's
    /// plugin from anyone else's.
    #[test]
    fn the_plugin_s_manifest_names_facade_framework_and_its_version() {
        let manifest = &plugin_files("/opt/facade-mcp", "/opt/facade")[0].1;
        let version: Vec<u64> = facade_base::VERSION
            .split('.')
            .map(|part| part.parse().unwrap())
            .collect();
        assert_eq!(plugin_version(manifest), Some(version));
        let extension = r#"{ "name": "facade", "description": "The Facade Code tools: start agents, send and read messages, and read or type into agent terminals." }"#;
        let others = [
            extension,
            r#"{ "name": "facade" }"#,
            r#"{ "name": "other", "description": "Facade Code Framework 1.0.0: x" }"#,
            r#"{ "name": "facade", "description": "Facade Code Framework 1.x: x" }"#,
        ];
        for theirs in others {
            assert_eq!(plugin_version(theirs), None, "{theirs}");
        }
    }

    #[test]
    fn an_isolated_plugin_uses_its_own_root_without_touching_user_arguments() {
        let rule = crate::rules()
            .unwrap()
            .iter()
            .find(|rule| rule.cli == "agy")
            .unwrap();
        let cwd = Path::new("workspace with spaces");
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
                cwd,
                facade: "my/bin/facade",
            },
            args: &[RUN_CREDENTIAL_ARG.into(), "test-credential".into()],
        };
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
        isolate_agy_plugin(rule, &mut launch, cwd, run);
        let extra = run.join(AGY_PLUGIN_ROOT);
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
        assert_eq!(
            read(&format!("{AGY_PLUGIN_ROOT}/.agents/plugins.json")),
            json!({"exclude": ["facade"]})
        );
        for (name, text) in plugin {
            let relative = format!("{AGY_PLUGIN_ROOT}/{PRIVATE_PLUGIN_FOLDER}/{name}");
            if name == "plugin.json" {
                assert_eq!(read(&relative)["name"], PRIVATE_PLUGIN_NAME);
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
        let permissions = &read("settings.json")["permissions"];
        assert_eq!(
            permissions["allow"],
            json!([ALLOW_TOOLS, "mcp(facaderun_facade/*)"])
        );
        assert_eq!(
            permissions["deny"],
            json!([
                "mcp(facade_facade/send_message)",
                "mcp(other/*)",
                "mcp(facaderun_facade/send_message)"
            ])
        );
        assert!(
            launch
                .launch_notes
                .iter()
                .any(|note| note.contains(&cwd.join(PLUGIN_FOLDER).to_string_lossy().to_string()))
        );
        assert!(
            launch
                .launch_notes
                .iter()
                .all(|note| !note.contains("test-credential"))
        );
    }
}
