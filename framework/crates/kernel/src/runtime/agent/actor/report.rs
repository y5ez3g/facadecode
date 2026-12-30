//! Records the agent's state and publishes changes.

use facade_base::model::agent::{ManagedAgentState, StateReason, WaitKind};
use facade_base::model::terminal::InputState;
use facade_base::process::{self, ProcessState};
use facade_kernel::interface::reading;
use facade_screen::ParsedOutput;
use tokio::time::Instant;

use super::{Actor, SCREEN_STATUS_DELAY, log};
use crate::runtime::agent::Trouble;
use crate::runtime::agent::state::Viewing;

impl Actor {
    /// Shows viewers the CLI's window title in its driver's words for the last recorded state. While
    /// a frame is being drawn the title stays: the status read after the frame records a state again.
    fn show_title(&mut self) {
        let drawing = self
            .screen()
            .screen()
            .synchronized_update_deadline()
            .is_some();
        let Some(cli) = self.cli.filter(|_| !drawing) else {
            return;
        };
        let (state, second) = (self.title_state, self.title_second);
        let words = move |title: &str| reading::window_title(cli, title, state?, second);
        let viewer_output = self.screen_mut().word_title(Box::new(words));
        if !viewer_output.is_empty() {
            self.viewers.show(&ParsedOutput {
                viewer_output,
                ..ParsedOutput::default()
            });
            self.wake_behind_viewers();
        }
    }

    pub(super) fn advance_title(&mut self) {
        self.title_at = None;
        self.title_second += 1;
        self.show_title();
    }

    /// Reads the first usable startup frame once the input is ready (START-42).
    fn read_initial_screen_status(&mut self) {
        if self.before_input_box
            && self.screen_status_at.is_some()
            && !self.quiet
            && !self.ended()
            && self.state.can_read_initial_screen(Instant::now())
            && !self.readiness.is_under_way()
            && !self.input_gate.blocks_delivery()
            && self.screen().screen().output_frame_complete()
            && self.read_screen_input().info.state == InputState::Usable
        {
            self.read_screen_status();
            // START-44. An ordinary screen can accept keys before it tells us
            // the session has started. Keep the startup status check armed.
            if self.state.can_read_initial_screen(Instant::now()) {
                self.screen_status_at = Some(Instant::now() + SCREEN_STATUS_DELAY);
                self.before_input_box = true;
            }
        }
    }

    /// Reads the CLI's status from its screen, once no frame is being drawn. An ended run's
    /// screen says nothing.
    pub(super) fn read_screen_status(&mut self) {
        self.screen_status_at = None;
        if self.ended() {
            return;
        }
        if self
            .screen()
            .screen()
            .synchronized_update_deadline()
            .is_some()
        {
            // A frame is still open: the read waits again.
            facade_base::perf_mark!("c4.status.armed", self.id, 1);
            self.screen_status_at = Some(Instant::now() + SCREEN_STATUS_DELAY);
            return;
        }
        facade_base::perf_mark!("c4.status.read", self.id);
        let frame = self.screen().frame();
        // MSG-30. A timer can still see the frame from before a wait. Only the output
        // reader can tell which rows the CLI has redrawn since that report.
        if self.state.reported_wait().is_none() {
            self.state.observe(&frame);
        }
        let input = self.read_screen_input();
        let wait = (input.info.state == InputState::Interaction
            && !self.readiness.in_opened_dialog(&frame))
        .then_some(input.wait_kind.unwrap_or(WaitKind::Unknown));
        let now = Instant::now();
        let prior_bound = self.state.start_bound();
        self.state.asks(wait, now);
        if self.readiness.waiting_for_input() && self.state.start_bound() != prior_bound {
            self.ready_at = Some(now);
        }
        let input_shown = matches!(input.info.state, InputState::Usable | InputState::Draft);
        self.before_input_box &= !input_shown;
        self.state_changed = true;
    }

