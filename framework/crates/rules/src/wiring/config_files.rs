//! Where the CLIs keep the configuration a run reads, by the environment it starts with, and
//! reading it as they do.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use facade_base::system::{env_var, home_folder_in};
use serde_json::Value;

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

/// The user configuration folder of `environment`: an absolute `XDG_CONFIG_HOME`, or `.config` in
/// the home folder.
pub(super) fn config_home(environment: &BTreeMap<String, String>) -> Option<PathBuf> {
    let xdg = env_var(environment, "XDG_CONFIG_HOME").map(PathBuf::from);
    xdg.filter(|folder| folder.is_absolute())
        .or_else(|| Some(home(environment)?.join(".config")))
}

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
