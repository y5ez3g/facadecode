//! MSG-29, MSG-33–37. A message goes into the input box: its symbol first, the rest once the
//! symbol showed in an empty box, then one Enter once the paste showed and the box stood still.
//! Only a receipt advances a delivery to its next write.

use facade_kernel::interface::input_box::{
    self, Content, Landing, Shape, new_symbol, plain_landing, text_on_other_rows,
};
use facade_kernel::interface::reading::{Frame, Ready, before_typing};

use super::*;

/// The message's symbol, which goes first, and the rest of it.
pub(super) fn split(text: &str) -> (&str, &str) {
    text.split_at(text.chars().next().map_or(0, char::len_utf8))
}

/// What the input showed when the typist last read it. A message that never went in reports it
/// at its deadline (MSG-54).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Seen {
    /// No box was found, or none was read yet.
    #[default]
    Unknown,
    Empty,
    Text,
    Dialog,
}

impl Seen {
    pub(super) fn reason(self) -> DeliveryFailure {
        match self {
            Seen::Unknown => DeliveryFailure::InputUnknown,
            Seen::Empty => DeliveryFailure::Timeout,
            Seen::Text => DeliveryFailure::InputDraft,
            Seen::Dialog => DeliveryFailure::InputInteraction,
        }
    }
}

/// MSG-33. What the rows the typist watches showed in the last 200 ms, and when it last wrote.
#[derive(Default)]
pub(super) struct Watch {
    /// What they show now comes last.
    shown: Vec<Shown>,
    pub(super) wrote: Option<Instant>,
    /// Whether a dialog or native wait has occurred since the typist last read the watched rows.
    asked: bool,
    /// Whether the typist wrote what the CLI's driver asks for before a message, and every frame
    /// since has shown that the driver still asks.
    pub(super) first_written: bool,
}

struct Shown {
    /// The last frame that showed them.
    view: Arc<Frame>,
    rows: Vec<(usize, String)>,
    from: Instant,
    until: Instant,
    /// Since when the rows have been still.
    since: Instant,
    /// When a read of the CLI's output changed the rows to these, and which change that was.
    changed: Instant,
    change: u64,
}

impl Watch {
    fn now(&self) -> Option<&Shown> {
        self.shown.last()
    }

    fn view(&self) -> Option<&Frame> {
        self.now().map(|shown| shown.view.as_ref())
    }

    /// When the rows will have been still for 200 ms, which count from the typist's last write.
    fn quiet_at(&self) -> Option<Instant> {
        let since = self.now().map(|now| now.since);
        since.max(self.wrote).map(|since| since + QUIET)
    }

    /// Records what the watched rows show starting at `at`. A read can end midway through a redraw.
    /// When the previous contents return, keep the original start time if the rows differed for
    /// less than 100 ms in total during the last 200 ms. The strict cutoff prevents both the
    /// partial frame and the complete frame from counting as still.
    fn show(&mut self, view: Arc<Frame>, rows: Vec<(usize, String)>, at: Instant, change: u64) {
        if self.asked {
            self.shown.clear();
        }
        if let Some(last) = self.shown.last_mut() {
            last.until = at;
        }
        self.shown.retain(|shown| at < shown.until + QUIET);
        let mut now = Shown {
            view,
            rows,
            from: at,
            until: at,
            since: at,
            changed: at,
            change,
        };
        let mut other = Duration::ZERO;
        for shown in self.shown.iter().rev() {
            if shown.rows == now.rows {
                (now.since, now.changed, now.change) = (shown.from, shown.changed, shown.change);
                continue;
            }
            other += shown.until - shown.from;
            if other >= QUIET / 2 {
                break;
            }
        }
        self.shown.push(now);
    }
}

