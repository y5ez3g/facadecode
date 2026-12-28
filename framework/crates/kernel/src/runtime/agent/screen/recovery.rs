//! Reconstruct a screen without overwriting a chain until its replacement is published.
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use facade_screen::Screen;

use super::codec::*;
use super::disk::*;
use super::{MAX_LOG_BYTES, SCROLLBACK_ROWS, ScreenLog, forced_checkpoint_losses, warn};

const FALLBACK_SIZE: (u16, u16) = (80, 24);

/// The recovered screen and its append log. An unreadable chain is preserved with no log.
pub(in crate::runtime) struct RecoveredScreen {
    pub screen: Screen,
    pub log: Option<ScreenLog>,
}

/// Reads an ended screen without modifying checkpoint or log contents; blocks and takes no lock.
/// `narrow` is the screen's width of an emoji with U+FE0F (TERM-45), here and below.
pub(in crate::runtime) fn load(
    dir: &Path,
    agent_id: &str,
    narrow: bool,
) -> io::Result<(Screen, Option<String>)> {
    read_saved(dir, agent_id, None, &|| {}, &open_log_file, false, narrow)
        .map(|saved| (saved.screen, saved.title))
}

/// Restores the screen of a run held by the keeper. The CLI's `rule` determines how the screen
/// counts columns (TERM-45). If `log_is_complete` is true, the previous daemon logged everything it
/// read and new output can go into the same log. Otherwise, recovery starts a new log. Blocks
/// without taking a lock.
pub(in crate::runtime) fn recover_screen(
    dir: &Path,
    agent_id: &str,
    rule: Option<&str>,
    terminal_size: Option<(u16, u16)>,
    log_is_complete: bool,
    progress: &dyn Fn(),
) -> RecoveredScreen {
    let narrow = super::narrows_selector(rule);
    let recover = if log_is_complete {
        recover_after_clean_end
    } else {
        recover
    };
    recover(dir, agent_id, terminal_size, progress, narrow)
}

/// Replays and publishes a combined generation for future appends; blocks and takes no lock.
pub(super) fn recover(
    dir: &Path,
    agent_id: &str,
    terminal_size: Option<(u16, u16)>,
    progress: &dyn Fn(),
    narrow: bool,
) -> RecoveredScreen {
    recover_with(
        dir,
        agent_id,
        terminal_size,
        progress,
        &open_log_file,
        narrow,
    )
}

/// Replays after clean handover and continues its log when whole; blocks and takes no lock.
fn recover_after_clean_end(
    dir: &Path,
    agent_id: &str,
    terminal_size: Option<(u16, u16)>,
    progress: &dyn Fn(),
    narrow: bool,
) -> RecoveredScreen {
    let saved = read_saved(
        dir,
        agent_id,
        terminal_size,
        progress,
        &open_log_file,
        false,
        narrow,
    );
    match saved {
        Ok(saved) => {
            if let Some(log) = saved.continue_log(dir, agent_id) {
                RecoveredScreen {
                    log: Some(log),
                    screen: saved.screen,
                }
            } else {
                saved.fold(dir, agent_id)
            }
        }
        Err(e) => unreadable(agent_id, terminal_size, e, narrow),
    }
}

/// Reads the final size from the usable record chain, without feeding output to an engine.
/// This blocks on disk and takes no lock.
pub(in crate::runtime) fn saved_size(dir: &Path) -> (u16, u16) {
    let base = Generations::scan(dir).and_then(|found| choose_checkpoint(dir, &found));
    let Ok(Some((number, captured, _))) = base else {
        return FALLBACK_SIZE;
    };
    let mut dimensions = captured.size();
    let mut next = number;
    while let Ok(Some(mut reader)) = LogReader::open(&log_path(dir, next), &open_log_file) {
        if next > number && reader.requires_own_checkpoint {
            break;
        }
        let complete = loop {
            match reader.next_record() {
                Ok(None) => break true,
                Err(_) => break false,
                Ok(Some(LogRecord::Resize(x, y))) => dimensions = (x, y),
                Ok(Some(_)) => (),
            }
        };
        if !complete {
            break;
        }
        next += 1;
    }
    (dimensions.0.max(2), dimensions.1.max(1))
}

fn recover_with(
    dir: &Path,
    id: &str,
    size: Option<(u16, u16)>,
    progress: &dyn Fn(),
    opener: OpenLog<'_>,
    narrow: bool,
) -> RecoveredScreen {
    match read_saved(dir, id, size, progress, opener, true, narrow) {
        Err(e) => unreadable(id, size, e, narrow),
        Ok(saved) => saved.fold(dir, id),
    }
}
fn empty(size: Option<(u16, u16)>, narrow: bool) -> Screen {
    let dimensions = size.unwrap_or(FALLBACK_SIZE);
    let mut screen = Screen::new(dimensions.0, dimensions.1, SCROLLBACK_ROWS);
    screen.set_narrow_selector(narrow);
    screen
}
fn unreadable(
    id: &str,
    size: Option<(u16, u16)>,
    failure: io::Error,
    narrow: bool,
) -> RecoveredScreen {
    warn(&format!(
        "could not read the screen files of {id}: {failure}; its screen starts empty, and its output is not saved until Facade restarts"
    ));
    RecoveredScreen {
        screen: empty(size, narrow),
        log: None,
    }
}

