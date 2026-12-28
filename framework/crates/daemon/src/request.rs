//! Checks and formats request IDs, calculates the time left before a deadline and tracks
//! cancellation requests. All five main daemon modules can use `request`.

use std::time::{Duration, Instant};

use facade_base::model::error::ErrorBody;
use tokio::sync::watch;

/// Refuses a request ID that is not 1 to 200 characters.
pub(crate) fn check_request_id(request_id: &str) -> Result<(), ErrorBody> {
    let count = request_id.chars().count();
    if (1..=200).contains(&count) {
        return Ok(());
    }
    Err(ErrorBody::invalid_argument(format!(
        "request_id must contain 1 to 200 characters; received {count}"
    )))
}

/// How a log line names a call's request ID, where it has one.
pub(crate) fn request_words(request_id: Option<&str>) -> String {
    request_id
        .map(|id| format!(", request {id}"))
        .unwrap_or_default()
}

/// Time left to begin the effect itself. Request-key receipt lookups may outlive this budget.
pub(crate) fn effect_time_left(deadline: Option<Instant>) -> Result<Option<Duration>, ErrorBody> {
    deadline
        .map(|deadline| {
            deadline
                .checked_duration_since(Instant::now())
                .filter(|left| !left.is_zero())
                .ok_or_else(ErrorBody::deadline_passed)
        })
        .transpose()
}

/// A call's cancellation, which its client's `cancel` asks for. A closed connection asks for none.
#[derive(Clone, Default)]
pub(crate) struct Cancel(Option<watch::Receiver<bool>>);

impl Cancel {
    /// The cancellation `cancel` asks for once it turns true.
    pub(crate) fn of(cancel: watch::Receiver<bool>) -> Cancel {
        Cancel(Some(cancel))
    }

    pub(crate) fn is_requested(&self) -> bool {
        self.0.as_ref().is_some_and(|cancel| *cancel.borrow())
    }

    /// Waits until the call is cancelled: never where it cannot be.
    pub(crate) async fn requested(&mut self) {
        if let Some(cancel) = self.0.as_mut()
            && cancel.wait_for(|cancelled| *cancelled).await.is_ok()
        {
            return;
        }
        std::future::pending().await
    }

    /// What turns true once the call is cancelled. None where it cannot be.
    pub(crate) fn into_watch(self) -> Option<watch::Receiver<bool>> {
        self.0
    }
}
