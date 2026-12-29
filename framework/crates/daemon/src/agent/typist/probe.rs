//! A probe of an input whose first row may be a hint or a draft: a space typed where the input
//! starts, the input read after it draws, then Backspace and the input read again.
//! A late space is still taken back. A late synchronized restoration can still settle a verdict.

use std::time::Duration;

use facade_base::model::terminal::InputState;
use facade_rules::{
    BoxReading, InputLine, InputRule, LineCell, ProbeVerdict, moved_input, restored, shape_of,
    space_taken, verdict_of,
};
use tokio::time::Instant;

use super::ProbeKey;

/// How often a probe reads the input while it waits for it to be drawn still.
pub(super) const PROBE_READ: Duration = Duration::from_millis(100);
/// How long to establish a verdict for an echo after its key reached the terminal.
const PROBE_STILL: Duration = Duration::from_secs(2);

/// The key a probe pressed last.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pressed {
    Space,
    Backspace,
}

/// A probe under way.
pub(super) struct Probe {
    before: InputLine,
    pressed: Pressed,
    /// When its last key was written.
    since: Instant,
    /// The space echo deadline.
    echo_deadline: Instant,
    /// The terminal took this probe's Space.
    space_written: bool,
    /// A complete input frame already showed the space, even if an offered erase was revoked.
    space_seen: bool,
    /// Every input redraw before the echo has kept the same input, wherever it drew it.
    follows_redraws: bool,
    /// The last reading and when it was taken.
    last: Option<(Instant, BoxReading)>,
    /// The latest frame that drew the input after this key's write boundary.
    frame: Option<ProbeFrame>,
    /// The Space reading that proved a hint, until Backspace is written.
    hint_echo: Option<BoxReading>,
    /// A later complete frame or the write check revoked this probe's hint.
    hint_rejected: bool,
    verdict: ProbeVerdict,
    /// A native synchronized frame proved what the space changed.
    synchronized_echo: bool,
    /// Other keys went into the input after its space: a late space is not taken back.
    followed: bool,
}

struct ProbeFrame {
    reading: BoxReading,
    complete: bool,
    synchronized: bool,
    first_restore_read: Option<Instant>,
}

fn same_input(left: &BoxReading, right: &BoxReading) -> bool {
    left.info.state == right.info.state && left.line == right.line
}

/// What a probe does next.
pub(super) enum Next {
    /// Reads the input again then, or when another frame arrives.
    Wait(Instant),
    /// Presses Backspace.
    Backspace,
    /// It found what the row was, and presses nothing more.
    Done(ProbeVerdict),
    /// Release held keys while still watching for a late space or synchronized restoration.
    LateEcho,
}

pub(super) enum LateRestoration {
    Confirmed(ProbeVerdict),
    ReadAgain(Instant),
}

impl Probe {
    /// A probe of `line`, whose space is queued now.
    pub(super) fn new(line: InputLine, now: Instant) -> Probe {
        Probe {
            before: line,
            pressed: Pressed::Space,
            since: now,
            echo_deadline: now + PROBE_STILL,
            space_written: false,
            space_seen: false,
            follows_redraws: true,
            last: None,
            frame: None,
            hint_echo: None,
            hint_rejected: false,
            verdict: ProbeVerdict::Other,
            synchronized_echo: false,
            followed: false,
        }
    }

    /// The row it probes.
    pub(super) fn row(&self) -> &[LineCell] {
        &self.before.cells
    }

    #[cfg(test)]
    pub(super) fn echo_deadline(&self) -> Instant {
        self.echo_deadline
    }

    /// Begins the echo budget when the terminal takes the key.
    pub(super) fn wrote_key(&mut self, now: Instant) {
        if self.pressed == Pressed::Space {
            self.space_written = true;
            self.echo_deadline = now + PROBE_STILL;
        } else {
            self.hint_echo = None;
        }
        self.since = now;
    }

