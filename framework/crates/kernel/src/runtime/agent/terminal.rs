//! Terminal I/O and the ordered input waiting to reach the CLI.

use std::collections::VecDeque;
use std::future::{Future, pending, poll_fn};
use std::io;
use std::sync::OnceLock;
use std::task::Poll;

use facade_base::terminal::{PtyIo, PtyMaster, WriteCheck, WriteObservation};
use tokio::time::Instant;

/// The most bytes one read takes from the terminal.
pub(super) const MAX_READ_BYTES: usize = 64 * 1024;
const MAX_WRITE_BYTES: usize = 64 * 1024;

// MSG-33. No split inside a UTF-8 character. Leave room for the final paste
// marker, including its key-down encoding on a console.
fn chunk(bytes: &[u8]) -> &[u8] {
    if bytes.len() <= 4096 {
        return bytes;
    }
    let mut end = 3840;
    while bytes[end] & 0xc0 == 0x80 {
        end -= 1;
    }
    &bytes[..end]
}

/// What the terminal did while the actor waited on it.
pub(super) enum TerminalEvent {
    /// Output arrived; `Terminal::output` holds it.
    Read,
    /// The CLI side closed: nothing more to read.
    Closed { checking_delivery: bool },
    /// The terminal failed to return output.
    ReadFailed(io::Error),
    /// Queued input was written.
    Wrote,
    /// The system took a new delivery write.
    DeliveryIssued { offset: u64, wrote: bool },
    /// The system took the tool preparation's current stroke.
    KeyWriteIssued { offset: u64, wrote: bool },
    /// The startup deadline passed before the system took this stroke.
    KeyWriteExpired,
    /// Writing failed: the terminal takes no more input.
    WriteFailed(std::io::Error),
}

/// What `Terminal::ready` waits for.
pub(super) enum TerminalWait {
    ReadAndWrite,
    WriteOnly,
}

/// Bytes delivery proposes to write once the already admitted input has drained.
pub(super) struct DeliveryInput<'a> {
    pub bytes: &'a [u8],
    /// The end of the ready output that first deferred this intent.
    pub read_through: &'a mut Option<u64>,
    pub deadline: Instant,
    pub pastes: bool,
}

pub(super) enum CheckedInput<'a> {
    Delivery(DeliveryInput<'a>),
    StartKey {
        bytes: &'a [u8],
        deadline: Instant,
        read_through: &'a mut Option<u64>,
    },
}

enum DeliveryEvent {
    Issued,
    Written(io::Result<Option<usize>>),
    Read(io::Result<usize>),
}

/// A selected input byte and the end of the output already readable when its write was issued.
struct OutputBoundary {
    input: u64,
    before: Option<u64>,
}

impl OutputBoundary {
    fn in_write(&self, sent: u64, end: u64) -> bool {
        self.input > sent && self.input <= end
    }

    fn precedes(&self, output_start: u64) -> bool {
        self.before.is_some_and(|before| output_start >= before)
    }
}

/// MSG-39. The person's keys that may have changed a message in the input, but for those that a
/// question of the CLI's took.
#[derive(Default)]
struct DraftEdits {
    /// The last of them.
    last: Option<DraftEdit>,
    /// The start of a key whose rest may still come.
    partial: Option<DraftEdit>,
    /// Whether the last is not the only one.
    several: bool,
    /// Whether one went with no question open, and so into the message: it gets no Enter.
    in_message: bool,
    /// Whether a question closed after several: the box tells whether it holds one of them.
    in_doubt: bool,
}

struct DraftEdit {
    boundary: OutputBoundary,
    /// Whether a question was open in all the output readable when its write was issued.
    answers: bool,
}

impl DraftEdit {
    fn new(input: u64) -> Self {
        Self {
            boundary: OutputBoundary {
                input,
                before: None,
            },
            answers: false,
        }
    }
}

impl DraftEdits {
    fn boundaries(&self) -> impl Iterator<Item = &OutputBoundary> {
        let edits = self.last.iter().chain(&self.partial);
        edits.map(|edit| &edit.boundary)
    }

    fn boundaries_mut(&mut self) -> impl Iterator<Item = &mut OutputBoundary> {
        let edits = self.last.iter_mut().chain(&mut self.partial);
        edits.map(|edit| &mut edit.boundary)
    }
}

/// The first later key that may change a pending submission's input.
struct FollowingEdit {
    boundary: OutputBoundary,
    provisional: bool,
}

struct SubmissionOrder {
    enter: OutputBoundary,
    following_edit: Option<FollowingEdit>,
}

/// How far to read before deciding a delivery receipt.
#[derive(Clone, Copy)]
enum DeliveryOutput {
    Through(u64),
    ToEof,
}

enum IoReady {
    Issued(Option<usize>),
    Written(io::Result<usize>, Option<Option<usize>>),
    Read(io::Result<usize>),
}

/// An agent's terminal and the input waiting for it. Owned by its actor, without locks.
pub(super) struct Terminal {
    /// None between runs and once the run's output ended.
    master: Option<PtyIo>,
    /// MSG-37. Unissued paste bytes have priority over later keys but need a fresh check.
    tail: VecDeque<u8>,
    permit: Option<Instant>,
    /// MSG-38. End of the output available on the first attempt to write this part of the paste.
    tail_read_through: Option<u64>,
    input: VecDeque<u8>,
    /// The bytes at the head of `input` that a write under way was given: the terminal may still
    /// take them, so they stay at the head until a write returns.
    writing: usize,
    /// Position in the input queue.
    sent: u64,
    #[cfg(test)]
    written: u64,
    last_write: Option<Instant>,
    buffer: Vec<u8>,
    received: usize,
    output_read: u64,
    delivery_output: Option<DeliveryOutput>,
    paste: Option<OutputBoundary>,
    draft_edits: DraftEdits,
    submissions: VecDeque<SubmissionOrder>,
    /// The current automatic submission or erase, with the first external key after it.
    delivery_write: Option<SubmissionOrder>,
}

impl Terminal {
    /// The terminal of `master`; none for an agent whose terminal closed.
    pub(super) fn new(master: Option<PtyMaster>) -> anyhow::Result<Terminal> {
        let mut terminal = Self {
            master: None,
            tail: VecDeque::new(),
            permit: None,
            tail_read_through: None,
            input: VecDeque::new(),
            writing: 0,
            sent: 0,
            #[cfg(test)]
            written: 0,
            last_write: None,
            buffer: Vec::new(),
            received: 0,
            output_read: 0,
            delivery_output: None,
            paste: None,
            draft_edits: DraftEdits::default(),
            submissions: VecDeque::new(),
            delivery_write: None,
        };
        if let Some(master) = master {
            terminal.install(master)?;
        }
        Ok(terminal)
    }

