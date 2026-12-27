//! Durable screen changes and the lifetime of an agent's in-memory terminal.
mod admission;
mod codec;
mod disk;
mod recovery;

use std::fs::File;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use facade_base::service::blocking_in_place;
use facade_kernel::reading::Frame;
use facade_screen::{InputEvent, ParsedOutput, Screen, TerminalColors};
use tokio::task::JoinHandle;

use super::SCROLLBACK_ROWS;
use super::frames::Frames;
use admission::{Admission, Writers, Writing};
pub(crate) use codec::Checkpoint;
use codec::*;
use disk::*;
pub(crate) use recovery::{load, recover, recover_after_clean_end, saved_size};

/// The most bytes one feed takes; used to bound a complete disk record.
pub(crate) const MAX_FEED_BYTES: usize = 64 * 1024;
/// Maximum bytes in a screen log, including its header and record framing.
pub(crate) const MAX_LOG_BYTES: u64 = 64 * 1024 * 1024;
const CHECKPOINT_AFTER_BYTES: u64 = 4 * 1024 * 1024;
const FALLBACK_SIZE: (u16, u16) = (80, 24);
static SCREEN_WRITERS: Writers = Writers::new();

/// The checkpoint task's publication and cleanup result; waiting holds no lock.
pub(crate) type Written = Result<io::Result<Cleanup>, tokio::task::JoinError>;

/// Number of checkpoints being prepared or written, read without waiting or taking a lock.
pub(crate) fn screen_writes() -> usize {
    SCREEN_WRITERS.active()
}

pub(crate) fn stop_optional_checkpoints() {
    SCREEN_WRITERS.stop_optional();
}

enum CheckpointWork {
    Retry,
    Capture { clean: bool },
}

fn warn(text: &str) {
    facade_base::log::write("daemon", "warn", text);
}

/// Appends records and owns the pending checkpoint; all synchronous methods may touch disk.
pub(crate) struct ScreenLog {
    dir: PathBuf,
    agent_id: String,
    generation: u64,
    published: u64,
    file: Option<File>,
    log_bytes: u64,
    /// Records in the current screen log, so that the latest is that number.
    records: u64,
    pending: Option<Arc<Checkpoint>>,
    writer: Option<JoinHandle<io::Result<Cleanup>>>,
    output_since_capture: u64,
    cleanup_after_sync: Option<u64>,
    follows_gap: bool,
    failure_logged: Option<bool>,
    /// Passed with a recovered screen and taken when the actor installs it.
    pub(super) recovered_title: Option<String>,
}

impl ScreenLog {
    fn open(
        dir: PathBuf,
        agent_id: &str,
        generation: u64,
        file: Option<File>,
        log_bytes: u64,
    ) -> Self {
        Self {
            dir,
            agent_id: agent_id.into(),
            generation,
            published: generation,
            file,
            log_bytes,
            records: 0,
            pending: None,
            writer: None,
            output_since_capture: 0,
            cleanup_after_sync: None,
            follows_gap: false,
            failure_logged: None,
            recovered_title: None,
        }
    }

    /// Creates private files and publishes the initial checkpoint synchronously, without locks.
    /// A disk failure returns a sealed log that later checkpoint attempts can repair.
    pub(crate) fn create(dir: PathBuf, agent_id: &str, checkpoint: Checkpoint) -> ScreenLog {
        let initial = || -> io::Result<(File, u64, Cleanup)> {
            create_agent_dir(&dir)?;
            let opened = create_log(&dir, 1, false)?;
            write_checkpoint(&dir, 1, &checkpoint)?;
            Ok((opened.0, opened.1, publish(&dir, 1, 1)?))
        };
        match initial() {
            Err(e) => {
                let mut journal = Self::open(dir, agent_id, 1, None, 0);
                journal.published = 0;
                journal.log_failure(&format!(
                    "could not create the initial checkpoint and screen log: {e}"
                ));
                journal
            }
            Ok((handle, length, cleanup)) => {
                let mut journal = Self::open(dir, agent_id, 1, Some(handle), length);
                journal.cleaned_up(1, cleanup);
                journal
            }
        }
    }

