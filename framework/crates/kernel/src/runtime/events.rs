//! What a run reports: one stream for each run, in order.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use facade_base::model::agent::Stopper;
use facade_base::process::{ProcessExit, ProcessIdentity};
use tokio::sync::{mpsc, oneshot};

/// One run of an agent, while one daemon runs. It tells only whether two are the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RunId(pub(super) u64);

/// One report of a run.
#[derive(Debug)]
pub enum Event {
    /// The agent's [`Status`](super::Status) changed: read it again. Changes nobody read yet come
    /// as one.
    StatusChanged,
    /// The CLI reported another session than its record holds, or that it has none any more. Where
    /// the receipt is dropped, the session comes again only as the CLI's report is next read, which
    /// follows its output.
    SessionChanged {
        /// The session ID, or `None` if the CLI no longer has a session.
        session: Option<String>,
        /// The receipt to sign after saving the session change.
        receipt: Receipt,
    },
    /// The CLI reported the session that its record holds already, as after a resume.
    SessionConfirmed,
    /// The agent's creator stopped this process, and the keeper, an older one, keeps no receipt of
    /// it: save that. This comes before the run's exit, and nothing waits until it is saved. Where
    /// it is not, a later daemon can no longer tell who stopped the run.
    CreatorStopAccepted(ProcessIdentity),
    /// The run ended. Every message it was given has settled, unless what runs the agent had
    /// stopped by itself: what is still open then is settled as this exit is saved. The run is held
    /// until its receipt is signed. Where that is dropped, the run is held for as long as this
    /// daemon runs, and its exit is not reported again.
    Exited {
        /// The run's exit details and cause.
        end: RunEnd,
        /// The receipt to sign once the exit is saved.
        receipt: Receipt,
    },
    /// The ended run's last output was read, its last session was reported, the run is let go, and
    /// the files that only its CLI needed are deleted. This does not say that the last session was
    /// saved. Only the status can change after it.
    Drained,
}

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunEnd {
    /// The process's exit details.
    pub exit: ProcessExit,
    /// Whether the run exited on its own or was stopped, and by whom if known.
    pub cause: EndCause,
}

/// What ended a run (LIFE-15).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EndCause {
    /// No stop did.
    Exited,
    /// A stop, and who asked for it, where known.
    Stopped(Option<Stopper>),
    /// The agent's creator stopped it, as the keeper's receipt or the agent's record says.
    StoppedByCreator,
}

/// Asks for what an event says to be saved. It counts as saved once this is signed, and as not
/// saved where this is dropped.
#[derive(Debug)]
#[must_use = "what the event says counts as not saved until this is signed"]
pub struct Receipt(oneshot::Sender<()>);

impl Receipt {
    /// A receipt, and what learns whether it was signed.
    pub(super) fn new() -> (Receipt, oneshot::Receiver<()>) {
        let (sign, signed) = oneshot::channel();
        (Receipt(sign), signed)
    }

    /// What the event says is saved now.
    pub fn sign(self) {
        let _ = self.0.send(());
    }
}

/// The reports of one run, as they come.
#[derive(Debug)]
#[must_use = "a run whose reports nobody takes is never let go of"]
pub struct Events {
    run: RunId,
    queue: mpsc::UnboundedReceiver<Event>,
    changed: Arc<AtomicBool>,
}

impl Events {
    /// The run that reports.
    pub fn run(&self) -> RunId {
        self.run
    }

    /// The next report, or None once nothing of the run can report any more.
    pub async fn recv(&mut self) -> Option<Event> {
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
        if matches!(event, Event::StatusChanged) {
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
    /// The stream of the new run `run`.
    pub(super) fn new(run: RunId) -> (Reporter, Events) {
        let (sender, queue) = mpsc::unbounded_channel();
        let changed = Arc::<AtomicBool>::default();
        let reporter = Reporter {
            queue: sender,
            changed: changed.clone(),
        };
        let events = Events {
            run,
            queue,
            changed,
        };
        (reporter, events)
    }

    /// Reports that the status changed. Called after the change.
    pub(super) fn changed(&self) {
        if !self.changed.swap(true, Ordering::SeqCst) {
            self.send(Event::StatusChanged);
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
        let (reporter, mut events) = Reporter::new(RunId(1));
        reporter.changed();
        reporter.changed();
        reporter.send(Event::Drained);
        reporter.changed();
        assert!(matches!(events.recv().await, Some(Event::StatusChanged)));
        reporter.changed();
        assert!(matches!(events.recv().await, Some(Event::Drained)));
        assert!(matches!(events.recv().await, Some(Event::StatusChanged)));
        drop(reporter);
        assert!(events.recv().await.is_none(), "nothing reports any more");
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
