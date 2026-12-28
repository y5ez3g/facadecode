//! Durable screen changes and the lifetime of an agent's in-memory terminal.
mod admission;
mod codec;
mod disk;
mod frames;
mod recovery;

use std::fs::File;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use facade_base::model::terminal::TerminalColors;
use facade_base::task::blocking_in_place;
use facade_kernel::interface::reading::Frame;
use facade_screen::{FeedEvent, ParsedOutput, QueryColors, Screen};
use tokio::task::JoinHandle;

use admission::{Admission, Writers, Writing};
pub(super) use codec::Checkpoint;
use codec::*;
pub(in crate::runtime) use disk::Screens;
use disk::*;
pub(super) use frames::Frames;
pub(in crate::runtime) use frames::release_view_storage;
use recovery::recover;
pub(in crate::runtime) use recovery::{load, recover_screen, saved_size};

/// Rows of scrollback each agent's screen keeps.
pub(super) const SCROLLBACK_ROWS: usize = 10_000;
/// The most bytes one feed takes; used to bound a complete disk record.
pub(super) const MAX_FEED_BYTES: usize = 64 * 1024;
/// Maximum bytes in a screen log, including its header and record framing.
pub(super) const MAX_LOG_BYTES: u64 = 64 * 1024 * 1024;
const CHECKPOINT_AFTER_BYTES: u64 = 4 * 1024 * 1024;
static SCREEN_WRITERS: Writers = Writers::new();

/// The checkpoint task's publication and cleanup result; waiting holds no lock.
type Written = Result<io::Result<Cleanup>, tokio::task::JoinError>;

/// Number of checkpoints being prepared or written, read without waiting or taking a lock.
pub(in crate::runtime) fn screen_writes() -> usize {
    SCREEN_WRITERS.active()
}

