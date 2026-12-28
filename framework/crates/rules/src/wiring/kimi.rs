//! Kimi Code's run-private home overlay: merged `config.toml`, `mcp.json` and `tui.toml` under the
//! run's `kimi-home` folder, selected through `KIMI_CODE_HOME`, with session and credential links
//! back to the person's Kimi home (START-67, SEC-48).

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use facade_base::system::env_var;
use serde_json::{Map, Value, json};

use super::config_files::{folder_named, home};
use super::servers::{Entry, SERVER};
use super::{Server, SessionReport, Wiring};
use crate::formats::{HookArg, facade_hook, parse_jsonc};

pub(crate) const KIMI_HOME_ENV: &str = "KIMI_CODE_HOME";
const ORIGINAL_HOME_ENV: &str = "FACADE_KIMI_ORIGINAL_HOME";
const OVERLAY_DIR: &str = "kimi-home";
const CONFIG_FILE: &str = "kimi-home/config.toml";
const MCP_FILE: &str = "kimi-home/mcp.json";
const TUI_FILE: &str = "kimi-home/tui.toml";
const SKIP_MIGRATION_FILE: &str = "kimi-home/.skip-migration-from-kimi-cli";
const ALLOW_PATTERN: &str = "mcp__facade__*";
const STARTUP_WAIT_MS: i64 = 8000;

fn user_home(environment: &BTreeMap<String, String>) -> Option<PathBuf> {
    folder_named(environment, KIMI_HOME_ENV)
        .or_else(|| home(environment).map(|home| home.join(".kimi-code")))
}

fn read_toml_table(path: &Path) -> Result<toml::Table, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => text.parse::<toml::Table>().map_err(|_| {
            format!(
                "{} is not a TOML table that Facade Framework can read",
                path.display()
            )
        }),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(toml::Table::new()),
        Err(error) => Err(format!("Could not read {}: {error}", path.display())),
    }
}

fn read_json_object(path: &Path) -> Result<Map<String, Value>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Map::new()),
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
    };
    match parse_jsonc(&text) {
        Ok(Value::Object(object)) => Ok(object),
        _ => Err(format!(
            "{} is not a JSON object that Facade Framework can read",
            path.display()
        )),
    }
}

fn table_field<'a>(
    table: &'a mut toml::Table,
    key: &str,
    label: &str,
) -> Result<&'a mut toml::Table, String> {
    if !table.contains_key(key) {
        table.insert(key.into(), toml::Value::Table(toml::Table::new()));
    }
    table
        .get_mut(key)
        .and_then(toml::Value::as_table_mut)
        .ok_or_else(|| format!("{label} in the user's Kimi configuration is not a table"))
}

fn array_field<'a>(
    table: &'a mut toml::Table,
    key: &str,
    label: &str,
) -> Result<&'a mut Vec<toml::Value>, String> {
    if !table.contains_key(key) {
        table.insert(key.into(), toml::Value::Array(Vec::new()));
    }
    table
        .get_mut(key)
        .and_then(toml::Value::as_array_mut)
        .ok_or_else(|| format!("{label} in the user's Kimi configuration is not an array"))
}

