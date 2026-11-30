//! A probe of an input whose first row may be a hint or a draft: a space typed where the input
//! starts, the input read once drawn still, then Backspace and the input read again. A space
//! that shows only after its echo budget is still taken back.

use std::time::Duration;

use facade_base::model::terminal::InputState;
use facade_rules::{
    BoxReading, InputLine, LineCell, ProbeVerdict, restored, shape_of, space_taken, verdict_of,
};
use tokio::time::Instant;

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
    /// A complete input frame already showed the space, even if an offered erase was revoked.
    space_seen: bool,
    /// Every input redraw before the echo has kept the same startup composer.
    follows_startup_redraws: bool,
    /// The last reading and when it was taken.
    last: Option<(Instant, BoxReading)>,
    /// A complete frame that drew its input after this key's write boundary.
    frame: Option<BoxReading>,
    verdict: ProbeVerdict,
    /// Other keys went into the input after its space: a late space is not taken back.
    followed: bool,
}

/// What a probe does next.
pub(super) enum Next {
    /// Reads the input again then, or when another frame arrives.
    Wait(Instant),
    /// Presses Backspace.
    Backspace,
    /// It found what the row was, and presses nothing more.
    Done(ProbeVerdict),
    /// Its space did not show by the echo deadline. It presses nothing more unless the space
    /// shows later at the original position.
    Unechoed,
}

impl Probe {
    /// A probe of `line`, whose space is queued now.
    pub(super) fn new(line: InputLine, now: Instant) -> Probe {
        Probe {
            before: line,
            pressed: Pressed::Space,
            since: now,
            echo_deadline: now + PROBE_STILL,
            space_seen: false,
            follows_startup_redraws: true,
            last: None,
            frame: None,
            verdict: ProbeVerdict::Other,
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
            self.echo_deadline = now + PROBE_STILL;
        }
        self.since = now;
    }

    pub(super) fn saw_frame(
        &mut self,
        reading: BoxReading,
        input_written: bool,
        startup_redraw: bool,
    ) {
        if !input_written {
            // A complete frame can erase the composer without printing any input cells.
            if reading.line.as_ref() != Some(&self.before) {
                self.interrupt_startup_redraws();
            }
            return;
        }
        // A complete redraw can move the same startup composer again before Space echoes.
        // Every redraw must still show the original line, and the echo must prove a Space there.
        if self.follows_startup_redraws && self.pressed == Pressed::Space && !self.space_seen {
            self.follows_startup_redraws = false;
            if startup_redraw
                && reading.unsure
                && let Some(line) = &reading.line
                && self.before.cursor.1 == self.before.row
            {
                let mut shifted = self.before.clone();
                shifted.row = line.row;
                shifted.cursor.1 = line.row;
                if &shifted == line {
                    self.before = shifted;
                    self.follows_startup_redraws = true;
                }
            }
        }
        self.frame = Some(reading);
    }

    pub(super) fn interrupt_startup_redraws(&mut self) {
        self.follows_startup_redraws = false;
    }

    pub(super) fn erasing(&self) -> bool {
        self.pressed == Pressed::Backspace
    }

    /// Other keys went into the input after its space.
    pub(super) fn followed(&mut self) {
        self.followed = true;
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
            self.follows_startup_redraws = false;
            self.last = None;
            self.frame = Some(reading.clone());
        }
        shown
    }

    /// The space still belongs at the input that prompted the probe.
    pub(super) fn can_write_space(&self, reading: &BoxReading) -> bool {
        reading.unsure && reading.line.as_ref() == Some(&self.before)
    }

    /// Rechecks a pending erase with the complete current frame. If it cannot go now,
    /// resume watching for our space at the original echo deadline.
    pub(super) fn recheck_erase(&mut self, reading: Option<&BoxReading>) -> bool {
        let allowed = reading.is_some_and(|reading| space_taken(&self.before, reading));
        if allowed {
            self.frame = None;
        } else {
            self.pressed = Pressed::Space;
            self.last = None;
        }
        allowed
    }

    /// A verdict needs two matching complete readings. Backspace needs a current reading that
    /// shows the space at its original position. An unconfirmed key ends the probe at its deadline.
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
        if now < due.min(deadline) {
            return Next::Wait(due.min(deadline));
        }
        let reading = read_screen();
        let ordinary = reading.info.state != InputState::Interaction
            && !reading.is_unread()
            && self.frame.as_ref().is_some_and(|frame| {
                frame.info.state == reading.info.state && frame.line == reading.line
            });
        let still = now >= due
            && self.last.as_ref().is_some_and(|(_, last)| {
                last.info.state == reading.info.state && last.line == reading.line
            });
        let ready = ordinary && (still || now >= deadline);
        let shows_space = space_taken(&self.before, &reading);
        if self.pressed == Pressed::Space && ready && shows_space {
            self.verdict = if still {
                verdict_of(&self.before, &reading)
            } else {
                ProbeVerdict::Other
            };
            self.space_seen = true;
            self.pressed = Pressed::Backspace;
            self.since = now;
            self.last = None;
            self.frame = None;
            return Next::Backspace;
        }
        let empty_after_space =
            ordinary && self.space_seen && !shows_space && reading.info.state == InputState::Usable;
        let put_back = self.pressed == Pressed::Backspace
            && ready
            && !shows_space
            && restored(self.verdict, &self.before, &reading);
        if (empty_after_space && still) || (!empty_after_space && put_back) {
            let verdict = if put_back && still {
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
            return match unechoed && !self.followed {
                true => Next::Unechoed,
                false => Next::Done(ProbeVerdict::Other),
            };
        }
        if empty_after_space && now < due && self.last.is_some() {
            return Next::Wait(due.min(deadline));
        }
        if ordinary {
            self.last = Some((now, reading));
        }
        Next::Wait((now + PROBE_READ).min(deadline))
    }
}

fn log(agent: &str, level: &str, message: &str) {
    facade_base::log::write("daemon", level, &format!("#{agent}: {message}"));
}
