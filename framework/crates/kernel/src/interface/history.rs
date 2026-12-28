//! Defines [`SavedSession`] and provides shared functions for reading CLI session histories.
//! These functions handle missing or partially written files, SQLite indexes, file URLs, titles
//! and timestamps. They can also read session metadata from the beginning, middle and end of a
//! transcript.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fmt::Display;
use std::fs::{self, File, Metadata};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use facade_base::files::{folder_key, immutable_uri, real_path};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::terminal::display_line;
use facade_base::system::{SYSTEM, System, env_var};
use memchr::memmem::Finder;
use rusqlite::{Connection, OpenFlags, Row};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::interface::config::data_folder;
use crate::interface::{Env, Profile};

/// Size in bytes of the window at the start of a transcript. It covers the instructions and
/// settings before the first prompt.
const HEAD_BYTES: u64 = 1024 * 1024;

/// Size in bytes of the window at the end of a transcript.
const TAIL_BYTES: u64 = 64 * 1024;

/// A resumable session that its CLI has saved in the selected folder's history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedSession {
    /// The CLI's ID for the session.
    pub id: String,
    /// The folder whose history contains the session.
    pub folder: PathBuf,
    /// The session name, or a preview if the session has no name. `None` if neither is available.
    pub title: Option<String>,
    /// The time the session last changed, if known.
    pub modified_at: Option<SystemTime>,
}

/// The folder whose sessions are wanted, and the one session, where only one is.
pub struct Folder<'a> {
    /// The folder the person selected.
    pub selected: &'a Path,
    /// The folder without links, where that is another path.
    pub resolved: Option<PathBuf>,
    /// The requested session ID, if any.
    pub id: Option<&'a str>,
}

impl<'a> Folder<'a> {
    /// Records the selected path and its resolved form when they differ.
    pub fn new(selected: &'a Path, id: Option<&'a str>) -> Self {
        let resolved = real_path(selected)
            .ok()
            .filter(|real| real.as_os_str() != selected.as_os_str());
        Self {
            selected,
            resolved,
            id,
        }
    }

    /// Accepts every ID unless the caller requested one session.
    pub fn includes_id(&self, id: &str) -> bool {
        self.id.is_none_or(|selected| selected == id)
    }

    /// Whether `recorded`, a path in the CLI's history, is this folder.
    pub fn matches(&self, recorded: &Path) -> bool {
        if !recorded.is_absolute() {
            return false;
        }
        let matches = |path: &Path| {
            let key = folder_key(path);
            self.forms()
                .any(|form| path == form || key == folder_key(form))
        };
        matches(recorded) || real_path(recorded).is_ok_and(|real| matches(&real))
    }

    /// The paths that name this folder.
    pub fn forms(&self) -> impl Iterator<Item = &Path> {
        std::iter::once(self.selected).chain(self.resolved.as_deref())
    }

    /// Builds a saved session using the selected folder path.
    pub fn session(
        &self,
        id: String,
        title: Option<String>,
        modified_at: Option<SystemTime>,
    ) -> SavedSession {
        SavedSession {
            id,
            folder: self.selected.to_path_buf(),
            title,
            modified_at,
        }
    }
}

/// Which sessions a driver reads from its CLI's history, and the launch they would open in.
pub struct History<'a> {
    /// The shared settings for this CLI.
    pub profile: &'a Profile,
    /// The folder and optional session ID to search for.
    pub scope: &'a Folder<'a>,
    /// The launch environment used to locate the CLI's history.
    pub environment: &'a Env,
    /// Launch arguments that affect the history lookup.
    pub args: &'a [String],
    /// The person's home folder in that environment.
    pub home: Option<&'a Path>,
}