/// One delivery's writes and what the screen showed of them.
#[derive(Default)]
pub(super) struct Posting {
    /// The screen when the symbol was written, or the last whole one before it.
    before: Option<Arc<Frame>>,
    pub(super) before_line: Option<Arc<Hint>>,
    /// Where the symbol showed, once a Backspace went to take it back.
    pub(super) taken_back: Option<(usize, usize)>,
    /// Whether the symbol landed beside text, a prerequisite for another probe (MSG-33).
    beside_text: bool,
    /// The box the symbol showed in empty, which the rest of the message goes into.
    learned: Option<Shape>,
    /// MSG-35. What that box showed before the symbol.
    hint: Option<String>,
    /// MSG-30, MSG-37. A question showed while some of the text was still to go: none of it goes.
    pub(super) stopped: bool,
    /// How many changes of the watched rows had been read when the rest of the message went: a
    /// change read after that shows the paste.
    pub(super) body_changes: Option<u64>,
    /// Whether the box showed without the message when Enter was due: the message left it with no
    /// Enter of ours, and it gets none (MSG-36).
    emptied: bool,
    /// Whether the CLI reported work when Enter went: only a new report confirms (MSG-35).
    was_working: bool,
}

impl Typist {
    /// MSG-33. The rows whose stillness the next decision waits for: the box, or the cursor's row
    /// where no box shows; after the symbol, its row and the box; after the paste, the box the
    /// symbol showed in, or every row above the end of the paste where the box's top left the
    /// screen. The rows right above and below a box are not watched: a CLI can animate them.
    fn watched(&self, view: &Frame) -> Vec<usize> {
        let cursor = view.cursor.1;
        let rows_of =
            |shape: Option<&Shape>| Some(shape?.find(view)?.rows().collect::<Vec<usize>>());
        let Some(batch) = self.batch.as_ref().filter(|batch| {
            matches!(
                batch.phase,
                DeliveryPhase::Draft | DeliveryPhase::Submitting { .. }
            )
        }) else {
            return rows_of(self.stored.as_ref()).unwrap_or_else(|| vec![cursor]);
        };
        let posting = &batch.posting;
        if posting.learned.is_some() {
            return rows_of(posting.learned.as_ref()).unwrap_or_else(|| (0..=cursor).collect());
        }
        let symbol = posting.taken_back.map(|(row, _)| row).or_else(|| {
            let before = posting.before.as_ref()?;
            new_symbol(before, view, split(&batch.text).0).map(|(row, _)| row)
        });
        let mut rows = rows_of(self.stored.as_ref()).unwrap_or_default();
        let symbol = symbol.unwrap_or(cursor);
        if !rows.contains(&symbol) {
            rows.push(symbol);
        }
        rows
    }

    fn watched_rows(&self, view: &Frame) -> Vec<(usize, String)> {
        self.watched(view)
            .into_iter()
            .map(|row| (row, view.line(row).to_owned()))
            .collect()
    }

    /// MSG-33. On the first read, count quiet time from the last output.
    pub(in crate::runtime::agent) fn observe_view(
        &mut self,
        view: Arc<Frame>,
        now: Instant,
        drawn: Instant,
    ) {
        // MSG-33. The sidebar is outside both the draft and the rows watched for quiet.
        let view = view.input_pane().map(Arc::new).unwrap_or(view);
        self.watch.first_written =
            self.watch.first_written && matches!(self.ready(&view), Ready::After(_));
        let rows = self.watched_rows(&view);
        if let Some(last) = self.watch.shown.last_mut()
            && last.rows == rows
        {
            last.view = view;
        } else {
            let at = if self.watch.now().is_none() {
                drawn.min(now)
            } else {
                now
            };
            self.changes += 1;
            self.watch.show(view, rows, at, self.changes);
        }
        self.watch.asked = false;
        self.frames += 1;
    }

    /// MSG-33. Records that a dialog or native wait interrupted the last interval between reads. If
    /// the watched rows change, time before the interruption no longer counts toward the 200 ms of
    /// stillness, however brief the interruption was.
    pub(in crate::runtime::agent) fn question_showed(&mut self) {
        self.watch.asked = true;
    }

    /// The typist's own write changed which rows it watches: what they show now is no change.
    pub(super) fn rewatch(&mut self) {
        if let Some(mut last) = self.watch.shown.pop() {
            last.rows = self.watched_rows(&last.view);
            self.watch.shown.clear();
            self.watch.shown.push(last);
        }
    }

