//! Reads terminal settings before an agent starts or resumes and identifies the agent for Attach to display.

use std::io::IsTerminal;

use facade_base::api_v1::daemon::AgentTarget;
use facade_base::model::terminal::{DEFAULT_TERMINAL_SIZE, TerminalColors};

use super::palette::{Probe, asks_colors};
use crate::output::console_size;

/// How an attachment began, for the line before the agent's screen.
pub(crate) enum Opening {
    /// `start` began the agent in this terminal.
    Started,
    /// `resume` began a new run of an existing agent.
    Resumed,
    /// `resume` started a new agent from a CLI's saved session.
    SavedSession { cli: String },
    /// `facade attach`.
    Attached,
}

/// The agent to display in this terminal and how the attachment began.
pub(crate) struct Shown {
    pub(crate) target: AgentTarget,
    pub(crate) opening: Opening,
}

/// The person's terminal at a launch.
pub(crate) struct LaunchConsole {
    pub(crate) size: (u16, u16),
    pub(crate) colors: TerminalColors,
    pub(crate) unattended: bool,
    /// The console a launch in the foreground keeps for its view.
    pub(super) view: Option<Probe>,
}

impl LaunchConsole {
    /// The terminal's size and colors, which a CLI in the background gets too: the person attaches to it
    /// from there. A launch without a terminal takes the defaults.
    pub(crate) fn read(detach: bool) -> anyhow::Result<Self> {
        if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
            return Ok(Self::without_terminal(detach));
        }
        let size = console_size().unwrap_or(DEFAULT_TERMINAL_SIZE);
        if detach && !asks_colors() {
            return Ok(Self {
                size,
                ..Self::without_terminal(true)
            });
        }
        if detach {
            return Ok(Self {
                size,
                colors: Probe::read_colors()?,
                unattended: true,
                view: None,
            });
        }
        let probe = Probe::read()?;
        Ok(Self {
            size,
            colors: probe.colors,
            unattended: false,
            view: Some(probe),
        })
    }

    /// Uses the default terminal size and no colors for a launch without a terminal.
    pub(crate) fn without_terminal(unattended: bool) -> Self {
        Self {
            size: DEFAULT_TERMINAL_SIZE,
            colors: TerminalColors::default(),
            unattended,
            view: None,
        }
    }

    /// Whether Attach will display the agent in this terminal.
    pub(crate) fn foreground(&self) -> bool {
        self.view.is_some()
    }
}
