//! MSG-29, MSG-31, MSG-32. Drive the real typist with recorded OMP readings, varying
//! which output is in the same PTY prefix and when key receipts and read timers arrive.

use facade_base::model::message::DeliveryStatus;
use facade_screen::Screen;
use tokio::sync::watch;

use super::*;
use crate::messages::tests::{message, messages, post_new};
use crate::messages::{Messages, Settled, number};

const SAMPLES: usize = 32_768;
const SEEDS: [u64; 3] = [
    0x6d6f_702d_7072_6f62,
    0x99c3_08d7_4ae8_f173,
    0x20ac_fd83_764b_0915,
];
const READ_MS: u64 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    SpaceEcho,
    ShiftedDraft,
    BlankFrame,
    GrayRestoration,
    BackspaceEcho,
    NativeClose,
    ViewerTimeout,
    ProbeDeadline,
    AttachInput,
    UserClears,
}

use Event::*;

struct Random(u64);

impl Random {
    fn pick(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }

    fn shuffle(&mut self, events: &mut [Event]) {
        for end in (1..events.len()).rev() {
            events.swap(end, self.pick(end + 1));
        }
    }
}

struct Readings {
    gray: BoxReading,
    space: BoxReading,
    shifted: BoxReading,
    empty: BoxReading,
    attached: BoxReading,
}

impl Readings {
    fn recorded(rule: &Rule) -> Self {
        let mut screen = Screen::new(120, 30, 0);
        screen.feed("\x1b[29;1H \x1b[38;2;107;114;128mπ\x1b[0m\x1b[30;4H".as_bytes());
        let mut frames = include_bytes!("omp-load.log").split(|&byte| byte == b'\n');
        let mut read = || {
            screen.feed(frames.next().unwrap());
            facade_rules::read_box_for_screen(&rule.input, &screen, false)
        };
        let gray = read();
        let space = read();
        let mut shifted = gray.clone();
        let line = shifted.line.as_mut().unwrap();
        line.cursor.0 += 1;
        line.cells.insert(
            0,
            LineCell {
                text: " ".into(),
                dim: false,
                colored: false,
            },
        );
        let mut empty = space.clone();
        empty.line.as_mut().unwrap().cursor.0 -= 1;
        let mut attached = gray.clone();
        attached.info.state = InputState::Draft;
        attached.unsure = false;
        attached.draft = Some("person's draft".into());
        Self {
            gray,
            space,
            shifted,
            empty,
            attached,
        }
    }
}

struct Run<'a> {
    typist: Typist,
    frames: &'a Readings,
    current: &'a BoxReading,
    start: Instant,
    deadline: Instant,
    key: ProbeKey,
    key_at: u64,
    written: u64,
    erase_offered: bool,
    attached: bool,
    pasted: bool,
    wake: Option<Instant>,
    receipt: watch::Receiver<Option<Settled>>,
}

impl<'a> Run<'a> {
    fn new(rule: &'static Rule, post: &Messages, frames: &'a Readings) -> Self {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(10);
        let mut typist = Typist::new("a1", Some(rule), None, post.delivery_handle());
        let (saved, receipt) = post_new(post, message(0, "a1"));
        typist.deliver(MessageTyping::new(
            "a message".into(),
            number(&saved),
            deadline,
            Submission {
                text: "a message".into(),
                sender: Sender::person(),
            },
        ));
        let mut run = Self {
            typist,
            frames,
            current: &frames.gray,
            start,
            deadline,
            key: ProbeKey::Space,
            key_at: 0,
            written: 0,
            erase_offered: false,
            attached: false,
            pasted: false,
            wake: None,
            receipt,
        };
        assert_eq!(run.step(0), b" ");
        run.written = 1;
        assert!(run.step(0).is_empty());
        run
    }

