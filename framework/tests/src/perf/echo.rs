use std::io;
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use facade_base::model::terminal::InputState;

use super::{Sample, json, now_ns};
use crate::TestTerminal;

const DRAFT_KEYS: usize = 20;
const LATE_GRACE: Duration = Duration::from_secs(2);

/// The display evidence for one key typed into the test's attached probe.
pub struct EchoAttempt {
    byte: u8,
    sent_ns: u64,
    deadline_ns: u64,
    observed_until_ns: u64,
    shown: Option<Frame>,
}

impl EchoAttempt {
    /// The echo latency when the probe saw the draft by the deadline.
    pub fn on_time_ms(&self) -> Option<f64> {
        let frame = self.shown.filter(|frame| frame.at_ns <= self.deadline_ns)?;
        Some((frame.at_ns - self.sent_ns) as f64 / 1e6)
    }

    pub fn sample(&self, mut sample: Sample) -> Sample {
        sample.at_ns = self.sent_ns;
        let sample = sample.part(
            "echo",
            json!({
                "key": char::from(self.byte).to_string(),
                "deadline_ns": self.deadline_ns,
                "observed_until_ns": self.observed_until_ns,
                "shown_ns": self.shown.map(|frame| frame.at_ns),
                "frame": self.shown.map(|frame| frame.index),
            }),
        );
        match (self.on_time_ms(), self.shown) {
            (Some(ms), _) => sample.total(ms),
            (_, Some(frame)) => sample
                .total((frame.at_ns - self.sent_ns) as f64 / 1e6)
                .failed("echo arrived after the deadline"),
            _ => sample.failed("echo not seen during observation"),
        }
    }
}

#[derive(Clone, Copy)]
struct Frame {
    index: usize,
    at_ns: u64,
}

struct Pending {
    draft: String,
    sent_ns: u64,
    shown: Option<Frame>,
}

#[derive(Default)]
struct Observations {
    times: Vec<u64>,
    empty_seen: bool,
    pending: Option<Pending>,
}

impl Observations {
    fn frame(&mut self, at_ns: u64, read_draft: impl FnOnce() -> Option<String>) -> bool {
        let frame = Frame {
            index: self.times.len(),
            at_ns,
        };
        self.times.push(at_ns);
        let pending = self
            .pending
            .as_mut()
            .filter(|want| at_ns >= want.sent_ns && want.shown.is_none());
        if self.empty_seen && pending.is_none() {
            return false;
        }
        let draft = read_draft();
        let became_ready = !self.empty_seen && draft.as_deref() == Some("");
        self.empty_seen |= became_ready;
        if let Some(want) = pending
            && draft.as_deref() == Some(want.draft.as_str())
        {
            want.shown = Some(frame);
            return true;
        }
        became_ready
    }
}

/// Measures text on a dedicated attached agent in the run's isolated home (ENG-23). Each complete
/// displayed update is timestamped in the reader. TERM-33 and TERM-57 define when a frame is visible.
pub struct EchoProbe {
    term: TestTerminal,
    observed: Arc<(Mutex<Observations>, Condvar)>,
    draft: String,
}

