//! The folders where CLIs keep their own configuration, which two children read: sessions finds a
//! CLI's history there, and wiring its settings.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use facade_base::system::{env_var, home_folder_in};

use crate::Rule;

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
