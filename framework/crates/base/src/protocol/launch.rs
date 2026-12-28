//! Carries launch details from the Shell to the daemon in private environment variables: the
//! terminal colors and whether the run is unattended. The daemon removes these variables before
//! the CLI starts.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::terminal::TerminalColors;

/// Private launch context, excluded from the CLI's environment by the daemon.
pub const LAUNCH_CONTEXT: &str = "FACADE_LAUNCH_CONTEXT";
const UNATTENDED: &str = "FACADE_LAUNCH_UNATTENDED";

/// Carries the Shell's explicit background launch choice.
pub fn carry_unattended(env: &mut BTreeMap<String, String>, unattended: bool) {
    if unattended {
        env.insert(UNATTENDED.into(), "1".into());
    } else {
        env.remove(UNATTENDED);
    }
}

/// Takes the private entry out of the environment before it is used to launch a CLI.
pub fn take_unattended(env: &mut BTreeMap<String, String>) -> bool {
    env.remove(UNATTENDED).as_deref() == Some("1")
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TerminalContext {
    terminal_colors: TerminalColors,
}

/// Carries a nonempty color sample in the launch environment.
pub fn carry_terminal_colors(env: &mut BTreeMap<String, String>, colors: &TerminalColors) {
    if *colors == TerminalColors::default() {
        env.remove(LAUNCH_CONTEXT);
        return;
    }
    let context = TerminalContext {
        terminal_colors: *colors,
    };
    env.insert(
        LAUNCH_CONTEXT.into(),
        serde_json::to_string(&context).expect("the terminal context is JSON"),
    );
}

/// Removes the reserved entry and returns its colors if valid and nonempty.
pub fn take_terminal_colors(env: &mut BTreeMap<String, String>) -> Option<TerminalColors> {
    let entry = env.remove(LAUNCH_CONTEXT)?;
    let context: TerminalContext = serde_json::from_str(&entry).ok()?;
    let colors = context.terminal_colors;
    (colors != TerminalColors::default()).then_some(colors)
}
