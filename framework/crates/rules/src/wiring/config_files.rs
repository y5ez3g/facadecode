//! Where the CLIs keep the configuration a run reads, by the environment it starts with, and
//! reading it as they do.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use facade_base::system::{env_var, home_folder_in};
use serde_json::Value;

use super::servers::SERVER;
use crate::formats::parse_jsonc;

/// The project MCP file Claude Code and Muse Code read in a folder.
pub(super) const MCP_FILE: &str = ".mcp.json";

/// A configuration file's JSON, comments allowed, or None where it is missing or cannot be read.
pub(super) fn read_config(file: &Path) -> Option<Value> {
    parse_jsonc(&std::fs::read_to_string(file).ok()?).ok()
}

/// A Codex configuration file's TOML, or None where it is missing or cannot be read.
pub(super) fn read_codex_config(file: &Path) -> Option<toml::Table> {
    std::fs::read_to_string(file).ok()?.parse().ok()
}

/// The `facade` servers of `.claude.json` in `$CLAUDE_CONFIG_DIR` or the home folder: the user's,
/// and the one of the project in `cwd`, each with the file's path. Claude Code reads them, and
/// Grok Build imports them.
pub(super) fn claude_json_servers(
    cwd: &Path,
    environment: &BTreeMap<String, String>,
) -> Vec<(String, Value)> {
    let mut found = Vec::new();
    let folder = folder_named(environment, "CLAUDE_CONFIG_DIR").or_else(|| home(environment));
    let Some(file) = folder.map(|folder| folder.join(".claude.json")) else {
        return found;
    };
    let Some(config) = read_config(&file) else {
        return found;
    };
    found.extend(facade_in(&file, &config["mcpServers"]));
    // Claude Code keys a project by its folder, which may be the canonical path, and on Windows
    // with forward slashes.
    let canonical = std::fs::canonicalize(cwd).ok();
    let mut keys: Vec<String> = Vec::new();
    for folder in std::iter::once(cwd.to_path_buf()).chain(canonical) {
        let folder = folder.to_string_lossy();
        for key in [folder.to_string(), folder.replace('\\', "/")] {
            if !keys.contains(&key) {
                found.extend(facade_in(&file, &config["projects"][&key]["mcpServers"]));
                keys.push(key);
            }
        }
    }
    found
}

/// The `facade` server among `servers` of the configuration in `file`, if it names one.
pub(super) fn facade_in(file: &Path, servers: &Value) -> Option<(String, Value)> {
    Some((file.display().to_string(), servers.get(SERVER)?.clone()))
}

/// The home folder of `environment`.
pub(super) fn home(environment: &BTreeMap<String, String>) -> Option<PathBuf> {
    home_folder_in(environment)
}

/// The folder `name` in `environment` names, where it is set and not empty.
pub(super) fn folder_named(environment: &BTreeMap<String, String>, name: &str) -> Option<PathBuf> {
    env_var(environment, name)
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
}

pub(super) use crate::config_dirs::config_home;

/// Muse Code's settings file.
pub(super) fn muse_settings_file(environment: &BTreeMap<String, String>) -> Option<PathBuf> {
    Some(config_home(environment)?.join("muse").join("settings.json"))
}

/// Antigravity's settings file.
pub(super) fn agy_settings_file(environment: &BTreeMap<String, String>) -> Option<PathBuf> {
    Some(
        home(environment)?
            .join(".gemini")
            .join("antigravity-cli")
            .join("settings.json"),
    )
}

/// The folders from `cwd` to the nearest repository marker, or `cwd` alone outside a repository.
pub(super) fn project_folders<'a>(
    cwd: &'a Path,
    markers: &[&str],
) -> impl Iterator<Item = &'a Path> {
    let top = cwd
        .ancestors()
        .position(|folder| markers.iter().any(|marker| folder.join(marker).exists()));
    cwd.ancestors().take(top.map_or(1, |top| top + 1))
}

/// The files named `names` in the project folders, nearest first.
pub(super) fn project_files(cwd: &Path, names: &[&str]) -> Vec<PathBuf> {
    project_folders(cwd, &[".git"])
        .flat_map(|folder| names.iter().map(move |name| folder.join(name)))
        .collect()
}