    pub(super) fn saw_frame(
        &mut self,
        rule: &InputRule,
        reading: BoxReading,
        input_written: bool,
        complete: bool,
        synchronized: bool,
    ) {
        if !input_written {
            // A complete frame can erase the composer without printing any input cells. One that
            // repaints only rows above it, as Kiro's spinner does, still shows the same input.
            if reading.line.as_ref() != Some(&self.before)
                && moved_input(rule, &self.before, &reading).is_none()
            {
                self.interrupt_redraws();
            }
            if complete
                && let Some(frame) = &mut self.frame
                && !same_input(&frame.reading, &reading)
            {
                frame.complete = false;
                frame.synchronized = false;
                frame.first_restore_read = None;
            }
            return;
        }
        // A complete redraw can move the same input before Space echoes, as output above it
        // pushes it down. Every redraw must still show the original line, or a hint the rule
        // knows, and the echo must prove a Space there.
        if self.follows_redraws && self.pressed == Pressed::Space && !self.space_seen {
            self.follows_redraws = false;
            if complete && let Some(shifted) = moved_input(rule, &self.before, &reading) {
                self.before = shifted;
                self.follows_redraws = true;
            }
        }
        // MSG-31. Output above the input can also move it before the redraw that takes the Space
        // back out: that redraw of the same input on another row is the input.
        if self.pressed == Pressed::Backspace
            && complete
            && !self.followed
            && let Some(shifted) = moved_input(rule, &self.before, &reading)
        {
            self.before = shifted;
        }
        let synchronized = synchronized && complete && !reading.cursor_inferred && !self.followed;
        let first_restore_read = self.frame.as_ref().and_then(|frame| {
            frame.first_restore_read.filter(|_| {
                complete && !reading.cursor_inferred && same_input(&frame.reading, &reading)
            })
        });
        self.frame = Some(ProbeFrame {
            reading,
            complete,
            synchronized,
            first_restore_read,
        });
    }

    pub(super) fn interrupt_redraws(&mut self) {
        self.follows_redraws = false;
    }

    pub(super) fn erasing(&self) -> bool {
        self.pressed == Pressed::Backspace
    }

    pub(super) fn can_watch_restore(&self) -> bool {
        self.erasing()
            && self.synchronized_echo
            && self.verdict != ProbeVerdict::Other
            && !self.followed
    }

    /// Other keys went into the input after its space.
    pub(super) fn followed(&mut self) {
        self.followed = true;
    }

    pub(super) fn can_keep_verdict(&self) -> bool {
        !self.followed
    }

    /// MSG-29, MSG-31. Some editors read as empty with the cursor one cell past where
    /// Space went in. That paint still has the probe key at the original input position.
    pub(super) fn shows_blank_space(&self, reading: &BoxReading) -> bool {
        self.space_written
            && !self.followed
            && !reading.cursor_inferred
            && reading.line.as_ref().is_some_and(|line| {
                line.row == self.before.row
                    && line.start == self.before.start
                    && line.cursor == (self.before.cursor.0 + 1, self.before.cursor.1)
                    && line.cells.is_empty()
            })
    }

    pub(super) fn interrupt_late_restoration(&mut self) {
        self.frame = None;
    }

    /// Resumes an unechoed probe once `reading`, a complete frame, shows its space at the original
    /// position. The probe then takes the space back as if it had shown in time.
    pub(super) fn echoed_late(&mut self, now: Instant, reading: &BoxReading) -> bool {
        let shown = reading.info.state != InputState::Interaction
            && !reading.is_unread()
            && space_taken(&self.before, reading);
        if shown {
            self.since = now;
            self.echo_deadline = now + PROBE_STILL;
            self.space_seen = true;
            self.follows_redraws = false;
            self.last = None;
            self.frame = Some(ProbeFrame {
                reading: reading.clone(),
                complete: true,
                synchronized: false,
                first_restore_read: None,
            });
        }
        shown
    }

    /// MSG-29, MSG-31, MSG-32. A complete redraw after Backspace can still prove restoration
    /// after the hold on other keys ends. Without a native close it needs two matching reads.
    pub(super) fn late_restoration(
        &mut self,
        now: Instant,
        reading: &BoxReading,
    ) -> Option<LateRestoration> {
        let restored = self.restoration_reading_matches(reading);
        let frame = self.frame.as_mut()?;
        if !restored {
            frame.first_restore_read = None;
            return None;
        }
        if frame.synchronized {
            return Some(LateRestoration::Confirmed(self.verdict));
        }
        let again = *frame.first_restore_read.get_or_insert(now) + PROBE_READ;
        if now >= again {
            Some(LateRestoration::Confirmed(self.verdict))
        } else {
            Some(LateRestoration::ReadAgain(again))
        }
    }

