//! Whether delivery may write into the current run's input.

use facade_base::model::{agent::WaitKind, terminal::InputState};
use tokio::time::Instant;

use super::QUIET;

impl super::InputObservation {
    /// MSG-30. The CLI reports a wait, or its screen shows one: a dialog, or a sign-in, trust or
    /// permission screen that its rule reads as blocked.
    pub(super) fn waiting(&self) -> bool {
        self.native_wait.is_some() || self.current.info.state == InputState::Interaction
    }
}

#[derive(Default)]
pub(in crate::runtime::agent) struct InputGate {
    /// MSG-30. The last ordinary frame can precede a native withdrawal.
    needs_composer: bool,
    withdrawn: Option<Instant>,
    /// The last complete frame that decided this showed a menu.
    menu: bool,
    /// Output position of the last complete redraw of that menu.
    menu_redraw: Option<u64>,
    /// Whether a dialog or native wait has occurred since the typist last read the input.
    asked: bool,
}

impl InputGate {
    /// When a withdrawn native wait lets the gate open again.
    pub(in crate::runtime::agent) fn recheck(&self) -> Option<Instant> {
        self.withdrawn
    }

    // MSG-30, MSG-33, MSG-39. Evaluate both the proposal and the final handoff here.
    pub(in crate::runtime::agent) fn writes(
        &self,
        complete: bool,
        starting: bool,
        person: bool,
        waiting: bool,
    ) -> super::BoxWrites {
        if !complete || starting || person || waiting || self.blocks_delivery() {
            super::BoxWrites::ObserveOnly
        } else {
            super::BoxWrites::Allowed
        }
    }

    /// MSG-30. Whether a withdrawn native wait has had its quiet interval.
    pub(in crate::runtime::agent) fn accepts_input(&mut self, now: Instant) -> bool {
        if self.withdrawn.is_some_and(|until| now >= until) {
            self.needs_composer = false;
            self.withdrawn = None;
        }
        self.withdrawn.is_none()
    }

    pub(in crate::runtime::agent) fn needs_withdrawal_check(&self) -> bool {
        self.needs_composer && self.withdrawn.is_some()
    }

    // MSG-30. With no native wait, a complete ordinary screen ends the wait for the person's keys
    // and the card, whatever rows were written. Automatic writes keep the quiet period after a
    // withdrawal until a frame writes the cursor's row.
    pub(in crate::runtime::agent) fn ordinary_screen(&mut self, state: InputState) {
        if matches!(state, InputState::Usable | InputState::Draft) {
            self.menu = false;
            self.menu_redraw = None;
            self.needs_composer = false;
        }
    }

    pub(in crate::runtime::agent) fn report(&mut self, native_wait: Option<WaitKind>) {
        if native_wait.is_some() {
            self.asked = true;
            self.needs_composer = true;
            self.withdrawn = None;
        } else if self.needs_composer {
            self.withdrawn.get_or_insert_with(|| Instant::now() + QUIET);
        }
    }

    pub(in crate::runtime::agent) fn frame(
        &mut self,
        state: InputState,
        native_wait: Option<WaitKind>,
    ) {
        if state == InputState::Interaction {
            self.asked = true;
            self.menu = true;
        } else if matches!(state, InputState::Usable | InputState::Draft) {
            self.menu = false;
            self.menu_redraw = None;
            if native_wait.is_none() {
                self.needs_composer = false;
                self.withdrawn = None;
            }
        }
    }

    pub(in crate::runtime::agent) fn note_menu_redraw(&mut self, start: u64) {
        self.menu_redraw = Some(start);
    }

    pub(in crate::runtime::agent) fn menu_redraw(&self) -> Option<u64> {
        self.menu_redraw
    }

    pub(in crate::runtime::agent) fn blocked(&self) -> bool {
        self.needs_composer || self.menu
    }

    /// MSG-33. Returns whether a dialog or native wait is active now or was active at any time
    /// since the last call.
    pub(in crate::runtime::agent) fn take_asked(&mut self) -> bool {
        std::mem::take(&mut self.asked) || self.blocked()
    }

    /// Whether no question is open by what the CLI wrote, though a frame may have yet to show the
    /// input again.
    pub(in crate::runtime::agent) fn closed(&self) -> bool {
        !self.menu && (!self.needs_composer || self.withdrawn.is_some())
    }

    pub(in crate::runtime::agent) fn blocks_delivery(&self) -> bool {
        self.blocked() || self.withdrawn.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn withdrawal_needs_an_ordinary_frame_in_that_order() {
        let mut gate = InputGate::default();
        let wait = Some(WaitKind::Question);
        gate.report(wait);
        gate.frame(InputState::Usable, wait);
        gate.report(None);
        assert!(gate.blocked());

        gate.frame(InputState::Unknown, None);
        assert!(gate.blocked());
        // A draft can show that the menu is gone. The person's keys still have priority.
        gate.frame(InputState::Draft, None);
        assert!(!gate.blocked());
    }

    #[test]
    fn a_question_that_closed_between_two_readings_is_still_told() {
        let mut gate = InputGate::default();
        assert!(!gate.take_asked());
        gate.frame(InputState::Interaction, None);
        gate.frame(InputState::Usable, None);
        assert!(gate.take_asked());
        assert!(!gate.take_asked());

        gate.report(Some(WaitKind::Question));
        assert!(gate.take_asked() && gate.take_asked(), "it is still open");
        gate.report(None);
        gate.frame(InputState::Usable, None);
        assert!(!gate.take_asked());
    }

    #[test]
    fn a_complete_menu_blocks_even_without_native_reports() {
        let mut gate = InputGate::default();
        gate.frame(InputState::Interaction, None);
        gate.frame(InputState::Unknown, None);
        assert!(gate.blocked());

        gate.frame(InputState::Usable, None);
        assert!(!gate.blocked());
    }
}