    fn job(&self) -> Option<CheckpointJob> {
        Some(CheckpointJob {
            checkpoint: self.pending.clone()?,
            dir: self.dir.clone(),
            keep_from: self.published,
            generation: self.generation,
        })
    }
    fn start_writer(&mut self, job: Option<CheckpointJob>, guard: Writing) {
        if let Some(job) = job {
            self.writer = Some(tokio::task::spawn_blocking(move || {
                let _guard = guard;
                job.run()
            }));
        }
    }
    fn begin_checkpoint(&mut self, captured: Checkpoint, writing: Writing) {
        let job = self.prepare_checkpoint(captured);
        self.start_writer(job, writing);
    }
    fn retry_due(&self) -> bool {
        self.writer.is_none()
            && self.pending.is_some()
            && self.output_since_capture >= CHECKPOINT_AFTER_BYTES
    }
    fn prepare_retry(&mut self) -> Option<CheckpointJob> {
        debug_assert!(self.retry_due());
        self.output_since_capture = 0;
        match published_generation(&self.dir) {
            Ok(Some(number)) if number == self.generation => {
                self.cleanup_after_sync = Some(self.mark_published());
                None
            }
            Ok(_) => self.job(),
            Err(e) => {
                self.log_failure(&format!(
                    "could not determine whether checkpoint {} was published: {e}",
                    self.generation
                ));
                None
            }
        }
    }
    fn prepare_checkpoint(&mut self, captured: Checkpoint) -> Option<CheckpointJob> {
        self.output_since_capture = 0;
        if let Some(keep) = self.cleanup_after_sync {
            match clean_up(&self.dir, self.published, keep) {
                Cleanup::Done => self.cleanup_after_sync = None,
                Cleanup::FolderNotSynced(e) => {
                    self.log_failure(&format!(
                        "could not sync the folder for checkpoint {}: {e}",
                        self.published
                    ));
                    return None;
                }
            }
        }
        let next = self.generation + 1;
        let gap = self.file.is_none();
        let opening = create_agent_dir(&self.dir).and_then(|()| create_log(&self.dir, next, gap));
        match opening {
            Err(e) => {
                let _ = remove_file(&log_path(&self.dir, next));
                self.log_failure(&format!("could not create screen log {next}: {e}"));
                None
            }
            Ok((handle, bytes)) => {
                self.file = Some(handle);
                self.log_bytes = bytes;
                self.records = 0;
                self.generation = next;
                self.follows_gap = gap;
                self.pending = Some(Arc::new(captured));
                self.job()
            }
        }
    }