    fn restoration_reading_matches(&self, reading: &BoxReading) -> bool {
        self.frame.as_ref().is_some_and(|frame| {
            frame.complete
                && !frame.reading.cursor_inferred
                && !reading.cursor_inferred
                && same_input(&frame.reading, reading)
                && self.restored_at_caret(reading)
        })
    }

    pub(super) fn restoration_reread_at(&self) -> Option<Instant> {
        self.frame
            .as_ref()
            .and_then(|frame| frame.first_restore_read)
            .map(|first| first + PROBE_READ)
    }

    fn restored_at_caret(&self, reading: &BoxReading) -> bool {
        let before = &self.before;
        reading.line.as_ref().is_some_and(|line| {
            !line.rest
                && !self.followed
                && (line.row, line.start, line.cursor) == (before.row, before.start, before.cursor)
                && match self.verdict {
                    ProbeVerdict::Hint => {
                        reading.info.state == InputState::Usable
                            || (reading.unsure && line == before)
                    }
                    ProbeVerdict::Draft => {
                        reading.info.state != InputState::Interaction && line == before
                    }
                    ProbeVerdict::Other => false,
                }
        })
    }

    /// The space still belongs at the input that prompted the probe.
    pub(super) fn can_write_space(&self, reading: &BoxReading) -> bool {
        reading.unsure && reading.line.as_ref() == Some(&self.before)
    }

    /// Rechecks a pending erase with the complete current frame. If it cannot go now,
    /// resume watching for our space at the original echo deadline.
    pub(super) fn recheck_erase(&mut self, reading: Option<&BoxReading>) -> bool {
        let Some(reading) = reading.filter(|reading| space_taken(&self.before, reading)) else {
            self.pressed = Pressed::Space;
            self.last = None;
            self.hint_rejected |= self.hint_echo.take().is_some();
            self.verdict = ProbeVerdict::Other;
            self.synchronized_echo = false;
            return false;
        };
        let synchronized = self
            .frame
            .as_ref()
            .is_some_and(|frame| frame.synchronized && same_input(&frame.reading, reading));
        self.observe_space_evidence(ProbeKey::Space, reading, true, synchronized);
        self.frame = None;
        true
    }

    /// MSG-29, MSG-31. A complete Space echo can reveal a draft before the first typist step.
    /// Keep that evidence and any later contradiction of a hint until the probe ends.
    pub(super) fn observe_space_evidence(
        &mut self,
        key: ProbeKey,
        reading: &BoxReading,
        input_written: bool,
        synchronized: bool,
    ) {
        self.space_written |= key == ProbeKey::Space && input_written;
        let contradicts_hint = key == ProbeKey::Space
            && self.hint_echo.as_ref().is_some_and(|echo| {
                echo.cursor_inferred != reading.cursor_inferred || !same_input(echo, reading)
            });
        let shows_draft = input_written
            && reading
                .line
                .as_ref()
                .is_some_and(|line| !line.cells.is_empty())
            && space_taken(&self.before, reading)
            && verdict_of(&self.before, reading) == ProbeVerdict::Draft;
        if !contradicts_hint && !shows_draft {
            return;
        }
        self.hint_echo = None;
        self.hint_rejected = true;
        if shows_draft {
            self.synchronized_echo = (synchronized && !reading.cursor_inferred)
                || (self.verdict == ProbeVerdict::Draft && self.synchronized_echo);
            self.verdict = ProbeVerdict::Draft;
        } else if self.verdict != ProbeVerdict::Draft {
            self.verdict = ProbeVerdict::Other;
            self.synchronized_echo = false;
        }
    }

