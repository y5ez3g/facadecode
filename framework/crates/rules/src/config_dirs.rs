//! The folders where CLIs keep their own configuration, which two children read: sessions finds a
//! CLI's history there, and wiring its settings.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use facade_base::system::{SYSTEM, System, env_var, home_folder_in};

use crate::Rule;

/// The user configuration folder of `environment`: an absolute `XDG_CONFIG_HOME`, or `.config` in
/// the home folder.
pub(crate) fn config_home(environment: &BTreeMap<String, String>) -> Option<PathBuf> {
    let xdg = env_var(environment, "XDG_CONFIG_HOME").map(PathBuf::from);
    xdg.filter(|folder| folder.is_absolute())
        .or_else(|| Some(home_folder_in(environment)?.join(".config")))
}

/// Devin's user configuration folder: `devin` in the user configuration folder on Unix, and in
/// `APPDATA`, else `AppData\Roaming` in the home folder, on Windows.
pub(crate) fn devin_config_dir(environment: &BTreeMap<String, String>) -> Option<PathBuf> {
    let root = match SYSTEM {
        System::Unix => config_home(environment),
        System::Windows => env_var(environment, "APPDATA")
            .filter(|folder| !folder.is_empty())
            .map(PathBuf::from)
            .or_else(|| Some(home_folder_in(environment)?.join("AppData").join("Roaming"))),
    }?;
    Some(root.join("devin"))
}

/// Kiro V3's configuration folder: an absolute `KIRO_HOME` that is neither the home folder `home`
/// nor a folder above it, else `.kiro` in `home`.
pub(crate) fn kiro_config_root(
    home: Option<&Path>,
    env: &BTreeMap<String, String>,
) -> Option<PathBuf> {
    let override_path = env_var(env, "KIRO_HOME").map(|path| Path::new(path.trim()));
    override_path
        .filter(|path| {
            path.is_absolute()
                && path.parent().is_some()
                && home.is_none_or(|home| !home.starts_with(path))
        })
        .map(Path::to_path_buf)
        .or_else(|| home.map(|home| home.join(".kiro")))
}

/// Qoder's configuration folder for a launch in `cwd` with `words`: its `--config-dir`, else
/// `QODER_CONFIG_DIR`, else `.qoder` in `QODER_CLI_HOME` or the home folder.
pub(crate) fn qoder_config_dir(
    rule: &Rule,
    cwd: &Path,
    environment: &BTreeMap<String, String>,
    words: &[String],
) -> Option<PathBuf> {
    rule.arguments
        .found(words, "--config-dir")
        .into_iter()
        .next()
        .and_then(|option| option.value)
        .or_else(|| {
            env_var(environment, "QODER_CONFIG_DIR")
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        })
        .map(|path| cwd.join(path))
        .or_else(|| {
            env_var(environment, "QODER_CLI_HOME")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .or_else(|| home_folder_in(environment))
                .map(|home| cwd.join(home).join(".qoder"))
        })
}

/// GitHub Copilot CLI's configuration folder for a launch in `launch_cwd` with `words`: its
/// `--config-dir`, else `COPILOT_HOME`, else `.copilot` in the home folder.
pub(crate) fn copilot_config_dir(
    rule: &Rule,
    launch_cwd: &Path,
    environment: &BTreeMap<String, String>,
    words: &[String],
) -> Option<PathBuf> {
    let home = || home_folder_in(environment).map(|path| launch_cwd.join(path));
    if let Some(value) = rule
        .arguments
        .found(words, "--config-dir")
        .into_iter()
        .next()
        .and_then(|option| option.value)
    {
        let path = Path::new(&value);
        if let Ok(relative) = path.strip_prefix("~") {
            return home().map(|home| home.join(relative));
        }
        return Some(launch_cwd.join(path));
    }
    env_var(environment, "COPILOT_HOME")
        .filter(|path| !path.is_empty())
        .map(|path| launch_cwd.join(path))
        .or_else(|| home().map(|home| home.join(".copilot")))
}
