use std::time::Duration;

use facade_screen::Screen;

use crate::grok_editor::{Editor, Operation, ResultKind};

use facade_base::model::message::{DeliveryFailure, TextWritten};
use facade_base::model::terminal::InputState;
use tokio::time::Instant;

use super::{
    Batch, DeliveryPhase, DeliveryWrite, InputObservation, Modes, READ_INTERVAL, Step, Typist,
};
use super::{Cleanup, numbers};
use crate::agent::SLOWEST_DRAW;
use crate::messages::Outcome;

pub(in crate::agent) use facade_rules::GrokEditorPalette as Palette;

/// Each key follows the previous frame. Enter can only select the verified palette action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::agent) enum Key {
    Open,
    Search,
    Select,
    Close,
}

impl Key {
    pub(super) fn bytes(self) -> &'static [u8] {
        match self {
            Self::Open => b"\x10",
            Self::Search => Palette::QUERY.as_bytes(),
            Self::Select => b"\r",
            Self::Close => b"\x1b",
        }
    }
}

pub(super) struct Attempt {
    pub(super) editor: Editor,
    pub(super) operation: Operation,
    pub(super) key: Option<Key>,
    pub(super) ticket: u64,
    pub(super) offered: bool,
    pub(super) cancelled: bool,
    pub(super) cleanup_until: Option<Instant>,
    issued_at: Option<Instant>,
}

impl Attempt {
    pub(super) fn new(editor: &Editor, operation: Operation) -> Self {
        Self {
            editor: editor.clone(),
            operation,
            key: Some(Key::Open),
            ticket: facade_base::random_u64(),
            offered: false,
            cancelled: false,
            cleanup_until: None,
            issued_at: None,
        }
    }

    pub(super) fn issued(&mut self, key: Key) {
        self.issued_at = Some(Instant::now());
        debug_assert_eq!(self.key, Some(key));
        self.key = match key {
            Key::Open => Some(Key::Search),
            Key::Search => Some(Key::Select),
            Key::Select | Key::Close => None,
        };
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        if self.offered {
            self.editor.revoke(self.ticket, self.key.is_none());
        }
    }
}

impl Typist {
    pub(in crate::agent) fn set_grok_editor(&mut self, editor: Option<Editor>) {
        self.grok_editor = editor;
    }

    pub(in crate::agent) fn grok_palette(&self, screen: &Screen) -> Palette {
        if self.grok_editor.is_some() && (!self.inbox.is_empty() || self.batch.is_some()) {
            Palette::read(screen)
        } else {
            Palette::Closed
        }
    }

    /// Revokes a request before the person's keys reach Grok (MSG-39).
    pub(in crate::agent) fn interrupt_editor(&mut self) -> bool {
        let Some(attempt) = self
            .batch
            .as_mut()
            .and_then(|batch| batch.editor_attempt.as_mut())
        else {
            return false;
        };
        if attempt.offered {
            crate::blocking_in_place(|| {
                attempt.editor.revoke(attempt.ticket, attempt.key.is_none())
            });
        }
        attempt.cancelled = true;
        true
    }

    pub(super) fn editor_key(&mut self, batch: Batch, key: Key, now: Instant) -> Step {
        let deadline = Self::editor_deadline(&batch);
        self.batch = Some(batch);
        Step::delivery(
            key.bytes().to_vec(),
            DeliveryWrite::GrokEditor(key),
            Some((now + READ_INTERVAL).min(deadline)),
        )
    }