    fn append_output(&mut self, data: &[u8]) {
        self.output_since_capture += data.len() as u64;
        self.append(&output_record(data));
    }
    fn append_resize(&mut self, cols: u16, rows: u16) {
        self.append(&resize_record(cols, rows));
    }
    fn append_sync_end(&mut self) {
        self.append(SYNC_END_RECORD);
    }
    fn write_record(output: &mut impl Write, data: &[u8]) -> io::Result<()> {
        output.write_all(data)
    }
    fn append(&mut self, record: &[u8]) {
        if self.file.is_none() {
            return;
        }
        let length = self.log_bytes + record.len() as u64;
        let result = if length > MAX_LOG_BYTES {
            Err(format!(
                "screen log {} reached its {} MiB limit",
                self.generation,
                MAX_LOG_BYTES / (1024 * 1024)
            ))
        } else {
            Self::write_record(self.file.as_mut().unwrap(), record)
                .map_err(|e| format!("could not write screen log {}: {e}", self.generation))
        };
        match result {
            Ok(()) => {
                self.log_bytes = length;
                self.records += 1;
            }
            Err(message) => {
                self.seal();
                self.log_failure(&message);
            }
        }
    }
    fn seal(&mut self) {
        self.file.take();
        self.output_since_capture = 0;
    }
    /// The current screen log's number and its latest record's: where to look for what the screen
    /// showed last.
    fn place(&self) -> (u64, u64) {
        (self.generation, self.records)
    }
    fn log_failure(&mut self, detail: &str) {
        let sealed = self.file.is_none();
        match self.failure_logged {
            Some(true) => return,
            Some(false) if !sealed => return,
            _ => self.failure_logged = Some(sealed),
        }
        let recovery = if sealed {
            "recovery uses output logged before the failure until a later checkpoint is published"
        } else {
            "records continue in the current log; recovery can replay them, and checkpoint publication will be retried after more output"
        };
        warn(&format!(
            "screen log of {}: {detail}; the agent keeps running, and {recovery}",
            self.agent_id
        ));
    }
    fn cleaned_up(&mut self, keep: u64, result: Cleanup) {
        match result {
            Cleanup::Done => (),
            Cleanup::FolderNotSynced(e) => {
                self.cleanup_after_sync = Some(keep);
                self.log_failure(&format!(
                    "checkpoint {} is published, but its folder could not be synced: {e}",
                    self.published
                ));
            }
        }
    }
    fn mark_published(&mut self) -> u64 {
        let fallback = std::mem::replace(&mut self.published, self.generation);
        self.pending.take();
        self.follows_gap = false;
        self.failure_logged = None;
        fallback
    }
    fn wants_checkpoint(&self) -> bool {
        self.pending.is_none() && self.output_since_capture >= CHECKPOINT_AFTER_BYTES
    }
    fn near_cap(&self) -> bool {
        self.file.is_some() && MAX_LOG_BYTES < self.log_bytes + MAX_RECORD_BYTES
    }
    fn must_force_checkpoint(&self) -> bool {
        self.pending.is_none() && self.near_cap()
    }
    fn backpressured(&self) -> bool {
        self.writer.is_some() && self.near_cap()
    }
    fn checkpoint_running(&self) -> bool {
        self.writer.is_some()
    }
    async fn checkpoint_written(&mut self) -> Written {
        if let Some(task) = &mut self.writer {
            task.await
        } else {
            std::future::pending().await
        }
    }
    fn finish_checkpoint(&mut self, result: Written) {
        self.writer.take();
        let failure = match result {
            Ok(Ok(cleanup)) => {
                let keep = self.mark_published();
                self.cleaned_up(keep, cleanup);
                facade_base::service::mark_for_test(&format!(
                    "checkpoint-published-{}",
                    self.agent_id
                ));
                return;
            }
            Ok(Err(e)) => e,
            Err(join) => {
                match published_generation(&self.dir) {
                    Err(e) => {
                        self.output_since_capture = 0;
                        self.log_failure(&format!("could not determine whether checkpoint {} was published after its writer failed ({join}): {e}", self.generation));
                        return;
                    }
                    Ok(Some(number)) if number == self.generation => {
                        let keep = self.mark_published();
                        self.cleanup_after_sync = Some(keep);
                        self.log_failure(&format!("checkpoint {} is published, but its writer failed before cleanup: {join}", self.published));
                        return;
                    }
                    Ok(_) => io::Error::other(join),
                }
            }
        };
        self.output_since_capture = 0;
        if self.follows_gap {
            self.pending.take();
            let _ = remove_file(&checkpoint_path(&self.dir, self.generation));
            let _ = remove_file(&log_path(&self.dir, self.generation));
            self.seal();
        } else if self.file.is_none() || self.near_cap() {
            self.seal();
        }
        self.log_failure(&format!(
            "could not publish checkpoint {}: {failure}",
            self.generation
        ));
    }
    async fn finish(mut self) {
        if let Some(task) = self.writer.take() {
            let _ = task.await;
        }
    }
}