    /// MSG-31. An explicitly closed synchronized update can prove a key's effect immediately.
    /// Without it, keep the two matching reads. Backspace still needs the current space.
    pub(super) fn next(
        &mut self,
        agent: &str,
        now: Instant,
        read_screen: &dyn Fn() -> BoxReading,
    ) -> Next {
        let deadline = match self.pressed {
            Pressed::Space => self.echo_deadline,
            Pressed::Backspace => self.since + PROBE_STILL,
        };
        let due = self.last.as_ref().map_or(self.since, |(at, _)| *at) + PROBE_READ;
        if now < due.min(deadline) && !self.frame.as_ref().is_some_and(|frame| frame.synchronized) {
            return Next::Wait(due.min(deadline));
        }
        let reading = read_screen();
        let can_watch_restore = self.can_watch_restore();
        let keeps_restoration_read =
            can_watch_restore && self.restoration_reading_matches(&reading);
        if keeps_restoration_read
            && let Some(frame) = &mut self.frame
            && !frame.synchronized
        {
            frame.first_restore_read.get_or_insert(now);
        }
        let frame = self.frame.as_ref().filter(|frame| {
            reading.info.state != InputState::Interaction
                && !reading.is_unread()
                && same_input(&frame.reading, &reading)
        });
        let synchronized = !self.followed
            && frame.is_some_and(|frame| frame.synchronized)
            && (!self.erasing() || self.restored_at_caret(&reading));
        let still = now >= due
            && self
                .last
                .as_ref()
                .is_some_and(|(_, last)| same_input(last, &reading));
        let proved = synchronized || still;
        let ready = frame.is_some() && (proved || now >= deadline);
        let shows_space = space_taken(&self.before, &reading);
        if self.pressed == Pressed::Space && ready && shows_space {
            let verdict = if proved {
                verdict_of(&self.before, &reading)
            } else {
                ProbeVerdict::Other
            };
            if !self.hint_rejected || (verdict == ProbeVerdict::Draft && self.verdict != verdict) {
                self.verdict = verdict;
                self.synchronized_echo = synchronized;
            }
            self.space_seen = true;
            self.hint_echo = (self.verdict == ProbeVerdict::Hint).then_some(reading);
            self.pressed = Pressed::Backspace;
            self.since = now;
            self.last = None;
            self.frame = None;
            return Next::Backspace;
        }
        let empty_after_space = frame.is_some()
            && self.space_seen
            && !shows_space
            && reading.info.state == InputState::Usable;
        let put_back = self.pressed == Pressed::Backspace
            && ready
            && !shows_space
            && restored(self.verdict, &self.before, &reading);
        // MSG-32. The echo budget releases the person's keys. A qualified first ordinary
        // reading still has its original time when the second would fall after the budget.
        let watch_late_restore = now >= deadline && can_watch_restore;
        if (empty_after_space && proved)
            || (!empty_after_space && put_back && (proved || !watch_late_restore))
        {
            let verdict = if put_back && proved {
                self.verdict
            } else {
                ProbeVerdict::Other
            };
            let what = match verdict {
                ProbeVerdict::Hint => "a hint",
                ProbeVerdict::Draft => "a draft",
                ProbeVerdict::Other => "neither a hint nor a draft for sure",
            };
            let before = shape_of(Some(&self.before));
            log(
                agent,
                "info",
                &format!("a probe found the input's row {what}: {before}"),
            );
            return Next::Done(verdict);
        }
        if now >= deadline {
            let unechoed = self.pressed == Pressed::Space && !self.space_seen;
            let pending = match self.pressed {
                Pressed::Space => "the probe space did not show at its input position",
                Pressed::Backspace => "the probe backspace did not visibly restore the input",
            };
            let before = shape_of(Some(&self.before));
            let after = shape_of(reading.line.as_ref());
            log(
                agent,
                "info",
                &format!("{pending}; before {before}; after {after}"),
            );
            if watch_late_restore || (!self.followed && unechoed) {
                self.last = None;
                if !keeps_restoration_read {
                    self.frame = None;
                }
                return Next::LateEcho;
            }
            return Next::Done(ProbeVerdict::Other);
        }
        if empty_after_space && now < due && self.last.is_some() {
            return Next::Wait(due.min(deadline));
        }
        if frame.is_some() {
            self.last = Some((now, reading));
        }
        Next::Wait((now + PROBE_READ).min(deadline))
    }
}