impl EchoProbe {
    /// Opens `facade attach` and waits for the CLI to display its empty input.
    pub fn spawn(command: &mut Command, cli: &str, cols: u16, rows: u16) -> io::Result<Self> {
        let rule = facade_rules::find(cli)
            .map_err(io::Error::other)?
            .ok_or_else(|| io::Error::other(format!("no input rule for {cli}")))?;
        let observed = Arc::new((Mutex::new(Observations::default()), Condvar::new()));
        let reader = Arc::clone(&observed);
        let term = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            TestTerminal::spawn_observing(command, cols, rows, move |at_ns, screen| {
                let (observations, changed) = &*reader;
                if observations.lock().unwrap().frame(at_ns, || {
                    let (info, draft) = facade_rules::read_draft(&rule.input, &screen.view());
                    match info.state {
                        InputState::Usable => Some(String::new()),
                        InputState::Draft => draft,
                        _ => None,
                    }
                }) {
                    changed.notify_all();
                }
            })
        }))
        .map_err(|_| io::Error::other("the probe's attach did not open"))?;
        let (state, changed) = &*observed;
        let (state, _) = changed
            .wait_timeout_while(state.lock().unwrap(), Duration::from_secs(10), |state| {
                !state.empty_seen
            })
            .unwrap();
        if !state.empty_seen {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the probe's empty input did not appear",
            ));
        }
        drop(state);
        Ok(Self {
            term,
            observed,
            draft: String::with_capacity(DRAFT_KEYS),
        })
    }

    /// Types one lowercase ASCII probe key. The reader keeps looking for a late echo for two
    /// more seconds after a deadline. The draft is erased between groups and after a miss.
    pub fn key(&mut self, byte: u8, timeout: Duration) -> EchoAttempt {
        assert!(
            byte.is_ascii_lowercase(),
            "echo probe keys must be lowercase ASCII"
        );
        self.draft.push(char::from(byte));
        let (sent_ns, shown, observed_until_ns) = self.type_and_observe(
            &[byte],
            self.draft.clone(),
            timeout.saturating_add(LATE_GRACE),
        );
        let deadline_ns = sent_ns.saturating_add(nanos(timeout));
        if self.draft.len() == DRAFT_KEYS || shown.is_none() {
            self.clear();
        }
        EchoAttempt {
            byte,
            sent_ns,
            deadline_ns,
            observed_until_ns,
            shown,
        }
    }

    fn type_and_observe(
        &self,
        keys: &[u8],
        draft: String,
        timeout: Duration,
    ) -> (u64, Option<Frame>, u64) {
        let (state, changed) = &*self.observed;
        let mut state = state.lock().unwrap();
        let sent_ns = now_ns();
        state.pending = Some(Pending {
            draft,
            sent_ns,
            shown: None,
        });
        drop(state);
        self.term.send(keys);
        let deadline = sent_ns.saturating_add(nanos(timeout));
        let (mut state, _) = changed
            .wait_timeout_while(
                self.observed.0.lock().unwrap(),
                Duration::from_nanos(deadline.saturating_sub(now_ns())),
                |state| {
                    state
                        .pending
                        .as_ref()
                        .is_some_and(|want| want.shown.is_none())
                },
            )
            .unwrap();
        (
            sent_ns,
            state.pending.take().and_then(|want| want.shown),
            now_ns(),
        )
    }

    fn clear(&mut self) {
        if !self.draft.is_empty() {
            self.type_and_observe(
                &[0x7f; DRAFT_KEYS][..self.draft.len()],
                String::new(),
                LATE_GRACE,
            );
            self.draft.clear();
        }
    }

    /// Clears the unsubmitted draft, detaches (TERM-2) and returns every display update's
    /// monotonic time. An attempt's `frame` is the zero-based index in this list.
    pub fn finish(mut self) -> Vec<u64> {
        self.clear();
        self.term.send(b"\x1d");
        let _ = self.term.wait_exit(Duration::from_millis(500));
        std::mem::take(&mut self.observed.0.lock().unwrap().times)
    }
}

fn nanos(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_visible_draft_keeps_its_frame_and_receive_time() {
        let mut state = Observations {
            empty_seen: true,
            pending: Some(Pending {
                draft: "jk".into(),
                sent_ns: 20_000_000,
                shown: None,
            }),
            ..Observations::default()
        };
        assert!(!state.frame(19_000_000, || Some("jk".into())));
        assert!(!state.frame(25_000_000, || Some("k".into())));
        assert!(state.frame(35_000_000, || Some("jk".into())));
        let attempt = EchoAttempt {
            byte: b'k',
            sent_ns: 20_000_000,
            deadline_ns: 30_000_000,
            observed_until_ns: 36_000_000,
            shown: state.pending.unwrap().shown,
        };
        let sample = attempt.sample(Sample::new("ramp", "echo", 1, 0));
        assert_eq!(sample.at_ns, 20_000_000);
        assert_eq!(sample.parts["echo"]["shown_ns"], state.times[2]);
        assert_eq!(sample.parts["echo"]["frame"], 2);
        assert_eq!(sample.t_ms, 15.0);
        assert!(!sample.ok);
    }
}
