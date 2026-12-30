//! Oh My Pi.

mod launch;
mod session;

use facade_base::model::error::ErrorBody;
use facade_kernel::interface::Program;
use facade_kernel::interface::reading::Reading;
use facade_kernel::interface::tools::{NativeRelay, RelayOwner, Tools};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Driver {}

impl Program for Driver {}

impl Tools for Driver {
    fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        Ok(match relay.helpers {
            [] => RelayOwner::Run,
            _ => RelayOwner::Other,
        })
    }
}

impl Reading for Driver {}

#[cfg(test)]
mod tests {
    use facade_kernel::interface::tools::RelayOwner;

    use crate::test_support::{ID, own_process, reach, relay_owner, wait_on};

    /// Checks that a relay without a run credential belongs to the run when Oh My Pi starts it
    /// directly, with no process between them (SEC-25).
    #[test]
    fn a_relay_without_a_credential_started_directly_by_oh_my_pi_is_the_run_s() {
        assert_eq!(relay_owner("omp", &[], Some(ID), None), RelayOwner::Run);
        assert_eq!(
            relay_owner("omp", &[own_process()], Some(ID), None),
            RelayOwner::Other
        );
    }

    #[test]
    fn msg_59_how_far_from_the_bottom_its_controls_count() {
        let row = "│ ⏎ models · ↑/↓ providers · type to search · ⌥←/⌥→ kind · ⎋ close │";
        assert_eq!(reach("omp", row), 20);
    }

    /// MSG-59. Dialogs that no recording holds, in the words an earlier version of the rules had
    /// for them.
    #[test]
    fn msg_59_dialogs_that_no_recording_holds() {
        for keys in [
            "↑/↓ select · ⏎ confirm · ⎋ skip · ⌃C exit setup",
            "↑/↓ select · ⏎ confirm · ⎋ skip · Ctrl+C exit setup",
            "Up/Down select · Enter confirm · Esc skip · Ctrl+C exit setup",
            "↑/↓ select · \u{F0311} confirm · \u{F12B7} skip · \u{F0634} C exit setup",
        ] {
            let rows = ["Welcome", "", "❯ One", "  Two", "", keys];
            assert!(wait_on("omp", 80, &rows).is_some(), "{keys}");
        }
    }
}
