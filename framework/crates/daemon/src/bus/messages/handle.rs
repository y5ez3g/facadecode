//! The handle an agent's typist delivers messages through.

use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;

use crate::bus::messages::{Deliveries, warn};
use crate::records::time_limits;
use facade_base::{task::blocking_in_place, test_points::pause_for_test};
use facade_kernel::runtime::ledger::{Ledger, Outcome, PasteDecision, Settlement};

/// What a typist may ask of the messages: whether a message is still to be typed, leave to paste
/// one, and how their delivery ended.
#[derive(Clone)]
pub(crate) struct DeliveryHandle(Arc<Deliveries>);

impl DeliveryHandle {
    pub(super) fn of(deliveries: Arc<Deliveries>) -> DeliveryHandle {
        DeliveryHandle(deliveries)
    }

    /// Writes that a paste of `numbers` begins, in that order and named by the first, and returns
    /// those it may type: the ones still to be typed. Returns None where the table could not write
    /// it: nothing may be typed then, or a restart could type it again.
    pub(super) fn reserve_paste(&self, numbers: &[u64]) -> Option<Vec<u64>> {
        let mut open = self.0.lock();
        let granted: Vec<u64> = numbers
            .iter()
            .copied()
            .filter(|number| {
                open.agents
                    .get(number)
                    .is_some_and(|delivery| !delivery.pasted)
            })
            .collect();
        if granted.is_empty() {
            return Some(granted);
        }
        facade_base::perf_mark!(
            "c1.commit.paste.start",
            facade_base::perf::MessageKey(granted[0])
        );
        if let Err(err) = blocking_in_place(|| self.0.table.begin_paste(&granted)) {
            warn(&format!("{err:#}; it is not typed now"));
            return None;
        }
        facade_base::perf_mark!(
            "c1.commit.paste.end",
            facade_base::perf::MessageKey(granted[0])
        );
        pause_for_test("after-paste-commit");
        for number in &granted {
            if let Some(delivery) = open.agents.get_mut(number) {
                delivery.pasted = true;
            }
        }
        Some(granted)
    }

    /// MSG-55: moves the deadline of the open deliveries among `numbers` on to `until`, for the
    /// settlement that waits for them.
    pub(super) fn move_deadline(&self, numbers: &[u64], until: Instant) {
        let mut open = self.0.lock();
        for number in numbers {
            if let Some(delivery) = open.agents.get_mut(number) {
                delivery.moved_deadline = delivery.moved_deadline.max(Some(until));
            }
        }
    }
}

impl Ledger for DeliveryHandle {
    fn still_to_type(&self, number: u64) -> bool {
        self.0.still_to_type(number)
    }

    fn begin_paste(
        &self,
        number: u64,
        now: Instant,
        deadline: Instant,
        needs: Duration,
    ) -> PasteDecision {
        match self.reserve_paste(&[number]) {
            None => PasteDecision::NotNow,
            Some(granted) if granted.is_empty() => PasteDecision::Gone,
            Some(_) => {
                let until = deadline
                    .max(now + needs + time_limits::delivery_limit())
                    .min(now + time_limits::MAX_TERMINAL_SEND);
                if until != deadline {
                    self.move_deadline(&[number], until);
                }
                PasteDecision::Granted { until }
            }
        }
    }

    fn give_back(&self, number: u64) -> bool {
        let mut open = self.0.lock();
        if let Err(err) = blocking_in_place(|| self.0.table.release_unissued_paste(&[number])) {
            warn(&format!("{err:#}; retaining the paste reservation"));
            return false;
        }
        if let Some(delivery) = open.agents.get_mut(&number) {
            delivery.pasted = false;
        }
        true
    }

    fn settle(&self, numbers: &[u64], outcome: Outcome) -> Settlement {
        self.0.settle(numbers, outcome, false)
    }
}
