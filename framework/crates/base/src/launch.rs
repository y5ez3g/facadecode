//! Defines the command that starts a CLI. Private environment variables carry the terminal colors
//! and indicate whether the run is unattended. The daemon removes these variables before the CLI
//! starts.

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

/// The program, arguments and working folder for a CLI run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchCommand {
    /// The program to start.
    pub program: String,
    /// The arguments to pass to the program.
    pub args: Vec<String>,
    /// The working folder.
    pub folder: String,
}

impl LaunchCommand {
    /// Splits a legacy command vector. An empty vector leaves an empty program for the
    /// receiving operation to refuse.
    pub fn from_words(command: Vec<String>, folder: String) -> Self {
        let mut words = command.into_iter();
        let program = words.next().unwrap_or_default();
        Self {
            program,
            args: words.collect(),
            folder,
        }
    }

    /// The old wire formats put the program before the CLI's arguments.
    pub fn into_words(self) -> (Vec<String>, String) {
        let command = std::iter::once(self.program).chain(self.args).collect();
        (command, self.folder)
    }
}
