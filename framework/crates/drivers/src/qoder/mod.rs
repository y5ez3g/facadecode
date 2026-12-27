//! Qoder.

mod launch;
mod session;

use std::path::{Path, PathBuf};

use facade_base::system::{env_var, home_folder_in};
use facade_kernel::rules::catalog::{Env, Profile, Program, Registration};
use facade_kernel::rules::project::Project;
use facade_kernel::rules::reading::Reading;
use serde::Deserialize;

pub(super) const REGISTRATION: Registration =
    Registration::new::<Driver>("qoder", include_str!("qoder.json"));

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Driver {}

impl Program for Driver {}

impl Project for Driver {}

impl Reading for Driver {}

/// The hook by which runs that earlier versions started report the session of a submitted prompt.
const PROMPT_HOOK: &str = "UserPromptSubmit";

/// The folder of the person's Qoder configuration and sessions.
fn config_dir(
    profile: &Profile,
    cwd: &Path,
    environment: &Env,
    words: &[String],
) -> Option<PathBuf> {
    profile
        .arguments()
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

#[cfg(test)]
mod tests {
    use facade_base::model::agent::WaitKind;
    use facade_base::model::error::Reason;

    use crate::test_support::recorded;
    use crate::test_support::{
        built_in, labeled, program_on_path, read_state, runs_its_name_on_path,
        waits_without_its_composer, written,
    };

    /// MSG-48. Its trust question shows at any height, and the input is the line its hidden cursor
    /// is in. A screen drawn only down to its status row has none yet.
    #[test]
    fn msg_48_the_recorded_screens_show_their_state() {
        for (label, state) in [
            (
                "qoder-1.1.106-windows-nocolor-80/trust-question",
                "blocked:permission",
            ),
            ("qoder-1.1.106-macos-nocolor-120/starting", "none"),
            ("qoder-1.1.106-macos-nocolor-120/started", "idle"),
            ("qoder-1.1.106-macos-nocolor-120/draft-multiline", "idle"),
            ("qoder-1.1.106-macos-nocolor-120/menu", "none"),
            ("qoder-1.1.106-macos-nocolor-120/working", "working"),
        ] {
            let screen = labeled("qoder", "input", "qoder-platforms", label);
            let frame = recorded::view_of(&screen).into();
            assert_eq!(
                written(read_state(built_in("qoder"), &frame)),
                state,
                "{label}"
            );
        }
    }

    #[test]
    fn msg_30_a_screen_its_status_patterns_read_as_blocked_is_a_wait() {
        waits_without_its_composer(
            "qoder",
            " Waiting for user confirmation...",
            WaitKind::Permission,
            " > ",
        );
        waits_without_its_composer(
            "qoder",
            " Waiting for authentication...",
            WaitKind::Auth,
            " > ",
        );
    }

    /// Its former program `qodercli` runs only where the settings name it, and names no CLI.
    #[test]
    fn the_native_name_uses_its_default_program_on_path() {
        let folder = runs_its_name_on_path("qoder");
        let executable = |name| folder.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        let former = executable("qodercli");
        std::fs::rename(executable("qoder"), &former).unwrap();
        let run = |name, settings| program_on_path(name, settings, &folder);
        assert_eq!(run("qoder", "{}"), Err(Reason::NotFound));
        let configured = r#"{"clis":{"qoder":{"program":"qodercli"}}}"#;
        assert_eq!(run("qoder", configured), Ok(former));
        assert_eq!(run("qodercli", "{}"), Err(Reason::NotFound));
    }
}