/// START-67: the run's private Kimi home holds the person's merged TOML and MCP settings, with
/// Facade's server non-deferred, its credential in args and `FACADE_HOME` alone in env. Reads the
/// person's files only; preparation writes the returned files and links into the run folder.
pub(crate) fn tools(
    server: &Server<'_>,
    entry: &Entry<'_>,
    environment: &BTreeMap<String, String>,
    yolo: bool,
) -> Result<Wiring, String> {
    let user = user_home(environment)
        .ok_or_else(|| "The person's Kimi home folder could not be found.".to_string())?;
    let config_path = user.join("config.toml");
    let mut config = read_toml_table(&config_path)?;
    if !array_field(&mut config, "hooks", "hooks")?
        .iter()
        .all(toml::Value::is_table)
    {
        return Err(format!(
            "hooks in {} is not an array of tables",
            config_path.display()
        ));
    }
    {
        let permission = table_field(&mut config, "permission", "permission")?;
        let rules = array_field(permission, "rules", "permission.rules")?;
        if !rules.iter().all(toml::Value::is_table) {
            return Err(format!(
                "permission.rules in {} is not an array of tables",
                config_path.display()
            ));
        }
        let mut grant = toml::Table::new();
        grant.insert("decision".into(), toml::Value::String("allow".into()));
        grant.insert("pattern".into(), toml::Value::String(ALLOW_PATTERN.into()));
        let grant = toml::Value::Table(grant);
        if !rules.contains(&grant) {
            rules.push(grant);
        }
    }
    if !yolo {
        config.insert(
            "default_permission_mode".into(),
            toml::Value::String("manual".into()),
        );
    }
    table_field(&mut config, "mcp", "mcp")?.insert(
        "startup_wait_ms".into(),
        toml::Value::Integer(STARTUP_WAIT_MS),
    );

    let mut tui = read_toml_table(&user.join("tui.toml"))?;
    tui.insert("tui_mode".into(), toml::Value::String("fullscreen".into()));
    tui.insert("cache_expiry_hint".into(), toml::Value::Boolean(false));
    table_field(&mut tui, "upgrade", "upgrade")?
        .insert("auto_install".into(), toml::Value::Boolean(false));

    let mut mcp = read_json_object(&user.join("mcp.json"))?;
    if !mcp.contains_key("mcpServers") {
        mcp.insert("mcpServers".into(), json!({}));
    }
    let servers = mcp
        .get_mut("mcpServers")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "mcpServers in the user's Kimi mcp.json is not an object".to_string())?;
    let env: Map<String, Value> = entry
        .env
        .iter()
        .filter(|(name, _)| name == "FACADE_HOME")
        .map(|(name, value)| (name.clone(), json!(value)))
        .collect();
    servers.insert(
        SERVER.into(),
        json!({
            "command": entry.program,
            "args": entry.args.as_slice(),
            "env": Value::Object(env),
            "deferred": false,
        }),
    );

    // Kimi never passes an MCP server's initialize instructions to the model. Its SessionStart
    // hook runs `facade hook instructions kimi`, which prints them as additionalContext.
    let instructions_command = facade_hook(
        "kimi",
        server.facade,
        "instructions",
        &[HookArg::Word("kimi")],
        [],
    );
    let mut instructions_hook = toml::Table::new();
    instructions_hook.insert("event".into(), toml::Value::String("SessionStart".into()));
    instructions_hook.insert("command".into(), toml::Value::String(instructions_command));
    instructions_hook.insert("timeout".into(), toml::Value::Integer(10));
    array_field(&mut config, "hooks", "hooks")?.push(toml::Value::Table(instructions_hook));

    let config_text = toml::to_string(&config)
        .map_err(|_| "the merged Kimi config.toml could not be serialized".to_string())?;
    let tui_text = toml::to_string(&tui)
        .map_err(|_| "the merged Kimi tui.toml could not be serialized".to_string())?;
    let overlay = server.folder.join(OVERLAY_DIR);
    let overlay_text = overlay.to_string_lossy().into_owned();
    let original = env_var(environment, KIMI_HOME_ENV).map(str::to_owned);
    let saved = serde_json::to_string(&(overlay_text.as_str(), original))
        .map_err(|_| "the original KIMI_CODE_HOME could not be saved".to_string())?;

    Ok(Wiring {
        env: vec![
            (KIMI_HOME_ENV.into(), overlay_text),
            (ORIGINAL_HOME_ENV.into(), saved),
        ],
        files: vec![
            (CONFIG_FILE.into(), config_text),
            (MCP_FILE.into(), format!("{:#}\n", Value::Object(mcp))),
            (TUI_FILE.into(), tui_text),
            (SKIP_MIGRATION_FILE.into(), String::new()),
            (
                super::INSTRUCTIONS_FILE.into(),
                server.instructions.to_owned(),
            ),
        ],
        ..Wiring::default()
    })
}