    /// Takes a resumed run's master in place of none, without waiting or taking locks.
    pub(super) fn install(&mut self, master: PtyMaster) -> anyhow::Result<()> {
        self.master = Some(PtyIo::new(master)?);
        self.received = 0;
        self.output_read = 0;
        self.delivery_output = None;
        self.paste = None;
        self.delivery_write = None;
        self.draft_edits = DraftEdits::default();
        self.stop_observing_submission();
        Ok(())
    }

    /// Lets go of the master and the run's input observations on failure or before a resume.
    pub(super) fn detach(&mut self) {
        self.close_io();
        self.output_read = 0;
        self.clear();
    }

    /// Drops the closed terminal and its unwritten input. Already observed frames still use
    /// their original write boundaries until the actor settles them.
    fn close_io(&mut self) {
        self.master = None;
        self.writing = 0;
        self.tail.clear();
        self.tail_read_through = None;
        self.input = VecDeque::new();
        self.buffer = Vec::new();
        self.received = 0;
        self.delivery_output = None;
    }

    #[cfg(test)]
    pub(super) async fn ready_with_delivery(
        &mut self,
        wait: TerminalWait,
        delivery: Option<DeliveryInput<'_>>,
    ) -> TerminalEvent {
        self.ready_with_input(wait, delivery.map(CheckedInput::Delivery))
            .await
    }

    /// Offers an unissued write once the admitted input has drained.
    pub(super) async fn ready_with_input(
        &mut self,
        wait: TerminalWait,
        input: Option<CheckedInput<'_>>,
    ) -> TerminalEvent {
        if let Some(input) = input
            && matches!(wait, TerminalWait::ReadAndWrite)
            && self.queued() == 0
        {
            return self.ready_checked_input(input).await;
        }
        self.ready(wait).await
    }

    async fn ready_checked_input(&mut self, input: CheckedInput<'_>) -> TerminalEvent {
        let (delivery, start_key) = match input {
            CheckedInput::Delivery(delivery) => (delivery, false),
            CheckedInput::StartKey {
                bytes,
                deadline,
                read_through,
            } => {
                if Instant::now() >= deadline {
                    return TerminalEvent::KeyWriteExpired;
                }
                (
                    DeliveryInput {
                        bytes,
                        read_through,
                        deadline,
                        pastes: false,
                    },
                    true,
                )
            }
        };
        let Some(master) = self.master.as_ref() else {
            return pending().await;
        };
        self.buffer.resize(self.read_limit(), 0);
        if let Some(through) = *delivery.read_through
            && through > self.output_read
        {
            self.buffer.truncate((through - self.output_read) as usize);
            let result = master.read(&mut self.buffer).await;
            return self.take_read(result);
        }
        let head = if delivery.pastes {
            chunk(delivery.bytes)
        } else {
            delivery.bytes
        };
        let issued = OnceLock::new();
        let check = WriteCheck {
            // MSG-38. For this delivery write, wait only for output available on the first attempt.
            // Otherwise, continuous redraws could delay the write until the message expires.
            defer_for_output: start_key || delivery.read_through.is_none(),
            deadline: Some(delivery.deadline.into_std()),
            issued: &issued,
        };
        let write = async {
            let observation = Some(WriteObservation::Checked(check));
            let mut write = std::pin::pin!(master.write(head, observation));
            poll_fn(|cx| match write.as_mut().poll(cx) {
                Poll::Ready(result) => Poll::Ready(DeliveryEvent::Written(result)),
                Poll::Pending if issued.get().is_some() => Poll::Ready(DeliveryEvent::Issued),
                Poll::Pending => Poll::Pending,
            })
            .await
        };
        let event = tokio::select! {
            biased;
            event = write => event,
            event = master.read(&mut self.buffer) => DeliveryEvent::Read(event),
        };
        let (issued_len, written) = match event {
            DeliveryEvent::Issued => (head.len(), 0),
            DeliveryEvent::Written(Ok(Some(0))) => {
                return TerminalEvent::WriteFailed(io::ErrorKind::WriteZero.into());
            }
            DeliveryEvent::Written(Ok(Some(n))) => (n, n),
            DeliveryEvent::Written(Ok(None))
                if start_key && Instant::now() >= delivery.deadline =>
            {
                return TerminalEvent::KeyWriteExpired;
            }
            DeliveryEvent::Written(Ok(None)) => {
                if delivery.read_through.is_none()
                    && let Ok(ready) = master.queued_output_bytes()
                    && ready > 0
                {
                    *delivery.read_through = Some(self.output_read + ready as u64);
                    self.buffer.truncate(ready);
                }
                let result = master.read(&mut self.buffer).await;
                return self.take_read(result);
            }
            DeliveryEvent::Written(Err(error)) => return TerminalEvent::WriteFailed(error),
            DeliveryEvent::Read(read) => {
                if delivery.read_through.is_none()
                    && let Ok(n) = read.as_ref()
                    && *n > 0
                    && let Ok(ready) = master.queued_output_bytes()
                {
                    *delivery.read_through = Some(self.output_read + (*n + ready) as u64);
                }
                return self.take_read(read);
            }
        };
        if !start_key {
            self.mark_delivery_write(&delivery, issued_len, issued.get().copied().flatten());
        }
        let offset = self.sent;
        self.writing = issued_len - written;
        self.input.extend(&head[written..issued_len]);
        let rest = &delivery.bytes[issued_len..];
        if delivery.pastes {
            self.tail.extend(rest);
        } else {
            self.input.extend(rest);
        }
        let wrote = written > 0;
        if wrote {
            self.note_written(written);
        }
        if start_key {
            TerminalEvent::KeyWriteIssued { offset, wrote }
        } else {
            TerminalEvent::DeliveryIssued { offset, wrote }
        }
    }

    fn note_written(&mut self, n: usize) {
        self.sent += n as u64;
        // The next part gets its own output boundary on its first write attempt.
        self.tail_read_through = None;
        #[cfg(test)]
        {
            self.written += n as u64;
        }
        self.last_write = Some(Instant::now());
    }

    fn mark_delivery_write(
        &mut self,
        delivery: &DeliveryInput<'_>,
        written: usize,
        before: Option<usize>,
    ) {
        let first = self.sent + 1;
        if delivery.pastes {
            self.draft_edits = DraftEdits::default();
            self.observe_paste_from(first);
        } else {
            self.observe_delivery_write(first);
        }
        self.mark_output(self.sent + written as u64, before);
    }

    pub(super) fn has_keys(&self) -> bool {
        self.input.len() > self.writing
    }

    pub(super) fn has_tail(&self) -> bool {
        !self.tail.is_empty()
    }