    /// MSG-33. During a partial redraw, the cursor row and all rows below it can be blank.
    /// In that case, prefer the most recent retained frame that showed text there.
    fn whole_view(&self) -> Option<Arc<Frame>> {
        let whole = self.watch.shown.iter().rev().find(|shown| {
            let view = &shown.view;
            (view.cursor.1..view.rows.len()).any(|row| !view.line(row).trim().is_empty())
        });
        Some(whole.or_else(|| self.watch.now())?.view.clone())
    }

    /// MSG-33. What the CLI's driver answers before a message goes over `view`.
    fn ready(&self, view: &Frame) -> Ready {
        self.cli.map_or(Ready::Yes, |cli| before_typing(cli, view))
    }

    /// Whether the typist has a frame to read the input by.
    pub(in crate::runtime::agent) fn has_view(&self) -> bool {
        self.watch.now().is_some()
    }

    /// When the watched rows will have been still for 200 ms.
    #[cfg(test)]
    pub(in crate::runtime::agent) fn quiet_at(&self) -> Option<Instant> {
        self.watch.quiet_at()
    }

    /// The typist reads no input: what it saw last does not count for the next message.
    pub(in crate::runtime::agent) fn forget_view(&mut self) {
        self.watch = Watch::default();
    }

    /// MSG-29, MSG-33. Wait until the CLI is ready, the input box has settled and the
    /// person has paused typing. If the probe appeared beside a draft, retry only after
    /// that same box clears. If the stored box reads as empty, the typist can type the
    /// symbol directly.
    pub(super) fn begin(
        &mut self,
        now: Instant,
        seen: &InputObservation,
        retracted: Option<&Retracted>,
    ) -> Result<(), Option<Instant>> {
        if seen.waiting() {
            self.seen = Seen::Dialog;
            return Err(None);
        }
        let shown = self.watch.now().ok_or(None)?;
        let view = &shown.view;
        let emptied = retracted.is_some_and(|symbol| {
            symbol
                .beside_text
                .as_ref()
                .is_some_and(|before| self.emptied(before, view, symbol.before_line.as_deref()))
        });
        // Keep the previous reading until the watched rows change. If the draft disappeared while
        // the typist was taking the symbol back, no further change is needed.
        let unchanged = !emptied && retracted.is_some_and(|symbol| shown.changed <= symbol.at);
        let content = self.content(view);
        // MSG-54. The deadline reports what the box showed last, whatever held the message.
        if !unchanged {
            match content {
                Some(Content::Empty) => self.seen = Seen::Empty,
                Some(Content::Text) => self.seen = Seen::Text,
                _ if emptied => self.seen = Seen::Empty,
                // A landing beside text stays what the typist knows until the box shows again.
                _ if self.seen == Seen::Text => {}
                _ => self.seen = Seen::Unknown,
            }
        }
        if let Some(at) = seen
            .person_key
            .map(|key| key + crate::runtime::agent::SLOWEST_DRAW)
            .filter(|at| now < *at)
        {
            return Err(Some(at));
        }
        if let Some(at) = self.watch.quiet_at().filter(|at| now < *at) {
            return Err(Some(at));
        }
        if unchanged {
            return Err(None);
        }
        match content {
            Some(Content::Empty) => Ok(()),
            Some(Content::MaybeHint) | None if retracted.is_none() || emptied => Ok(()),
            _ => Err(None),
        }
    }

    /// Returns the result of `Shape::content` if `view` shows the stored box. Otherwise, returns
    /// `Some(Content::Text)` if the cursor is visible and `text_on_other_rows` finds draft text in
    /// the same box. Returns `None` if neither check determines what the box holds.
    fn content(&self, view: &Frame) -> Option<Content> {
        let stored = self.stored.as_ref();
        let shown = stored.and_then(|shape| Some(shape.content(view, &shape.find(view)?)));
        shown.or_else(|| {
            let (column, row) = view.cursor;
            (view.cursor_visible && text_on_other_rows(view, (row, column)))
                .then_some(Content::Text)
        })
    }

    /// MSG-33. Checks whether the box reads empty in `view` but did not in `before`, the frame just
    /// before the typist wrote the symbol. The stored box can show that the draft is gone even when
    /// the cursor is outside it.
    fn emptied(&self, before: &Frame, view: &Frame, hint: Option<&Hint>) -> bool {
        let reads_empty = |view: &Frame| self.content(view) == Some(Content::Empty);
        input_box::emptied(before, view, hint) || (reads_empty(view) && !reads_empty(before))
    }