/// Appends the session-reporting `SessionStart` and `UserPromptSubmit` hooks (`event`, `command`,
/// `timeout` only) to the run's merged `config.toml`, beside the instructions hook. START-67:
/// `SessionStart` lags `/new` and names the fork on `/fork`, so `session-prompt` re-reports the
/// active session on each prompt.
pub(crate) fn report(wiring: &mut Wiring, session: &SessionReport<'_>) -> bool {
    let Some((_, text)) = wiring
        .files
        .iter_mut()
        .find(|(name, _)| name == CONFIG_FILE)
    else {
        return false;
    };
    let Ok(mut config) = text.parse::<toml::Table>() else {
        return false;
    };
    let Ok(hooks) = array_field(&mut config, "hooks", "hooks") else {
        return false;
    };
    let mut hook = toml::Table::new();
    hook.insert("event".into(), toml::Value::String("SessionStart".into()));
    hook.insert(
        "command".into(),
        toml::Value::String(session.hook("kimi", [])),
    );
    hook.insert("timeout".into(), toml::Value::Integer(10));
    hooks.push(toml::Value::Table(hook));

    let file = session.file.to_string_lossy();
    let prompt_command = facade_hook(
        "kimi",
        session.facade,
        "session-prompt",
        &[HookArg::Literal(&file), HookArg::Word("kimi")],
        [],
    );
    let mut prompt_hook = toml::Table::new();
    prompt_hook.insert(
        "event".into(),
        toml::Value::String("UserPromptSubmit".into()),
    );
    prompt_hook.insert("command".into(), toml::Value::String(prompt_command));
    prompt_hook.insert("timeout".into(), toml::Value::Integer(10));
    hooks.push(toml::Value::Table(prompt_hook));

    let Ok(updated) = toml::to_string(&config) else {
        return false;
    };
    *text = updated;
    wiring.captures = true;
    true
}

/// START-57: gives back the `KIMI_CODE_HOME` the run replaced, where it still holds the overlay,
/// and always removes the private restoration record.
pub(crate) fn restore_home(environment: &mut BTreeMap<String, String>) {
    let Some(saved) = env_var(environment, ORIGINAL_HOME_ENV).map(str::to_owned) else {
        return;
    };
    remove_var(environment, ORIGINAL_HOME_ENV);
    let Ok((overlay, original)) = serde_json::from_str::<(String, Option<String>)>(&saved) else {
        return;
    };
    if env_var(environment, KIMI_HOME_ENV) == Some(overlay.as_str()) {
        remove_var(environment, KIMI_HOME_ENV);
        if let Some(original) = original {
            environment.insert(KIMI_HOME_ENV.into(), original);
        }
    }
}

fn remove_var(environment: &mut BTreeMap<String, String>, name: &str) {
    if cfg!(windows) {
        environment.retain(|key, _| !key.eq_ignore_ascii_case(name));
    } else {
        environment.remove(name);
    }
}