    /// Whether some of a paste's text is still to go, not only the marker that closes it.
    pub(super) fn has_unsent_text(&self, closer: &[u8]) -> bool {
        let closing = closer.len().checked_sub(self.tail.len());
        self.has_tail() && closing.is_none_or(|at| self.tail != &closer[at..])
    }

    pub(super) fn permit_tail(&mut self, allowed: bool, deadline: Option<Instant>, closer: &[u8]) {
        if deadline.is_none() {
            self.cut_tail(closer);
        }
        if !allowed {
            self.tail_read_through = None;
        }
        self.permit =
            allowed.then(|| deadline.unwrap_or_else(|| Instant::now() + super::typist::QUIET));
    }

    /// Leaves of the tail only what closes the paste.
    fn cut_tail(&mut self, closer: &[u8]) {
        if !closer.ends_with(self.tail.make_contiguous()) {
            // MSG-37. A short PTY write can stop inside a character. Finish only
            // that character and the marker before releasing queued keys.
            let rest = self.tail.iter().take_while(|&&b| b & 0xc0 == 0x80).count();
            self.tail.truncate(rest);
            self.tail.extend(closer);
        }
    }

    /// MSG-37, MSG-42. Ends a partly written paste for the daemon that takes over, which has
    /// neither the text nor the keys: what closes it goes next, before the keys, without a check.
    pub(super) fn close_paste(&mut self, closer: &[u8]) {
        if self.has_tail() {
            self.cut_tail(closer);
            let keys = self.input.split_off(self.writing);
            self.input.append(&mut self.tail);
            self.input.extend(keys);
        }
    }

    /// Waits until output can be read (only with `ReadAndWrite`) or queued input can be written, and does one of them.
    /// Pending forever with nothing to do. Safe to cancel in `select!`.
    pub(super) async fn ready(&mut self, wait: TerminalWait) -> TerminalEvent {
        let read = matches!(wait, TerminalWait::ReadAndWrite);
        loop {
            let read_size = self.read_limit();
            let Some(master) = self.master.as_ref() else {
                return pending().await;
            };
            if read {
                self.buffer.resize(read_size, 0);
            }
            // A write under way is given the same bytes again until it returns.
            if self.input.as_slices().0.len() < self.writing {
                self.input.make_contiguous();
            }
            self.tail.make_contiguous();
            let (head, _) = self.input.as_slices();
            let part = self.writing == 0 && self.has_tail();
            let head = match self.writing {
                0 if part && (!read || self.permit.is_none()) => &head[..0],
                0 if part => chunk(self.tail.as_slices().0),
                0 => &head[..head.len().min(MAX_WRITE_BYTES)],
                writing => &head[..writing],
            };
            if !part {
                self.writing = head.len();
            }
            let end = self.sent + head.len() as u64;
            let watch = self
                .output_boundaries()
                .any(|boundary| boundary.in_write(self.sent, end));
            let started = OnceLock::new();
            let observation = if part {
                Some(WriteObservation::Checked(WriteCheck {
                    // MSG-38. Later output alone must not delay this part of the paste.
                    defer_for_output: self
                        .tail_read_through
                        .is_none_or(|through| through > self.output_read),
                    deadline: self.permit.map(Instant::into_std),
                    issued: &started,
                }))
            } else {
                watch.then_some(WriteObservation::Prefix(&started))
            };
            let write = async {
                let mut writing = std::pin::pin!(async {
                    match master.write(head, observation).await? {
                        Some(n) => Ok(n),
                        // The check deferred this part of the paste. Wait for more CLI output.
                        None => pending().await,
                    }
                });
                poll_fn(|cx| match writing.as_mut().poll(cx) {
                    Poll::Ready(result) => {
                        Poll::Ready(IoReady::Written(result, started.get().copied()))
                    }
                    Poll::Pending => started.get().map_or(Poll::Pending, |&prefix| {
                        Poll::Ready(IoReady::Issued(prefix))
                    }),
                })
                .await
            };
            let event = tokio::select! {
                // A write that is done counts before the output's end lets go of the terminal.
                biased;
                event = write, if !head.is_empty() => event,
                result = master.read(&mut self.buffer), if read => IoReady::Read(result),
                else => pending().await,
            };
            match event {
                IoReady::Issued(prefix) => {
                    if part {
                        self.writing = head.len();
                        self.input.extend(self.tail.drain(..self.writing));
                        self.input.rotate_right(self.writing);
                    }
                    self.mark_output(end, prefix);
                }
                IoReady::Written(result, prefix) => {
                    self.writing = 0;
                    let n = match result {
                        Ok(n) => n,
                        Err(error) => return TerminalEvent::WriteFailed(error),
                    };
                    let written = self.sent + n as u64;
                    if let Some(prefix) = prefix {
                        self.mark_output(written, prefix);
                    }
                    for boundary in self
                        .paste
                        .iter_mut()
                        .chain(self.draft_edits.boundaries_mut())
                        .chain(
                            self.submissions
                                .iter_mut()
                                .chain(self.delivery_write.iter_mut())
                                .flat_map(|submission| {
                                    std::iter::once(&mut submission.enter).chain(
                                        submission
                                            .following_edit
                                            .iter_mut()
                                            .map(|edit| &mut edit.boundary),
                                    )
                                }),
                        )
                    {
                        if boundary.in_write(written, end) {
                            boundary.before = None;
                        }
                    }
                    if part {
                        self.tail.drain(..n);
                    } else {
                        self.input.drain(..n);
                    }
                    self.note_written(n);
                    return TerminalEvent::Wrote;
                }
                IoReady::Read(result) => {
                    if part
                        && !head.is_empty()
                        && self.tail_read_through.is_none()
                        && let Ok(n) = result.as_ref()
                        && let Ok(ready) = master.queued_output_bytes()
                    {
                        self.tail_read_through = Some(self.output_read + (*n + ready) as u64);
                    }
                    return self.take_read(result);
                }
            }
        }
    }

    fn take_read(&mut self, result: io::Result<usize>) -> TerminalEvent {
        match result {
            Ok(n) if n > 0 => {
                self.record_read(n);
                TerminalEvent::Read
            }
            Ok(_) => {
                let checking_delivery = self.delivery_output.is_some();
                self.close_io();
                TerminalEvent::Closed { checking_delivery }
            }
            Err(error) => {
                self.detach();
                TerminalEvent::ReadFailed(error)
            }
        }
    }

