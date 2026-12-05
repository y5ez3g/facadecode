//! FW-265: account for one preserved terminal recording, without a daemon or model requests.
//! TERM-47/TERM-49 use a checkpoint followed by framed output, resizes and forced sync endings.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use facade_screen::Screen;
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};

const HISTORY_ROWS: usize = 10_000;
const FEED_BYTES: usize = 64 * 1024;
const REPORT_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, Default, Serialize)]
struct Counts {
    allocations: u64,
    frees: u64,
    allocated_bytes: u64,
    freed_bytes: u64,
    live_bytes: i64,
    peak_live_bytes: i64,
}

thread_local! {
    static ENABLED: Cell<bool> = const { Cell::new(false) };
    static COUNTS: Cell<Counts> = Cell::new(Counts::default());
}

fn account(allocated: usize, freed: usize, allocations: u64, frees: u64) {
    if !ENABLED.try_with(Cell::get).unwrap_or(false) {
        return;
    }
    let _ = COUNTS.try_with(|cell| {
        let mut count = cell.get();
        count.allocations += allocations;
        count.frees += frees;
        count.allocated_bytes += allocated as u64;
        count.freed_bytes += freed as u64;
        count.live_bytes += allocated as i64 - freed as i64;
        count.peak_live_bytes = count.peak_live_bytes.max(count.live_bytes);
        cell.set(count);
    });
}

struct Counting;

// SAFETY: forwards every allocation to System and counts only successful operations. The replay
// is single-threaded; measured objects are both created and dropped inside measured operations.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let result = unsafe { System.alloc(layout) };
        if !result.is_null() {
            account(layout.size(), 0, 1, 0);
        }
        result
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let result = unsafe { System.alloc_zeroed(layout) };
        if !result.is_null() {
            account(layout.size(), 0, 1, 0);
        }
        result
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) };
        account(0, layout.size(), 0, 1);
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let result = unsafe { System.realloc(pointer, layout, size) };
        if !result.is_null() {
            account(size, layout.size(), 1, 1);
        }
        result
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn measured<T>(work: impl FnOnce() -> T) -> T {
    struct Scope;
    impl Drop for Scope {
        fn drop(&mut self) {
            ENABLED.set(false);
        }
    }
    ENABLED.set(true);
    let _scope = Scope;
    work()
}

struct Input {
    reader: BufReader<File>,
    line: String,
    buffer: Vec<u8>,
    digest: Sha256,
}

impl Input {
    fn open(path: &Path) -> Result<Self> {
        Ok(Self {
            reader: BufReader::new(File::open(path).context("open the copied recording")?),
            line: String::with_capacity(128),
            buffer: vec![0; FEED_BYTES],
            digest: Sha256::new(),
        })
    }

    fn line(&mut self) -> Result<&str> {
        self.line.clear();
        let count = self.reader.by_ref().take(256).read_line(&mut self.line)?;
        ensure!(
            count > 0 && self.line.ends_with('\n'),
            "incomplete record header"
        );
        self.digest.update(self.line.as_bytes());
        Ok(self.line.trim_end_matches('\n'))
    }

    fn field(&mut self, field: &str) -> Result<usize> {
        self.line()?
            .strip_prefix(field)
            .context("unexpected checkpoint field")?
            .parse()
            .context("invalid field length")
    }

    fn newline(&mut self) -> Result<()> {
        let mut byte = [0];
        self.reader.read_exact(&mut byte)?;
        ensure!(byte == *b"\n", "missing record terminator");
        self.digest.update(byte);
        Ok(())
    }

    fn feed(&mut self, screen: &mut Screen, mut length: usize) -> Result<()> {
        while length > 0 {
            let count = length.min(self.buffer.len());
            self.reader.read_exact(&mut self.buffer[..count])?;
            self.digest.update(&self.buffer[..count]);
            measured(|| drop(screen.feed(&self.buffer[..count])));
            length -= count;
        }
        Ok(())
    }
}

fn dimensions(line: &str) -> Result<(u16, u16)> {
    let (cols, rows) = line
        .split_once(' ')
        .context("missing terminal dimensions")?;
    let size = (cols.parse()?, rows.parse()?);
    ensure!(size.0 >= 2 && size.1 >= 1, "invalid terminal dimensions");
    Ok(size)
}