/// The links into the overlay's `kimi-home` back to the person's `sessions` and `credentials`
/// folders (SEC-48). Only these two are linked: `session_index.jsonl` and `database/` are not
/// needed for `--session` resume, which rebuilds the derived index from `sessions`.
pub(crate) fn links(environment: &BTreeMap<String, String>) -> Vec<(String, PathBuf)> {
    user_home(environment)
        .map(|user| {
            vec![
                (format!("{OVERLAY_DIR}/sessions"), user.join("sessions")),
                (
                    format!("{OVERLAY_DIR}/credentials"),
                    user.join("credentials"),
                ),
            ]
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::{LaunchOrigin, LaunchPolicy, start_managed_launch_command};
    use crate::wiring::{Server, restore_config_environment};
    use crate::{Capture, ManagedServer, RUN_CREDENTIAL_ARG, Tools};
    use serde_json::{Value, json};
    use std::fs;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn relay_program() -> &'static str {
        if cfg!(windows) {
            "C:/opt/facade/facade-mcp.exe"
        } else {
            "/opt/facade/facade-mcp"
        }
    }

    fn facade_program() -> &'static str {
        if cfg!(windows) {
            "C:/opt/facade/facade.exe"
        } else {
            "/opt/facade/facade"
        }
    }

    struct Fixture {
        root: crate::test_folder::TestFolder,
        cwd: PathBuf,
        folder: PathBuf,
        user_kimi: PathBuf,
        environment: BTreeMap<String, String>,
    }

    fn fixture(name: &str) -> Fixture {
        let root = crate::test_folder::TestFolder::new(name);
        let cwd = root.join("project");
        let folder = root.join("run");
        let user_kimi = root.join("user-kimi");
        fs::create_dir_all(cwd.join(".git")).unwrap();
        fs::create_dir_all(&user_kimi).unwrap();
        fs::create_dir_all(&folder).unwrap();
        let environment = BTreeMap::from([
            (
                "HOME".into(),
                root.join("os-home").to_string_lossy().into_owned(),
            ),
            (
                "USERPROFILE".into(),
                root.join("os-home").to_string_lossy().into_owned(),
            ),
            (
                "FACADE_HOME".into(),
                root.join("facade-home").to_string_lossy().into_owned(),
            ),
            (
                "KIMI_CODE_HOME".into(),
                user_kimi.to_string_lossy().into_owned(),
            ),
        ]);
        Fixture {
            root,
            cwd,
            folder,
            user_kimi,
            environment,
        }
    }

    fn compose_kimi(
        fixture: &Fixture,
        environment: &BTreeMap<String, String>,
        yolo: bool,
    ) -> crate::CommandLine {
        let mut rule: crate::Rule =
            serde_json::from_str(include_str!("../../../../rules/devin.json")).unwrap();
        rule.cli = "kimi".into();
        rule.program = "kimi".into();
        rule.session.capture = Capture::SessionStart;
        let run_env = [
            ("FACADE_AGENT".to_string(), "a1".to_string()),
            (
                "FACADE_HOME".to_string(),
                environment["FACADE_HOME"].clone(),
            ),
        ];
        let server = Server {
            program: relay_program(),
            env: &run_env,
            folder: &fixture.folder,
            instructions: "Use Facade tools.",
            cwd: &fixture.cwd,
            facade: facade_program(),
        };
        let args = vec![RUN_CREDENTIAL_ARG.to_string(), TOKEN.to_string()];
        let managed = ManagedServer {
            server,
            args: &args,
        };
        let session_file = fixture.folder.join("session");
        let report = SessionReport {
            facade: facade_program(),
            file: &session_file,
            cwd: &fixture.cwd,
        };
        start_managed_launch_command(
            &rule,
            &[],
            Some(&report),
            Some(&managed),
            environment,
            LaunchPolicy {
                origin: LaunchOrigin::Person,
                unattended: false,
                yolo: yolo.then_some(fixture.cwd.as_path()),
            },
        )
    }

    fn file_text(launch: &crate::CommandLine, name: &str) -> String {
        launch
            .files
            .iter()
            .find(|(file, _)| file == name)
            .map(|(_, text)| text.clone())
            .unwrap_or_else(|| {
                panic!(
                    "missing run file {name}: {:?}",
                    launch.files.iter().map(|(n, _)| n).collect::<Vec<_>>()
                )
            })
    }

    fn write_user_configs(fixture: &Fixture) -> [String; 3] {
        let config = r#"default_model = "provider/my-model"
default_permission_mode = "auto"
telemetry = false

[providers.p]
type = "kimi"
base_url = "https://example.invalid/v1"

[[hooks]]
event = "PreToolUse"
matcher = "Bash"
command = "echo user-hook"
timeout = 7

[mcp]
default_deferred = true

[[permission.rules]]
decision = "deny"
pattern = "Bash(rm -rf*)"
"#;
        let mcp = "{\n  // person's server\n  \"mcpServers\": { \"db\": { \"command\": \"db-server\", \"args\": [\"-x\"] } },\n}\n";
        let tui = "theme = \"dark\"\n[upgrade]\nauto_install = true\n";
        fs::write(fixture.user_kimi.join("config.toml"), config).unwrap();
        fs::write(fixture.user_kimi.join("mcp.json"), mcp).unwrap();
        fs::write(fixture.user_kimi.join("tui.toml"), tui).unwrap();
        [config.into(), mcp.into(), tui.into()]
    }

    #[test]
    fn kimi_overlay_merges_mcp_config_tui_and_permissions() {
        let fixture = fixture("kimi-overlay-merge");
        let originals = write_user_configs(&fixture);

        let off = compose_kimi(&fixture, &fixture.environment, false);
        assert_eq!(off.tools, Tools::Injected);
        assert!(off.captures);
        let overlay = fixture.folder.join("kimi-home");
        assert_eq!(
            off.env
                .iter()
                .find(|(k, _)| k == "KIMI_CODE_HOME")
                .map(|(_, v)| v.as_str()),
            overlay.to_str()
        );
        assert!(!off.env.iter().any(|(k, _)| k == "FACADE_RUN_TOKEN"));

        let mcp: Value = serde_json::from_str(&file_text(&off, "kimi-home/mcp.json")).unwrap();
        assert_eq!(mcp["mcpServers"]["db"]["command"], "db-server");
        let ours = &mcp["mcpServers"]["facade"];
        assert_eq!(ours["command"], relay_program());
        assert_eq!(ours["args"], json!([RUN_CREDENTIAL_ARG, TOKEN]));
        assert_eq!(
            ours["env"],
            json!({ "FACADE_HOME": fixture.environment["FACADE_HOME"] })
        );
        assert_eq!(ours["deferred"], false);
        assert!(ours.get("type").is_none());

        let config: toml::Table = file_text(&off, "kimi-home/config.toml").parse().unwrap();
        assert_eq!(config["default_model"].as_str(), Some("provider/my-model"));
        assert_eq!(config["default_permission_mode"].as_str(), Some("manual"));
        assert_eq!(config["telemetry"].as_bool(), Some(false));
        assert!(config["providers"].get("p").is_some());
        assert_eq!(config["mcp"]["startup_wait_ms"].as_integer(), Some(8000));
        assert_eq!(config["mcp"]["default_deferred"].as_bool(), Some(true));
        let hooks = config["hooks"].as_array().unwrap();
        assert_eq!(hooks.len(), 4);
        assert_eq!(
            hooks[0].get("event").and_then(|v| v.as_str()),
            Some("PreToolUse")
        );
        let added = hooks[2].as_table().unwrap();
        assert_eq!(
            hooks[2].get("event").and_then(|v| v.as_str()),
            Some("SessionStart")
        );
        assert!(
            added
                .get("command")
                .and_then(|v| v.as_str())
                .is_some_and(|c| !c.is_empty())
        );
        assert_eq!(added.get("timeout").and_then(|v| v.as_integer()), Some(10));
        assert!(
            added
                .keys()
                .all(|k| ["event", "matcher", "command", "timeout"].contains(&k.as_str()))
        );
        assert_eq!(added.len(), 3);
        let instructions = hooks[1].as_table().unwrap();
        assert_eq!(
            instructions.get("event").and_then(|v| v.as_str()),
            Some("SessionStart")
        );
        let instructions_cmd = instructions
            .get("command")
            .and_then(|v| v.as_str())
            .unwrap()
            .to_string();
        let words = crate::formats::shell_words(&instructions_cmd).unwrap();
        assert_eq!(&words[words.len() - 3..], ["hook", "instructions", "kimi"]);
        assert_eq!(words[0], facade_program());
        assert_eq!(instructions.len(), 3);
        assert!(
            added
                .get("command")
                .and_then(|v| v.as_str())
                .is_some_and(|c| c.contains("hook session-start"))
        );
        let prompt_hook = hooks[3].as_table().unwrap();
        assert_eq!(
            prompt_hook.get("event").and_then(|v| v.as_str()),
            Some("UserPromptSubmit")
        );
        assert_eq!(
            prompt_hook.get("timeout").and_then(|v| v.as_integer()),
            Some(10)
        );
        assert_eq!(prompt_hook.len(), 3);
        let prompt_cmd = prompt_hook.get("command").and_then(|v| v.as_str()).unwrap();
        let prompt_words = crate::formats::shell_words(prompt_cmd).unwrap();
        assert_eq!(prompt_words[0], facade_program());
        assert_eq!(
            prompt_words[prompt_words.len() - 4..],
            [
                "hook",
                "session-prompt",
                fixture.folder.join("session").to_str().unwrap(),
                "kimi"
            ]
        );
        assert_eq!(file_text(&off, "instructions.md"), "Use Facade tools.");
        let rules = config["permission"]["rules"].as_array().unwrap();
        assert_eq!(rules.len(), 2);
        assert!(
            rules.contains(&toml::Value::Table(
                [
                    ("decision".into(), toml::Value::String("allow".into())),
                    (
                        "pattern".into(),
                        toml::Value::String("mcp__facade__*".into())
                    )
                ]
                .into_iter()
                .collect()
            ))
        );

        let tui: toml::Table = file_text(&off, "kimi-home/tui.toml").parse().unwrap();
        assert_eq!(tui["theme"].as_str(), Some("dark"));
        assert_eq!(tui["tui_mode"].as_str(), Some("fullscreen"));
        assert_eq!(tui["cache_expiry_hint"].as_bool(), Some(false));
        assert_eq!(tui["upgrade"]["auto_install"].as_bool(), Some(false));
        assert_eq!(
            file_text(&off, "kimi-home/.skip-migration-from-kimi-cli"),
            ""
        );

        let links = off.links(&fixture.environment);
        assert!(links.contains(&(
            "kimi-home/sessions".into(),
            fixture.user_kimi.join("sessions")
        )));
        assert!(links.contains(&(
            "kimi-home/credentials".into(),
            fixture.user_kimi.join("credentials")
        )));

        let on = compose_kimi(&fixture, &fixture.environment, true);
        let on_config: toml::Table = file_text(&on, "kimi-home/config.toml").parse().unwrap();
        assert_eq!(on_config["default_permission_mode"].as_str(), Some("auto"));

        assert_eq!(
            [
                fs::read_to_string(fixture.user_kimi.join("config.toml")).unwrap(),
                fs::read_to_string(fixture.user_kimi.join("mcp.json")).unwrap(),
                fs::read_to_string(fixture.user_kimi.join("tui.toml")).unwrap(),
            ],
            originals
        );

        // With no KIMI_CODE_HOME, the person's home is ~/.kimi-code.
        let mut default_env = fixture.environment.clone();
        default_env.remove("KIMI_CODE_HOME");
        let default_user = fixture.root.join("os-home/.kimi-code");
        fs::create_dir_all(&default_user).unwrap();
        fs::write(
            default_user.join("mcp.json"),
            r#"{"mcpServers":{"other":{"command":"other"}}}"#,
        )
        .unwrap();
        let from_default = compose_kimi(&fixture, &default_env, false);
        let default_mcp: Value =
            serde_json::from_str(&file_text(&from_default, "kimi-home/mcp.json")).unwrap();
        assert_eq!(default_mcp["mcpServers"]["other"]["command"], "other");
        assert_eq!(
            from_default.links(&default_env),
            vec![
                (
                    "kimi-home/sessions".to_string(),
                    default_user.join("sessions")
                ),
                (
                    "kimi-home/credentials".to_string(),
                    default_user.join("credentials")
                ),
            ]
        );
    }

    #[test]
    fn kimi_overlay_rejects_invalid_sources_and_conflicts() {
        for (name, file, text) in [
            ("bad-toml", "config.toml", "default_model = ["),
            ("bad-hooks", "config.toml", "hooks = \"bad\"\n"),
            ("bad-rules", "config.toml", "permission = { rules = 3 }\n"),
            ("bad-mcp-json", "mcp.json", "{\"mcpServers\":"),
            ("bad-mcp-shape", "mcp.json", "{\"mcpServers\": []}"),
            ("bad-tui-toml", "tui.toml", "[upgrade\n"),
            ("bad-upgrade", "tui.toml", "upgrade = 1\n"),
            ("bad-mcp-section", "config.toml", "mcp = 1\n"),
        ] {
            let fixture = fixture(name);
            fs::write(fixture.user_kimi.join(file), text).unwrap();
            let launch = compose_kimi(&fixture, &fixture.environment, false);
            assert!(
                matches!(launch.tools, Tools::NotGiven(_)),
                "{name}: {:?}",
                launch.tools
            );
            assert!(launch.files.is_empty(), "{name}");
            assert!(!launch.env.iter().any(|(k, _)| k == "KIMI_CODE_HOME"));
            assert_eq!(
                fs::read_to_string(fixture.user_kimi.join(file)).unwrap(),
                text
            );
        }

        let unreadable = fixture("kimi-dir-config");
        fs::create_dir(unreadable.user_kimi.join("config.toml")).unwrap();
        assert!(matches!(
            compose_kimi(&unreadable, &unreadable.environment, false).tools,
            Tools::NotGiven(_)
        ));

        let foreign_user = fixture("kimi-foreign-user");
        let foreign_mcp = r#"{"mcpServers":{"facade":{"command":"their-mcp-server"}}}"#;
        fs::write(foreign_user.user_kimi.join("mcp.json"), foreign_mcp).unwrap();
        let launch = compose_kimi(&foreign_user, &foreign_user.environment, false);
        assert!(matches!(launch.tools, Tools::NotGiven(_)));
        assert_eq!(
            fs::read_to_string(foreign_user.user_kimi.join("mcp.json")).unwrap(),
            foreign_mcp
        );

        let project = fixture("kimi-project-conflict");
        let project_file = project.cwd.join(".kimi-code/mcp.json");
        fs::create_dir_all(project_file.parent().unwrap()).unwrap();
        let project_mcp = r#"{"mcpServers":{"facade":{"command":"facade-mcp"}}}"#;
        fs::write(&project_file, project_mcp).unwrap();
        let launch = compose_kimi(&project, &project.environment, false);
        assert!(
            matches!(launch.tools, Tools::NotGiven(_)),
            "{:?}",
            launch.tools
        );
        assert_eq!(fs::read_to_string(&project_file).unwrap(), project_mcp);

        fs::write(
            &project_file,
            r#"{"mcpServers":{"facade":{"command":"facade-mcp","enabled":false}}}"#,
        )
        .unwrap();
        assert_eq!(
            compose_kimi(&project, &project.environment, false).tools,
            Tools::Injected
        );
    }

    #[test]
    fn kimi_home_is_restored_on_both_start_57_paths() {
        for original in [Some("/person/custom-kimi".to_string()), None] {
            let fixture = fixture("kimi-restore");
            let mut base = fixture.environment.clone();
            match &original {
                Some(value) => {
                    base.insert("KIMI_CODE_HOME".into(), value.clone());
                }
                None => {
                    base.remove("KIMI_CODE_HOME");
                }
            }
            let launch = compose_kimi(&fixture, &base, false);
            let mut started = base.clone();
            for (key, value) in &launch.env {
                started.insert(key.clone(), value.clone());
            }
            assert_ne!(started.get("KIMI_CODE_HOME"), base.get("KIMI_CODE_HOME"));
            assert!(started.contains_key("FACADE_KIMI_ORIGINAL_HOME"));

            let mut rule: crate::Rule =
                serde_json::from_str(include_str!("../../../../rules/devin.json")).unwrap();
            rule.cli = "kimi".into();

            let mut via_rule = started.clone();
            rule.remove_wiring_environment(&mut via_rule);
            assert_eq!(via_rule.get("KIMI_CODE_HOME"), base.get("KIMI_CODE_HOME"));
            assert!(!via_rule.contains_key("FACADE_KIMI_ORIGINAL_HOME"));

            let mut via_config = started.clone();
            restore_config_environment(&mut via_config);
            assert_eq!(via_config.get("KIMI_CODE_HOME"), base.get("KIMI_CODE_HOME"));
            assert!(!via_config.contains_key("FACADE_KIMI_ORIGINAL_HOME"));

            let mut edited = started.clone();
            edited.insert("KIMI_CODE_HOME".into(), "/shell/changed".into());
            rule.remove_wiring_environment(&mut edited);
            assert_eq!(
                edited.get("KIMI_CODE_HOME").map(String::as_str),
                Some("/shell/changed")
            );
            assert!(!edited.contains_key("FACADE_KIMI_ORIGINAL_HOME"));
        }
    }
}
