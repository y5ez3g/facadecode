//! MSG-29, MSG-30. Project a complete frame and known edits onto the public input
//! state. The old layout and scroll fields are only present on older daemons.
use super::person::KeyText;
use facade_base::model::agent::WaitKind;
use facade_base::model::terminal::{InputInfo, InputState};
use facade_kernel::interface::catalog::Cli;
use facade_kernel::interface::reading::{self, Frame};
use facade_screen::Screen;

#[derive(Clone, Debug)]
pub(super) struct Reading {
    pub(super) info: InputInfo,
    pub(super) wait_kind: Option<WaitKind>,
}

impl Reading {
    pub(super) fn at(
        cli: Option<&Cli>,
        ended: bool,
        undrawn: Option<&str>,
        frame: &Frame,
        keys: &KeyText,
    ) -> Self {
        let wait_kind = cli.and_then(|cli| reading::read_wait(cli, frame));
        let (state, evidence) = if ended {
            (InputState::Unknown, "the agent ended")
        } else if let Some(reason) = undrawn {
            (InputState::Unknown, reason)
        } else if wait_kind.is_some() {
            (
                InputState::Interaction,
                "the screen suggests the CLI is waiting for input",
            )
        } else if keys.has_text() {
            (InputState::Draft, "keystrokes suggest pending input")
        } else {
            (InputState::Usable, "no pending input observed")
        };
        Self {
            info: InputInfo {
                state,
                evidence: evidence.to_owned(),
                mechanism: None,
                hidden: None,
            },
            wait_kind,
        }
    }
}

/// Visible physical rows, preserving blank rows and soft wraps.
pub(super) fn visible(screen: &Screen) -> String {
    screen.visible_text()
}

#[cfg(test)]
impl Reading {
    pub(super) fn sample(state: InputState) -> Self {
        Self {
            info: InputInfo {
                state,
                evidence: String::new(),
                mechanism: None,
                hidden: None,
            },
            wait_kind: (state == InputState::Interaction).then_some(WaitKind::Unknown),
        }
    }
}