    fn step(&mut self, elapsed: u64) -> Vec<u8> {
        if self.pasted {
            return Vec::new();
        }
        self.typist.wrote(self.written);
        let can_probe = !self.attached;
        let reading = self.current;
        let step = self.typist.step(
            self.start + Duration::from_millis(elapsed),
            self.written,
            self.written + u64::from(self.erase_offered),
            Modes {
                bracketed_paste: true,
                ..Modes::default()
            },
            if can_probe {
                BoxWrites::Allowed
            } else {
                BoxWrites::ObserveOnly
            },
            &|| InputObservation {
                edit_waiting_for_write: false,
                original_frame: false,
                untouched_paste: false,
                current: reading.clone(),
                native_wait: None,
                waits_for_frame: false,
                draft_after_menu: false,
                after_write: false,
                undrawn_since_write: false,
                empty_after_write: None,
                can_probe,
                submitted: None,
                awaiting_after_interaction: false,
            },
        );
        self.erase_offered |= step.write.as_slice() == b"\x7f";
        self.pasted |= matches!(step.delivery, Some(DeliveryWrite::Paste));
        self.wake = step.wake;
        step.write
    }

    fn paint(&mut self, reading: &'a BoxReading, synchronized: bool) {
        if !self.attached {
            self.current = reading;
            self.typist
                .observe_probe_frame(self.key, reading.clone(), true, true, synchronized);
        }
    }

    fn write_backspace(&mut self, elapsed: u64) -> bool {
        self.step(elapsed);
        if self.erase_offered {
            let reading = (!self.attached).then_some(self.current);
            let sent = self.typist.recheck_probe_erase(reading);
            self.erase_offered = false;
            self.written += 1;
            if sent {
                self.key = ProbeKey::Backspace;
                self.key_at = elapsed;
            }
            self.step(elapsed);
            sent
        } else {
            false
        }
    }

    fn attach(&mut self) {
        self.attached = true;
        self.current = &self.frames.attached;
        self.typist.others_write();
    }

    fn clear(&mut self, elapsed: u64) -> bool {
        // The person owns the first frame that proves they cleared the old composer.
        self.typist.others_write();
        self.attached = true;
        self.current = &self.frames.empty;
        self.step(elapsed);
        // The next frame can redraw exactly the old text as a genuine prediction.
        self.attached = false;
        self.current = &self.frames.gray;
        if self.step(elapsed + 1).as_slice() == b" " {
            self.key = ProbeKey::Space;
            self.key_at = elapsed + 1;
            self.written += 1;
            self.step(elapsed + 1);
            true
        } else {
            false
        }
    }