impl History<'_> {
    /// The folder the variable `name` names, or `default` in the home folder.
    pub fn configured(&self, name: &str, default: &str) -> Option<PathBuf> {
        env_var(self.environment, name)
            .filter(|value| !value.is_empty())
            .map(|value| self.scope.selected.join(value))
            .or_else(|| self.home.map(|home| home.join(default)))
    }

    /// The folder for programs' data, as the XDG base directories name it.
    pub fn data(&self) -> Option<PathBuf> {
        data_folder(self.environment, self.scope.selected)
    }

    /// What `read` finds under `root`, or nothing without a root.
    pub fn under(
        &self,
        root: Option<PathBuf>,
        read: impl FnOnce(&Path, &Folder) -> Result<Vec<SavedSession>, ErrorBody>,
    ) -> Result<Vec<SavedSession>, ErrorBody> {
        root.map_or_else(|| Ok(Vec::new()), |root| read(&root, self.scope))
    }
}

/// Reads metadata if the path exists.
pub fn metadata(path: &Path) -> Result<Option<Metadata>, ErrorBody> {
    if_present(path, fs::metadata(path))
}

/// Checks whether an absolute path names a regular file.
pub fn saved_file(path: &Path) -> Result<bool, ErrorBody> {
    Ok(path.is_absolute() && metadata(path)?.is_some_and(|meta| meta.is_file()))
}

/// Treats a missing path as absent and reports other I/O errors.
pub fn if_present<T>(path: &Path, result: io::Result<T>) -> Result<Option<T>, ErrorBody> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(store_error(path, error)),
    }
}

/// Reports a history read failure with the affected path.
pub fn store_error(path: &Path, error: impl Display) -> ErrorBody {
    ErrorBody::new(
        Reason::Unavailable,
        format!(
            "Could not read session history at {}: {error}",
            path.display()
        ),
    )
}

/// Lists matching paths, returning an empty list for a missing folder.
pub fn directory_entries(
    dir: &Path,
    take: impl Fn(&str) -> bool,
) -> Result<Vec<PathBuf>, ErrorBody> {
    let mut paths = Vec::new();
    if let Some(entries) = if_present(dir, fs::read_dir(dir))? {
        for entry in entries {
            let entry = entry.map_err(|error| store_error(dir, error))?;
            if entry.file_name().to_str().is_some_and(&take) {
                paths.push(entry.path());
            }
        }
    }
    Ok(paths)
}

/// Finds directories whose names encode one of the paths for the selected folder.
pub fn stores_at(
    scope: &Folder,
    root: &Path,
    encode: impl Fn(&Path) -> String,
) -> Result<Vec<PathBuf>, ErrorBody> {
    let names: Vec<_> = scope
        .forms()
        .map(|form| folder_key(Path::new(&encode(form))))
        .collect();
    directory_entries(root, |name| {
        let key = folder_key(Path::new(name));
        names.contains(&key)
    })
}

/// Reads a JSON value if the file exists and parses successfully.
pub fn json_file(path: &Path) -> Result<Option<Value>, ErrorBody> {
    Ok(if_present(path, fs::read(path))?.and_then(|bytes| serde_json::from_slice(&bytes).ok()))
}

/// Reads a small native metadata sidecar, which may be between writes during an active session.
pub fn read_metadata<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, ErrorBody> {
    Ok(read_metadata_bytes(path, 1024 * 1024)?
        .and_then(|bytes| serde_json::from_slice(&bytes).ok()))
}