fn restore(input: &mut Input) -> Result<Screen> {
    ensure!(
        input.line()? == "facade screen checkpoint",
        "invalid checkpoint header"
    );
    let size = dimensions(
        input
            .line()?
            .strip_prefix("size ")
            .context("missing size")?,
    )?;
    let title_length = input.field("title ")?;
    let mut title = vec![0; title_length];
    input.reader.read_exact(&mut title)?;
    input.digest.update(&title);
    input.newline()?;
    let length = input.field("redraw ")?;
    let mut screen = measured(|| Screen::new(size.0, size.1, HISTORY_ROWS));
    input.feed(&mut screen, length)?;
    let digest = format!("{:x}", input.digest.clone().finalize());
    input.newline()?;
    let expected = input
        .line()?
        .strip_prefix("checksum ")
        .context("missing checksum")?;
    ensure!(expected == digest, "checkpoint checksum mismatch");
    ensure!(
        input.reader.fill_buf()?.is_empty(),
        "trailing checkpoint bytes"
    );
    if !title.is_empty() {
        let title = std::str::from_utf8(&title)?;
        measured(|| screen.restore_title(title));
    }
    screen.hold_frame_ends();
    Ok(screen)
}

fn report(
    out: &mut impl Write,
    phase: &str,
    records: u64,
    bytes: u64,
    screen: Option<&Screen>,
) -> Result<()> {
    // Reading the store can initialize its platform mutex. Include this screen-owned allocation
    // before taking counters; formatting and writing the report remain outside the scope.
    let (rows, kept_bytes) = measured(|| {
        (
            screen.map(Screen::scrollback_rows),
            screen.map(Screen::scrollback_bytes),
        )
    });
    let counts = COUNTS.get();
    let row = json!({
        "phase": phase, "records": records, "output_bytes": bytes,
        "rust_allocations": counts,
        "scrollback_rows": rows,
        "scrollback_bytes": kept_bytes,
        "history_limit_rows": HISTORY_ROWS,
    });
    serde_json::to_writer(&mut *out, &row)?;
    writeln!(out)?;
    Ok(())
}

