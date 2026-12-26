//! What a CLI's reader makes of a screen, as the recordings write it.

use facade_kernel::catalog::Cli;
use facade_kernel::reading::{Frame, FrameReading, ScreenState, read_frame};

/// The state that `cli` shows on `frame`, whether it is the state or corrects the reported one.
pub fn read_state(cli: &Cli, frame: &Frame) -> Option<ScreenState> {
    match read_frame(cli, frame) {
        FrameReading::Replace(state) | FrameReading::Correct(state) => state,
    }
}

/// How a recording writes `state`.
pub fn written(state: Option<ScreenState>) -> String {
    match state {
        None => "none".into(),
        Some(ScreenState::Working) => "working".into(),
        Some(ScreenState::Idle) => "idle".into(),
        Some(ScreenState::Blocked(kind)) => format!("blocked:{kind:?}").to_lowercase(),
        Some(ScreenState::Error(words)) => format!("error:{words}"),
    }
}
