//! Defines how a driver handles the CLI's hooks and determines whether a relay belongs to a run.

use std::path::{Path, PathBuf};

use facade_base::model::error::ErrorBody;
use facade_base::process::ProcessIdentity;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::interface::hooks::{Hook, HookOutcome, session_start};
use crate::interface::{Catalog, Cli};

/// How the CLI receives Facade Framework's tools and managed instructions.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolsRule {
    /// Whether the CLI gets the managed instructions through its own channel.
    #[serde(default)]
    pub(crate) managed_instructions_from_hook: bool,
    /// Whether the CLI starts the relay at launch and defers requesting the tool list until the
    /// model first needs a Facade Framework tool. If so, Facade Framework treats the tools as
    /// available as soon as the relay answers `initialize` (START-46).
    #[serde(default)]
    pub(crate) deferred_tool_list: bool,
}

/// The driver's operations for CLI hooks and MCP relays.
pub trait Tools {
    /// Returns any session change reported by the hook and any text the hook should print. The
    /// CLI's hook runs `facade hook`, which calls this method. By default, the method reads the
    /// session from a standard `SessionStart` event and returns no text to print.
    fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
        session_start(hook)
    }

    /// Determines whether a relay without a run credential belongs to this run, to another session
    /// or to another program. By default, a relay without a run credential does not belong to this
    /// run.
    fn relay_owner(&self, _relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        Ok(RelayOwner::Other)
    }

    /// The projects that hold what an earlier version placed for every run there, by their records
    /// among `records`.
    fn placed_projects(&self, _records: &Path) -> Vec<PathBuf> {
        Vec::new()
    }

    /// Takes what an earlier version placed for every run out of `project`, with its record.
    /// Returns why files stay that anyone changed since. An error keeps the record, for another
    /// try.
    fn retire_placed(&self, _records: &Path, _project: &Path) -> Result<Option<String>, String> {
        Ok(None)
    }
}

/// A relay without a run credential and the CLI process it descends from. The daemon has verified
/// that the CLI process matches the one recorded for the run (SEC-25).
pub struct NativeRelay<'a> {
    /// The processes between the CLI and the relay, starting with the one closest to the CLI.
    pub helpers: &'a [ProcessIdentity],
    /// The identity of the run's CLI process.
    pub cli: &'a ProcessIdentity,
    /// The identity of the relay process.
    pub relay: &'a ProcessIdentity,
    /// The folder in which the run started.
    pub folder: &'a Path,
    /// The session ID recorded for the run, if any.
    pub session: Option<&'a str>,
    /// The tool call's `_meta` field, or `None` if the relay has received no call or the call has
    /// no metadata.
    pub meta: Option<&'a Value>,
}

/// The owner of a relay without a run credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayOwner {
    /// The managed run.
    Run,
    /// Another session of the run's CLI process, or a session that the driver cannot identify.
    OtherSession,
    /// Another program started by the run's CLI process.
    Other,
}

impl Cli {
    /// See [`Tools::on_hook`].
    pub fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
        self.driver().on_hook(hook)
    }

    /// Calls [`Tools::relay_owner`] on the CLI's driver. This call blocks.
    pub fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        self.driver().relay_owner(relay)
    }

    /// Whether the CLI gets the managed instructions through its own channel, so that the MCP
    /// server leaves them out.
    pub fn instructs_by_hook(&self) -> bool {
        self.profile().tools.managed_instructions_from_hook
    }

    /// Whether the CLI starts the relay at launch and defers requesting the tool list until the
    /// model first needs a Facade Framework tool. If so, Facade Framework treats the tools as
    /// available as soon as the relay answers `initialize` (START-46).
    pub fn defers_tool_list(&self) -> bool {
        self.profile().tools.deferred_tool_list
    }
}

/// Each project with a record, and the CLI whose record it is ([`Tools::placed_projects`]).
pub fn placed_projects<'a>(catalog: &'a Catalog, records: &Path) -> Vec<(&'a Cli, PathBuf)> {
    (catalog.clis().iter().copied())
        .flat_map(|cli| {
            let projects = cli.driver().placed_projects(records).into_iter();
            projects.map(move |project| (cli, project))
        })
        .collect()
}

/// See [`Tools::retire_placed`].
pub fn retire_placed(cli: &Cli, records: &Path, project: &Path) -> Result<Option<String>, String> {
    cli.driver().retire_placed(records, project)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::interface::history::{History, SavedSession};
    use crate::interface::launch::{Launch, LaunchPlan, Run};
    use crate::interface::reading::Reading;
    use crate::interface::session::Session;
    use crate::interface::{Program, Registration};
    use crate::test_support::{catalog, profile_json, rule_only};

    /// Fails to retire anything, in its own name.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Failing {
        name: String,
    }

    impl Program for Failing {}

    impl Session for Failing {
        fn history(&self, _: &History) -> Result<Vec<SavedSession>, ErrorBody> {
            Ok(Vec::new())
        }
    }

    impl Reading for Failing {}

    impl Launch for Failing {
        fn prepare(&self, _: &Run, _: &mut LaunchPlan) -> Result<(), ErrorBody> {
            Ok(())
        }
    }

    impl Tools for Failing {
        fn placed_projects(&self, records: &Path) -> Vec<PathBuf> {
            vec![records.join(&self.name)]
        }

        fn retire_placed(&self, _: &Path, _: &Path) -> Result<Option<String>, String> {
            Err(format!("{} project", self.name))
        }
    }

    /// Checks that, by default, a relay without a run credential does not belong to the run even if
    /// the CLI starts it directly (SEC-25).
    #[test]
    fn a_relay_without_a_run_credential_is_not_the_run_s_by_default() {
        let process = |pid| ProcessIdentity {
            pid,
            birth: "1".into(),
        };
        let relay = NativeRelay {
            helpers: &[],
            cli: &process(1),
            relay: &process(9),
            folder: Path::new("/work"),
            session: None,
            meta: None,
        };
        let catalog = catalog(&[("plain", json!({}))]);
        let owner = catalog.get("plain").unwrap().unwrap().relay_owner(&relay);
        assert_eq!(owner, Ok(RelayOwner::Other));
    }

    #[test]
    fn one_cli_s_failure_leaves_the_others_their_turn() {
        let more = |order: u32| json!({ "catalog": { "order": order } });
        let failing = |name: &'static str, order: u32| {
            let mut json = profile_json(name, &more(order));
            json["own"] = json!({ "name": name });
            Registration::new::<Failing>(name, json.to_string().leak())
        };
        let plain = profile_json("plain", &more(2)).to_string().leak();
        let registrations = vec![
            failing("one", 1),
            rule_only("plain", plain),
            failing("two", 3),
        ];
        let catalog = Catalog::new(registrations.leak());
        let cli = |name| catalog.get(name).unwrap().unwrap();
        let (run, records) = (Path::new("run"), Path::new("records"));

        let projects: Vec<_> = placed_projects(&catalog, records)
            .into_iter()
            .map(|(cli, project)| (cli.name(), project))
            .collect();
        assert_eq!(
            projects,
            [("one", records.join("one")), ("two", records.join("two"))]
        );
        assert_eq!(
            retire_placed(cli("two"), records, run),
            Err("two project".into())
        );
        assert_eq!(retire_placed(cli("plain"), records, run), Ok(None));
    }
}