pub(in crate::runtime) fn stop_optional_checkpoints() {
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
pub(in crate::runtime) struct ScreenLog {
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
    pub(super) fn create(dir: PathBuf, agent_id: &str, checkpoint: Checkpoint) -> ScreenLog {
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
        let Some(file) = &mut self.file else {
            return;
        };
        let length = self.log_bytes + record.len() as u64;
        let result = if length > MAX_LOG_BYTES {
            Err(format!(
                "screen log {} reached its {} MiB limit",
                self.generation,
                MAX_LOG_BYTES / (1024 * 1024)
            ))
        } else {
            Self::write_record(file, record)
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
                facade_base::test_points::mark_for_test(&format!(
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
pub(super) fn narrows_selector(rule: Option<&str>) -> bool {
    facade_base::system::SYSTEM == facade_base::system::System::Windows
        && crate::runtime::catalog::cli_if_valid(rule)
            .is_some_and(facade_kernel::interface::reading::narrow_selector)
}

/// An agent's screen and log; changes reach disk before they reach the terminal engine.
pub(super) struct LoggedScreen {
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
    pub(super) async fn create(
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
    pub(super) fn recovered(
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
    pub(super) fn released(folder: PathBuf, agent_id: &str) -> LoggedScreen {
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
    pub(super) fn log_place(&self) -> Option<(u64, u64)> {
        self.log.as_ref().map(ScreenLog::place)
    }
    /// The terminal colors for the screen's query replies.
    pub(super) fn colors(&self) -> TerminalColors {
        self.colors
    }

    /// Keeps the supplied colors on the current screen and every screen loaded later.
    pub(super) fn set_colors(&mut self, colors: TerminalColors) {
        self.colors = colors;
        if let Some(screen) = &mut self.screen {
            screen.set_colors(query_colors(colors));
        }
    }
    /// Updates the named colors while keeping the current indexed palette.
    pub(super) fn set_named_colors(&mut self, colors: TerminalColors) {
        self.set_colors(TerminalColors {
            ansi: self.colors.ansi,
            ..colors
        });
    }
    /// Sets how the current screen, and every screen loaded later, counts columns (TERM-45).
    pub(super) fn set_narrow_selector(&mut self, narrow: bool) {
        self.narrow_selector = narrow;
        if let Some(screen) = &mut self.screen {
            screen.set_narrow_selector(narrow);
        }
    }
    /// Sets the viewer title's status glyph and returns its update bytes without logging them.
    pub(super) fn set_status_glyph(&mut self, glyph: Option<String>) -> Vec<u8> {
        self.screen
            .as_deref_mut()
            .map_or_else(Vec::new, |screen| screen.set_status_glyph(glyph))
    }
    /// Borrows the held screen, or the two-column placeholder; takes no lock.
    pub(super) fn screen(&self) -> &Screen {
        static BLANK: LazyLock<Screen> = LazyLock::new(|| Screen::new(2, 1, 0));
        self.screen.as_deref().unwrap_or_else(|| &*BLANK)
    }

    /// The frame the screen shows, which its readers share until the screen changes.
    pub(super) fn frame(&self) -> Arc<Frame> {
        self.frames.of(self.screen())
    }

    /// Lets go of the frame unless a reader keeps it.
    pub(super) fn rest_frame(&mut self) {
        self.frames.rest();
    }

    fn mutable_screen(&mut self) -> &mut Screen {
        let (colors, narrow) = (self.colors, self.narrow_selector);
        self.screen.get_or_insert_with(|| {
            let mut screen = Screen::new(2, 1, 0);
            screen.set_colors(query_colors(colors));
            screen.set_narrow_selector(narrow);
            Box::new(screen)
        })
    }

    pub(super) fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }
    /// Whether the screen is held in memory; does not wait or take a lock.
    pub(super) fn is_held(&self) -> bool {
        self.held
    }
    /// Appends output in a blocking region before parsing it; takes no lock.
    pub(super) fn feed(&mut self, bytes: &[u8]) -> ParsedOutput {
        self.append_output(bytes);
        let parsed = self.mutable_screen().feed(bytes);
        self.record_title(&parsed);
        parsed
    }

    /// Like [Self::feed], with a reader for the input events encountered while parsing. It takes
    /// the frame of an event from the frames it is given, and the last one stays for those who
    /// read the screen next.
    pub(super) fn feed_observing(
        &mut self,
        bytes: &[u8],
        observe: &mut dyn FnMut(FeedEvent<'_>, &Frames),
    ) -> ParsedOutput {
        self.append_output(bytes);
        let frames = std::mem::take(&mut self.frames);
        let parsed = self
            .mutable_screen()
            .feed_observing(bytes, &mut |event| observe(event, &frames));
        self.frames = frames;
        self.record_title(&parsed);
        parsed
    }

    fn append_output(&mut self, bytes: &[u8]) {
        if let Some(journal) = &mut self.log {
            blocking_in_place(|| journal.append_output(bytes));
        }
    }

    pub(super) fn mark_input_boundary(&mut self) {
        self.mutable_screen().mark_input_boundary();
    }

    /// Logs a changed size before applying it; may block on disk and takes no lock.
    pub(super) fn resize(&mut self, cols: u16, rows: u16) {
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
    pub(super) fn end_synchronized_update(&mut self, retain_input: bool) -> ParsedOutput {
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
    pub(super) fn checkpoint_if_due(&mut self) {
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
    pub(super) fn is_full(&self) -> bool {
        self.log.as_ref().is_some_and(ScreenLog::backpressured)
    }
    /// Whether a checkpoint task exists; takes no lock and never waits.
    pub(super) fn checkpoint_running(&self) -> bool {
        self.log.as_ref().is_some_and(ScreenLog::checkpoint_running)
    }
    /// Waits for the checkpoint task without locks; cancellation leaves the task available.
    #[cfg(test)]
    async fn checkpoint_written(&mut self) -> Written {
        match &mut self.log {
            Some(journal) => journal.checkpoint_written().await,
            None => std::future::pending().await,
        }
    }
    /// Consumes a task result, recording publication or failure; may block on disk, without locks.
    pub(super) fn finish_checkpoint(&mut self, written: Written) {
        if let Some(journal) = &mut self.log {
            journal.finish_checkpoint(written);
        }
    }
    /// Drops the in-memory screen and waits for any writer before closing its log; takes no lock.
    pub(super) async fn let_go(&mut self) {
        self.admission = None;
        self.screen = None;
        self.frames.forget();
        self.held = false;
        if let Some(journal) = self.log.take() {
            journal.finish().await;
            self.log_closed = true;
        }
        facade_base::test_points::mark_for_test(&format!("screen-dropped-{}", self.id));
    }
    /// Loads a released screen on a blocking thread; takes no lock.
    pub(super) async fn hold(&mut self) -> bool {
        self.restore(false).await
    }
    /// Loads a released screen and reopens its log on a blocking thread; takes no lock.
    pub(super) async fn hold_with_log(&mut self) -> bool {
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
                    facade_base::test_points::mark_for_test(&format!("screen-loaded-{}", self.id));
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
        screen.set_colors(query_colors(self.colors));
        self.screen = Some(Box::new(screen));
        self.frames.forget();
        self.held = true;
    }
    /// Waits for any writer and closes the log, without taking a lock.
    pub(super) async fn finish(&mut self) {
        if let Some(journal) = self.log.take() {
            journal.finish().await;
        }
    }
}

/// Converts the shared terminal colors to `QueryColors` here because the screen crate has no
/// dependencies on other Facade Framework crates.
fn query_colors(colors: TerminalColors) -> QueryColors {
    let TerminalColors {
        foreground,
        background,
        cursor,
        ansi,
    } = colors;
    QueryColors {
        foreground,
        background,
        cursor,
        ansi,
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
mod tests {
    use std::path::Path;

    use facade_base::test_support::TestFolder;
    use tokio::sync::oneshot;

    use super::*;
    use crate::runtime::agent::screen::recovery::RecoveredScreen;

    impl ScreenLog {
        /// Starts a test checkpoint whose disk task waits for release; takes no lock.
        pub(in crate::runtime::agent) fn begin_stalled_checkpoint(
            &mut self,
            checkpoint: Checkpoint,
            released: oneshot::Receiver<()>,
        ) {
            if let Some(job) = self.prepare_checkpoint(checkpoint) {
                self.writer = Some(tokio::spawn(async move {
                    let _ = released.await;
                    tokio::task::spawn_blocking(move || job.run())
                        .await
                        .unwrap_or_else(|e| Err(io::Error::other(e)))
                }));
            }
        }
        /// Fills the test log until even the smallest record no longer fits; blocks without locks.
        pub(in crate::runtime::agent) fn fill_to_the_cap(&mut self) {
            let chunk = vec![b'x'; MAX_FEED_BYTES];
            while !self.near_cap() {
                self.append_output(&chunk);
            }
            loop {
                let room = MAX_LOG_BYTES - self.log_bytes;
                let overhead = 9 + room.to_string().len() as u64;
                if room < overhead {
                    break;
                }
                self.append_output(&vec![b'x'; (room - overhead) as usize]);
            }
        }
    }

    #[test]
    fn editor_named_colors_preserve_indexed_replies_until_the_next_launch() {
        let mut screen =
            LoggedScreen::recovered(PathBuf::new(), "a1", Screen::new(80, 24, 0), None);
        let mut launch_colors = TerminalColors {
            foreground: Some([0x11; 3]),
            background: Some([0x22; 3]),
            cursor: Some([0x33; 3]),
            ..TerminalColors::default()
        };
        launch_colors.ansi[0] = Some([0x44; 3]);
        launch_colors.ansi[15] = Some([0x55; 3]);
        screen.set_colors(launch_colors);

        let queries =
            b"\x1b]10;?\x07\x1b]4;0;?\x07\x1b]11;?\x07\x1b]4;7;?\x07\x1b]12;?\x07\x1b]4;15;?\x07";
        assert_eq!(
            screen.feed(queries).query_replies,
            b"\x1b]10;rgb:1111/1111/1111\x07\x1b]4;0;rgb:4444/4444/4444\x07\
              \x1b]11;rgb:2222/2222/2222\x07\x1b]12;rgb:3333/3333/3333\x07\
              \x1b]4;15;rgb:5555/5555/5555\x07",
        );

        screen.set_named_colors(TerminalColors {
            foreground: Some([0x66; 3]),
            background: Some([0x77; 3]),
            cursor: Some([0x88; 3]),
            ..TerminalColors::default()
        });
        assert_eq!(
            screen.feed(queries).query_replies,
            b"\x1b]10;rgb:6666/6666/6666\x07\x1b]4;0;rgb:4444/4444/4444\x07\
              \x1b]11;rgb:7777/7777/7777\x07\x1b]12;rgb:8888/8888/8888\x07\
              \x1b]4;15;rgb:5555/5555/5555\x07",
        );

        let editor_colors = TerminalColors {
            foreground: Some([0x99; 3]),
            background: None,
            cursor: Some([0xaa; 3]),
            ..TerminalColors::default()
        };
        screen.set_named_colors(editor_colors);
        assert_eq!(
            screen.colors,
            TerminalColors {
                ansi: launch_colors.ansi,
                ..editor_colors
            },
        );
        assert_eq!(
            screen.feed(queries).query_replies,
            b"\x1b]10;rgb:9999/9999/9999\x07\x1b]4;0;rgb:4444/4444/4444\x07\
              \x1b]12;rgb:aaaa/aaaa/aaaa\x07\x1b]4;15;rgb:5555/5555/5555\x07",
        );

        let mut next_launch = TerminalColors {
            background: Some([0xbb; 3]),
            ..TerminalColors::default()
        };
        next_launch.ansi[7] = Some([0xcc; 3]);
        screen.set_colors(next_launch);
        assert_eq!(
            screen.feed(queries).query_replies,
            b"\x1b]11;rgb:bbbb/bbbb/bbbb\x07\x1b]4;7;rgb:cccc/cccc/cccc\x07",
        );
    }

    /// Agent a1's screen folder in a folder of the test's own.
    pub(super) fn temp_dir(test: &str) -> (TestFolder, PathBuf) {
        let folder = TestFolder::new(&format!("screen-log-{test}"));
        let dir = folder.join("screens").join("a1");
        (folder, dir)
    }

    #[test]
    fn released_screens_share_the_read_only_placeholder() {
        let first = LoggedScreen::released(PathBuf::new(), "a1");
        let second = LoggedScreen::released(PathBuf::new(), "a2");
        assert!(!first.is_held() && !second.is_held());
        assert_eq!((first.screen().cols(), first.screen().rows()), (2, 1));
        assert!(std::ptr::eq(first.screen(), second.screen()));
    }

    /// Copies an agent folder, so each simulated crash recovers from the same files.
    pub(super) fn copy_dir(from: &Path, to: &Path) {
        let _ = std::fs::remove_dir_all(to);
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }

    /// Logs output the way the actor does: each chunk to the log, then to the screen.
    pub(super) struct Recorder {
        pub(super) screen: Screen,
        pub(super) log: ScreenLog,
    }

    impl Recorder {
        pub(super) fn new(dir: &Path, cols: u16, rows: u16) -> Recorder {
            let screen = Screen::new(cols, rows, SCROLLBACK_ROWS);
            let log = ScreenLog::create(dir.to_path_buf(), "a1", Checkpoint::capture(&screen));
            Recorder { screen, log }
        }

        pub(super) fn output(&mut self, bytes: &[u8]) {
            self.log.append_output(bytes);
            self.screen.feed(bytes);
        }

        pub(super) fn resize(&mut self, cols: u16, rows: u16) {
            self.log.append_resize(cols, rows);
            self.screen.resize(cols, rows);
        }

        /// Ends a synchronized update the way the actor does when the CLI does not end it in time.
        pub(super) fn end_sync(&mut self) {
            self.log.append_sync_end();
            self.screen.end_synchronized_update();
        }

        /// Takes a checkpoint and moves logging to the next generation without publishing it.
        pub(super) fn capture(&mut self) -> CheckpointJob {
            self.log
                .prepare_checkpoint(Checkpoint::capture(&self.screen))
                .expect("expected a log for the checkpoint")
        }

        /// Runs a checkpoint job and records its result, as the actor does when the writer task
        /// ends.
        pub(super) fn finish(&mut self, job: CheckpointJob) -> io::Result<()> {
            let result = job.run();
            let failed = result
                .as_ref()
                .map_err(|err| io::Error::new(err.kind(), err.to_string()))
                .err();
            self.log.finish_checkpoint(Ok(result));
            failed.map_or(Ok(()), Err)
        }
    }

    /// The state recovery must reproduce: every retained row, cursor, pen, and mode.
    #[derive(Debug, PartialEq)]
    pub(super) struct State {
        redraw: Vec<u8>,
        text: Vec<String>,
        cursor: (u16, u16),
        alternate: bool,
    }

    pub(super) fn state(screen: &Screen) -> State {
        State {
            redraw: screen.redraw_for_checkpoint(),
            text: screen.text(usize::from(screen.rows()) + SCROLLBACK_ROWS),
            cursor: screen.cursor(),
            alternate: screen.on_alternate_screen(),
        }
    }

    pub(super) fn recover_quietly(dir: &Path, live_size: Option<(u16, u16)>) -> RecoveredScreen {
        recover(dir, "a1", live_size, &|| {}, false)
    }

    /// The generation numbers left in a folder.
    pub(super) fn generations(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    pub(super) fn numbered_lines(from: usize, to: usize) -> Vec<u8> {
        (from..to)
            .map(|n| format!("line {n:05} \x1b[3{}mcolour\x1b[0m\r\n", n % 8))
            .collect::<String>()
            .into_bytes()
    }

    #[test]
    fn a_crash_at_any_step_of_publishing_a_checkpoint_loses_nothing() {
        let (_folder, dir) = temp_dir("publication");
        let mut recorder = Recorder::new(&dir, 40, 6);
        recorder.output(&numbered_lines(0, 50));
        let first = recorder.capture();
        recorder.finish(first).unwrap();
        recorder.output(&numbered_lines(50, 100));
        let second = recorder.capture();
        recorder.output(&numbered_lines(100, 120));
        let expected = state(&recorder.screen);
        let encoded = second.checkpoint.encode();
        // Simulate a crash before any write, after half or all of the checkpoint, after replacing
        // `current`, and after deleting the oldest generation.
        let steps: [&dyn Fn(&Path); 5] = [
            &|_| {},
            &|dir| std::fs::write(checkpoint_path(dir, 3), &encoded[..encoded.len() / 2]).unwrap(),
            &|dir| write_checkpoint(dir, 3, &second.checkpoint).unwrap(),
            &|dir| {
                write_checkpoint(dir, 3, &second.checkpoint).unwrap();
                // Generation 1 is the lowest: nothing is below it to delete.
                publish(dir, 3, 1).unwrap();
            },
            &|dir| {
                write_checkpoint(dir, 3, &second.checkpoint).unwrap();
                publish(dir, 3, 2).unwrap();
            },
        ];
        let copy = dir.with_file_name("a1-copy");
        for (step, crash_after) in steps.iter().enumerate() {
            copy_dir(&dir, &copy);
            crash_after(&copy);
            let recovered = recover_quietly(&copy, None);
            assert_eq!(
                state(&recovered.screen),
                expected,
                "crash after step {step}"
            );
            assert_eq!(
                generations(&copy).len(),
                3,
                "step {step}: one checkpoint, one log, and current remain: {:?}",
                generations(&copy)
            );
        }
    }

    #[test]
    fn a_write_error_seals_the_log_until_a_later_checkpoint_is_published() {
        let (_folder, dir) = temp_dir("sealed");
        let mut recorder = Recorder::new(&dir, 40, 6);
        recorder.output(b"before the failure\r\n");
        let sealed_point = state(&recorder.screen);
        // The disk refuses the next record before a single byte of it is written, as on a full
        // disk.
        recorder.log.file = Some(File::open(log_path(&dir, 1)).unwrap());
        recorder.output(b"not logged\r\n");
        assert!(recorder.log.file.is_none(), "a write error seals the log");
        recorder.output(b"not logged either\r\n");
        let job = recorder.capture();
        assert!(
            LogReader::open(&log_path(&dir, 2), &open_log_file)
                .unwrap()
                .unwrap()
                .requires_own_checkpoint,
            "the log after a gap says so"
        );
        recorder.output(b"logged again\r\n");
        let copy = dir.with_file_name("a1-copy");
        copy_dir(&dir, &copy);
        let recovered = recover_quietly(&copy, None);
        assert_eq!(
            state(&recovered.screen),
            sealed_point,
            "a log after a gap requires its own published checkpoint"
        );
        recorder.finish(job).unwrap();
        let recovered = recover_quietly(&dir, None);
        assert_eq!(state(&recovered.screen), state(&recorder.screen));
    }

    #[test]
    fn a_checkpoint_that_keeps_failing_is_written_again_for_the_same_generation() {
        // Fail checkpoint writing, `current` replacement, and syncing. Simulate failures with a
        // blocked path or an injected error.
        type Obstacle = dyn Fn(&Path) -> Option<io::Error>;
        let obstacles: [&Obstacle; 3] = [
            &|dir| {
                std::fs::create_dir(checkpoint_path(dir, 2)).unwrap();
                None
            },
            &|dir| {
                std::fs::create_dir(dir.join("current.next")).unwrap();
                None
            },
            &|_| Some(io::Error::other("the disk could not sync")),
        ];
        for (case, obstacle) in obstacles.iter().enumerate() {
            let (_folder, dir) = temp_dir(&format!("failing{case}"));
            let mut recorder = Recorder::new(&dir, 40, 6);
            recorder.output(b"FIRST\r\n");
            let synced = obstacle(&dir);
            let job = recorder.capture();
            let first_attempt = match &synced {
                Some(err) => Err(io::Error::new(err.kind(), err.to_string())),
                None => job.run(),
            };
            recorder.log.finish_checkpoint(Ok(first_attempt));
            for attempt in 0..6 {
                recorder.output(format!("line {attempt}\r\n").as_bytes());
                recorder.log.output_since_capture = CHECKPOINT_AFTER_BYTES;
                let retry = recorder
                    .log
                    .prepare_retry()
                    .expect("a failed checkpoint is written again after more output");
                assert_eq!(
                    retry.generation, 2,
                    "case {case}: retry the same checkpoint and log"
                );
                let result = match &synced {
                    Some(err) => Err(io::Error::new(err.kind(), err.to_string())),
                    None => retry.run(),
                };
                recorder.log.finish_checkpoint(Ok(result));
                let numbers = Generations::scan(&dir).unwrap().numbers;
                assert!(
                    numbers.len() <= 2,
                    "case {case}, attempt {attempt}: {:?}",
                    generations(&dir)
                );
                assert!(recorder.log.log_bytes <= MAX_LOG_BYTES);
            }
            let _ = std::fs::remove_dir(checkpoint_path(&dir, 2));
            let _ = std::fs::remove_dir(dir.join("current.next"));
            recorder.output(b"SECOND\r\n");
            recorder.log.output_since_capture = CHECKPOINT_AFTER_BYTES;
            let retry = recorder.log.prepare_retry().expect("a retry");
            recorder.finish(retry).unwrap();
            assert_eq!(recorder.log.published, 2, "case {case}");
            recorder.output(b"THIRD\r\n");
            let recovered = recover_quietly(&dir, None);
            assert_eq!(
                state(&recovered.screen),
                state(&recorder.screen),
                "case {case}"
            );
        }
    }

    #[test]
    fn a_full_log_after_a_failed_checkpoint_is_sealed_rather_than_holding_back_output() {
        let (_folder, dir) = temp_dir("failedfull");
        let mut recorder = Recorder::new(&dir, 80, 6);
        recorder.output(b"before\r\n");
        std::fs::create_dir(dir.join("current.next")).unwrap();
        let job = recorder.capture();
        recorder.finish(job).unwrap_err();
        let chunk = vec![b'x'; 64 * 1024];
        let mut written = 0;
        while recorder.log.file.is_some() {
            assert!(
                !recorder.log.backpressured(),
                "a failed checkpoint never holds back output"
            );
            assert!(
                written < 2 * MAX_LOG_BYTES,
                "the log must be sealed at the cap"
            );
            recorder.log.append_output(&chunk);
            written += chunk.len() as u64;
            assert!(recorder.log.log_bytes <= MAX_LOG_BYTES);
        }
        assert!(
            written >= MAX_LOG_BYTES - 2 * MAX_RECORD_BYTES,
            "sealed early, after {written} bytes"
        );
        // Output continues without logging. Retry the pending checkpoint with the same generation
        // number.
        for _ in 0..3 {
            recorder.log.append_output(&chunk);
            recorder.log.output_since_capture = CHECKPOINT_AFTER_BYTES;
            let retry = recorder
                .log
                .prepare_retry()
                .expect("the sealed log's checkpoint is written again");
            assert_eq!(retry.generation, 2);
            recorder.finish(retry).unwrap_err();
            assert!(
                Generations::scan(&dir).unwrap().numbers.len() <= 3,
                "{:?}",
                generations(&dir)
            );
        }
        std::fs::remove_dir(dir.join("current.next")).unwrap();
        recorder.log.output_since_capture = CHECKPOINT_AFTER_BYTES;
        let retry = recorder.log.prepare_retry().expect("a retry");
        recorder.finish(retry).unwrap();
        // The next checkpoint, at a clean point, starts a log after the gap and resumes logging.
        recorder.screen = Screen::new(80, 6, SCROLLBACK_ROWS);
        recorder.output(b"\x1b[H\x1b[Jafter the gap\r\n");
        let job = recorder.capture();
        assert!(
            job.generation == 3
                && LogReader::open(&log_path(&dir, 3), &open_log_file)
                    .unwrap()
                    .unwrap()
                    .requires_own_checkpoint
        );
        recorder.finish(job).unwrap();
        recorder.output(b"logged again\r\n");
        assert!(
            Generations::scan(&dir).unwrap().numbers.len() <= 3,
            "{:?}",
            generations(&dir)
        );
        let recovered = recover_quietly(&dir, None);
        assert_eq!(recovered.screen.text(10), recorder.screen.text(10));
    }

    /// Puts a folder holding a file where `path` was, so that deleting it fails.
    pub(super) fn make_undeletable(path: &Path) {
        let _ = std::fs::remove_file(path);
        std::fs::create_dir(path).unwrap();
        std::fs::write(path.join("kept"), b"").unwrap();
    }

    #[test]
    fn a_checkpoint_published_before_its_cleanup_fails_stays_published() {
        let (_folder, dir) = temp_dir("checkpointcleanup");
        let mut recorder = Recorder::new(&dir, 40, 6);
        recorder.output(b"FIRST\r\n");
        let job = recorder.capture();
        recorder.finish(job).unwrap();
        recorder.output(b"SECOND\r\n");
        // Generation 1, which the next publication deletes, cannot be deleted.
        make_undeletable(&log_path(&dir, 1));
        // Seal the log with a write error. The next checkpoint follows a gap; treating it as
        // unpublished would discard it.
        recorder.log.file = Some(File::open(log_path(&dir, 2)).unwrap());
        recorder.output(b"not logged\r\n");
        let job = recorder.capture();
        recorder
            .finish(job)
            .expect("the checkpoint is published even though the cleanup after it failed");
        recorder.output(b"THIRD\r\n");
        for recovery in 1..=2 {
            assert_eq!(
                recover_quietly(&dir, None).screen.text(10),
                recorder.screen.text(10),
                "recovery {recovery}"
            );
        }
    }

    #[test]
    fn an_old_file_that_cannot_be_deleted_keeps_no_other_generation() {
        let (_folder, dir) = temp_dir("undeletableoldlog");
        let mut recorder = Recorder::new(&dir, 40, 6);
        recorder.output(b"FIRST\r\n");
        let job = recorder.capture();
        recorder.finish(job).unwrap();
        make_undeletable(&log_path(&dir, 1));
        for step in 1..=6 {
            recorder.output(format!("STEP {step}\r\n").as_bytes());
            let job = recorder.capture();
            recorder.finish(job).unwrap();
            // The folder in place of 1.log stays; every generation older than the fallback is
            // deleted.
            let published = recorder.log.published;
            let numbers: Vec<u64> = Generations::scan(&dir)
                .unwrap()
                .numbers
                .into_iter()
                .collect();
            assert_eq!(
                numbers,
                [1, published - 1, published],
                "step {step}: {:?}",
                generations(&dir)
            );
        }
        std::fs::remove_dir_all(log_path(&dir, 1)).unwrap();
        assert_eq!(
            recover_quietly(&dir, None).screen.text(10),
            recorder.screen.text(10)
        );
    }

    #[tokio::test]
    async fn a_writer_that_fails_after_publishing_still_counts_as_published() {
        let (_folder, dir) = temp_dir("writerfails");
        let mut recorder = Recorder::new(&dir, 40, 6);
        recorder.output(b"FIRST\r\n");
        let job = recorder.capture();
        recorder.finish(job).unwrap();
        // Seal the log with a write error. The next checkpoint follows a gap; treating it as
        // unpublished would discard it.
        recorder.log.file = Some(File::open(log_path(&dir, 2)).unwrap());
        recorder.output(b"GAP\r\n");
        for step in 1..=6 {
            recorder.output(format!("STEP {step}\r\n").as_bytes());
            let job = recorder.capture();
            // The writer task publishes the checkpoint, then fails before it reports back.
            recorder.log.writer = Some(tokio::task::spawn_blocking(move || {
                job.run().expect("the checkpoint is published");
                panic!("the writer task fails after publishing");
            }));
            let written = recorder.log.checkpoint_written().await;
            assert!(written.is_err(), "{written:?}");
            recorder.log.finish_checkpoint(written);
            let current = published_generation(&dir).unwrap().unwrap();
            assert_eq!(
                recorder.log.published, current,
                "step {step}: the checkpoint `current` names counts as published"
            );
            assert!(
                checkpoint_path(&dir, current).is_file(),
                "step {step}: the published checkpoint was deleted"
            );
            assert!(
                Generations::scan(&dir).unwrap().numbers.len() <= 3,
                "step {step}: {:?}",
                generations(&dir)
            );
        }
        assert_eq!(
            recover_quietly(&dir, None).screen.text(10),
            recorder.screen.text(10)
        );
    }

    #[tokio::test]
    async fn confirming_a_published_retry_rotates_the_full_log_before_the_next_record() {
        static WRITERS: Writers = Writers::new();
        let _first = WRITERS.request().unwrap().try_admit().unwrap();
        let _second = WRITERS.request().unwrap().try_admit().unwrap();
        let (_folder, dir) = temp_dir("published-retry-at-cap");
        let mut logged = LoggedScreen::create(dir.clone(), "a1", 40, 6).await;
        logged.feed(b"FIRST\r\n");
        let captured = Checkpoint::capture_with_title(logged.screen(), None);
        let journal = logged.log.as_mut().unwrap();
        journal.prepare_checkpoint(captured).unwrap().run().unwrap();
        assert_eq!(published_generation(&dir).unwrap(), Some(2));
        assert!(journal.pending.is_some());
        journal.output_since_capture = CHECKPOINT_AFTER_BYTES;
        journal.log_bytes = MAX_LOG_BYTES;

        logged.checkpoint_with_writers(&WRITERS);
        assert!(
            logged.checkpoint_running(),
            "TERM-48: the full log rotates this turn"
        );
        assert_eq!(logged.log.as_ref().unwrap().generation, 3);
        logged.feed(b"SECOND\r\n");
        assert!(logged.log.as_ref().unwrap().file.is_some());
        let written = logged.checkpoint_written().await;
        logged.finish_checkpoint(written);
        assert_eq!(published_generation(&dir).unwrap(), Some(3));
        assert_eq!(
            load(&dir, "a1", false).unwrap().0.text(10),
            ["FIRST", "SECOND"]
        );
    }

    #[tokio::test]
    async fn a_stalled_checkpoint_writer_stops_reading_only_at_the_cap() {
        let (_folder, dir) = temp_dir("stalled");
        let mut recorder = Recorder::new(&dir, 40, 6);
        let job = recorder.capture();
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        recorder.log.writer = Some(tokio::task::spawn(async move {
            let _ = released.await;
            tokio::task::spawn_blocking(move || job.run())
                .await
                .unwrap()
        }));
        let chunk = vec![b'x'; 64 * 1024];
        let mut logged = 0;
        while !recorder.log.backpressured() {
            assert!(logged < MAX_LOG_BYTES, "the cap must stop reading");
            recorder.log.append_output(&chunk);
            logged += chunk.len() as u64;
        }
        assert!(
            logged + MAX_RECORD_BYTES > MAX_LOG_BYTES - 2 * MAX_RECORD_BYTES,
            "reading stops only near the cap, after {logged} bytes"
        );
        assert!(
            !recorder.log.wants_checkpoint() && !recorder.log.must_force_checkpoint(),
            "one checkpoint is pending at a time"
        );
        assert!(
            recorder.log.backpressured(),
            "a full log waits while its checkpoint is being written"
        );
        release.send(()).unwrap();
        let written = recorder.log.checkpoint_written().await;
        recorder.log.finish_checkpoint(written);
        assert!(
            !recorder.log.backpressured() && recorder.log.must_force_checkpoint(),
            "once published, a full log forces the next checkpoint"
        );
    }

    #[test]
    fn screen_files_are_private_to_the_user() {
        let (_folder, dir) = temp_dir("private");
        let mut recorder = Recorder::new(&dir, 40, 6);
        recorder.output(b"secret output\r\n");
        let job = recorder.capture();
        recorder.finish(job).unwrap();
        drop(recover_quietly(&dir, None));
        for folder in [dir.parent().unwrap(), &dir] {
            assert!(
                facade_base::test_support::is_private(folder).unwrap(),
                "{}",
                folder.display()
            );
        }
        for name in generations(&dir) {
            assert!(
                facade_base::test_support::is_private(&dir.join(&name)).unwrap(),
                "{name}"
            );
        }
    }
    #[test]
    fn a_forced_checkpoint_names_what_a_recovery_from_it_loses() {
        let lost = |bytes: &[u8]| {
            let mut screen = Screen::new(20, 4, 100);
            screen.feed(bytes);
            forced_checkpoint_losses(&screen)
        };
        assert_eq!(lost(b"\x1b[?1049halt"), ["the hidden main screen"]);
        assert_eq!(
            lost(b"\x1b]0;a long title that never ends"),
            ["the unfinished character or sequence"]
        );
        assert_eq!(
            lost(b"\x1b[?2026hhalf a frame"),
            ["the frame buffered by its open synchronized update"]
        );
        assert_eq!(
            lost(b"\x1b[?1049h\x1b[?2026h\x1b[3"),
            [
                "the hidden main screen",
                "the unfinished character or sequence",
                "the frame buffered by its open synchronized update"
            ]
        );
        assert!(lost(b"plain").is_empty(), "a clean screen loses nothing");
    }
}