fn replay(
    mut input: Input,
    screen: &mut Screen,
    out: &mut impl Write,
    checkpoint: bool,
) -> Result<(u64, u64)> {
    let header = input.line()?;
    ensure!(
        matches!(
            header,
            "facade screen log" | "facade screen log requires-own-checkpoint"
        ),
        "invalid screen log header"
    );
    ensure!(
        checkpoint || header == "facade screen log",
        "this log requires its own checkpoint"
    );
    let (mut records, mut bytes, mut next) = (0, 0, REPORT_BYTES);
    while !input.reader.fill_buf()?.is_empty() {
        let line = input.line()?;
        if let Some(length) = line.strip_prefix("output ") {
            let length: usize = length.parse()?;
            ensure!(
                length <= FEED_BYTES,
                "output record exceeds a production read"
            );
            input.feed(screen, length)?;
            input.newline()?;
            bytes += length as u64;
        } else if let Some(size) = line.strip_prefix("resize ") {
            let (cols, rows) = dimensions(size)?;
            measured(|| screen.resize(cols, rows));
        } else if line == "sync_end" {
            measured(|| drop(screen.end_synchronized_update_retaining_input()));
        } else {
            bail!("unknown screen log record");
        }
        records += 1;
        if bytes >= next {
            report(out, "replay", records, bytes, Some(screen))?;
            next = bytes + REPORT_BYTES;
        }
    }
    report(out, "replay_end", records, bytes, Some(screen))?;
    writeln!(
        out,
        "{}",
        json!({"phase":"log_digest", "sha256":format!("{:x}",input.digest.finalize())})
    )?;
    Ok((records, bytes))
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let (mut checkpoint, mut log, mut out, mut empty_size) = (None, None, None, None);
    while let Some(flag) = args.next() {
        let target = match flag.to_str() {
            Some("--checkpoint") => &mut checkpoint,
            Some("--log") => &mut log,
            Some("--out") => &mut out,
            Some("--empty-size") => &mut empty_size,
            _ => bail!(
                "usage: facade-memory-replay (--checkpoint <copy> | --empty-size <cols>x<rows>) --log <copy> --out <new-jsonl>"
            ),
        };
        ensure!(target.is_none(), "repeated argument");
        *target = Some(PathBuf::from(args.next().context("argument needs a path")?));
    }
    ensure!(
        checkpoint.is_some() != empty_size.is_some(),
        "choose checkpoint or explicit empty dimensions"
    );
    let log = log.context("--log is required")?;
    let input = Input::open(&log)?;
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(out.context("--out is required")?)?;
    let mut out = BufWriter::new(file);
    let has_checkpoint = checkpoint.is_some();
    let mut screen = if let Some(checkpoint) = checkpoint {
        ensure!(
            checkpoint.file_stem() == log.file_stem(),
            "checkpoint and log must name the same generation"
        );
        let mut source = Input::open(&checkpoint)?;
        let screen = restore(&mut source)?;
        writeln!(
            out,
            "{}",
            json!({"phase":"checkpoint_digest", "sha256":format!("{:x}",source.digest.finalize())})
        )?;
        screen
    } else {
        let size = empty_size.context("empty dimensions")?;
        let size = dimensions(
            &size
                .to_str()
                .context("empty dimensions must be UTF-8")?
                .replace('x', " "),
        )?;
        writeln!(
            out,
            "{}",
            json!({"phase":"initial_state","source":"assumed_empty","cols":size.0,"rows":size.1,"checkpoint_missing":true})
        )?;
        let mut screen = measured(|| Screen::new(size.0, size.1, HISTORY_ROWS));
        screen.hold_frame_ends();
        screen
    };
    report(&mut out, "restored", 0, 0, Some(&screen))?;
    let (records, bytes) = replay(input, &mut screen, &mut out, has_checkpoint)?;
    measured(|| drop(screen));
    report(&mut out, "dropped", records, bytes, None)?;
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fw265_reporting_a_blank_screen_is_in_the_allocation_scope() -> Result<()> {
        let before = COUNTS.get().live_bytes;
        let screen = measured(|| Screen::new(120, 30, HISTORY_ROWS));
        let mut out = Vec::new();
        report(&mut out, "blank", 0, 0, Some(&screen))?;
        measured(|| drop(screen));
        assert_eq!(COUNTS.get().live_bytes, before);
        Ok(())
    }

    #[test]
    fn term_49_streamed_recording_checks_checksum_resize_and_truncation() -> Result<()> {
        let home = facade_scenarios::TestHome::new("memory-replay-records");
        let checkpoint = home.folder().join("1.checkpoint");
        let log = home.folder().join("1.log");
        let mut data = b"facade screen checkpoint\nsize 80 24\ntitle 0\n\nredraw 3\nabc".to_vec();
        let digest = format!("{:x}", Sha256::digest(&data));
        data.extend_from_slice(format!("\nchecksum {digest}\n").as_bytes());
        fs_write(&checkpoint, &data)?;
        fs_write(
            &log,
            b"facade screen log\noutput 3\ndef\nresize 100 30\nsync_end\n",
        )?;
        let mut screen = restore(&mut Input::open(&checkpoint)?)?;
        let mut out = Vec::new();
        assert_eq!(
            replay(Input::open(&log)?, &mut screen, &mut out, true)?,
            (3, 3)
        );
        assert_eq!((screen.cols(), screen.rows()), (100, 30));
        fs_write(&log, b"facade screen log\noutput 3\nde")?;
        assert!(replay(Input::open(&log)?, &mut screen, &mut out, true).is_err());
        measured(|| drop(screen));
        data[0] = b'X';
        fs_write(&checkpoint, &data)?;
        assert!(restore(&mut Input::open(&checkpoint)?).is_err());
        Ok(())
    }

    fn fs_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        std::fs::write(path, bytes)
    }

    #[test]
    fn term_55_measured_screen_allocations_balance_after_drop() {
        let before = COUNTS.get().live_bytes;
        let mut screen = measured(|| Screen::new(120, 30, HISTORY_ROWS));
        let output = b"recorded output\r\n".repeat(20_000);
        measured(|| drop(screen.feed(&output)));
        assert!(screen.scrollback_rows() > 100);
        assert!(screen.scrollback_bytes() <= facade_screen::SCROLLBACK_BUDGET);
        assert!(COUNTS.get().live_bytes > before);
        measured(|| drop(screen));
        assert_eq!(COUNTS.get().live_bytes, before);
    }
}
