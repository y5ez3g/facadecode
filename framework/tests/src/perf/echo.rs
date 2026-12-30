use std::io;
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use super::{Sample, json, now_ns};
use crate::TestTerminal;

const DRAFT_KEYS: usize = 20;
const ATTACH_QUIET: Duration = Duration::from_millis(200);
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

/// The row the probe's keys showed on, and what it showed before the first of them.
struct Typed {
    row: usize,
    base: String,
}

impl Typed {
    fn new(before: &str, row: usize) -> Self {
        let base = before
            .lines()
            .nth(row)
            .unwrap_or_default()
            .trim_end()
            .to_owned();
        Self { row, base }
    }

    /// The row of `shown` that ends with `draft` and changed since `previous`.
    fn row(previous: &str, shown: &str, draft: &str) -> Option<usize> {
        let old: Vec<&str> = previous.lines().map(str::trim_end).collect();
        shown
            .lines()
            .map(str::trim_end)
            .enumerate()
            .find_map(|(i, line)| {
                (line.ends_with(draft) && old.get(i).copied() != Some(line)).then_some(i)
            })
    }

    /// The keys are gone: their row shows again what it showed before them.
    fn restored(&self, shown: &str) -> bool {
        shown.lines().nth(self.row).map(str::trim_end) == Some(self.base.as_str())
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
        // The reader also needs idle frames to keep the baseline for the next key.
        let draft = read_draft();
        let became_ready = !self.empty_seen && draft.as_deref() == Some("");
        self.empty_seen = draft.as_deref() == Some("");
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
        let cli = facade_drivers::catalog()
            .get(cli)
            .map_err(io::Error::other)?
            .ok_or_else(|| io::Error::other(format!("no input rule for {cli}")))?;
        let observed = Arc::new((Mutex::new(Observations::default()), Condvar::new()));
        let reader = Arc::clone(&observed);
        let term = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut previous = String::new();
            let mut last = None::<Typed>;
            TestTerminal::spawn_observing(command, cols, rows, move |at_ns, screen| {
                let (observations, changed) = &*reader;
                let mut state = observations.lock().unwrap();
                let expected = state
                    .pending
                    .as_ref()
                    .filter(|p| p.sent_ns <= at_ns && p.shown.is_none())
                    .map(|p| p.draft.clone());
                if state.frame(at_ns, || {
                    // The attach banner precedes the first CLI frame.
                    if !screen.on_alternate_screen()
                        || !screen.output_frame_complete()
                        || screen.awaiting_sync_end()
                    {
                        return None;
                    }
                    if facade_kernel::interface::reading::read_wait(cli, &screen.view().into())
                        .is_some()
                    {
                        return None;
                    }
                    let shown = screen.visible_text();
                    if shown.trim().is_empty() {
                        return None;
                    }
                    if let Some(text) = expected {
                        if text.is_empty() {
                            last.take_if(|typed| typed.restored(&shown))?;
                        } else {
                            let row = Typed::row(&previous, &shown, &text)?;
                            let base = last.take().filter(|typed| typed.row == row);
                            last = Some(base.unwrap_or_else(|| Typed::new(&previous, row)));
                        }
                        previous = shown;
                        return Some(text);
                    }
                    previous = shown;
                    Some(String::new())
                }) {
                    changed.notify_all();
                }
            })
        }))
        .map_err(|_| io::Error::other("the probe's attach did not open"))?;
        let (state, changed) = &*observed;
        // TERM-33. Attach may deliver a single redraw in several complete reads.
        let deadline = now_ns() + nanos(Duration::from_secs(10));
        let mut state = state.lock().unwrap();
        loop {
            let now = now_ns();
            let quiet = state.times.last().copied().unwrap_or(now) + nanos(ATTACH_QUIET);
            if state.empty_seen && now >= quiet {
                break;
            }
            if now >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the probe's empty input did not appear",
                ));
            }
            let wake = if state.empty_seen {
                quiet.min(deadline)
            } else {
                deadline
            };
            state = changed
                .wait_timeout(state, Duration::from_nanos(wake - now))
                .unwrap()
                .0;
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

    /// TERM-33. The first nine reads contain only the top of the attach redraw.
    #[cfg(unix)]
    #[test]
    fn the_first_probe_key_waits_for_the_complete_attach_redraw() {
        let mut child = Command::new("sh");
        child.args([
            "-c",
            r#"
            stty raw -echo
            printf '\033[?1049h'
            for i in 1 2 3 4 5 6 7 8 9; do
                printf 'line %s\r\n' "$i"
                sleep 0.02
            done
            printf 'input '
            dd bs=1 count=1 2>/dev/null
            dd bs=1 count=1 >/dev/null 2>&1
            printf '\r\033[Kinput '
            dd bs=1 count=1 >/dev/null 2>&1
        "#,
        ]);
        let mut probe = EchoProbe::spawn(&mut child, "fake", 80, 24).unwrap();
        let key = probe.key(b'k', Duration::from_secs(2));
        let frames = probe.finish();
        let last = frames
            .iter()
            .copied()
            .take_while(|&at| at <= key.sent_ns)
            .last()
            .unwrap();
        assert!(key.sent_ns >= last + 200_000_000);
        assert!(key.on_time_ms().is_some());
    }

    /// Attach can deliver the banner, the empty probe and the echo in three reads.
    #[test]
    fn a_redraw_between_attach_and_the_first_key_updates_the_echo_baseline() {
        let mut state = Observations::default();
        let mut previous = "starting\n".to_string();
        assert!(state.frame(1, || Some(String::new())));
        assert!(!state.frame(2, || {
            previous = "ready\ninput\nfooter\n".into();
            Some(String::new())
        }));
        state.pending = Some(Pending {
            draft: "a".into(),
            sent_ns: 3,
            shown: None,
        });
        assert!(state.frame(4, || {
            Typed::row(&previous, "ready\ninput a\nfooter\n", "a").map(|_| "a".to_string())
        }));
        assert_eq!(state.pending.unwrap().shown.unwrap().index, 2);
    }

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