    /// A read ends at an input write's output boundary or the end of a sampled ready prefix.
    fn read_limit(&self) -> usize {
        let delivery_end = match self.delivery_output {
            Some(DeliveryOutput::Through(end)) => Some(end),
            _ => None,
        };
        self.output_boundaries()
            .filter_map(|boundary| boundary.before)
            .chain(delivery_end)
            .chain(self.tail_read_through)
            .filter(|before| *before > self.output_read)
            .map(|before| (before - self.output_read).min(MAX_READ_BYTES as u64) as usize)
            .min()
            .unwrap_or(MAX_READ_BYTES)
    }

    fn output_boundaries(&self) -> impl Iterator<Item = &OutputBoundary> {
        self.paste
            .iter()
            .chain(self.draft_edits.boundaries())
            .chain(
                self.submissions
                    .iter()
                    .chain(self.delivery_write.iter())
                    .flat_map(|submission| {
                        std::iter::once(&submission.enter)
                            .chain(submission.following_edit.iter().map(|edit| &edit.boundary))
                    }),
            )
    }

    fn mark_output(&mut self, end: u64, prefix: Option<usize>) {
        let before = prefix.map(|n| self.output_read + n as u64);
        if let Some(boundary) = &mut self.paste
            && boundary.in_write(self.sent, end)
        {
            boundary.before = before;
        }
        for edit in self.draft_edits.boundaries_mut() {
            if edit.in_write(self.sent, end) {
                edit.before = before;
            }
        }
        for submission in self
            .submissions
            .iter_mut()
            .chain(self.delivery_write.iter_mut())
        {
            if submission.enter.in_write(self.sent, end) {
                submission.enter.before = before;
            }
            if let Some(edit) = &mut submission.following_edit
                && edit.boundary.in_write(self.sent, end)
            {
                // If the prefix could not be sampled, only output already read precedes the edit.
                edit.boundary.before = Some(before.unwrap_or(self.output_read));
            }
        }
    }

    fn record_read(&mut self, count: usize) {
        self.received = count;
        self.output_read += count as u64;
    }

    /// Samples bytes already readable without waiting. A closed peer may have left output behind,
    /// so its remaining bytes are read through EOF.
    pub(super) fn sample_ready_delivery_output(&mut self) -> io::Result<()> {
        if self.delivery_output.is_none() {
            let ready = if self.is_open() {
                self.queued_output_bytes()
            } else {
                Ok(0)
            };
            self.delivery_output = Some(match ready {
                Ok(bytes) => DeliveryOutput::Through(self.output_read + bytes as u64),
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => DeliveryOutput::ToEof,
                Err(error) => return Err(error),
            });
        }
        Ok(())
    }

    pub(super) fn delivery_output_pending(&self) -> bool {
        match self.delivery_output {
            Some(DeliveryOutput::Through(end)) => self.output_read < end,
            Some(DeliveryOutput::ToEof) => true,
            None => false,
        }
    }

    pub(super) fn finish_delivery_output(&mut self) {
        self.delivery_output = None;
    }

    /// One read that does not wait: how many bytes it brought, or None when nothing is there or the terminal closed.
    pub(super) fn read_now(&mut self) -> Option<usize> {
        self.try_read_now(MAX_READ_BYTES).ok().flatten()
    }

    pub(super) fn queued_output_bytes(&self) -> io::Result<usize> {
        self.master
            .as_ref()
            .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?
            .queued_output_bytes()
    }