/// Returns the contents of a regular file only if it fits within the byte limit.
pub fn read_metadata_bytes(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, ErrorBody> {
    let Some((file, _)) = open_regular(path)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| store_error(path, error))?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

/// Collects sessions from rows accepted by the driver.
pub fn read_index(
    path: &Path,
    query: impl FnOnce(&Connection) -> rusqlite::Result<Option<String>>,
    mut session: impl FnMut(&Row<'_>) -> Result<Option<SavedSession>, ErrorBody>,
) -> Result<Vec<SavedSession>, ErrorBody> {
    Ok(read_database(path, |db| {
        let error = |error| store_error(path, error);
        let mut result = Vec::new();
        if let Some(query) = query(db).map_err(error)? {
            let mut statement = db.prepare(&query).map_err(error)?;
            let mut rows = statement.query([]).map_err(error)?;
            while let Some(row) = rows.next().map_err(error)? {
                result.extend(session(row)?);
            }
        }
        Ok(result)
    })?
    .unwrap_or_default())
}

/// Reads a CLI's SQLite index without writing to its database, or gives None where there is none. A
/// quiet index is immutable so SQLite creates no journal or shared-memory files. When a WAL
/// holds changes, read the live index with its WAL so committed sessions are visible.
pub fn read_database<T>(
    path: &Path,
    query: impl FnOnce(&Connection) -> Result<T, ErrorBody>,
) -> Result<Option<T>, ErrorBody> {
    if metadata(path)?.is_none() {
        return Ok(None);
    }
    let mut wal = OsString::from(path.as_os_str());
    wal.push("-wal");
    let has_wal = metadata(Path::new(&wal))?.is_some_and(|meta| meta.len() > 0);
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = if has_wal {
        Connection::open_with_flags(path, flags)
    } else {
        let uri = immutable_uri(path).ok_or_else(|| store_error(path, "the path is not UTF-8"))?;
        Connection::open_with_flags(uri, flags | OpenFlags::SQLITE_OPEN_URI)
    }
    .map_err(|error| store_error(path, error))?;
    query(&connection).map(Some)
}

/// A vendor's versioned schema. Callers supply table names fixed by the vendor format.
pub fn columns(db: &Connection, table: &str) -> rusqlite::Result<HashSet<String>> {
    let mut statement = db.prepare(&format!("PRAGMA table_info({table})"))?;
    statement.query_map([], |row| row.get(1))?.collect()
}

/// Reads a column as text when possible.
pub fn text<'a>(row: &'a Row<'_>, index: usize) -> Option<&'a str> {
    row.get_ref(index).ok()?.as_str().ok()
}

/// Reads a column as a signed integer when possible.
pub fn integer(row: &Row<'_>, index: usize) -> Option<i64> {
    row.get(index).ok()
}

/// A transcript with bounded windows for reading metadata.
pub struct Transcript {
    /// Complete records at the start of the file.
    pub head: Vec<Value>,
    tail: Option<Vec<Value>>,
    file: File,
    middle: Range<u64>,
    /// The last modification time, if available.
    pub modified_at: Option<SystemTime>,
}

impl Transcript {
    /// Returns the final records or the initial window if there is no separate tail.
    pub fn tail(&self) -> &[Value] {
        self.tail.as_deref().unwrap_or(&self.head)
    }

    /// Keeps the last matching name from the records between the metadata windows.
    pub fn latest_middle(
        &self,
        path: &Path,
        kind: &str,
        field: &str,
    ) -> Result<Option<String>, ErrorBody> {
        if self.middle.is_empty() {
            return Ok(None);
        }
        self.scan_middle(kind, field)
            .map_err(|error| store_error(path, error))
    }

    fn scan_middle(&self, kind: &str, field: &str) -> io::Result<Option<String>> {
        // Skip JSON decoding unless the line contains the quoted record type or a Unicode escape
        // that could encode part of it. Check the decoded type below.
        let quoted = format!("\"{kind}\"");
        let (literal, escape) = (Finder::new(&quoted), Finder::new(br"\u"));
        let mut file = &self.file;
        file.seek(SeekFrom::Start(self.middle.start))?;
        let mut reader = BufReader::new(file.take(self.middle.end - self.middle.start));
        let mut bytes = Vec::new();
        let mut name = None;
        while reader.read_until(b'\n', &mut bytes)? != 0 {
            if (literal.find(&bytes).is_some() || escape.find(&bytes).is_some())
                && let Ok(record) = serde_json::from_slice::<Value>(&bytes)
                && record["type"] == kind
                && let Some(text) = record[field].as_str()
            {
                name = Some(text.to_owned());
            }
            bytes.clear();
        }
        Ok(name)
    }
}

/// Reads complete JSON records within the metadata windows of a transcript.
pub fn read_transcript(path: &Path, tail: bool) -> Result<Option<Transcript>, ErrorBody> {
    let Some((file, meta)) = open_regular(path)? else {
        return Ok(None);
    };
    read_windows(file, &meta, tail)
        .map(Some)
        .map_err(|error| store_error(path, error))
}

/// Finds the most recent string field in records of the requested type.
pub fn latest<'a>(lines: &'a [Value], kind: &str, field: &str) -> Option<&'a str> {
    lines
        .iter()
        .rev()
        .filter(|line| line["type"] == kind)
        .find_map(|line| line[field].as_str())
}

