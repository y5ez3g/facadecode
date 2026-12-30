//! Records the agent's state and publishes changes.

use facade_base::model::agent::{ManagedAgentState, StateDetail, StateReason, WaitKind};
use facade_base::model::terminal::InputState;
use facade_base::process::{self, ProcessState};
use facade_kernel::interface::reading;
use facade_screen::ParsedOutput;
use tokio::time::Instant;

use super::{Actor, SCREEN_STATUS_DELAY, log};
use crate::runtime::agent::Trouble;
use crate::runtime::agent::state::Viewing;

impl Actor {
    /// Give the screen the wording for the last recorded state, including during a redraw.
    fn show_title(&mut self) {
        let Some(cli) = self.cli else { return };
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
        // SEC-4, START-45. Only the card and its notification change. The wait still blocks delivery.
        use ManagedAgentState::{Idle, Starting, Unknown, WaitingForYou};
        if self.readiness.check_answer()
            && matches!(reading.state, Starting | WaitingForYou | Idle | Unknown)
            && self.whole_frame()
        {
            let report = self.state.reported_wait();
            let kind = self.read_screen_input().wait_kind;
            if self
                .readiness
                .answering_question(now, report, kind.is_some())
            {
                if reading.state != Idle || kind.is_some() {
                    (reading.state, reading.detail) = (Starting, None);
                }
            } else if report.is_none() && kind.is_some() {
                // A handoff can precede the next scheduled screen reading.
                reading.state = WaitingForYou;
                reading.detail = Some(StateDetail {
                    kind,
                    ..Default::default()
                });
            }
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use facade_base::model::agent::ManagedAgentState::{Idle, Starting, WaitingForYou};
    use facade_base::test_support::TestFolder;

    use super::*;
    use crate::runtime::agent::actor::tests::{IDLE, read_queued_input, test_actor_for};
    use crate::runtime::runs::ToolsGiven;
    use crate::runtime::test_support::ledger::messages;

    // Claude Code's folder check and the permission report that follows it in the same draw.
    const TRUST: &str = "\x1b[2J\x1b[H\x1b[?25l Trust this folder?\r\n\r\n ❯ No, exit\r\n   Yes, I trust this folder\r\n\r\n enter to confirm · esc to cancel";
    const PERMISSION: &str =
        "\x1b]7501;state=blocked:app=claude-code:kind=permission:msg=dHJ1c3QgdGhpcyBmb2xkZXI=\x07";
    const MODEL: &str = "\x1b[2J\x1b[H\x1b[?25l Meet a newer model.\r\n\r\n› 1. Try new model\r\n  2. Use existing model\r\n\r\n  enter/esc confirm · ⌃c quit";
    const TOOLS: &str = "\x1b[2J\x1b[H\x1b[?25l Warning: Kiro is running in trust all tools mode\r\n\r\n ❯ No, exit\r\n   Yes, I accept\r\n   Yes, and don't ask again\r\n\r\n  esc to cancel · ↑↓ to navigate · ↵ to select";

    fn start(actor: &mut Actor, allowed: bool) {
        let now = Instant::now();
        actor.state.restarted(now, ToolsGiven::Injected);
        actor.ready_at = actor.readiness.begin(now, ToolsGiven::Injected, allowed);
        actor.publish_state();
        check_card(actor, Starting);
    }

    fn draw(actor: &mut Actor, text: &str) {
        let event = actor.terminal.replay_read(text.as_bytes());
        actor.take_terminal(event);
        actor.publish_state();
    }

    fn check_card(actor: &Actor, state: ManagedAgentState) {
        let status = actor.links.shared.show();
        assert_eq!(status.state, state);
        if state == WaitingForYou {
            assert!(matches!(status.incident.trouble, Some(Trouble::Waiting(_))));
        } else {
            assert_eq!(status.incident.number, 0, "no wait notification");
            assert!(status.state_detail.is_none());
        }
    }

    async fn after(actor: &mut Actor, seconds: u64) {
        tokio::time::advance(Duration::from_secs(seconds)).await;
        actor.step_start();
        actor.type_next();
        actor.end_turn().await;
    }

    async fn automatic(cli_name: &str, menu: &str, selected: &str, report: Option<&str>) {
        let home = TestFolder::new("startup-card");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, cli_name).await;
        start(&mut actor, true);
        draw(&mut actor, menu);
        check_card(&actor, Starting);
        if let Some(report) = report {
            draw(&mut actor, report);
            assert!(actor.input_gate.blocks_delivery());
            check_card(&actor, Starting);
        }
        actor.read_screen_status();
        actor.publish_state();
        assert!(actor.delivery_blocked());
        check_card(&actor, Starting);
        after(&mut actor, 1).await;
        assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"\x1b[B");
        check_card(&actor, Starting);
        draw(&mut actor, selected);
        check_card(&actor, Starting);
        after(&mut actor, 1).await;
        assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"\r");
        check_card(&actor, Starting);
        assert!(actor.delivery_blocked());
        assert_eq!(
            serde_json::to_value(actor.state.kept()).unwrap()["counts_turns"],
            false
        );
        if report.is_some() {
            assert!(actor.input_gate.blocks_delivery());
            draw(&mut actor, "\x1b]7501;state=clear\x07");
            check_card(&actor, Starting);
        }
        draw(&mut actor, "\x1b[2J\x1b[H\x1b[?25h> ");
        check_card(&actor, Starting);
        draw(&mut actor, IDLE);
        actor.read_screen_status();
        actor.publish_state();
        check_card(&actor, Idle);
        after(&mut actor, 3).await;
        check_card(&actor, Idle);
    }

    /// SEC-4, START-45. Claude Code shows the trust question before reporting permission.
    /// The selection moves, Enter goes once and the report clears before the screen does.
    #[tokio::test(start_paused = true)]
    async fn sec_4_the_folder_check_stays_at_starting() {
        let selected = TRUST.replace("❯ No", "  No").replace("  Yes", "❯ Yes");
        automatic("claude", TRUST, &selected, Some(PERMISSION)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn sec_4_the_model_choice_stays_at_starting() {
        let selected = MODEL.replace("› 1.", "  1.").replace("  2.", "› 2.");
        automatic("codex", MODEL, &selected, None).await;
    }

    #[tokio::test(start_paused = true)]
    async fn sec_4_the_tools_warning_stays_at_starting() {
        let selected = TOOLS
            .replace("❯ No", "  No")
            .replace("  Yes, I", "❯ Yes, I");
        automatic("kiro-cli", TOOLS, &selected, None).await;
    }

    /// SEC-4. Neither a screen match without authority nor a different native wait belongs
    /// to the automatic answer.
    #[tokio::test(start_paused = true)]
    async fn sec_4_other_questions_need_the_person() {
        let changed = TRUST.replace("Yes, I trust this folder", "Proceed");
        for (allowed, menu, report) in [
            (false, TRUST, ""),
            (true, changed.as_str(), ""),
            (true, TRUST, "\x1b]7501;state=blocked:kind=auth\x07"),
            (true, TRUST, "\x1b]7501;state=blocked:kind=question\x07"),
        ] {
            let home = TestFolder::new("startup-person");
            let (messages, _) = messages();
            let (mut actor, _cli) = test_actor_for(&home, &messages, "claude").await;
            start(&mut actor, allowed);
            draw(&mut actor, menu);
            if report.is_empty() {
                actor.read_screen_status();
                actor.publish_state();
            } else {
                draw(&mut actor, report);
            }
            assert!(actor.delivery_blocked());
            check_card(&actor, WaitingForYou);
        }
    }

    /// Once the menu closes, a new permission report needs the person even before
    /// the startup plan finishes checking that the answer took effect.
    #[tokio::test(start_paused = true)]
    async fn sec_4_a_permission_after_the_menu_closes_is_a_new_wait() {
        let home = TestFolder::new("startup-new-wait");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "claude").await;
        start(&mut actor, true);
        let selected = TRUST.replace("❯ No", "  No").replace("  Yes", "❯ Yes");
        draw(&mut actor, &selected);
        after(&mut actor, 1).await;
        assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"\r");
        check_card(&actor, Starting);
        draw(&mut actor, "\x1b[2J\x1b[H> ");
        draw(&mut actor, PERMISSION);
        check_card(&actor, WaitingForYou);
        assert!(actor.delivery_blocked());
    }

    /// SEC-4. The person's arrow stops the automatic answer even if the CLI never redraws.
    #[tokio::test(start_paused = true)]
    async fn sec_4_a_persons_arrow_shows_the_question_without_a_redraw() {
        use crate::runtime::agent::Input;
        use crate::runtime::agent::actor::tests::{published, reports};

        let home = TestFolder::new("startup-handoff");
        let (messages, _) = messages();
        let (mut actor, mut cli) = test_actor_for(&home, &messages, "codex").await;
        start(&mut actor, true);
        draw(&mut actor, MODEL);
        check_card(&actor, Starting);
        let mut changes = reports(&mut actor);
        actor
            .take_input(Input::Raw(b"\x1b[B".to_vec()), actor.run)
            .unwrap();
        actor.end_turn().await;
        assert_eq!(
            published(&actor, &mut changes).unwrap().state,
            WaitingForYou
        );
        assert_eq!(read_queued_input(&mut actor, &mut cli).await, b"\x1b[B");
        assert!(actor.delivery_blocked());
        after(&mut actor, 1).await;
        check_card(&actor, WaitingForYou);
        assert_eq!(actor.terminal.queued(), 0);
    }

    /// A silent CLI can leave either selection or confirmation to time out.
    #[tokio::test(start_paused = true)]
    async fn sec_4_an_unanswered_question_goes_to_the_person() {
        let selected = MODEL.replace("› 1.", "  1.").replace("  2.", "› 2.");
        for (menu, timeout) in [(MODEL, 10), (selected.as_str(), 5)] {
            let home = TestFolder::new("startup-unanswered");
            let (messages, _) = messages();
            let (mut actor, mut cli) = test_actor_for(&home, &messages, "codex").await;
            start(&mut actor, true);
            draw(&mut actor, menu);
            actor.read_screen_status();
            actor.publish_state();
            after(&mut actor, 1).await;
            assert!(!read_queued_input(&mut actor, &mut cli).await.is_empty());
            check_card(&actor, Starting);
            after(&mut actor, timeout).await;
            check_card(&actor, WaitingForYou);
            assert!(actor.delivery_blocked());
        }
    }
}