/// Whether the screen of an agent whose CLI `rule` names counts columns as that CLI does on this
/// system (TERM-45).
pub(crate) fn narrows_selector(rule: Option<&str>) -> bool {
    facade_base::system::SYSTEM == facade_base::system::System::Windows
        && crate::catalog::cli(rule).is_some_and(facade_kernel::reading::narrow_selector)
}

/// An agent's screen and log; changes reach disk before they reach the terminal engine.
pub(crate) struct LoggedScreen {
    folder: PathBuf,
    id: String,
    held: bool,
    log_closed: bool,
    screen: Option<Box<Screen>>,
    frames: Frames,
    title: Option<String>,
    colors: TerminalColors,
    narrow_selector: bool,
    log: Option<ScreenLog>,
    admission: Option<Admission>,
    optional_checkpoints: bool,
}
impl LoggedScreen {
    /// Creates a screen, waiting for its initial files on a blocking thread; holds no lock.
    pub(crate) async fn create(
        folder: PathBuf,
        agent_id: &str,
        cols: u16,
        rows: u16,
    ) -> LoggedScreen {
        let screen = Screen::new(cols, rows, SCROLLBACK_ROWS);
        let capture = Checkpoint::capture(&screen);
        let (path, id) = (folder.clone(), agent_id.to_owned());
        let log = tokio::task::spawn_blocking(move || ScreenLog::create(path, &id, capture))
            .await
            .ok();
        Self::recovered(folder, agent_id, screen, log)
    }
    /// Takes an already recovered screen and optional log, without I/O or locks.
    pub(crate) fn recovered(
        folder: PathBuf,
        agent_id: &str,
        screen: Screen,
        mut log: Option<ScreenLog>,
    ) -> LoggedScreen {
        let title = log.as_mut().and_then(|log| log.recovered_title.take());
        Self {
            folder,
            id: agent_id.into(),
            held: true,
            log_closed: false,
            screen: Some(Box::new(screen)),
            frames: Frames::default(),
            title,
            colors: TerminalColors::default(),
            narrow_selector: false,
            log,
            admission: None,
            optional_checkpoints: true,
        }
    }
    /// Represents an ended screen kept only in its files; does no I/O and takes no lock.
    pub(crate) fn released(folder: PathBuf, agent_id: &str) -> LoggedScreen {
        Self {
            folder,
            id: agent_id.into(),
            held: false,
            log_closed: true,
            screen: None,
            frames: Frames::default(),
            title: None,
            colors: TerminalColors::default(),
            narrow_selector: false,
            log: None,
            admission: None,
            optional_checkpoints: true,
        }
    }
    /// The current screen log's number and its latest record's, while the screen keeps a log.
    pub(crate) fn log_place(&self) -> Option<(u64, u64)> {
        self.log.as_ref().map(ScreenLog::place)
    }
    /// The terminal colors for the screen's query replies.
    pub(crate) fn colors(&self) -> TerminalColors {
        self.colors
    }

    /// Keeps the supplied colors on the current screen and every screen loaded later.
    pub(crate) fn set_colors(&mut self, colors: TerminalColors) {
        self.colors = colors;
        if let Some(screen) = &mut self.screen {
            screen.set_colors(colors);
        }
    }
    /// Updates the named colors while keeping the current indexed palette.
    pub(crate) fn set_named_colors(&mut self, colors: TerminalColors) {
        self.set_colors(TerminalColors {
            ansi: self.colors.ansi,
            ..colors
        });
    }
    /// Sets how the current screen, and every screen loaded later, counts columns (TERM-45).
    pub(crate) fn set_narrow_selector(&mut self, narrow: bool) {
        self.narrow_selector = narrow;
        if let Some(screen) = &mut self.screen {
            screen.set_narrow_selector(narrow);
        }
    }
    /// Sets the viewer title's status glyph and returns its update bytes without logging them.
    pub(crate) fn set_status_glyph(&mut self, glyph: Option<String>) -> Vec<u8> {
        self.screen
            .as_deref_mut()
            .map_or_else(Vec::new, |screen| screen.set_status_glyph(glyph))
    }
    /// Borrows the held screen, or the two-column placeholder; takes no lock.
    pub(crate) fn screen(&self) -> &Screen {
        static BLANK: LazyLock<Screen> = LazyLock::new(|| Screen::new(2, 1, 0));
        self.screen.as_deref().unwrap_or_else(|| &*BLANK)
    }