/// Extracts prompt text and skips empty or markup-prefixed content.
pub fn prompt_text(content: &Value) -> Option<&str> {
    content
        .as_str()
        .or_else(|| text_parts(content).next())
        .filter(|text| !text.trim().is_empty() && !text.trim_start().starts_with('<'))
}

/// The first text of a message's content that is not blank: the content itself, or one of its text
/// parts.
pub fn first_text(content: &Value) -> Option<&str> {
    let nonempty = |text: &&str| !text.trim().is_empty();
    content
        .as_str()
        .filter(nonempty)
        .or_else(|| text_parts(content).find(nonempty))
}

/// Uses the first line of the saved name if it can be displayed, otherwise the first line of the
/// prompt.
pub fn title(native: Option<&str>, prompt: Option<&str>) -> Option<String> {
    let display = |text: &str| {
        let line = display_line(text.trim().lines().next().unwrap_or_default(), 120);
        (!line.is_empty()).then_some(line)
    };
    native
        .and_then(display)
        .or_else(|| prompt.and_then(display))
}

/// Converts a nonnegative timestamp to system time using the supplied unit.
pub fn unix_time(value: Option<i64>, duration: fn(u64) -> Duration) -> Option<SystemTime> {
    let value = u64::try_from(value?).ok()?;
    UNIX_EPOCH.checked_add(duration(value))
}

/// Returns a valid UUID in lowercase.
pub fn uuid(id: &str) -> Option<String> {
    is_uuid(id).then(|| id.to_ascii_lowercase())
}

/// 32 hex digits in groups of 8, 4, 4, 4 and 12, joined by hyphens.
pub(crate) fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(at, b)| match at {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// Decodes a `file:` URL into a workspace or history folder path.
pub fn file_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file:")?;
    let rest = rest.split(['?', '#']).next()?;
    let (host, encoded) = match rest.strip_prefix("//") {
        Some(authority) => authority.split_at(authority.find('/')?),
        None => ("", rest),
    };
    let mut bytes = encoded.bytes();
    let mut decoded = Vec::new();
    while let Some(byte) = bytes.next() {
        let byte = if byte == b'%' {
            let high = (bytes.next()? as char).to_digit(16)?;
            let low = (bytes.next()? as char).to_digit(16)?;
            let decoded = (high * 16 + low) as u8;
            if decoded == b'/' || (SYSTEM == System::Windows && decoded == b'\\') {
                return None;
            }
            decoded
        } else {
            byte
        };
        if byte == 0 {
            return None;
        }
        decoded.push(byte);
    }
    let decoded = String::from_utf8(decoded).ok()?;
    let local = host.is_empty() || host.eq_ignore_ascii_case("localhost");
    let path = match SYSTEM {
        System::Windows if local => PathBuf::from(decoded.strip_prefix('/')?),
        System::Windows => PathBuf::from(format!("//{host}{decoded}")),
        System::Unix if local => PathBuf::from(decoded),
        System::Unix => return None,
    };
    path.is_absolute().then_some(path)
}

/// Opens `path` and returns the file and its metadata. Returns `Ok(None)` if the path is missing or
/// does not point to a regular file.
fn open_regular(path: &Path) -> Result<Option<(File, Metadata)>, ErrorBody> {
    let Some(meta) = metadata(path)?.filter(Metadata::is_file) else {
        return Ok(None);
    };
    Ok(if_present(path, File::open(path))?.map(|file| (file, meta)))
}