    /// Waits for a test's output to reach the Unix PTY reader without consuming it.
    #[cfg(test)]
    pub(super) async fn wait_for_queued_output(&self, bytes: usize) {
        use tokio::time::{Duration, sleep, timeout};

        // A Unix PTY can make output readable after the slave's write has returned.
        if cfg!(unix) && bytes != 0 {
            timeout(Duration::from_secs(5), async {
                while self.queued_output_bytes().expect("the test PTY is open") < bytes {
                    sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("the test's output reaches the PTY reader");
        }
    }

    /// Reads at most the remainder of a previously sampled output prefix.
    pub(super) fn try_read_now(&mut self, limit: usize) -> io::Result<Option<usize>> {
        let read_size = self.read_limit().min(limit);
        let Some(master) = self.master.as_ref() else {
            return Ok(None);
        };
        self.buffer.resize(read_size, 0);
        match master.try_read(&mut self.buffer) {
            Ok(0) => {
                self.close_io();
                Ok(None)
            }
            Ok(n) => {
                self.record_read(n);
                Ok(Some(n))
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => {
                self.detach();
                Err(error)
            }
        }
    }

    /// Leaves no read under way; output not read stays for the next reader. A failure lets go of
    /// the master, as a failed read does. Nothing with no master.
    pub(super) async fn stop_reading(&mut self) {
        if let Some(master) = self.master.as_mut()
            && master.stop_reading().await.is_err()
        {
            self.detach();
        }
    }

    /// Lets go of the terminal's signal pipe ahead of a stop; reading and writing go on. Nothing
    /// with no master.
    pub(super) fn let_go_before_stop(&mut self) {
        if let Some(master) = &mut self.master {
            master.let_go_before_stop();
        }
    }

    /// Gives the actor one recorded PTY read with its original byte boundary.
    #[cfg(test)]
    pub(super) fn replay_read(&mut self, bytes: &[u8]) -> TerminalEvent {
        assert!(!bytes.is_empty() && bytes.len() <= self.read_limit());
        self.buffer.clear();
        self.buffer.extend_from_slice(bytes);
        self.take_read(Ok(bytes.len()))
    }

    /// What the last `TerminalEvent::Read` or `read_now` brought.
    pub(super) fn output(&self) -> &[u8] {
        &self.buffer[..self.received]
    }

    /// Whether there is a master.
    pub(super) fn is_open(&self) -> bool {
        self.master.is_some()
    }

    /// Whether nothing more can be read: no master.
    pub(super) fn is_closed(&self) -> bool {
        !self.is_open()
    }

    /// Queues input after what waits, without writing or waiting.
    pub(super) fn push_input(&mut self, bytes: &[u8]) {
        self.input.extend(bytes);
    }

    #[cfg(test)]
    fn push(&mut self, bytes: &[u8]) {
        self.push_input(bytes);
    }

    /// Drops the queued input, but for what a write under way was given.
    pub(super) fn clear(&mut self) {
        self.tail.clear();
        self.tail_read_through = None;
        self.input.truncate(self.writing);
        self.delivery_output = None;
        self.paste = None;
        self.delivery_write = None;
        self.draft_edits = DraftEdits::default();
        self.stop_observing_submission();
    }

    /// Bytes queued and not yet written.
    pub(super) fn queued(&self) -> usize {
        self.input.len() + self.tail.len()
    }

    /// Whether this read belongs to bytes already waiting when the last automatic write began.
    pub(super) fn output_precedes_delivery_write(&self) -> bool {
        self.delivery_write
            .as_ref()
            .and_then(|write| write.enter.before)
            .is_some_and(|before| self.output_read <= before)
    }

    /// Whether the current output was read beyond the issue of the last automatic write.
    pub(super) fn output_follows_delivery_write_at(&self, start: u64) -> bool {
        self.delivery_write
            .as_ref()
            .is_some_and(|write| write.enter.precedes(start))
    }

    /// The input queue position.
    pub(super) fn input_through(&self) -> u64 {
        self.sent
    }

    /// Bytes physically written since the actor started, including earlier runs.
    #[cfg(test)]
    pub(super) fn written(&self) -> u64 {
        self.written
    }

    /// Models a one-byte write the CLI has read whose completion has yet to reach the actor.
    #[cfg(test)]
    pub(super) fn withhold_last_write_acknowledgement(&mut self) {
        assert_eq!(self.queued(), 0);
        self.sent -= 1;
    }

    /// When input was last written.
    pub(super) fn written_at(&self) -> Option<Instant> {
        self.last_write
    }

    /// Establish an output boundary when the write that starts a paste is issued.
    fn observe_paste_from(&mut self, first: u64) {
        debug_assert!(first > self.sent);
        self.delivery_write = None;
        self.paste = Some(OutputBoundary {
            input: first,
            before: None,
        });
    }

    /// Establish an output boundary when the write that includes the pending Enter is issued.
    pub(super) fn observe_output_after(&mut self, through: u64) {
        debug_assert!(through > self.sent);
        self.submissions.push_back(SubmissionOrder {
            enter: OutputBoundary {
                input: through,
                before: None,
            },
            following_edit: None,
        });
    }

    /// Tracks the last byte of the typist's submission or erase using the same write issue sample.
    fn observe_delivery_write(&mut self, through: u64) {
        debug_assert!(through > self.sent);
        self.delivery_write = Some(SubmissionOrder {
            enter: OutputBoundary {
                input: through,
                before: None,
            },
            following_edit: None,
        });
    }

    pub(super) fn stop_observing_delivery(&mut self) {
        self.delivery_write = None;
    }

    pub(super) fn observes_delivery_write(&self) -> bool {
        self.delivery_write.is_some()
    }

    pub(super) fn output_follows_delivery_write(&self) -> bool {
        self.delivery_write
            .as_ref()
            .is_some_and(|delivery| self.latest_output_follows(&delivery.enter))
    }

    /// Whether the frame is after the automatic write and before the first following edit.
    pub(super) fn delivery_frame_precedes_edit(&self, frame: u64) -> bool {
        self.delivery_write.as_ref().is_some_and(|delivery| {
            delivery.enter.before.is_some_and(|before| frame > before)
                && delivery
                    .following_edit
                    .as_ref()
                    .and_then(|edit| edit.boundary.before)
                    .is_none_or(|before| frame <= before)
        })
    }

    fn awaiting_following_edit(&mut self) -> impl Iterator<Item = &mut SubmissionOrder> {
        self.submissions
            .back_mut()
            .into_iter()
            .chain(self.delivery_write.iter_mut())
    }

    fn stop_observing_submission(&mut self) {
        self.submissions.clear();
    }

    /// The oldest submitted Enter's eligible output has been considered.
    pub(super) fn finish_observing_submission(&mut self, through: u64) {
        let done = self.submissions.pop_front();
        debug_assert!(done.is_none_or(|submission| submission.enter.input == through));
    }

    /// Follows the last of the person's keys that may change a message in the input, independent of
    /// the Enter queue. It can be one of `several`.
    pub(super) fn watch_draft_edit(&mut self, input: u64, several: bool) {
        debug_assert!(input > self.sent);
        let edits = &mut self.draft_edits;
        edits.several |= several || edits.last.is_some();
        edits.last = Some(DraftEdit::new(input));
    }

    /// Follows the start of a key whose rest may still come.
    pub(super) fn watch_partial_draft_edit(&mut self, input: u64) {
        debug_assert!(input > self.sent);
        self.draft_edits.partial = Some(DraftEdit::new(input));
    }

    /// Reuses the prefix's actual write position once PersonKeys has classified the sequence.
    pub(super) fn classify_draft_edit(&mut self, edits: bool) {
        let draft = &mut self.draft_edits;
        if let Some(edit) = draft.partial.take()
            && edits
        {
            draft.several |= draft.last.is_some();
            draft.last = Some(edit);
        }
    }

    pub(super) fn has_draft_edit(&self) -> bool {
        self.draft_edits.boundaries().next().is_some()
    }

    pub(super) fn output_precedes_draft_edit(&self) -> bool {
        let last = self.draft_edits.last.as_ref();
        last.is_some_and(|edit| !self.latest_output_follows(&edit.boundary))
    }

    pub(super) fn read_starts_at_draft_edit(&self) -> bool {
        let start = self.output_read_start();
        self.draft_edits
            .boundaries()
            .any(|edit| edit.before == Some(start))
    }

    /// MSG-39. A question was open in all the output before this read: the keys that went by then
    /// went to it.
    pub(super) fn question_open_at_read(&mut self) {
        let start = self.output_read_start();
        let edits = &mut self.draft_edits;
        for edit in edits.last.iter_mut().chain(&mut edits.partial) {
            edit.answers |= edit.boundary.precedes(start);
        }
    }

    /// MSG-39. A question drawn whole or reported at `start` took the keys written before that.
    pub(super) fn question_took_draft_edits(&mut self, start: u64) {
        let edits = &mut self.draft_edits;
        if edits.partial.is_none()
            && edits
                .last
                .take_if(|edit| edit.boundary.precedes(start))
                .is_some()
        {
            edits.several = false;
        }
    }

    /// MSG-39. No question is open. The one that closed took a key that went to it alone. Of
    /// several it may have closed at the first, with the others in the box. A key that went later
    /// is in the message.
    pub(super) fn settle_draft_edits(&mut self) {
        let edits = &mut self.draft_edits;
        if edits.partial.is_some() {
            return;
        }
        if edits.last.take_if(|edit| edit.answers).is_some() {
            edits.in_doubt |= std::mem::take(&mut edits.several);
        } else {
            edits.in_message |= edits.last.is_some();
        }
    }

    /// MSG-39. Whether a key of the person's went into the message in the input.
    pub(super) fn draft_is_edited(&self) -> bool {
        self.draft_edits.in_message
    }

    /// MSG-39. Whether only the box tells that it holds no key of the person's.
    pub(super) fn draft_is_in_doubt(&self) -> bool {
        self.draft_edits.in_doubt
    }

    /// Keeps the prefix already readable at the first following edit's actual write issue.
    pub(super) fn observe_following_edit(&mut self, first: u64, provisional: bool) {
        debug_assert!(first > self.sent);
        for submission in self.awaiting_following_edit() {
            submission.following_edit.get_or_insert(FollowingEdit {
                boundary: OutputBoundary {
                    input: first,
                    before: None,
                },
                provisional,
            });
        }
    }

    /// The pending sequence was classified as a key, including a standalone Escape.
    pub(super) fn confirm_following_edit(&mut self) {
        for edit in self
            .awaiting_following_edit()
            .filter_map(|order| order.following_edit.as_mut())
        {
            edit.provisional = false;
        }
    }

    /// The pending sequence was a report. Any subsequent edit gets its own boundary.
    pub(super) fn forget_provisional_edit(&mut self) {
        for submission in self.awaiting_following_edit() {
            submission.following_edit.take_if(|edit| edit.provisional);
        }
    }

    pub(super) fn next_edit_is_provisional(&self) -> bool {
        self.submissions
            .front()
            .and_then(|s| s.following_edit.as_ref())
            .is_some_and(|edit| edit.provisional)
    }

    pub(super) fn output_before_following_edit(&self) -> Option<u64> {
        self.submissions
            .front()?
            .following_edit
            .as_ref()?
            .boundary
            .before
    }

    pub(super) fn output_read_start(&self) -> u64 {
        self.output_read - self.received as u64
    }

    fn latest_output_follows(&self, boundary: &OutputBoundary) -> bool {
        boundary.precedes(self.output_read_start())
    }

    /// Whether the latest read is on this side of the active paste's write.
    pub(super) fn output_follows_paste(&self) -> bool {
        self.output_follows_paste_at(self.output_read_start())
    }

    pub(super) fn output_follows_paste_at(&self, start: u64) -> bool {
        self.paste
            .as_ref()
            .is_some_and(|paste| paste.precedes(start))
    }

    /// Whether this read starts at the output boundary of the paste's first write.
    pub(super) fn read_starts_at_paste(&self) -> bool {
        let start = self.output_read - self.received as u64;
        self.paste
            .as_ref()
            .is_some_and(|paste| paste.before == Some(start))
    }

    /// Whether the latest read lacks proof it follows the issue of the tracked Enter.
    pub(super) fn output_precedes_submission(&self) -> bool {
        self.submissions
            .back()
            .is_some_and(|submission| !self.latest_output_follows(&submission.enter))
    }

    pub(super) fn output_follows_first_submission(&self) -> bool {
        self.submissions
            .front()
            .is_some_and(|submission| self.latest_output_follows(&submission.enter))
    }

    /// A draft drawn between two Enters can be evidence for the later one.
    pub(super) fn output_between_submissions(&self) -> bool {
        let Some(first) = self.submissions.front() else {
            return false;
        };
        self.submissions.get(1).is_some_and(|next| {
            first.following_edit.as_ref().is_some_and(|edit| {
                edit.boundary.input == next.enter.input
                    && self.latest_output_follows(&first.enter)
                    && edit
                        .boundary
                        .before
                        .is_none_or(|before| self.output_read <= before)
            })
        })
    }

    /// Marks an unfinished frame when this read starts just past a tracked write's output prefix.
    pub(super) fn read_starts_after_write(&self) -> bool {
        let start = self.output_read_start();
        self.submissions
            .iter()
            .chain(self.delivery_write.iter())
            .any(|s| s.enter.before == Some(start))
    }

    pub(super) fn output_position(&self) -> u64 {
        self.output_read
    }

    /// Whether the observed frame followed the issue of this Enter's write.
    pub(super) fn submission_issued_before(&self, through: u64, frame: u64) -> bool {
        self.submissions.front().is_some_and(|submission| {
            let enter = &submission.enter;
            enter.input == through && enter.before.is_some_and(|before| frame > before)
        })
    }

    /// Sets the terminal's size immediately; nothing without a master. Takes no locks.
    pub(super) fn set_size(&mut self, cols: u16, rows: u16) {
        if let Some(master) = &self.master {
            master.set_size(cols, rows);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use facade_base::terminal::{TestCli, key_down_records, key_down_records_len, test_terminal};

    use super::*;
    use crate::runtime::agent::typist::Typist;
    use crate::runtime::test_support::ledger::messages;

    fn opened() -> (Terminal, TestCli) {
        let (master, cli) = test_terminal(80, 24).unwrap();
        (Terminal::new(Some(master)).unwrap(), cli)
    }

    /// Whether nothing of the run is left: no handle of its terminal, no input, no buffer.
    fn let_go(terminal: &Terminal) -> bool {
        !terminal.is_open()
            && terminal.is_closed()
            && (terminal.input.capacity(), terminal.buffer.capacity()) == (0, 0)
    }

    /// The terminal's next event, or a failure after 10 seconds.
    async fn next(terminal: &mut Terminal) -> TerminalEvent {
        let event = terminal.ready(TerminalWait::ReadAndWrite);
        tokio::time::timeout(Duration::from_secs(10), event)
            .await
            .expect("an event")
    }

    #[tokio::test]
    async fn msg_37_a_short_write_finishes_the_character_before_the_marker_and_keys() {
        let (mut terminal, mut cli) = opened();
        let text = "字é📨后文";
        let end = b"\x1b[201~";
        for n in (1..text.len()).filter(|&i| !text.is_char_boundary(i)) {
            let mut bytes = text.as_bytes()[..n].to_vec();
            terminal.tail.extend(&text.as_bytes()[n..]);
            terminal.tail.extend(end);
            terminal.push(b"K");
            terminal.permit_tail(false, None, end);
            terminal.permit_tail(true, None, end);
            while terminal.queued() > 0 {
                assert!(matches!(next(&mut terminal).await, TerminalEvent::Wrote));
            }
            let mut rest = [0; 32];
            while bytes.len() < text.ceil_char_boundary(n) + end.len() + 1 {
                let read = cli.read_input(&mut rest).unwrap();
                assert_ne!(read, 0);
                bytes.extend_from_slice(&rest[..read]);
            }
            assert_eq!(
                String::from_utf8(bytes).unwrap(),
                format!("{}\x1b[201~K", &text[..text.ceil_char_boundary(n)])
            );
        }
    }

    /// MSG-37. On Windows Oh My Pi's paste goes as key-down records, and its typist closes a paste
    /// with a marker of key-down records too. The first chunk of a long paste ends inside a record;
    /// where the message ends there, the typist's own marker closes the paste right after the cut
    /// record, which is not finished, before the keys after it.
    #[tokio::test]
    async fn msg_37_omp_s_paste_cut_inside_a_record_closes_with_key_records() {
        let program = crate::runtime::catalog::cli_if_valid(Some("omp"));
        let (messages, _) = messages();
        let mut typist = Typist::new(program, None, messages.delivery_handle());
        typist.set_typing(facade_kernel::interface::typing::console(
            program.unwrap(),
            true,
        ));
        let end = typist.paste_closer();
        let paste = key_down_records(&format!("\x1b[200~{}\x1b[201~", "字".repeat(300)));
        let n = chunk(&paste).len();
        let open = key_down_records_len("\x1b[200~");
        assert_ne!((n - open) % key_down_records_len("字"), 0);
        let (mut terminal, mut cli) = opened();
        let mut bytes = paste[..n].to_vec();
        terminal.tail.extend(&paste[n..]);
        terminal.push(b"K");
        terminal.permit_tail(false, None, &end);
        terminal.permit_tail(true, None, &end);
        while terminal.queued() > 0 {
            assert!(matches!(next(&mut terminal).await, TerminalEvent::Wrote));
        }
        let mut rest = [0; 256];
        while !bytes.ends_with(b"K") {
            let read = cli.read_input(&mut rest).unwrap();
            assert_ne!(read, 0);
            bytes.extend_from_slice(&rest[..read]);
        }
        let closed = [&paste[..n], &key_down_records("\x1b[201~")[..], &b"K"[..]].concat();
        assert!(
            bytes == closed,
            "{:?}",
            String::from_utf8_lossy(&bytes[n - 20..])
        );
    }

    /// MSG-38. Each part waits for all output available on the first attempt to write it. Further
    /// redraws alone must not delay the write.
    #[tokio::test]
    async fn msg_38_each_part_of_a_message_waits_only_for_the_output_ready_at_first() {
        let (mut terminal, mut cli) = opened();
        let end = b"\x1b[201~";
        let text = [&[b'x'; 5_000][..], end].concat();
        terminal.tail.extend(&text);
        let mut taken = Vec::new();
        let mut parts = 0;
        while terminal.has_tail() {
            for wrote in [false, true] {
                // A redraw from the previous part may still be waiting to be read.
                let unread = terminal.queued_output_bytes().unwrap();
                cli.write_output(b"a frame").unwrap();
                terminal
                    .wait_for_queued_output(unread + b"a frame".len())
                    .await;
                let deadline = Instant::now() + Duration::from_secs(5);
                terminal.permit_tail(true, Some(deadline), end);
                let event = next(&mut terminal).await;
                assert_eq!(matches!(event, TerminalEvent::Wrote), wrote, "part {parts}");
            }
            // Read this part to make room for the next one in the terminal.
            let mut room = [0; 4096];
            while taken.len() < terminal.written() as usize {
                let read = cli.read_input(&mut room).unwrap();
                assert_ne!(read, 0);
                taken.extend_from_slice(&room[..read]);
            }
            parts += 1;
        }
        assert!(parts > 1);
        assert_eq!(taken, text);
    }

    /// MSG-38. Even if the first read stops short, the terminal must read all the output that was
    /// available when it first tried to write the closing marker. It must leave later output
    /// queued.
    #[tokio::test]
    async fn msg_38_a_later_part_waits_for_all_the_output_ready_at_first() {
        let (mut terminal, mut cli) = opened();
        let end = b"\x1b[201~";
        terminal.tail.extend(end);
        // An earlier write sets an output boundary after the first four bytes.
        terminal.paste = Some(OutputBoundary {
            input: 0,
            before: Some(b"half".len() as u64),
        });
        for (output, read) in [
            (&b"half a frame"[..], Some(&b"half"[..])),
            (b"a later frame", Some(b" a frame")),
            (b"one more", None),
        ] {
            let unread = terminal.queued_output_bytes().unwrap();
            cli.write_output(output).unwrap();
            terminal.wait_for_queued_output(unread + output.len()).await;
            let deadline = Instant::now() + Duration::from_secs(5);
            terminal.permit_tail(true, Some(deadline), end);
            match (next(&mut terminal).await, read) {
                (TerminalEvent::Read, Some(read)) => assert_eq!(terminal.output(), read),
                (TerminalEvent::Wrote, None) => assert!(!terminal.has_tail()),
                _ => panic!("another event at {:?}", output.escape_ascii().to_string()),
            }
        }
    }

    #[tokio::test]
    async fn a_delivery_output_sample_ends_before_newly_arrived_bytes() {
        let (mut terminal, mut cli) = opened();
        cli.write_output(b"already readable").unwrap();
        terminal.sample_ready_delivery_output().unwrap();
        assert!(terminal.delivery_output_pending());
        cli.write_output(b"arrived after the sample").unwrap();
        terminal.sample_ready_delivery_output().unwrap();

        assert!(matches!(next(&mut terminal).await, TerminalEvent::Read));
        assert_eq!(terminal.output(), b"already readable");
        assert!(!terminal.delivery_output_pending());
        terminal.finish_delivery_output();
        assert!(matches!(next(&mut terminal).await, TerminalEvent::Read));
        assert_eq!(terminal.output(), b"arrived after the sample");
    }

    #[tokio::test]
    async fn a_delivery_reads_the_whole_ready_prefix_before_admitting_a_write() {
        let (mut terminal, mut cli) = opened();
        let ready = b"frame\x1b]7501;state=blocked:kind=question\x07";
        cli.write_output(ready).unwrap();
        // An earlier submission already limits the next read to its own output boundary.
        terminal.paste = Some(OutputBoundary {
            input: 0,
            before: Some(b"frame".len() as u64),
        });
        let mut through = None;
        let delivery = DeliveryInput {
            bytes: b"\r",
            read_through: &mut through,
            deadline: Instant::now() + Duration::from_secs(5),
            pastes: false,
        };
        assert!(matches!(
            terminal
                .ready_with_delivery(
                    TerminalWait::ReadAndWrite,
                    Some(DeliveryInput {
                        read_through: &mut *delivery.read_through,
                        ..delivery
                    })
                )
                .await,
            TerminalEvent::Read
        ));
        assert_eq!(terminal.output(), b"frame");
        assert_eq!(*delivery.read_through, Some(ready.len() as u64));

        cli.write_output(b"later frames").unwrap();
        assert!(matches!(
            terminal
                .ready_with_delivery(TerminalWait::ReadAndWrite, Some(delivery))
                .await,
            TerminalEvent::Read
        ));
        assert_eq!(terminal.output(), &ready[b"frame".len()..]);
        assert_eq!(terminal.written(), 0);
    }

    #[tokio::test]
    async fn a_terminal_is_let_go_of_as_its_output_ends() {
        let (mut terminal, mut cli) = opened();
        cli.write_output(b"last words").unwrap();
        terminal.push(b"never read");
        // Darwin's closing slave waits for the master to read its output. A real CLI closes it
        // independently of the daemon, so the reader must be able to run during the close.
        let closing = tokio::task::spawn_blocking(move || drop(cli));
        let mut read = Vec::new();
        loop {
            assert!(terminal.is_open(), "open until its output was read");
            match next(&mut terminal).await {
                TerminalEvent::Read => read.extend_from_slice(terminal.output()),
                TerminalEvent::Closed { .. } => break,
                TerminalEvent::ReadFailed(error) => {
                    panic!("terminal ended with a read error: {error}")
                }
                TerminalEvent::Wrote => {}
                TerminalEvent::DeliveryIssued { .. }
                | TerminalEvent::KeyWriteIssued { .. }
                | TerminalEvent::KeyWriteExpired => unreachable!("no automatic intent"),
                TerminalEvent::WriteFailed(_) => terminal.clear(),
            }
        }
        closing.await.unwrap();
        assert_eq!(read, b"last words");
        assert!(let_go(&terminal));
    }

    #[tokio::test]
    async fn queued_input_goes_on_while_earlier_output_waits_to_be_read() {
        let (mut terminal, mut cli) = opened();
        let waits = tokio::time::timeout(
            Duration::from_millis(10),
            terminal.ready(TerminalWait::ReadAndWrite),
        );
        assert!(waits.await.is_err(), "arm a read before the earlier output");
        let earlier = b"earlier output";
        let newer = b"newer output";
        cli.write_output(earlier).unwrap();
        terminal.wait_for_queued_output(earlier.len()).await;
        terminal.push(b"\r");
        terminal.observe_output_after(1);
        assert!(matches!(next(&mut terminal).await, TerminalEvent::Wrote));
        cli.write_output(newer).unwrap();
        terminal
            .wait_for_queued_output(earlier.len() + newer.len())
            .await;

        terminal.push(b"new input");
        assert!(matches!(next(&mut terminal).await, TerminalEvent::Wrote));
        assert!(matches!(next(&mut terminal).await, TerminalEvent::Read));
        assert_eq!(terminal.output(), earlier);
        assert!(terminal.output_precedes_submission());
        assert!(matches!(next(&mut terminal).await, TerminalEvent::Read));
        assert_eq!(terminal.output(), newer);
        assert!(!terminal.output_precedes_submission());
    }

    /// Issues a tracked Enter in a full pipe, drains it, and leaves the CLI's reply waiting.
    #[cfg(windows)]
    async fn pending_enter() -> (Terminal, TestCli) {
        let (mut terminal, mut cli) = opened();
        let mut input = vec![b'x'; 2 * MAX_WRITE_BYTES];
        *input.last_mut().unwrap() = b'\r';
        terminal.push(&input);
        assert!(matches!(next(&mut terminal).await, TerminalEvent::Wrote));
        assert_eq!(terminal.written(), MAX_WRITE_BYTES as u64);
        terminal.observe_output_after(input.len() as u64);
        let waiting = tokio::time::timeout(
            Duration::from_millis(20),
            terminal.ready(TerminalWait::WriteOnly),
        );
        assert!(waiting.await.is_err(), "the marked write is pending");

        let mut received = vec![0; input.len()];
        let mut read = 0;
        while read < received.len() {
            let n = cli.read_input(&mut received[read..]).unwrap();
            assert!(n > 0);
            read += n;
        }
        assert_eq!(received, input);
        cli.write_output(b"\x1b[H\x1b[2K").unwrap();
        (terminal, cli)
    }

    /// The reply can already be readable when the original write result is collected.
    #[cfg(windows)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_reply_to_a_pending_enter_is_after_that_write() {
        let (mut terminal, _cli) = pending_enter().await;
        let completion = tokio::time::timeout(
            Duration::from_secs(5),
            terminal.ready(TerminalWait::WriteOnly),
        )
        .await
        .expect("the CLI took the tracked Enter");
        assert!(matches!(completion, TerminalEvent::Wrote));
        assert!(matches!(next(&mut terminal).await, TerminalEvent::Read));
        assert_eq!(terminal.output(), b"\x1b[H\x1b[2K");
        assert!(!terminal.output_precedes_submission());
    }

    #[cfg(windows)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pending_enter_can_be_confirmed_before_collecting_its_write() {
        let (mut terminal, _cli) = pending_enter().await;
        tokio::time::timeout(Duration::from_secs(5), async {
            while terminal.read_now().is_none() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("the reply is readable without collecting the write");
        assert_eq!(terminal.written(), MAX_WRITE_BYTES as u64);
        assert_eq!(terminal.output(), b"\x1b[H\x1b[2K");
        assert!(
            terminal
                .submission_issued_before(2 * MAX_WRITE_BYTES as u64, terminal.output_position())
        );
        assert!(matches!(next(&mut terminal).await, TerminalEvent::Wrote));
    }

    /// A write waits while the CLI reads nothing. What the CLI read before it closed was written.
    #[cfg(windows)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_write_that_is_done_counts_before_the_output_s_end() {
        for _ in 0..20 {
            let (mut terminal, mut cli) = opened();
            // The terminal holds the first of two writes while the CLI reads nothing.
            terminal.push(&[b'x'; 2 * MAX_WRITE_BYTES]);
            assert!(matches!(next(&mut terminal).await, TerminalEvent::Wrote));
            let waits = tokio::time::timeout(
                Duration::from_millis(20),
                terminal.ready(TerminalWait::ReadAndWrite),
            );
            assert!(waits.await.is_err(), "the second write waits");
            let mut left = 2 * MAX_WRITE_BYTES;
            let mut input = vec![0; MAX_WRITE_BYTES];
            while left > 0 {
                left -= cli.read_input(&mut input).unwrap();
            }
            drop(cli);
            // Both the write and the output's end are there.
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert!(matches!(next(&mut terminal).await, TerminalEvent::Wrote));
            assert_eq!(terminal.written(), 2 * MAX_WRITE_BYTES as u64);
            assert!(matches!(
                next(&mut terminal).await,
                TerminalEvent::Closed { .. }
            ));
            assert!(let_go(&terminal));
        }
    }

    #[tokio::test]
    async fn a_read_that_does_not_wait_lets_go_of_an_ended_terminal() {
        let (mut terminal, mut cli) = opened();
        cli.write_output(b"last words").unwrap();
        let closing = tokio::task::spawn_blocking(move || drop(cli));
        let mut read = Vec::new();
        let ended = async {
            while terminal.is_open() {
                if terminal.read_now().is_some() {
                    read.extend_from_slice(terminal.output());
                }
                tokio::task::yield_now().await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), ended)
            .await
            .expect("let go of at its end");
        closing.await.unwrap();
        assert_eq!(read, b"last words");
        assert!(let_go(&terminal));
    }
}