    /// The frame the screen shows, which its readers share until the screen changes.
    pub(crate) fn frame(&self) -> Arc<Frame> {
        self.frames.of(self.screen())
    }

    /// Lets go of the frame unless a reader keeps it.
    pub(crate) fn rest_frame(&mut self) {
        self.frames.rest();
    }

    fn mutable_screen(&mut self) -> &mut Screen {
        let (colors, narrow) = (self.colors, self.narrow_selector);
        self.screen.get_or_insert_with(|| {
            let mut screen = Screen::new(2, 1, 0);
            screen.set_colors(colors);
            screen.set_narrow_selector(narrow);
            Box::new(screen)
        })
    }

    pub(crate) fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }
    /// Whether the screen is held in memory; does not wait or take a lock.
    pub(crate) fn is_held(&self) -> bool {
        self.held
    }
    /// Appends output in a blocking region before parsing it; takes no lock.
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> ParsedOutput {
        self.append_output(bytes);
        let parsed = self.mutable_screen().feed(bytes);
        self.record_title(&parsed);
        parsed
    }

    /// Like [Self::feed], with a reader for the input events encountered while parsing. It takes
    /// the frame of an event from the frames it is given, and the last one stays for those who
    /// read the screen next.
    pub(crate) fn feed_observing(
        &mut self,
        bytes: &[u8],
        observe: &mut dyn FnMut(InputEvent<'_>, &Frames),
    ) -> ParsedOutput {
        self.append_output(bytes);
        let frames = std::mem::take(&mut self.frames);
        let parsed = self
            .mutable_screen()
            .feed_observing(bytes, Some(&mut |event| observe(event, &frames)));
        self.frames = frames;
        self.record_title(&parsed);
        parsed
    }

    fn append_output(&mut self, bytes: &[u8]) {
        if let Some(journal) = &mut self.log {
            blocking_in_place(|| journal.append_output(bytes));
        }
    }

    pub(crate) fn mark_pending_frame_earlier(&mut self) {
        self.mutable_screen().mark_pending_frame_earlier();
    }

    /// Logs a changed size before applying it; may block on disk and takes no lock.
    pub(crate) fn resize(&mut self, cols: u16, rows: u16) {
        if (cols, rows) == (self.screen().cols(), self.screen().rows()) {
            return;
        }
        self.checkpoint_if_due();
        if let Some(journal) = &mut self.log {
            blocking_in_place(|| journal.append_resize(cols, rows));
        }
        self.mutable_screen().resize(cols, rows);
    }
    /// Logs an overdue synchronized update's end before applying it; takes no lock.
    pub(crate) fn end_synchronized_update(&mut self, retain_input: bool) -> ParsedOutput {
        self.checkpoint_if_due();
        if let Some(journal) = &mut self.log {
            blocking_in_place(|| journal.append_sync_end());
        }
        let screen = self.mutable_screen();
        let parsed = if retain_input {
            screen.end_synchronized_update_retaining_input()
        } else {
            screen.end_synchronized_update()
        };
        self.record_title(&parsed);
        parsed
    }

    fn record_title(&mut self, parsed: &ParsedOutput) {
        if let Some(title) = &parsed.title_change {
            self.title = (!title.is_empty()).then(|| title.clone());
        }
    }
    /// Schedules due, forced, or failed checkpoints; disk setup may block, with no locks held.
    pub(crate) fn checkpoint_if_due(&mut self) {
        self.checkpoint_with_writers(&SCREEN_WRITERS);
    }

    pub(super) fn stop_optional_checkpoints(&mut self) {
        self.optional_checkpoints = false;
        self.admission = None;
    }

    fn checkpoint_with_writers(&mut self, writers: &'static Writers) {
        let Some((work, required)) = self.checkpoint_work() else {
            self.admission = None;
            return;
        };
        if required {
            self.admission = None;
            self.start_checkpoint(work, writers.force());
            return;
        }
        // Register once at a clean point, before allocating the redraw (TERM-48).
        if self.admission.is_none()
            && let Some(mut admission) = writers.request()
        {
            if let Some(writing) = admission.try_admit() {
                self.start_checkpoint(work, writing);
            } else {
                self.admission = Some(admission);
            }
        }
    }

    fn checkpoint_work(&self) -> Option<(CheckpointWork, bool)> {
        let journal = self.log.as_ref()?;
        if journal.retry_due() {
            // A sealed or nearly full journal can repair itself while rotations are in flight.
            let required = journal.file.is_none() || journal.near_cap();
            return (required || self.optional_checkpoints)
                .then_some((CheckpointWork::Retry, required));
        }
        let clean = journal.wants_checkpoint() && self.screen().at_clean_point();
        let required = journal.must_force_checkpoint();
        (required || (self.optional_checkpoints && clean))
            .then_some((CheckpointWork::Capture { clean }, required))
    }

    fn start_checkpoint(&mut self, work: CheckpointWork, writing: Writing) {
        let journal = self.log.as_mut().expect("checkpoint has an open journal");
        let screen = self
            .screen
            .as_deref()
            .expect("the journal has an open screen");
        let clean = match work {
            CheckpointWork::Retry => {
                if let Some(job) = blocking_in_place(|| journal.prepare_retry()) {
                    journal.start_writer(Some(job), writing);
                    return;
                }
                // Recognizing an already published checkpoint can leave a full current log.
                // Keep the slot until that log has a new generation (TERM-48).
                if !journal.must_force_checkpoint() {
                    return;
                }
                screen.at_clean_point()
            }
            CheckpointWork::Capture { clean } => clean,
        };
        if !clean {
            warn(&format!(
                "the screen log of {} reached {} MiB without a clean point; forcing a checkpoint; recovery from it loses {}",
                self.id,
                MAX_LOG_BYTES / (1024 * 1024),
                forced_checkpoint_losses(screen).join(" and ")
            ));
        }
        blocking_in_place(|| {
            let captured = Checkpoint::capture_with_title(screen, self.title.as_deref());
            journal.begin_checkpoint(captured, writing);
        });
    }

    #[cfg(test)]
    pub(super) fn queue_checkpoint_for_test(&mut self) -> (Writing, Writing) {
        static WRITERS: Writers = Writers::new();
        let first = WRITERS.request().unwrap().try_admit().unwrap();
        let second = WRITERS.request().unwrap().try_admit().unwrap();
        self.log.as_mut().unwrap().output_since_capture = CHECKPOINT_AFTER_BYTES;
        self.checkpoint_with_writers(&WRITERS);
        (first, second)
    }

    pub(super) fn checkpoint_waiting(&self) -> bool {
        self.admission.is_some()
    }

    pub(super) fn checkpoint_waits(
        &mut self,
    ) -> (
        impl Future<Output = Writing> + '_,
        impl Future<Output = Written> + '_,
    ) {
        let admission = &mut self.admission;
        let journal = &mut self.log;
        (
            async move {
                match admission {
                    Some(admission) => admission.admitted().await,
                    None => std::future::pending().await,
                }
            },
            async move {
                match journal {
                    Some(journal) => journal.checkpoint_written().await,
                    None => std::future::pending().await,
                }
            },
        )
    }

    pub(super) fn admit_checkpoint(&mut self, writing: Writing) {
        self.admission = None;
        if let Some((work, _)) = self.checkpoint_work() {
            self.start_checkpoint(work, writing);
        }
    }
    /// Whether output must wait for the checkpoint; takes no lock and never waits.
    pub(crate) fn is_full(&self) -> bool {
        self.log.as_ref().is_some_and(ScreenLog::backpressured)
    }
    /// Whether a checkpoint task exists; takes no lock and never waits.
    pub(crate) fn checkpoint_running(&self) -> bool {
        self.log.as_ref().is_some_and(ScreenLog::checkpoint_running)
    }
    /// Waits for the checkpoint task without locks; cancellation leaves the task available.
    #[cfg(test)]
    pub(crate) async fn checkpoint_written(&mut self) -> Written {
        match &mut self.log {
            Some(journal) => journal.checkpoint_written().await,
            None => std::future::pending().await,
        }
    }
    /// Consumes a task result, recording publication or failure; may block on disk, without locks.
    pub(crate) fn finish_checkpoint(&mut self, written: Written) {
        if let Some(journal) = &mut self.log {
            journal.finish_checkpoint(written);
        }
    }
    /// Drops the in-memory screen and waits for any writer before closing its log; takes no lock.
    pub(crate) async fn let_go(&mut self) {
        self.admission = None;
        self.screen = None;
        self.frames.forget();
        self.held = false;
        if let Some(journal) = self.log.take() {
            journal.finish().await;
            self.log_closed = true;
        }
        facade_base::service::mark_for_test(&format!("screen-dropped-{}", self.id));
    }
    /// Loads a released screen on a blocking thread; takes no lock.
    pub(crate) async fn hold(&mut self) -> bool {
        self.restore(false).await
    }
    /// Loads a released screen and reopens its log on a blocking thread; takes no lock.
    pub(crate) async fn hold_with_log(&mut self) -> bool {
        self.restore(true).await
    }
    async fn restore(&mut self, with_log: bool) -> bool {
        let (folder, id) = (self.folder.clone(), self.id.clone());
        let narrow = self.narrow_selector;
        if with_log && self.log_closed {
            let recovering = move || recover(&folder, &id, None, &|| {}, narrow);
            match tokio::task::spawn_blocking(recovering).await {
                Ok(recovered) => {
                    self.keep_screen(recovered.screen);
                    self.log = recovered.log;
                    self.title = self.log.as_mut().and_then(|log| log.recovered_title.take());
                    self.log_closed = false;
                }
                Err(e) => warn(&format!("could not recover the screen of {}: {e}", self.id)),
            }
        } else if !self.held {
            let read = tokio::task::spawn_blocking(move || load(&folder, &id, narrow)).await;
            match read {
                Ok(Ok((screen, title))) => {
                    self.keep_screen(screen);
                    self.title = title;
                    facade_base::service::mark_for_test(&format!("screen-loaded-{}", self.id));
                }
                result => {
                    let failure = match result {
                        Ok(Err(e)) => e.to_string(),
                        Err(e) => e.to_string(),
                        _ => unreachable!(),
                    };
                    warn(&format!(
                        "could not read the screen of {} from its files: {failure}",
                        self.id
                    ));
                }
            }
        }
        self.held
    }

    fn keep_screen(&mut self, mut screen: Screen) {
        screen.set_colors(self.colors);
        self.screen = Some(Box::new(screen));
        self.frames.forget();
        self.held = true;
    }
    /// Waits for any writer and closes the log, without taking a lock.
    pub(crate) async fn finish(&mut self) {
        if let Some(journal) = self.log.take() {
            journal.finish().await;
        }
    }
}

fn forced_checkpoint_losses(screen: &Screen) -> Vec<&'static str> {
    let mut losses = Vec::new();
    for (missing, explanation) in [
        (screen.on_alternate_screen(), "the hidden main screen"),
        (
            screen.has_unfinished_unit(),
            "the unfinished character or sequence",
        ),
        (
            screen.synchronized_update_deadline().is_some(),
            "the frame buffered by its open synchronized update",
        ),
    ] {
        if missing {
            losses.push(explanation);
        }
    }
    losses
}

#[cfg(test)]
#[path = "tests.rs"]
mod test_suite;