/// Reads the start of a transcript. If `tail` is true and the file is longer than `TAIL_BYTES`,
/// also reads the final records.
fn read_windows(mut file: File, meta: &Metadata, tail: bool) -> io::Result<Transcript> {
    let len = meta.len();
    let mut bytes = Vec::new();
    (&mut file).take(HEAD_BYTES).read_to_end(&mut bytes)?;
    let mut head_end = bytes.len() as u64;
    let mut head = bytes.split(|&byte| byte == b'\n');
    if len > HEAD_BYTES
        && !bytes.ends_with(b"\n")
        && let Some(partial) = head.next_back()
    {
        head_end -= partial.len() as u64;
    }
    let head = records(head);
    // Include the records cut by either window edge in the middle scan.
    let mut middle = 0..0;
    let tail = if tail && len > TAIL_BYTES {
        let offset = len - TAIL_BYTES - 1;
        file.seek(SeekFrom::Start(offset))?;
        let mut reader = BufReader::new((&mut file).take(TAIL_BYTES + 1));
        bytes.clear();
        let skipped = reader.read_until(b'\n', &mut bytes)?;
        middle = head_end..offset + skipped as u64;
        bytes.clear();
        reader.read_to_end(&mut bytes)?;
        Some(records(bytes.split(|&byte| byte == b'\n')))
    } else {
        None
    };
    Ok(Transcript {
        head,
        tail,
        file,
        middle,
        modified_at: meta.modified().ok(),
    })
}

/// Collects JSON objects from `lines`. Skips malformed lines because the CLI may still be writing
/// the last record.
fn records<'a>(lines: impl Iterator<Item = &'a [u8]>) -> Vec<Value> {
    lines
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .filter(Value::is_object)
        .collect()
}

/// Iterates over the text parts of a multipart message.
fn text_parts(content: &Value) -> impl Iterator<Item = &str> {
    (content.as_array().into_iter().flatten())
        .filter(|part| part["type"] == "text")
        .filter_map(|part| part["text"].as_str())
}

#[cfg(test)]
mod tests {
    use facade_base::test_support::TestFolder;
    use serde_json::json;

    use super::*;

    #[test]
    fn middle_titles_match_an_unfiltered_scan() {
        let home = TestFolder::new("middle-titles");
        let padding = b"{\"type\":\"assistant\",\"message\":\"A generated reply\"}\n";
        let head = padding.repeat(HEAD_BYTES as usize / padding.len() + 1);
        let tail = padding.repeat(TAIL_BYTES as usize / padding.len() + 1);
        let title_changes = br#"{"type":"custom-title","customTitle":"First name"}
{"type":"custom-title","customTitle":"Second name"}
{"t\u0079pe":"custom\u002dtitle","customTitle":"Latest middle name"}
"#;
        let other_records = br#"{"type":"assistant","customTitle":"custom-title"}
{"type":"custom-title","customTitle":"Incomplete
"#;
        for (middle, expected) in [
            (
                br#"{"type":"custom-title","customTitle":"Literal title"}"#.as_slice(),
                Some("Literal title"),
            ),
            (title_changes.as_slice(), Some("Latest middle name")),
            (&[][..], None),
        ] {
            let path = home.join("session.jsonl");
            let data = [
                head.as_slice(),
                middle,
                b"\n",
                other_records,
                tail.as_slice(),
            ]
            .concat();
            fs::write(&path, &data).unwrap();
            let log = read_transcript(&path, true).unwrap().unwrap();
            assert!(latest(&log.head, "custom-title", "customTitle").is_none());
            assert!(latest(log.tail(), "custom-title", "customTitle").is_none());
            let range = log.middle.start as usize..log.middle.end as usize;
            let unfiltered = records(data[range].split(|&byte| byte == b'\n'));
            assert_eq!(latest(&unfiltered, "custom-title", "customTitle"), expected);
            assert_eq!(
                log.latest_middle(&path, "custom-title", "customTitle")
                    .unwrap()
                    .as_deref(),
                expected,
            );
        }
    }

    #[test]
    fn the_first_text_of_a_message_is_not_blank() {
        let text = |kind: &str, text: &str| json!({ "type": kind, "text": text });
        for (content, first) in [
            (json!("a prompt"), Some("a prompt")),
            (json!("  "), None),
            (
                json!([
                    text("image", "x"),
                    text("text", " "),
                    text("text", "b"),
                    text("text", "c")
                ]),
                Some("b"),
            ),
            (json!([]), None),
            (json!(null), None),
        ] {
            assert_eq!(first_text(&content), first, "{content}");
        }
    }
}
