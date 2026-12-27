//! What a run reports: one stream for each run, in order.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use facade_base::model::agent::Stopper;
use facade_base::process::{ProcessExit, ProcessIdentity};
use tokio::sync::{mpsc, oneshot};

/// One report of a run.
#[derive(Debug)]
pub enum Event {
    /// The agent's [`Status`](super::Status) changed: read it again. Changes nobody read yet come
    /// as one.
    Changed,
    /// The CLI reported its session, or that it has none any more. `saved` is None where the
    /// record holds that session already, as after a resume. A session that is not saved comes
    /// again with the next read.
    Session {
        session: Option<String>,
        saved: Option<Receipt>,
    },
    /// The agent's creator stopped `process`, and the keeper, an older one, keeps no receipt of
    /// it. This comes before the run's exit.
    StoppedByCreator(ProcessIdentity),
    /// The run ended. Every delivery it was given has settled. The run is held until its exit is
    /// saved.
    Exited { end: RunEnd, saved: Receipt },
    /// The ended run's last output was read, its last session was reported, and the run is let
    /// go. Only the status can change after this.
    Drained,
}

/// How a run ended.
#[derive(Clone, Debug)]
pub struct RunEnd {
    pub exit: ProcessExit,
    /// Whether a stop ended it, and who asked for that stop, where known (LIFE-15).
    pub stopped: bool,
    pub stopped_by: Option<Stopper>,
    /// The keeper's receipt says that the agent's creator stopped it.
    pub creator_receipt: bool,
}

/// Asks for what an event says to be saved. It counts as saved once this is signed, and as not
/// saved where this is dropped.
#[derive(Debug)]
pub struct Receipt(oneshot::Sender<()>);

impl Receipt {
    /// A receipt, and what learns whether it was signed.
    pub(super) fn new() -> (Receipt, oneshot::Receiver<()>) {
        let (sign, signed) = oneshot::channel();
        (Receipt(sign), signed)
    }

    pub fn sign(self) {
        let _ = self.0.send(());
    }
}

/// The reports of one run, as they come.
pub struct Events {
    queue: mpsc::UnboundedReceiver<Event>,
    changed: Arc<AtomicBool>,
}

impl Events {
    /// The next report, or None once nothing of the run can report any more.
    pub async fn next(&mut self) -> Option<Event> {
        let event = self.queue.recv().await?;
        self.read(&event);
        Some(event)
    }

    /// The next report, if there is one now.
    #[cfg(test)]
    pub(super) fn next_now(&mut self) -> Option<Event> {
        let event = self.queue.try_recv().ok()?;
        self.read(&event);
        Some(event)
    }

    fn read(&self, event: &Event) {
        if matches!(event, Event::Changed) {
            // A change from here on is reported again: the reader may have read the status before.
            self.changed.store(false, Ordering::SeqCst);
        }
    }
}

/// Where the parts of one run report.
#[derive(Clone)]
pub(super) struct Reporter {
    queue: mpsc::UnboundedSender<Event>,
    /// A change is reported and not read yet.
    changed: Arc<AtomicBool>,
}

impl Reporter {
    /// The stream of a new run.
    pub(super) fn new() -> (Reporter, Events) {
        let (sender, queue) = mpsc::unbounded_channel();
        let changed = Arc::<AtomicBool>::default();
        let reporter = Reporter {
            queue: sender,
            changed: changed.clone(),
        };
        (reporter, Events { queue, changed })
    }

    /// Reports that the status changed. Called after the change.
    pub(super) fn changed(&self) {
        if !self.changed.swap(true, Ordering::SeqCst) {
            self.send(Event::Changed);
        }
    }

    /// Reports `event`, where anyone still reads.
    pub(super) fn send(&self, event: Event) {
        let _ = self.queue.send(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changes nobody read come as one, every other report comes, and a change after the read of
    /// the one before comes again.
    #[tokio::test]
    async fn changes_nobody_read_come_as_one_and_nothing_else_is_lost() {
        let (reporter, mut events) = Reporter::new();
        reporter.changed();
        reporter.changed();
        reporter.send(Event::Drained);
        reporter.changed();
        assert!(matches!(events.next().await, Some(Event::Changed)));
        reporter.changed();
        assert!(matches!(events.next().await, Some(Event::Drained)));
        assert!(matches!(events.next().await, Some(Event::Changed)));
        drop(reporter);
        assert!(events.next().await.is_none(), "nothing reports any more");
    }

    /// A receipt counts as signed only where it was signed.
    #[tokio::test]
    async fn a_dropped_receipt_was_not_signed() {
        let (receipt, signed) = Receipt::new();
        receipt.sign();
        assert!(signed.await.is_ok());
        let (receipt, signed) = Receipt::new();
        drop(receipt);
        assert!(signed.await.is_err());
    }
}