    /// Reads the state into the status and hands changed facts to the task that keeps them.
    /// `Some(true)` where the change goes out at once: the CLI waits for the person or reports an
    /// error.
    pub(super) fn record_state(&mut self) -> Option<bool> {
        let prior_bound = self.state.start_bound();
        let first_relay = *self.links.first_relay.borrow_and_update();
        if let Some(relay) = first_relay.filter(|relay| relay.run == self.run)
            && let Some(line) = self.state.relay_connected(relay.at)
        {
            log("info", &format!("#{}: {line}", self.id));
        }
        let now = Instant::now();
        let process = self.start_process.as_ref();
        self.startup_at = self.state.advance_startup(now, process.is_some(), || {
            process::cpu_time(process?).ok().flatten()
        });
        if self.readiness.waiting_for_input() && self.state.start_bound() != prior_bound {
            self.ready_at = Some(now);
        }
        self.read_initial_screen_status();
        self.state_changed = false;
        let viewing = if self.viewers.is_watched() {
            Viewing::Watched
        } else {
            Viewing::Unwatched
        };
        let mut reading = self.state.read(now, viewing);
        if reading.state != ManagedAgentState::Starting {
            // START-63: a person can answer a startup question without holding up other starts.
            self.start_slot = None;
        }
        if reading.missed_start() {
            // START-70: publish the timeout while the diagnostic runs.
            self.startup_diagnostic.start();
            if let Some(hint) = self.startup_diagnostic.hint()
                && let Some(detail) = reading.detail.as_mut()
            {
                let reason = detail
                    .text
                    .as_deref()
                    .unwrap_or_else(|| StateReason::NotReady.words());
                detail.text = Some(format!("{reason}. {hint}"));
            }
        }
        self.start_rows &= !matches!(
            reading.state,
            ManagedAgentState::Working | ManagedAgentState::JustDone
        );
        self.viewers.set_working(matches!(
            reading.state,
            ManagedAgentState::Starting | ManagedAgentState::Working
        ));
        if self.screen.is_some() {
            self.title_state = self.state.has_report_evidence().then_some(reading.state);
            self.show_title();
        }
        // START-42. A start prompt still waiting goes in when the start's bound passes.
        let prompt_bound = (self.prompt_ready.as_ref())
            .and(self.state.start_bound())
            .filter(|bound| now < *bound);
        self.state_at = reading.wake.into_iter().chain(prompt_bound).min();
        if let Some(kept) = self.kept.as_ref() {
            let mut facts = self.state.kept();
            facts.keep_input_box(self.typist.stored.as_ref());
            kept.send_if_modified(|kept| {
                let changed = *kept != facts;
                *kept = facts;
                changed
            });
        }
        let said = self.state.said_line().cloned();
        let mut record = self.links.shared.record.lock().unwrap();
        let record = &mut *record;
        let status = &mut record.status;
        if self.process == ProcessState::Ended {
            status.process = self.process;
            status.exit.clone_from(&self.exit);
        }
        // MSG-48: what clients see stays Idle or Just finished while the reading is Unknown for
        // less than two seconds, as when a CLI clears its screen to exit. Everything above went by
        // the reading itself.
        if let Some((ends, state, detail)) = self.unknown_hold.stays(
            now,
            self.run,
            (status.state, &status.state_detail),
            (record.sent.0, &record.sent.1),
            reading.state,
        ) {
            (reading.state, reading.detail) = (state, detail);
            self.state_at = Some(self.state_at.map_or(ends, |at| at.min(ends)));
        }
        let same = status.state == reading.state
            && status.state_detail == reading.detail
            && status.said == said
            && status.tools_state == reading.tools
            && status.tools_reason == reading.tools_reason;
        if status.state != reading.state && reading.state == ManagedAgentState::Idle {
            if self.state.has_report_evidence() {
                facade_base::perf_mark!("c4.idle.report", self.id, self.run);
            } else {
                facade_base::perf_mark!("c4.idle.screen", self.id, self.run);
            }
        }
        if let Some(words) = crate::runtime::agent::state::entered_error(status.state, &reading) {
            log("warn", &format!("#{} {words}", self.id));
        }
        (status.state, status.state_detail, status.said) = (reading.state, reading.detail, said);
        (status.tools_state, status.tools_reason) = (reading.tools, reading.tools_reason);
        let trouble = Trouble::of(status);
        if trouble != status.incident.trouble {
            status.incident.trouble = trouble;
            status.incident.number += 1;
        }
        let urgent = matches!(
            status.state,
            ManagedAgentState::WaitingForYou | ManagedAgentState::Error
        );
        (!same).then_some(urgent)
    }

    pub(super) fn publish_state(&mut self) {
        match self.record_state() {
            Some(true) => self.publish_now(),
            Some(false) => self.publish_soon(),
            None => {}
        }
    }
}