    /// MSG-35. A report already in the PTY at the write belongs to the preceding turn, even if it
    /// is read after Enter.
    pub(in crate::runtime::agent) fn before_enter(&mut self, working: bool) {
        if let Some(batch) = &mut self.batch
            && matches!(batch.phase, DeliveryPhase::Submitting { .. })
        {
            batch.posting.was_working = working;
        }
    }

    /// Settles the batch as failed with what it wrote. What it typed stays in the input.
    fn fail_batch(
        &mut self,
        mut batch: Batch,
        reason: DeliveryFailure,
        text_written: TextWritten,
    ) -> Step {
        let outcome = batch.outcome(Outcome::Failed {
            reason,
            text_written,
            enter_written: Some(batch.enter_written),
        });
        let step = self.settle_delivery(&batch.messages, outcome);
        batch.messages.clear();
        batch.phase = DeliveryPhase::Failed;
        self.batch = Some(batch);
        step
    }

    pub(super) fn wait_for(&mut self, batch: Batch, at: Instant) -> Step {
        self.batch = Some(batch);
        Step::wait(Some(at))
    }

    pub(super) fn post(
        &mut self,
        mut batch: Batch,
        now: Instant,
        modes: Modes,
        allowed: bool,
        seen: &InputObservation,
    ) -> Step {
        let deadline = batch.paste_deadline;
        // Keep a crash test between the paste and its outcome.
        #[cfg(debug_assertions)]
        if batch.posting.body_changes.is_some()
            && !batch.enter_written
            && now < deadline
            && facade_base::test_points::failing_for_test("hold-message-enter")
        {
            return self.wait_for(batch, (now + READ_INTERVAL).min(deadline));
        }
        match batch.phase {
            DeliveryPhase::AwaitingPaste => {
                // MSG-29, MSG-33. A draft, dialog or keystroke can block delivery after the
                // reservation. Recheck the input until the terminal accepts the symbol.
                let message = batch.messages.first().expect("a reserved message");
                let fits = self.begin(now, seen, message.retracted.as_ref());
                if now >= deadline {
                    let reason = self.seen.reason();
                    return self.expire_reserved_paste(batch, now, reason);
                }
                if fits.is_err() {
                    if self.give_back(batch) {
                        return self.after_batch();
                    }
                    return Step::wait(Some(deadline.min(now + READ_INTERVAL)));
                }
                // MSG-42. During takeover only the reservation can go back to the next daemon.
                if !allowed || self.paste_held {
                    return self.wait_for(batch, deadline.min(now + READ_INTERVAL));
                }
                let before = self.whole_view();
                match before
                    .as_deref()
                    .map_or(Ready::Yes, |view| self.ready(view))
                {
                    Ready::Yes => {}
                    Ready::After(first) if !self.watch.first_written => {
                        self.batch = Some(batch);
                        return Step::delivery(first.into(), DeliveryWrite::First, Some(deadline));
                    }
                    Ready::NotYet | Ready::After(_) => {
                        return self.wait_for(batch, deadline.min(now + READ_INTERVAL));
                    }
                }
                batch.trace("c1.typist.header", 0);
                batch.posting.before = before;
                let bytes = self.encoded(TypedInput::Paste(split(&batch.text).0), modes);
                self.batch = Some(batch);
                Step::delivery(bytes, DeliveryWrite::Paste, Some(deadline))
            }
            // MSG-30. Stop writing the message if a question appears after the symbol, even if the
            // typist has retracted the symbol or the question disappears within the same read.
            DeliveryPhase::Draft
                if batch.posting.body_changes.is_none()
                    && (seen.waiting()
                        || batch.evidence == DeliveryEvidence::InteractionAfterWrite) =>
            {
                self.fail_batch(
                    batch,
                    DeliveryFailure::InteractionAfterWrite,
                    TextWritten::Partial,
                )
            }
            DeliveryPhase::Draft if batch.posting.taken_back.is_some() => {
                self.take_back(batch, now, deadline)
            }
            DeliveryPhase::Draft if batch.posting.body_changes.is_none() => {
                self.land(batch, now, deadline, allowed)
            }
            DeliveryPhase::Draft => self.submit(batch, now, deadline, allowed, seen),
            DeliveryPhase::Submitting { frames } => self.confirm(batch, now, frames, seen),
            DeliveryPhase::Failed => unreachable!("a failed delivery cannot post"),
        }
    }