fn log(agent: &str, level: &str, message: &str) {
    facade_base::log::write("daemon", level, &format!("#{agent}: {message}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use facade_rules::read_box_with_redraw;
    use facade_screen::{CursorRowWrites, FrameEnd, InputEvent, Screen};

    fn recorded_omp_frames() -> [BoxReading; 3] {
        let input = &facade_rules::find("omp").unwrap().unwrap().input;
        let mut screen = Screen::new(120, 30, 0);
        // The three recorded updates repaint only the bottom row. Supply the preceding status
        // band and place the cursor where the recording starts.
        screen.feed("\x1b[29;1H \x1b[38;2;107;114;128mπ\x1b[0m\x1b[30;4H".as_bytes());
        let records = include_bytes!("omp-load.log").split(|&byte| byte == b'\n');
        records
            .filter(|record| !record.is_empty())
            .map(|record| {
                screen.mark_pending_frame_earlier();
                let mut complete = None;
                screen.feed_observing(
                    record,
                    Some(&mut |event| {
                        if let InputEvent::Frame(screen, writes, FrameEnd::SynchronizedUpdate) =
                            event
                        {
                            let (reading, _) = read_box_with_redraw(input, screen, false);
                            assert!(
                                reading.frame_writes(screen, writes) == CursorRowWrites::Current
                            );
                            complete = Some(reading);
                        }
                    }),
                );
                complete.expect("OMP closes each recorded update")
            })
            .collect::<Vec<_>>()
            .try_into()
            .expect("prediction, Space echo, Backspace restoration")
    }

    fn replay_probe(
        frames: &[BoxReading; 3],
        space: u64,
        backspace: u64,
        synchronized: bool,
    ) -> ProbeVerdict {
        let [before, echo, restored] = frames;
        let input = &facade_rules::find("omp").unwrap().unwrap().input;
        let start = Instant::now();
        let mut probe = Probe::new(before.line.clone().unwrap(), start);
        probe.wrote_key(start);
        let mut reading = before;
        let mut output_at = Some(start + Duration::from_millis(space));
        let mut wake = start + PROBE_READ;
        for _ in 0..80 {
            let now = output_at.map_or(wake, |output| output.min(wake));
            if output_at == Some(now) {
                reading = if probe.erasing() { restored } else { echo };
                probe.saw_frame(input, reading.clone(), true, true, synchronized);
                output_at = None;
            }
            match probe.next("test", now, &|| reading.clone()) {
                Next::Wait(at) => wake = at,
                Next::Backspace => {
                    assert!(probe.recheck_erase(Some(reading)));
                    probe.wrote_key(now);
                    output_at = Some(now + Duration::from_millis(backspace));
                    wake = now + PROBE_READ;
                }
                Next::Done(verdict) => return verdict,
                Next::LateEcho if probe.erasing() => {
                    assert!(probe.late_restoration(now, reading).is_none());
                    let at = output_at.expect("the restoration is still in flight");
                    probe.saw_frame(input, restored.clone(), true, true, synchronized);
                    let Some(LateRestoration::Confirmed(verdict)) =
                        probe.late_restoration(at, restored)
                    else {
                        panic!("the late synchronized Backspace proves restoration");
                    };
                    probe.followed();
                    assert!(probe.late_restoration(at, restored).is_none());
                    return verdict;
                }
                Next::LateEcho => {
                    let at = output_at.take().expect("the Space is still in flight");
                    assert!(probe.echoed_late(at, echo));
                    reading = echo;
                    wake = at + PROBE_READ;
                }
            }
        }
        panic!("the probe did not settle");
    }

    /// MSG-29, MSG-31 and MSG-32. The captured Space and Backspace redraws from an Oh My Pi
    /// recipient at 100 agents. The recording has no key timestamps, so vary each echo's offset
    /// at the original two-second limit. Identical unframed readings still use two samples.
    #[test]
    fn omp_prediction_probe_uses_recorded_synchronized_echoes_at_the_deadline() {
        let frames = recorded_omp_frames();
        use ProbeVerdict::{Hint, Other};
        for (space, backspace, unframed) in [
            (20, 20, Hint),
            (1_890, 20, Hint),
            (1_950, 20, Other),
            (2_000, 20, Other),
            (2_100, 20, Hint),
            (20, 1_950, Other),
            (1_950, 1_950, Other),
            (20, 2_100, Other),
        ] {
            assert_eq!(replay_probe(&frames, space, backspace, false), unframed);
            assert_eq!(
                replay_probe(&frames, space, backspace, true),
                Hint,
                "Space at {space} ms, Backspace at {backspace} ms",
            );
        }
    }
}
