//! Copilot's private MCP override and the local plugin that reports its session.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use serde_json::json;

use super::config_files::read_config;
use super::servers::{Entry, SERVER, claude_entry};
use super::{MergedSettings, SessionReport, Wiring};
use crate::Rule;
use crate::config_dirs::copilot_config_dir;
use crate::formats::{powershell_word, shell_word};

const MCP_CONFIG: &str = "copilot-mcp.json";
const PLUGIN: &str = "copilot-session";

/// Copilot's highest-priority MCP override names Facade Framework's server for the run, so it wins over a
/// `facade` server in any other source. Its tools stay loaded: when Copilot defers them behind tool search,
/// a later turn's search no longer lists the tools an earlier turn loaded, and the model says it has no
/// `send_message`.
pub(super) fn tools(
    rule: &Rule,
    words: &[String],
    cwd: &Path,
    entry: &Entry<'_>,
    environment: &BTreeMap<String, String>,
) -> Wiring {
    let mut entry = claude_entry(entry);
    entry["type"] = json!("local");
    entry["tools"] = json!(["*"]);
    entry["deferTools"] = json!("never");
    let config = json!({ "mcpServers": { SERVER: entry } });
    Wiring {
        args: vec![format!("--allow-tool={SERVER}")],
        files: vec![(MCP_CONFIG.into(), format!("{config:#}\n"))],
        launch_notes: disabled_notice(rule, words, cwd, environment)
            .into_iter()
            .map(str::to_owned)
            .collect(),
        ..Wiring::default()
    }
}

fn disabled_notice(
    rule: &Rule,
    words: &[String],
    cwd: &Path,
    environment: &BTreeMap<String, String>,
) -> Option<&'static str> {
    let names_facade = |option| {
        rule.arguments
            .found(words, option)
            .iter()
            .any(|found| found.value.as_deref() == Some(SERVER))
    };
    if names_facade("--disable-mcp-server") {
        return Some("Copilot's facade MCP server is disabled by --disable-mcp-server.");
    }
    if names_facade("--enable-mcp-server") {
        return None;
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct McpSettings {
        disabled_mcp_servers: Vec<String>,
        #[serde(default)]
        enabled_mcp_servers: Vec<String>,
    }
    let path = copilot_config_dir(rule, cwd, environment, words)?.join("settings.json");
    let settings: McpSettings = serde_json::from_value(read_config(&path)?).ok()?;
    let lists_facade = |servers: &[String]| servers.iter().any(|name| name == SERVER);
    (lists_facade(&settings.disabled_mcp_servers) && !lists_facade(&settings.enabled_mcp_servers))
        .then_some("Copilot's facade MCP server is disabled in its settings.json.")
}

pub(super) fn report(wiring: &mut Wiring, session: &SessionReport<'_>) {
    let plugin = session.folder().join(PLUGIN);
    let manifest = json!({ "name": "facade-code-session", "version": "1.0.0" });
    let file = session.file.to_string_lossy();
    let bash = format!(
        "exec {} hook session-start {}",
        shell_word(session.facade),
        shell_word(&file),
    );
    let powershell = format!(
        "& {} 'hook' 'session-start' {}; exit $LASTEXITCODE",
        powershell_word(session.facade),
        powershell_word(&file),
    );
    let hooks = json!({
        "version": 1,
        "hooks": {
            "SessionStart": [{
                "type": "command",
                "bash": bash,
                "powershell": powershell,
                "timeoutSec": 10
            }]
        }
    });
    wiring
        .args
        .push(format!("--plugin-dir={}", plugin.display()));
    wiring.files.extend([
        (
            format!("{PLUGIN}/.plugin/plugin.json"),
            format!("{manifest:#}\n"),
        ),
        (format!("{PLUGIN}/hooks/hooks.json"), format!("{hooks:#}\n")),
    ]);
    wiring.captures = true;
}

pub(super) fn settings(wiring: &Wiring, words: Vec<String>, folder: &Path) -> MergedSettings {
    let late_args = if wiring.files.iter().any(|(name, _)| name == MCP_CONFIG) {
        let file = folder.join(MCP_CONFIG);
        vec![format!("--additional-mcp-config=@{}", file.display())]
    } else {
        Vec::new()
    };
    MergedSettings {
        late_args,
        rest: words,
        ..MergedSettings::default()
    }
}