    /// MSG-33. Wait for 200 ms of quiet so the screen can show where the symbol landed. Paste the
    /// body only if the symbol landed alone in an empty box. Retract a misplaced symbol and never
    /// retry a symbol that did not appear.
    fn land(&mut self, mut batch: Batch, now: Instant, deadline: Instant, allowed: bool) -> Step {
        if now >= deadline || batch.edited {
            return self.fail_batch(
                batch,
                DeliveryFailure::SubmissionUnconfirmed,
                TextWritten::Partial,
            );
        }
        let (header, body) = split(&batch.text);
        let spot = batch
            .posting
            .before
            .as_ref()
            .zip(self.watch.view())
            .and_then(|(before, view)| {
                new_symbol(before, view, header).map(|spot| (before, view, spot))
            });
        let Some((before, view, spot)) = spot else {
            return self.wait_for(batch, deadline);
        };
        if let Some(at) = self.watch.quiet_at().filter(|at| now < *at) {
            return self.wait_for(batch, at.min(deadline));
        }
        // MSG-33. A stored box that shows decides alone: a symbol outside it goes back. The rows
        // beside the symbol decide only where no box was stored or the stored one does not show.
        let shown = self
            .stored
            .as_ref()
            .filter(|shape| shape.find(view).is_some());
        let landing = match shown {
            Some(shape) => shape.landing(view, spot),
            None => plain_landing(before, view, spot, self.stored.is_some()),
        };
        if !allowed {
            return self.wait_for(batch, deadline.min(now + READ_INTERVAL));
        }
        if landing == Landing::Empty {
            let shape = Shape::learn(view, spot.0, spot.1);
            batch.posting.hint = shape.hint(before);
            batch.posting.learned = Some(shape);
            let bytes = self.encoded(TypedInput::Body(body), Modes::default());
            self.batch = Some(batch);
            return Step::delivery(bytes, DeliveryWrite::Body, Some(deadline));
        }
        // MSG-29, MSG-33. Text beside the symbol, or the symbol outside a box: take it back.
        batch.posting.beside_text = landing == Landing::Text;
        self.seen = if batch.posting.beside_text {
            Seen::Text
        } else {
            Seen::Unknown
        };
        let bytes = self.encoded(TypedInput::Retract, Modes::default());
        self.batch = Some(batch);
        Step::delivery(bytes, DeliveryWrite::Retract(spot), Some(deadline))
    }

    /// MSG-33. After Backspace, wait for the symbol to disappear and the input to
    /// settle. The previous row can return, or the person can clear the draft.
    fn take_back(&mut self, batch: Batch, now: Instant, deadline: Instant) -> Step {
        let (row, _) = batch.posting.taken_back.expect("a symbol taken back");
        let (header, _) = split(&batch.text);
        let gone = batch
            .posting
            .before
            .as_ref()
            .zip(self.watch.view())
            .is_some_and(|(before, view)| {
                input_box::restored(before, view, row, header)
                    || (batch.posting.beside_text
                        && new_symbol(before, view, header).is_none()
                        && self.emptied(before, view, batch.posting.before_line.as_deref()))
            });
        let quiet = self.watch.quiet_at().filter(|_| gone);
        if quiet.is_some_and(|at| now >= at) {
            let mut messages = batch.messages;
            let message = messages.first_mut().expect("a reserved message");
            if self.deliveries.give_back(message.number) {
                message.retracted = Some(Retracted {
                    at: now,
                    beside_text: batch.posting.before.filter(|_| batch.posting.beside_text),
                    before_line: batch.posting.before_line,
                });
                self.inbox.extend(messages);
                // The box's rows are watched from here, as they show now.
                self.rewatch();
                return self.after_batch();
            }
            let outcome = Outcome::untyped(self.seen.reason());
            return self.settle_delivery(&messages, outcome);
        }
        if now >= deadline {
            let reason = self.seen.reason();
            return self.fail_batch(batch, reason, TextWritten::Partial);
        }
        self.wait_for(batch, quiet.map_or(deadline, |at| at.min(deadline)))
    }