    pub(super) fn check_grok_editor(
        &mut self,
        mut batch: Batch,
        now: Instant,
        modes: Modes,
        may_write: bool,
        paused: Option<Instant>,
        seen: InputObservation<'_>,
    ) -> Step {
        let deadline = Self::editor_deadline(&batch);
        let mut attempt = batch.editor_attempt.take().expect("an editor attempt");
        let palette = modes.grok_palette;
        let allowed = may_write && paused.is_none() && seen.native_wait.is_none();
        let state = seen.current.info.state;
        if attempt.cancelled || now >= deadline {
            return self.fail_editor(
                &batch,
                &attempt,
                if attempt.cancelled {
                    DeliveryFailure::InputDraft
                } else {
                    DeliveryFailure::Timeout
                },
            );
        }
        if attempt.key == Some(Key::Select)
            && palette == Palette::NoEditor
            && attempt
                .issued_at
                .is_some_and(|at| now >= at + Duration::from_millis(150))
        {
            attempt.key = Some(Key::Close);
        }

        if let Some(key) = attempt.key {
            let ready = allowed
                && match key {
                    Key::Open => {
                        palette == Palette::Closed
                            && match attempt.operation {
                                Operation::Import => state == InputState::Usable,
                                Operation::ReadBack | Operation::Erase => {
                                    state == InputState::Draft
                                }
                            }
                    }
                    Key::Search => palette == Palette::Empty,
                    Key::Select => palette == Palette::Editor,
                    Key::Close => palette == Palette::NoEditor,
                };
            if ready {
                if key == Key::Select && !attempt.offered {
                    let request = crate::blocking_in_place(|| {
                        attempt.editor.offer(
                            attempt.ticket,
                            attempt.operation,
                            &batch.draft.paste.text,
                            deadline.duration_since(now),
                        )
                    });
                    if request.is_err() {
                        return self.fail_editor(&batch, &attempt, DeliveryFailure::InputDraft);
                    }
                    attempt.offered = true;
                }
                batch.editor_attempt = Some(attempt);
                return self.editor_key(batch, key, now);
            }
            if key == Key::Select && attempt.offered {
                crate::blocking_in_place(|| {
                    attempt.editor.revoke(attempt.ticket, attempt.key.is_none())
                });
                attempt.offered = false;
            }
        } else if palette == Palette::Closed
            && matches!(state, InputState::Draft | InputState::Usable)
        {
            if !attempt.offered {
                self.grok_editor = None;
                self.batch = Some(batch);
                return Step::wait(Some(now));
            }
            let result = crate::blocking_in_place(|| attempt.editor.take_result(attempt.ticket));
            match result {
                Ok(Some(ResultKind::Imported)) if attempt.operation == Operation::Import => {
                    batch.written_by_editor = true;
                    batch.phase = DeliveryPhase::Draft;
                    batch.editor_attempt = Some(Attempt::new(&attempt.editor, Operation::ReadBack));
                    self.batch = Some(batch);
                    return Step::wait(Some(now));
                }
                Ok(Some(ResultKind::Exact(proof))) if attempt.operation == Operation::ReadBack => {
                    if let Some(draft) = proof.projection(&batch.draft.paste.text) {
                        batch.draft.paste.text = draft.into_owned();
                        batch.draft.verified_by_editor = true;
                        batch.draft.hold_until = now;
                        batch.draft.stable = None;
                        self.batch = Some(batch);
                        return Step::wait(Some(now));
                    }
                    return self.fail_editor(&batch, &attempt, DeliveryFailure::InputDraft);
                }
                Ok(Some(ResultKind::Erased)) if attempt.operation == Operation::Erase => {
                    return self.after_batch();
                }
                Ok(None) => {}
                Ok(Some(_)) | Err(_)
                    if attempt.operation == Operation::ReadBack && !batch.written_by_editor =>
                {
                    self.batch = Some(batch);
                    return Step::wait(Some(now));
                }
                Ok(Some(_)) | Err(_) => {
                    return self.fail_editor(&batch, &attempt, DeliveryFailure::InputDraft);
                }
            }
        }

        batch.editor_attempt = Some(attempt);
        self.batch = Some(batch);
        Step::wait(Some((now + READ_INTERVAL).min(deadline)))
    }

    pub(super) fn editor_deadline(batch: &Batch) -> Instant {
        batch
            .editor_attempt
            .as_ref()
            .and_then(|attempt| attempt.cleanup_until)
            .or_else(|| batch.deadline())
            .expect("a delivery waiting for its editor")
    }

    pub(super) fn erase_editor_draft(
        &mut self,
        mut batch: Batch,
        editor: &Editor,
        now: Instant,
    ) -> Step {
        if !self
            .deliveries
            .settle(&numbers(&batch.messages), Self::uncleared(false))
        {
            self.batch = Some(batch);
            return Step::wait(Some(now + READ_INTERVAL));
        }
        let until = now + SLOWEST_DRAW;
        let mut attempt = Attempt::new(editor, Operation::Erase);
        attempt.cleanup_until = Some(until);
        batch.editor_attempt = Some(attempt);
        batch.phase = DeliveryPhase::Clearing(Cleanup {
            report: None,
            queued_after: None,
            replace_until: None,
        });
        self.editor_key(batch, Key::Open, now)
    }

    pub(super) fn fail_editor(
        &mut self,
        batch: &Batch,
        attempt: &Attempt,
        reason: DeliveryFailure,
    ) -> Step {
        if attempt.operation == Operation::Erase {
            return self.after_batch();
        }
        let text_written = if batch.written_by_editor || attempt.operation == Operation::ReadBack {
            TextWritten::Full
        } else if attempt.offered && attempt.key.is_none() {
            TextWritten::Unknown
        } else {
            TextWritten::None
        };
        self.settle_delivery(
            &batch.messages,
            Outcome::Withdrawn {
                reason,
                text_written,
                enter_written: Some(false),
            },
        )
    }
}