fn choose_checkpoint(
    dir: &Path,
    inventory: &Generations,
) -> io::Result<Option<(u64, Checkpoint, Vec<u8>)>> {
    let Some(current) = inventory.current else {
        return Ok(None);
    };
    for &number in inventory.numbers.range(..=current).rev() {
        match std::fs::read(checkpoint_path(dir, number)) {
            Ok(bytes) => {
                if let Some(captured) = Checkpoint::decode(&bytes) {
                    return Ok(Some((number, captured, bytes)));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

#[derive(Copy, Clone, PartialEq, Eq)]
struct Position {
    generation: u64,
    offset: u64,
}
/// The records screen log `number` holds, as far as they read.
fn records_in(dir: &Path, number: u64) -> u64 {
    let Ok(Some(mut reader)) = LogReader::open(&log_path(dir, number), &open_log_file) else {
        return 0;
    };
    let mut records = 0;
    while let Ok(Some(_)) = reader.next_record() {
        records += 1;
    }
    records
}

struct Extent {
    generation: u64,
    start: u64,
    end: u64,
    /// Records read from the log.
    records: u64,
}
struct Forced {
    at: Position,
    data: Vec<u8>,
    losses: Vec<&'static str>,
}
struct Replay {
    screen: Screen,
    title: Option<String>,
    extents: Vec<Extent>,
    clean: Option<Position>,
    forced: Option<Forced>,
    end: Position,
}
impl Replay {
    fn walk(
        dir: &Path,
        generation: u64,
        captured: &Checkpoint,
        stop: Option<Position>,
        progress: &dyn Fn(),
        opener: OpenLog<'_>,
        narrow: bool,
    ) -> io::Result<Self> {
        let screen = captured.restore(narrow);
        let start = Position {
            generation,
            offset: 0,
        };
        let mut replay = Self {
            clean: screen.at_clean_point().then_some(start),
            screen,
            title: captured.title.clone(),
            extents: Vec::new(),
            forced: None,
            end: start,
        };
        let mut number = generation;
        let mut bytes = 0;
        let header = LOG_HEADER_REQUIRES_OWN_CHECKPOINT.len() as u64;
        let mut tail = header;
        while let Some(mut reader) = LogReader::open(&log_path(dir, number), opener)? {
            if number != generation && reader.requires_own_checkpoint {
                break;
            }
            let start = reader.offset;
            let mut records = 0;
            let complete = loop {
                if stop == Some(replay.end) {
                    break false;
                }
                let previous = reader.offset;
                let record = match reader.next_record() {
                    Err(LogReadError::Io(e)) => return Err(e),
                    Err(LogReadError::Damaged) => break false,
                    Ok(None) => break true,
                    Ok(Some(record)) => record,
                };
                records += 1;
                let length = reader.offset - previous;
                let step = 4 * 1024 * 1024;
                if (bytes + length) / step != bytes / step {
                    progress();
                }
                bytes += length;
                if let Some(title) = record.apply(&mut replay.screen) {
                    replay.title = (!title.is_empty()).then_some(title);
                }
                replay.end = Position {
                    generation: number,
                    offset: reader.offset,
                };
                tail += length;
                if replay.screen.at_clean_point() {
                    replay.clean = Some(replay.end);
                    replay.forced = None;
                    tail = header;
                } else if stop.is_none() && tail + MAX_RECORD_BYTES > MAX_LOG_BYTES {
                    replay.forced = Some(Forced {
                        at: replay.end,
                        data: replay.checkpoint(),
                        losses: forced_checkpoint_losses(&replay.screen),
                    });
                    tail = header;
                }
            };
            replay.extents.push(Extent {
                generation: number,
                start,
                end: reader.offset,
                records,
            });
            if !complete {
                break;
            }
            number += 1;
        }
        Ok(replay)
    }

    fn checkpoint(&self) -> Vec<u8> {
        Checkpoint::capture_with_title(&self.screen, self.title.as_deref()).encode()
    }
}

struct Saved {
    inventory: Generations,
    base: Option<u64>,
    last: Option<u64>,
    screen: Screen,
    title: Option<String>,
    checkpoint: Vec<u8>,
    from: Position,
    logs: Vec<Extent>,
    synced: Option<io::Result<()>>,
}
fn read_saved(
    dir: &Path,
    id: &str,
    size: Option<(u16, u16)>,
    progress: &dyn Fn(),
    opener: OpenLog<'_>,
    sync: bool,
    narrow: bool,
) -> io::Result<Saved> {
    create_agent_dir(dir)?;
    let inventory = Generations::scan(dir)?;
    let base = choose_checkpoint(dir, &inventory)?;
    let synced = if sync { Some(sync_dir(dir)) } else { None };
    let Some((number, captured, bytes)) = base else {
        if !inventory.numbers.is_empty() {
            warn(&format!(
                "no valid screen checkpoint for {id}; its screen starts empty"
            ));
        }
        let screen = empty(size, narrow);
        let checkpoint = Checkpoint::capture(&screen).encode();
        let from = Position {
            generation: inventory.last() + 1,
            offset: 0,
        };
        return Ok(Saved {
            screen,
            title: None,
            checkpoint,
            from,
            inventory,
            base: None,
            last: None,
            logs: Vec::new(),
            synced,
        });
    };
    if Some(number) != inventory.current {
        warn(&format!(
            "the published checkpoint of {id} is damaged; recovering from checkpoint {number}"
        ));
    }
    let complete = Replay::walk(dir, number, &captured, None, progress, opener, narrow)?;
    let last = complete
        .extents
        .last()
        .map_or(number, |extent| extent.generation);
    let initial = Position {
        generation: number,
        offset: 0,
    };
    let (checkpoint, from) = if let Some(forced) = complete.forced {
        warn(&format!(
            "the screen log of {id} holds more than {} MiB after its last clean point; recovery checkpoints where the records reach that size, so a later recovery loses {}",
            MAX_LOG_BYTES / (1024 * 1024),
            forced.losses.join(" and ")
        ));
        (forced.data, forced.at)
    } else if let Some(clean) = complete.clean {
        if clean == complete.end {
            (complete.checkpoint(), clean)
        } else if clean == initial {
            (bytes, initial)
        } else {
            let prefix = Replay::walk(
                dir,
                number,
                &captured,
                Some(clean),
                progress,
                opener,
                narrow,
            )?;
            (prefix.checkpoint(), clean)
        }
    } else {
        (bytes, initial)
    };
    Ok(Saved {
        inventory,
        base: Some(number),
        last: Some(last),
        screen: complete.screen,
        title: complete.title,
        checkpoint,
        from,
        logs: complete.extents,
        synced,
    })
}
impl Saved {
    fn continue_log(&self, dir: &Path, id: &str) -> Option<ScreenLog> {
        let base = self.base?;
        let extent = self.logs.last()?;
        if self.inventory.current != Some(base)
            || self.last != Some(base)
            || self.inventory.last() != base
            || extent.generation != base
        {
            return None;
        }
        let file = OpenOptions::new()
            .append(true)
            .open(log_path(dir, base))
            .ok()?;
        let length = file.metadata().ok()?.len();
        if length != extent.end {
            return None;
        }
        let mut log = ScreenLog::open(dir.into(), id, base, Some(file), length);
        log.output_since_capture = extent.end - extent.start;
        log.records = extent.records;
        log.recovered_title.clone_from(&self.title);
        Some(log)
    }
    fn fold(mut self, dir: &Path, id: &str) -> RecoveredScreen {
        let next = self.inventory.last() + 1;
        let synchronized = self.synced.take().unwrap_or_else(|| sync_dir(dir));
        if let Some(last) = self.last {
            let _ = delete_generations(dir, self.inventory.numbers.range(last + 1..));
        }
        if synchronized.is_ok()
            && let Some(base) = self.base
            && let Err(e) = delete_generations(dir, self.inventory.numbers.range(..base))
        {
            warn(&format!(
                "could not delete all screen files of {id} before checkpoint {base}: {e}"
            ));
        }
        let writing = synchronized.and_then(|()| self.write_fold(dir, next));
        let mut log = match writing {
            Ok((file, bytes, cleanup)) => {
                let mut log = ScreenLog::open(dir.into(), id, next, Some(file), bytes);
                log.records = records_in(dir, next);
                log.cleaned_up(next, cleanup);
                log
            }
            Err(e) => {
                let _ = remove_file(&checkpoint_path(dir, next));
                let _ = remove_file(&log_path(dir, next));
                let mut log = ScreenLog::open(dir.into(), id, next - 1, None, 0);
                log.published = self.base.unwrap_or_default();
                log.cleanup_after_sync = Some(log.published);
                log.log_failure(&format!(
                    "could not write combined checkpoint {next} and its screen log: {e}"
                ));
                log
            }
        };
        log.recovered_title = self.title;
        RecoveredScreen {
            screen: self.screen,
            log: Some(log),
        }
    }
    fn write_fold(&self, dir: &Path, next: u64) -> io::Result<(File, u64, Cleanup)> {
        write_synced(&checkpoint_path(dir, next), &self.checkpoint)?;
        let (mut output, mut length) = create_log(dir, next, true)?;
        for extent in &self.logs {
            if extent.generation < self.from.generation {
                continue;
            }
            let start = if extent.generation == self.from.generation {
                extent.start.max(self.from.offset)
            } else {
                extent.start
            };
            if extent.end <= start {
                continue;
            }
            let mut source = File::open(log_path(dir, extent.generation))?;
            source.seek(SeekFrom::Start(start))?;
            length += io::copy(&mut source.take(extent.end - start), &mut output)?;
        }
        output.sync_all()?;
        let cleanup = publish(dir, next, next)?;
        Ok((output, length, cleanup))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::agent::screen::admission::Writers;
    use crate::runtime::agent::screen::tests::{
        Recorder, copy_dir, generations, make_undeletable, numbered_lines, recover_quietly, state,
        temp_dir,
    };
    use crate::runtime::agent::screen::{CHECKPOINT_AFTER_BYTES, LoggedScreen, MAX_FEED_BYTES};
    use facade_screen::RedrawScrollback;

    #[test]
    fn a_crash_inside_the_last_record_drops_only_that_record() {
        let (_folder, dir) = temp_dir("truncated");
        let mut recorder = Recorder::new(&dir, 40, 6);
        // Older checkpoints kept the title in metadata alone.
        let checkpoint = Checkpoint::capture_with_title(&recorder.screen, Some("checkpoint title"));
        write_checkpoint(&dir, 1, &checkpoint).unwrap();
        let (screen, title) = load(&dir, "a1", false).unwrap();
        assert_eq!(title.as_deref(), Some("checkpoint title"));
        let mut viewer = Screen::new(40, 6, SCROLLBACK_ROWS);
        let drawn = viewer.feed(&screen.redraw(RedrawScrollback::default()));
        assert_eq!(drawn.title_change.as_deref(), Some("checkpoint title"));

        recorder.output(b"first line\r\n\x1b]0;a title\x07");
        recorder.resize(30, 6);
        recorder.output(b"second line\r\n");
        let complete = state(&recorder.screen);
        let length = std::fs::metadata(log_path(&dir, 1)).unwrap().len();
        recorder.output(b"third \xe2\x82\xac line\r\n");
        let last = std::fs::metadata(log_path(&dir, 1)).unwrap().len();
        let copy = dir.with_file_name("a1-copy");
        for cut in length..last {
            copy_dir(&dir, &copy);
            OpenOptions::new()
                .write(true)
                .open(log_path(&copy, 1))
                .unwrap()
                .set_len(cut)
                .unwrap();
            let recovered = recover_quietly(&copy, None);
            assert_eq!(
                state(&recovered.screen),
                complete,
                "log cut at byte {cut} of {last}"
            );
        }
        copy_dir(&dir, &copy);
        let recovered = recover_quietly(&copy, None);
        assert_eq!(state(&recovered.screen), state(&recorder.screen));
        assert_eq!(
            recovered.log.unwrap().recovered_title.as_deref(),
            Some("a title")
        );
        let (screen, title) = load(&copy, "a1", false).unwrap();
        assert_eq!(title.as_deref(), Some("a title"));
        let mut viewer = Screen::new(30, 6, SCROLLBACK_ROWS);
        let drawn = viewer.feed(&screen.redraw(RedrawScrollback::default()));
        assert_eq!(drawn.title_change.as_deref(), Some("a title"));
    }

    /// The log of agent a1 in `dir`'s generation `generation`, and its length.
    fn log_length(dir: &Path, generation: u64) -> u64 {
        std::fs::metadata(log_path(dir, generation)).unwrap().len()
    }

    #[test]
    fn after_a_clean_end_output_goes_on_in_the_published_log_and_a_crash_recovery_gives_the_same_screen()
     {
        let (_folder, dir) = temp_dir("cleanend");
        let mut recorder = Recorder::new(&dir, 40, 6);
        recorder.output(&numbered_lines(0, 20));
        recorder.resize(30, 6);
        recorder.output(b"before the takeover \xe2\x82\xac\r\n");
        let Recorder { screen, log } = recorder;
        drop(log);
        let (files, length) = (generations(&dir), log_length(&dir, 1));
        let recovered = recover_after_clean_end(&dir, "a1", None, &|| {}, false);
        assert_eq!(state(&recovered.screen), state(&screen));
        assert_eq!(
            (generations(&dir), log_length(&dir, 1)),
            (files.clone(), length),
            "a clean end's recovery writes nothing"
        );
        let mut next = Recorder {
            screen: recovered.screen,
            log: recovered.log.expect("the log goes on"),
        };
        next.output(b"after the takeover\r\n");
        next.resize(40, 6);
        assert!(
            log_length(&dir, 1) > length && generations(&dir) == files,
            "the output goes on in the published log"
        );
        // A crash now: the next recovery replays both daemons' output from the same checkpoint.
        let copy = dir.with_file_name("a1-copy");
        copy_dir(&dir, &copy);
        assert_eq!(
            state(&recover_quietly(&copy, None).screen),
            state(&next.screen)
        );
        // A crash inside a record the new daemon appended drops only that record.
        let (complete, whole) = (state(&next.screen), log_length(&dir, 1));
        next.output(b"cut \xe2\x82\xac short\r\n");
        for cut in whole..log_length(&dir, 1) {
            copy_dir(&dir, &copy);
            OpenOptions::new()
                .write(true)
                .open(log_path(&copy, 1))
                .unwrap()
                .set_len(cut)
                .unwrap();
            assert_eq!(
                state(&recover_quietly(&copy, None).screen),
                complete,
                "log cut at byte {cut}"
            );
        }
    }

    #[test]
    fn files_a_clean_end_does_not_leave_are_folded_as_after_a_crash() {
        let (_folder, dir) = temp_dir("notclean");
        let mut recorder = Recorder::new(&dir, 40, 6);
        recorder.output(b"whole\r\n");
        let complete = state(&recorder.screen);
        let whole = log_length(&dir, 1);
        recorder.output(b"cut short\r\n");
        let copy = dir.with_file_name("a1-copy");
        // A log whose last record is cut: the new daemon appends nothing after it, and the fold
        // drops that record.
        copy_dir(&dir, &copy);
        OpenOptions::new()
            .write(true)
            .open(log_path(&copy, 1))
            .unwrap()
            .set_len(whole + 3)
            .unwrap();
        let recovered = recover_after_clean_end(&copy, "a1", None, &|| {}, false);
        assert_eq!(state(&recovered.screen), complete);
        assert_eq!(
            recovered.log.as_ref().map(|log| log.generation),
            Some(2),
            "{:?}",
            generations(&copy)
        );
        // A log after the published one that follows unlogged output, which no replay reads: a fold
        // deletes it, so the published log is not appended to with that log after it.
        copy_dir(&dir, &copy);
        create_log(&copy, 2, true).unwrap();
        let recovered = recover_after_clean_end(&copy, "a1", None, &|| {}, false);
        assert_eq!(
            recovered.log.as_ref().map(|log| log.generation),
            Some(3),
            "{:?}",
            generations(&copy)
        );
        assert!(!log_path(&copy, 2).exists(), "{:?}", generations(&copy));
        // A checkpoint under way when that daemon ended: its log goes on after the published one's,
        // and the two are folded.
        let _job = recorder.capture();
        recorder.output(b"in the next generation\r\n");
        let recovered = recover_after_clean_end(&dir, "a1", None, &|| {}, false);
        assert_eq!(state(&recovered.screen), state(&recorder.screen));
        assert_eq!(
            recovered.log.as_ref().map(|log| log.generation),
            Some(3),
            "{:?}",
            generations(&dir)
        );
    }

    #[test]
    fn a_damaged_published_checkpoint_falls_back_to_the_generation_before_it() {
        let (_folder, dir) = temp_dir("fallback");
        let mut recorder = Recorder::new(&dir, 40, 6);
        recorder.output(&numbered_lines(0, 40));
        let job = recorder.capture();
        recorder.finish(job).unwrap();
        recorder.output(&numbered_lines(40, 80));
        let job = recorder.capture();
        recorder.finish(job).unwrap();
        recorder.output(&numbered_lines(80, 90));
        // After the second publication, generations 2 and 3 remain: the fallback and the current
        // one.
        assert_eq!(
            generations(&dir),
            ["2.checkpoint", "2.log", "3.checkpoint", "3.log", "current"]
        );
        let mut damaged = std::fs::read(checkpoint_path(&dir, 3)).unwrap();
        let middle = damaged.len() / 2;
        damaged[middle] ^= 1;
        std::fs::write(checkpoint_path(&dir, 3), damaged).unwrap();
        let recovered = recover_quietly(&dir, None);
        assert_eq!(state(&recovered.screen), state(&recorder.screen));
        assert_eq!(
            generations(&dir),
            ["4.checkpoint", "4.log", "current"],
            "the fold leaves one checkpoint and one log"
        );
    }

    #[test]
    fn a_resize_after_a_checkpoint_replays_at_the_sizes_the_output_had() {
        let (_folder, dir) = temp_dir("resize");
        let mut recorder = Recorder::new(&dir, 80, 10);
        recorder.output(
            b"\x1b[2;70Hfar right\x1b[5;1Hwide line that is longer than forty columns, so it wraps \
              when narrow\r\n",
        );
        let job = recorder.capture();
        recorder.finish(job).unwrap();
        recorder.output(b"\x1b[3;60Hlater\x1b[3;62H\x1b[K\x1b[8;1Hbefore resize");
        recorder.resize(40, 10);
        recorder.output(
            b"\x1b[1;35Hedge\x1b[6;1H\x1b[2Kafter resize, a line longer than forty columns",
        );
        let recovered = recover_quietly(&dir, None);
        assert_eq!(state(&recovered.screen), state(&recorder.screen));
    }

    #[test]
    fn saved_size_is_the_size_recovery_restores_with_resizes_logged_after_the_checkpoint() {
        // After a restart, an ended agent takes its size from `saved_size`, which follows the chain
        // `replay` follows on its own.
        let (_folder, dir) = temp_dir("savedsize");
        let mut recorder = Recorder::new(&dir, 80, 10);
        recorder.output(b"before\r\n");
        recorder.resize(60, 12);
        let job = recorder.capture();
        recorder.finish(job).unwrap();
        assert_eq!(saved_size(&dir), (60, 12), "the checkpoint's size");
        recorder.resize(100, 30);
        recorder.output(b"after\r\n");
        recorder.resize(90, 25);
        assert_eq!(
            saved_size(&dir),
            (90, 25),
            "the last size logged after the checkpoint"
        );
        // A checkpoint taken and not yet published: the chain goes on into the next generation's
        // log.
        let _never_published = recorder.capture();
        recorder.resize(70, 20);
        assert_eq!(
            saved_size(&dir),
            (70, 20),
            "the last size logged in the next generation's log"
        );
        let recovered = recover_quietly(&dir, None);
        assert_eq!(
            (recovered.screen.cols(), recovered.screen.rows()),
            (70, 20),
            "the size recovery restores"
        );
    }

    #[test]
    fn the_logged_size_is_the_agent_s_size_and_the_terminal_s_counts_only_without_a_checkpoint() {
        let (_folder, dir) = temp_dir("loggedsize");
        let mut recorder = Recorder::new(&dir, 80, 10);
        recorder.output(b"some text\r\n");
        recorder.resize(60, 12);
        // A terminal left one column narrower by a recovery that ended inside its nudge does not
        // change the agent's size.
        for _ in 0..3 {
            let recovered = recover_quietly(&dir, Some((59, 12)));
            assert_eq!((recovered.screen.cols(), recovered.screen.rows()), (60, 12));
        }
        let empty = dir.with_file_name("a2");
        let recovered = recover_quietly(&empty, Some((59, 12)));
        assert_eq!(
            (recovered.screen.cols(), recovered.screen.rows()),
            (59, 12),
            "without a checkpoint, the terminal's size is all there is"
        );
    }

    #[test]
    fn crashes_before_a_fold_is_published_never_replay_a_line_twice() {
        let (_folder, dir) = temp_dir("refold");
        let mut recorder = Recorder::new(&dir, 40, 6);
        recorder.output(&numbered_lines(0, 60));
        let job = recorder.capture();
        recorder.finish(job).unwrap();
        recorder.output(&numbered_lines(60, 90));
        // Leave an unfinished sequence so recovery must keep the records after its checkpoint.
        recorder.output(b"tail \x1b[3");
        let expected = state(&recorder.screen);
        let copy = dir.with_file_name("a1-copy");
        let mut candidate: Option<String> = None;
        for attempt in 0..4 {
            // Simulate a recovery that deletes an unpublished candidate, writes its replacement,
            // and ends before publishing it.
            copy_dir(&dir, &copy);
            let _ = recover_quietly(&copy, None);
            let folded = std::fs::read_to_string(copy.join("current"))
                .unwrap()
                .trim()
                .to_string();
            if let Some(earlier) = candidate.replace(folded.clone()) {
                assert!(
                    folded.parse::<u64>().unwrap() > earlier.parse::<u64>().unwrap(),
                    "recovery chooses a checkpoint number above every file on disk"
                );
                std::fs::remove_file(dir.join(format!("{earlier}.checkpoint"))).unwrap();
                std::fs::remove_file(dir.join(format!("{earlier}.log"))).unwrap();
            }
            for file in [format!("{folded}.checkpoint"), format!("{folded}.log")] {
                std::fs::copy(copy.join(&file), dir.join(&file)).unwrap();
            }
            copy_dir(&dir, &copy);
            let recovered = recover_quietly(&copy, None);
            assert_eq!(state(&recovered.screen), expected, "attempt {attempt}");
            assert_eq!(
                generations(&copy).len(),
                3,
                "the next recovery deletes the unpublished candidate: {:?}",
                generations(&copy)
            );
        }
        let recovered = recover_quietly(&dir, None);
        assert_eq!(state(&recovered.screen), expected);
        assert_eq!(generations(&dir).len(), 3, "{:?}", generations(&dir));
    }

    #[test]
    fn an_unfinished_state_is_kept_raw_so_a_third_recovery_equals_the_original_chain() {
        let cases: [(&[u8], &[u8]); 4] = [
            (
                b"main text\r\n\x1b[?1049h\x1b[2;3Halternate",
                b" more\x1b[?1049lback on main",
            ),
            (b"plain \x1b[3", b"1mRED\x1b[0m done"),
            (b"euro \xe2\x82", b"\xac sign"),
            (b"\x1b[?2026hhalf a fr", b"ame\x1b[?2026l shown"),
        ];
        for (case, (unfinished, continuation)) in cases.iter().enumerate() {
            let (_folder, dir) = temp_dir(&format!("unfinished{case}"));
            let mut recorder = Recorder::new(&dir, 40, 6);
            recorder.output(&numbered_lines(0, 30));
            let job = recorder.capture();
            recorder.finish(job).unwrap();
            recorder.output(&numbered_lines(30, 40));
            recorder.output(unfinished);
            let second = recover_quietly(&dir, None);
            drop(second);
            let mut third = recover_quietly(&dir, None);
            third.screen.feed(continuation);
            recorder.output(continuation);
            assert_eq!(state(&third.screen), state(&recorder.screen), "case {case}");
        }
    }

    #[test]
    fn a_synchronized_update_the_daemon_ended_is_replayed_where_it_ended() {
        // Follow the synchronized-update end with a resize, a title change, or the rest of an
        // unfinished sequence.
        let after_end: [&[&[u8]]; 3] = [
            &[b"RESIZE"],
            &[b"\x1b]0;new title\x07", b"\x1b[?2026l"],
            &[b"\x1b[3", b"1mRED\x1b[0m"],
        ];
        for (case, steps) in after_end.iter().enumerate() {
            let (_folder, dir) = temp_dir(&format!("syncend{case}"));
            let mut recorder = Recorder::new(&dir, 80, 6);
            recorder.output(b"\x1b]0;old title\x07\x1b[?2026h\x1b[1;70HMARK");
            if case == 2 {
                recorder.output(steps[0]);
            }
            assert!(recorder.screen.synchronized_update_deadline().is_some());
            recorder.end_sync();
            match case {
                0 => recorder.resize(40, 6),
                1 => recorder.output(steps[0]),
                _ => recorder.output(steps[1]),
            }
            recorder.output(b"\x1b[?2026l tail");
            let recovered = recover_quietly(&dir, None);
            assert_eq!(
                state(&recovered.screen),
                state(&recorder.screen),
                "case {case}"
            );
        }
    }

    #[test]
    fn a_fold_whose_unclean_records_would_fill_a_log_checkpoints_where_they_do() {
        let (_folder, dir) = temp_dir("foldcap");
        let mut recorder = Recorder::new(&dir, 80, 6);
        recorder.output(b"MAIN\r\n\x1b[?1049hALT");
        // Fill the first log without reaching a clean point. Test a crash there, then another after
        // an unpublished forced checkpoint and a second full log.
        let chunk = vec![0u8; 64 * 1024];
        while !recorder.log.must_force_checkpoint() {
            recorder.output(&chunk);
        }
        let one_log = dir.with_file_name("a1-one-log");
        copy_dir(&dir, &one_log);
        let _never_published = recorder.capture();
        while recorder.log.log_bytes + MAX_RECORD_BYTES <= MAX_LOG_BYTES {
            recorder.output(&chunk);
        }
        let two_logs = dir.with_file_name("a1-two-logs");
        copy_dir(&dir, &two_logs);
        for copy in [&one_log, &two_logs] {
            let recovered = recover_quietly(copy, None);
            assert_eq!(recovered.screen.text(6), recorder.screen.text(6));
            let folded =
                std::fs::metadata(log_path(copy, recovered.log.as_ref().unwrap().generation))
                    .unwrap()
                    .len();
            assert!(
                folded + MAX_RECORD_BYTES <= MAX_LOG_BYTES,
                "{}: the folded log holds {folded} bytes, too many for the next record",
                copy.display()
            );
            // The actor can keep appending without sealing the log. Recovery must include those
            // records and keep the combined log within its limit.
            let (mut log, mut screen) = (recovered.log.unwrap(), recovered.screen);
            log.append_output(b"\r\nAFTER");
            screen.feed(b"\r\nAFTER");
            assert!(log.file.is_some(), "the log was sealed");
            drop(log);
            let again = recover_quietly(copy, None);
            assert_eq!(again.screen.text(6), screen.text(6));
            let refolded = std::fs::metadata(log_path(copy, again.log.unwrap().generation))
                .unwrap()
                .len();
            assert!(
                refolded <= folded + output_record(b"\r\nAFTER").len() as u64,
                "the log grew from {folded} to {refolded} bytes"
            );
        }
        // Once the CLI is back on the main screen, the fold starts from that clean point instead,
        // and keeps the main screen.
        recorder.output(b"\x1b[?1049lBACK");
        recover_quietly(&dir, None);
        assert_eq!(
            recover_quietly(&dir, None).screen.text(6),
            recorder.screen.text(6)
        );
    }

    #[test]
    fn a_fold_that_cannot_be_published_is_removed_and_its_generation_created_again() {
        let (_folder, dir) = temp_dir("foldfailed");
        let mut recorder = Recorder::new(&dir, 40, 6);
        recorder.output(b"FIRST\r\n");
        let job = recorder.capture();
        recorder.finish(job).unwrap();
        recorder.output(b"SECOND\r\n");
        std::fs::create_dir(dir.join("current.next")).unwrap();
        let recovered = recover_quietly(&dir, None);
        assert_eq!(recovered.screen.text(10), ["FIRST", "SECOND"]);
        // Recovery synced the folder first and deleted generation 1, below the one it started from;
        // the failed fold is removed.
        assert_eq!(
            generations(&dir),
            ["2.checkpoint", "2.log", "current", "current.next"]
        );
        std::fs::remove_dir(dir.join("current.next")).unwrap();
        let (mut log, mut screen) = (recovered.log.unwrap(), recovered.screen);
        assert!(log.file.is_none(), "the log starts sealed");
        screen.feed(b"THIRD\r\n");
        let job = log
            .prepare_checkpoint(Checkpoint::capture(&screen))
            .expect("expected a log for the checkpoint");
        assert_eq!(
            job.generation, 3,
            "retry the same checkpoint and log number"
        );
        let cleanup = job.run().unwrap();
        log.finish_checkpoint(Ok(Ok(cleanup)));
        assert_eq!(
            generations(&dir),
            ["2.checkpoint", "2.log", "3.checkpoint", "3.log", "current"],
            "the recovered checkpoint and log remain as the fallback"
        );
        let mut damaged = std::fs::read(checkpoint_path(&dir, 3)).unwrap();
        damaged[30] ^= 1;
        std::fs::write(checkpoint_path(&dir, 3), damaged).unwrap();
        assert_eq!(
            recover_quietly(&dir, None).screen.text(10),
            ["FIRST", "SECOND"]
        );
    }

    #[test]
    fn a_fold_published_before_its_cleanup_fails_stays_published() {
        let (_folder, dir) = temp_dir("foldcleanup");
        let mut recorder = Recorder::new(&dir, 40, 6);
        recorder.output(b"FIRST\r\n");
        let job = recorder.capture();
        recorder.finish(job).unwrap();
        recorder.output(b"SECOND\r\n");
        // Prevent deletion of the oldest log. Cleanup must still delete the other obsolete
        // generations before returning the error.
        make_undeletable(&log_path(&dir, 1));
        let recovered = recover_quietly(&dir, None);
        assert_eq!(recovered.screen.text(10), ["FIRST", "SECOND"]);
        assert!(
            recovered.log.as_ref().is_some_and(|log| log.file.is_some()),
            "the fold is published, so the actor logs into it"
        );
        drop(recovered);
        assert_eq!(
            recover_quietly(&dir, None).screen.text(10),
            ["FIRST", "SECOND"]
        );
    }

    #[test]
    fn replaying_a_long_run_of_resizes_reports_progress() {
        let (_folder, dir) = temp_dir("resizeprogress");
        let mut recorder = Recorder::new(&dir, 80, 24);
        let mut logged = 0;
        for rows in [24, 25].into_iter().cycle() {
            recorder.log.append_resize(80, rows);
            logged += resize_record(80, rows).len() as u64;
            if logged > CHECKPOINT_AFTER_BYTES {
                break;
            }
        }
        let reports = std::cell::Cell::new(0);
        recover(&dir, "a1", None, &|| reports.set(reports.get() + 1), false);
        assert!(
            reports.get() >= 1,
            "no progress over {logged} bytes of resizes"
        );
    }

    /// Reads `left` bytes from `inner`, then fails, to simulate a disk read failure.
    struct FailingAfter {
        inner: File,
        left: usize,
    }

    impl Read for FailingAfter {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.left == 0 {
                return Err(io::Error::other("a disk read failed"));
            }
            let wanted = buffer.len().min(self.left);
            let read = self.inner.read(&mut buffer[..wanted])?;
            self.left -= read;
            Ok(read)
        }
    }

    #[test]
    fn a_recovery_whose_log_fails_inside_a_record_leaves_the_files_to_the_next_one() {
        let (_folder, dir) = temp_dir("readfailure");
        let mut recorder = Recorder::new(&dir, 40, 6);
        recorder.output(b"FIRST\r\n");
        let job = recorder.capture();
        recorder.finish(job).unwrap();
        recorder.output(b"SECOND\r\n");
        recorder.output(&vec![0u8; MAX_FEED_BYTES]);
        drop(recorder);
        let files = || {
            generations(&dir)
                .iter()
                .map(|name| (name.clone(), std::fs::read(dir.join(name)).unwrap()))
                .collect::<Vec<_>>()
        };
        let before = files();
        // Generation 2's log fails after its first 8192 bytes, inside the body of its second
        // record.
        let failing = log_path(&dir, 2);
        let recovered = recover_with(
            &dir,
            "a1",
            None,
            &|| {},
            &|path| {
                let file = File::open(path)?;
                Ok(if path == failing {
                    Box::new(FailingAfter {
                        inner: file,
                        left: 8192,
                    }) as Box<dyn Read>
                } else {
                    Box::new(file)
                })
            },
            false,
        );
        assert!(
            recovered.screen.text(10).is_empty() && recovered.log.is_none(),
            "a read error is not a damaged record"
        );
        assert_eq!(files(), before);
        assert_eq!(
            recover_quietly(&dir, None).screen.text(10),
            ["FIRST", "SECOND"]
        );
    }

    /// TERM-45: a screen for a CLI that draws an emoji with U+FE0F one column wide stays so when it
    /// is read again from its checkpoint and log, loaded, held with its log or recovered.
    #[tokio::test]
    async fn term_45_a_screen_read_from_its_files_keeps_a_selected_emoji_narrow() {
        static WRITERS: Writers = Writers::new();
        let (_folder, dir) = temp_dir("narrow-selector");
        // Where the letter after the emoji stands on each of the first two rows.
        let columns = |screen: &Screen| {
            let view = screen.view();
            [0, 1].map(|row| {
                let letter = view.rows[row].iter().find(|cell| cell.text() == "x");
                letter.map(|cell| cell.column)
            })
        };
        let mut logged = LoggedScreen::create(dir.clone(), "a1", 40, 6).await;
        logged.set_narrow_selector(true);
        logged.feed("\u{2708}\u{fe0f}x\r\n".as_bytes());
        logged.log.as_mut().unwrap().output_since_capture = CHECKPOINT_AFTER_BYTES;
        logged.log.as_mut().unwrap().log_bytes = MAX_LOG_BYTES;
        logged.checkpoint_with_writers(&WRITERS);
        let written = logged.checkpoint_written().await;
        logged.finish_checkpoint(written);
        // The first row now comes from the checkpoint, and the second from the log after it.
        logged.feed("\u{2708}\u{fe0f}x".as_bytes());
        assert_eq!(columns(logged.screen()), [Some(1), Some(1)]);

        for with_log in [false, true] {
            logged.let_go().await;
            let held = if with_log {
                logged.hold_with_log().await
            } else {
                logged.hold().await
            };
            assert!(held);
            assert_eq!(columns(logged.screen()), [Some(1), Some(1)], "{with_log}");
        }
        logged.let_go().await;
        let wide = load(&dir, "a1", false).unwrap().0;
        assert_eq!(columns(&wide), [Some(2), Some(2)]);
        let recovered = recover(&dir, "a1", None, &|| {}, true);
        assert_eq!(columns(&recovered.screen), [Some(1), Some(1)]);
    }
}