    /// MSG-34, MSG-36. A folded paste can hide the message. Wait for the rows to change and settle
    /// and allow time for console input records (MSG-55). A CLI whose rule asks for a longer wait
    /// gets it from the same change. If the box has cleared, Enter could submit the person's text
    /// or accept a hint.
    fn submit(
        &mut self,
        batch: Batch,
        now: Instant,
        deadline: Instant,
        allowed: bool,
        seen: &InputObservation,
    ) -> Step {
        // MSG-39. A person taking over editing stops automatic submission.
        if now >= deadline || batch.edited {
            return self.fail_batch(
                batch,
                DeliveryFailure::SubmissionUnconfirmed,
                TextWritten::Full,
            );
        }
        let shown = batch
            .posting
            .body_changes
            .zip(self.watch.now())
            .is_some_and(|(changes, now)| now.change > changes);
        let typed = batch.began + console_time(self.typing, &batch.text);
        let own = self.paste_rule().map_or(QUIET, typing::settle_time);
        let longer = own.saturating_sub(QUIET);
        let ready = self
            .watch
            .quiet_at()
            .map(|quiet| (quiet + longer).max(typed));
        if !shown || seen.waiting() || !allowed {
            return self.wait_for(batch, deadline.min(now + READ_INTERVAL));
        }
        if let Some(at) = ready.filter(|at| now < *at) {
            return self.wait_for(batch, at.min(deadline));
        }
        let mut batch = batch;
        if self.without_message(&batch) {
            batch.posting.emptied = true;
        }
        // MSG-39. A key of the person's in the box shows there beside the message.
        if batch.posting.emptied || seen.box_decides && !self.shows_alone(&batch) {
            return self.wait_for(batch, deadline);
        }
        facade_base::test_points::pause_for_test("before-message-enter");
        batch.posting.was_working = self.native_working;
        self.send_submission(batch)
    }

    /// MSG-35, MSG-36. Check only the box where the first symbol appeared. An earlier message
    /// elsewhere on the screen must not affect this delivery.
    fn without_message(&self, batch: &Batch) -> bool {
        let posting = &batch.posting;
        posting
            .learned
            .as_ref()
            .zip(self.watch.view())
            .is_some_and(|(shape, view)| shape.cleared(view, &batch.text, posting.hint.as_deref()))
    }

    /// MSG-39. Whether the box shows the whole message and nothing else. A folded paste, or a box
    /// with room for a part of the message, does not show that.
    fn shows_alone(&self, batch: &Batch) -> bool {
        batch
            .posting
            .learned
            .as_ref()
            .zip(self.watch.view())
            .is_some_and(|(shape, view)| shape.holds_only(view, &batch.text))
    }

    /// MSG-35. Work already in progress at Enter cannot confirm this delivery. A later frame
    /// showing the box cleared can confirm it independently. The box is then stored for the next
    /// message.
    fn confirm(
        &mut self,
        mut batch: Batch,
        now: Instant,
        entered_frames: u64,
        seen: &InputObservation,
    ) -> Step {
        let deadline = batch.paste_deadline;
        if seen.waiting() {
            batch.evidence = DeliveryEvidence::InteractionAfterWrite;
        }
        let reported = !batch.posting.was_working && self.native_working;
        let cleared = self.frames > entered_frames && self.without_message(&batch);
        if reported || cleared {
            batch.trace("c1.typist.confirm", u64::from(cleared));
            if batch.evidence == DeliveryEvidence::Pending {
                self.stored.clone_from(&batch.posting.learned);
            }
            let outcome = batch.outcome(Outcome::Typed);
            return self.settle_delivery(&batch.messages, outcome);
        }
        if now >= deadline {
            return self.fail_batch(
                batch,
                DeliveryFailure::SubmissionUnconfirmed,
                TextWritten::Full,
            );
        }
        self.wait_for(batch, deadline)
    }
}
