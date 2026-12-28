//! Antigravity.
//!
//! Each run loads its plugin from its private folder.

mod launch;
mod session;

use facade_base::model::error::ErrorBody;
use facade_kernel::interface::Program;
use facade_kernel::interface::history::uuid;
use facade_kernel::interface::hooks::{Hook, HookOutcome};
use facade_kernel::interface::reading::Reading;
use facade_kernel::interface::tools::{NativeRelay, RelayOwner, Tools};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {}

impl Program for Driver {}

impl Tools for Driver {
    /// Reads the current conversation ID from the input to Antigravity's title command. For runs
    /// started by earlier versions, the `instructions` hook must also return a JSON object when no
    /// instructions are available.
    fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
        match hook.event {
            "title" => HookOutcome {
                session: session::shown_by_title(hook.input).unwrap_or_default(),
                output: None,
            },
            "instructions" => HookOutcome {
                output: Some(hook.instructions.map_or("{}".into(), |instructions| {
                    json!({ "injectSteps": [{ "ephemeralMessage": instructions }] }).to_string()
                })),
                ..HookOutcome::default()
            },
            _ => HookOutcome::default(),
        }
    }

    /// Checks the conversation ID in each call's metadata because all conversations in an
    /// Antigravity process share one relay. The recorded ID must be a canonical UUID.
    fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        if !relay.helpers.is_empty() {
            return Ok(RelayOwner::Other);
        }
        let key = "antigravity.google/root_conversation_id";
        let named = relay.meta.and_then(|meta| meta.get(key)?.as_str());
        let own = relay.session.filter(|id| uuid(id).as_deref() == Some(*id));
        Ok(if own.is_some() && named == own {
            RelayOwner::Run
        } else {
            RelayOwner::OtherSession
        })
    }
}

impl Reading for Driver {}

/// The dedicated Antigravity workspace root inside one run's private folder.
const PLUGIN_ROOT: &str = "agy-plugin";

/// The path to the `facade` plugin relative to the Antigravity workspace root.
const PLUGIN_FOLDER: &str = ".agents/plugins/facade";

#[cfg(test)]
mod tests {
    use facade_base::programs::encoded_powershell;

    use crate::test_support::{by_system, in_run, words};

    /// Antigravity's title command for the runs of these tests, which reports their session.
    pub(super) fn title_hook() -> String {
        title_hook_before("")
    }

    /// [`title_hook`], with `theirs`, the person's own title command as a quoted word after a
    /// space, for the shell Antigravity runs it with.
    pub(super) fn title_hook_before(theirs: &str) -> String {
        const FILE: &str = "'/home/.facade/framework/runs/a3/1f/session'";
        by_system(
            &format!("'/opt/facade' hook title {FILE}{theirs} --cli agy --home '/home/.facade'"),
            &encoded_powershell(&format!(
                "& '/opt/facade' 'hook' 'title' {FILE}{theirs} '--cli' 'agy' '--home' '/home/.facade'; exit $LASTEXITCODE"
            )),
        )
    }

    /// The command that starts Antigravity with the run's settings and plugin, and with `given` left
    /// of the person's words.
    pub(super) fn agy_command(given: &[&str]) -> Vec<String> {
        let (settings, plugin) = (in_run("settings.json"), in_run("agy-plugin"));
        let before = ["agy", "--settings", &settings];
        words(&[&before[..], given, &["--add-dir", &plugin]].concat())
    }
}