    fn settle_unwritten(&mut self) -> bool {
        self.step(self.deadline.duration_since(self.start).as_millis() as u64);
        matches!(self.receipt.borrow().as_ref(), Some(Settled::Withdrawn(message))
            if message.delivery.status == DeliveryStatus::Failure
                && matches!(message.delivery.reason,
                    Some(DeliveryFailure::InputDraft | DeliveryFailure::InputUnknown))
                && message.delivery.text_written == TextWritten::None
                && message.delivery.enter_written == Some(false))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Draft,
    Empty,
    Cleared,
}
use Family::*;

#[derive(Clone, Copy, Debug)]
struct Action {
    event: Event,
    delay: u64,
    poll: bool,
}

#[derive(Clone, Debug)]
struct Schedule {
    family: Family,
    actions: Vec<Action>,
    gray: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Violation {
    DraftBecameUsable,
    PasteOverDraft,
    ProvenEmptyHeld,
    ClearedDraftHeld,
    PasteBeforeRestoration,
    IncorrectReceipt,
}

fn generate(random: &mut Random, family: Family) -> Schedule {
    let mut order = match family {
        Draft => {
            let mut events = vec![SpaceEcho, ShiftedDraft, BlankFrame];
            random.shuffle(&mut events);
            let handoff = 1 + random.pick(events.len());
            events.insert(handoff, BackspaceEcho);
            events.push(GrayRestoration);
            let mut extras = [NativeClose, ViewerTimeout, ProbeDeadline, AttachInput];
            random.shuffle(&mut extras);
            for &event in &extras[..1 + random.pick(3)] {
                let position = random.pick(events.len() + 1);
                events.insert(position, event);
            }
            events
        }
        Empty => {
            let mut events = vec![SpaceEcho, BackspaceEcho];
            let mut tail = [GrayRestoration, ViewerTimeout, NativeClose, ProbeDeadline];
            random.shuffle(&mut tail);
            events.extend(tail);
            for extra in [BlankFrame, AttachInput] {
                if random.pick(2) == 0 {
                    let index = 2 + random.pick(events.len() - 1);
                    events.insert(index, extra);
                }
            }
            events
        }
        Cleared => {
            let mut events = vec![
                ShiftedDraft,
                BackspaceEcho,
                GrayRestoration,
                UserClears,
                SpaceEcho,
                BackspaceEcho,
                GrayRestoration,
            ];
            if random.pick(2) == 0 {
                events.insert(random.pick(2), SpaceEcho);
            }
            events
        }
    };
    assert!((6..=8).contains(&order.len()));
    if family == Empty && random.pick(16) == 0 {
        // The viewer can show its timed-out frame before the CLI ever closes it.
        let index = order
            .iter()
            .position(|event| *event == NativeClose)
            .unwrap();
        order[index] = GrayRestoration;
    }
    Schedule {
        family,
        gray: random.pick(2) == 0,
        actions: order
            .into_iter()
            .map(|event| Action {
                event,
                delay: random.pick(75) as u64,
                poll: random.pick(2) == 0,
            })
            .collect(),
    }
}

fn simulate(
    schedule: &Schedule,
    rule: &'static Rule,
    post: &Messages,
    readings: &Readings,
) -> Option<Violation> {
    let mut run = Run::new(rule, post, readings);
    let mut draft_present = schedule.family != Empty;
    let mut elapsed = 1;
    let mut painted = false;
    let mut timed_out = false;
    let mut closed = false;
    let mut complete_at = None;
    let mut cleared = false;

    for &Action { event, delay, poll } in &schedule.actions {
        let was_pasted = run.pasted;
        match event {
            SpaceEcho => run.paint(&readings.space, true),
            ShiftedDraft => run.paint(&readings.shifted, true),
            BackspaceEcho => {
                let sent = run.write_backspace(elapsed);
                if schedule.family == Cleared && cleared && !sent {
                    return Some(Violation::ClearedDraftHeld);
                }
            }
            GrayRestoration | BlankFrame if schedule.family == Empty => {
                elapsed = elapsed.max(run.key_at + 1_500);
                painted = true;
                if closed {
                    let reading = if schedule.gray {
                        &readings.gray
                    } else {
                        &readings.empty
                    };
                    run.paint(reading, false);
                    complete_at = Some(elapsed);
                }
            }
            BlankFrame => run.paint(&readings.space, true),
            GrayRestoration => run.paint(&readings.gray, true),
            ViewerTimeout if schedule.family == Empty => {
                elapsed = elapsed.max(run.key_at + 1_660);
                timed_out = painted && !closed;
                if timed_out && !run.attached {
                    run.current = if schedule.gray {
                        &readings.gray
                    } else {
                        &readings.empty
                    };
                }
            }
            NativeClose if schedule.family == Empty => {
                elapsed = elapsed.max(run.key_at + 1_920 + delay);
                closed = true;
                if painted {
                    let reading = if schedule.gray {
                        &readings.gray
                    } else {
                        &readings.empty
                    };
                    run.paint(reading, !timed_out);
                    complete_at = Some(elapsed);
                }
            }
            NativeClose | ViewerTimeout => {}
            ProbeDeadline => elapsed = elapsed.max(run.key_at + 2_000),
            AttachInput => {
                draft_present = true;
                run.attach();
            }
            UserClears => {
                draft_present = false;
                cleared = true;
                if !run.clear(elapsed) {
                    return Some(Violation::ClearedDraftHeld);
                }
                elapsed += 1;
            }
        }

        if schedule.family != Draft || poll || matches!(event, GrayRestoration | ProbeDeadline) {
            run.step(elapsed);
        }
        // The truth belongs to the simulated composer, independent of the probe's evidence.
        if draft_present && run.pasted && !was_pasted {
            return Some(Violation::PasteOverDraft);
        }
        if schedule.family == Empty && run.pasted && !was_pasted && complete_at.is_none() {
            return Some(Violation::PasteBeforeRestoration);
        }
        if draft_present && run.typist.recall(run.current.clone()).info.state == InputState::Usable
        {
            return Some(Violation::DraftBecameUsable);
        }
        elapsed += if schedule.family == Draft {
            delay % 20
        } else {
            1
        };
    }

    if schedule.family == Cleared && cleared && !run.pasted {
        return Some(Violation::ClearedDraftHeld);
    }
    if schedule.family == Empty {
        if let Some(at) = complete_at.filter(|_| !draft_present) {
            let until = run.start + Duration::from_millis(elapsed.max(at + 2 * READ_MS + 1));
            for _ in 0..3 {
                let Some(wake) = run.wake.filter(|wake| *wake <= until && !run.pasted) else {
                    break;
                };
                elapsed = elapsed.max(wake.duration_since(run.start).as_millis() as u64);
                run.step(elapsed);
                elapsed += 1;
            }
            if !run.pasted {
                return Some(Violation::ProvenEmptyHeld);
            }
        } else if !run.pasted && !run.settle_unwritten() {
            return Some(Violation::IncorrectReceipt);
        }
    }
    None
}

/// Keep the stimuli that make the sample meaningful when searching its subsets.
fn valid(schedule: &Schedule) -> bool {
    let events: Vec<_> = schedule.actions.iter().map(|action| action.event).collect();
    match schedule.family {
        Draft => {
            events.contains(&ShiftedDraft)
                && events.contains(&BackspaceEcho)
                && events.contains(&GrayRestoration)
        }
        Empty => events.contains(&SpaceEcho) && events.contains(&BackspaceEcho),
        Cleared => {
            events.contains(&ShiftedDraft)
                && events.contains(&UserClears)
                && events
                    .iter()
                    .filter(|&&event| event == BackspaceEcho)
                    .count()
                    == 2
                && events
                    .iter()
                    .filter(|&&event| event == GrayRestoration)
                    .count()
                    == 2
                && events.contains(&SpaceEcho)
        }
    }
}

/// At this length we can try every shorter sub-sequence of a representative.
fn minimize(
    schedule: &Schedule,
    violation: Violation,
    mut check: impl FnMut(&Schedule) -> Option<Violation>,
) -> Schedule {
    for len in 1..schedule.actions.len() {
        let end = 1u16 << schedule.actions.len();
        for mask in (1..end).filter(|mask| mask.count_ones() as usize == len) {
            let actions = schedule
                .actions
                .iter()
                .copied()
                .enumerate()
                .filter_map(|(index, action)| (mask & (1 << index) != 0).then_some(action))
                .collect();
            let sample = Schedule {
                actions,
                ..schedule.clone()
            };
            if valid(&sample) && check(&sample) == Some(violation) {
                return sample;
            }
        }
    }
    schedule.clone()
}

/// MSG-29, MSG-31, MSG-32. Test each seed with 65,536 event sequences across the two
/// primary families, plus variants where a person clears the draft and the same row returns.
#[test]
fn probe_interleavings_preserve_drafts_and_release_proved_empty_composers() {
    use std::collections::BTreeMap;
    let rule = facade_rules::find("omp").unwrap().unwrap();
    let readings = Readings::recorded(rule);
    let mut failures = BTreeMap::new();
    for seed in SEEDS {
        let (post, _store) = messages();
        let mut random = Random(seed);
        let check = |schedule: &Schedule| simulate(schedule, rule, &post, &readings);
        for family in [Draft, Empty, Cleared] {
            let count = if family == Cleared {
                SAMPLES / 4
            } else {
                SAMPLES
            };
            for _ in 0..count {
                let schedule = generate(&mut random, family);
                if let Some(violation) = check(&schedule) {
                    let (count, shortest) = failures
                        .entry((seed, violation))
                        .or_insert_with(|| (0, minimize(&schedule, violation, check)));
                    *count += 1;
                    if shortest.actions.len() > schedule.actions.len() {
                        *shortest = minimize(&schedule, violation, check);
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "probe violations by seed and kind (count, smallest reproducer): {failures:#?}"
    );
}
