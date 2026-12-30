//! Reads complete records from the start of a file with one JSON object per line. Can also read the
//! final records and scan the middle of the file for the last string value of a field.

use std::fs::{File, Metadata};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::Path;
use std::time::SystemTime;

use memchr::memmem::Finder;
use serde_json::Value;

use crate::platform::files::{ReadError, open_regular};

/// The number of bytes to read at the start of a file. This window is meant to include the
/// instructions and settings before the first prompt in a CLI transcript.
const HEAD_BYTES: u64 = 1024 * 1024;

/// The number of bytes to read at the end of a file.
const TAIL_BYTES: u64 = 64 * 1024;

/// The records at the start of a file and, if requested, those at the end.
pub struct Records {
    /// The complete records at the start of the file.
    pub head: Vec<Value>,
    tail: Option<Vec<Value>>,
    file: File,
    middle: Range<u64>,
    /// The last modification time, if available.
    pub modified_at: Option<SystemTime>,
}

impl Records {
    /// Returns the final records, or the records at the start if the end was not read separately.
    pub fn tail(&self) -> &[Value] {
        self.tail.as_deref().unwrap_or(&self.head)
    }

    /// Scans the records between the two windows and returns the last string value of `field` in a
    /// record of type `kind`. Any `ReadError` includes `path`.
    pub fn latest_middle(
        &self,
        path: &Path,
        kind: &str,
        field: &str,
    ) -> Result<Option<String>, ReadError> {
        if self.middle.is_empty() {
            return Ok(None);
        }
        self.scan_middle(kind, field)
            .map_err(|error| ReadError::new(path, error))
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
        let mut last = None;
        while reader.read_until(b'\n', &mut bytes)? != 0 {
            if (literal.find(&bytes).is_some() || escape.find(&bytes).is_some())
                && let Ok(record) = serde_json::from_slice::<Value>(&bytes)
                && record["type"] == kind
                && let Some(text) = record[field].as_str()
            {
                last = Some(text.to_owned());
            }
            bytes.clear();
        }
        Ok(last)
    }
}

/// Reads the complete records at the start of the file at `path` and, if `tail` is true, those at
/// its end. Returns `Ok(None)` if the path is missing or does not point to a regular file.
pub fn read(path: &Path, tail: bool) -> Result<Option<Records>, ReadError> {
    let Some((file, meta)) = open_regular(path)? else {
        return Ok(None);
    };
    read_windows(file, &meta, tail)
        .map(Some)
        .map_err(|error| ReadError::new(path, error))
}

/// Reads the records at the start of `file`. If `tail` is true and the file is longer than
/// `TAIL_BYTES`, also reads the final records.
fn read_windows(mut file: File, meta: &Metadata, tail: bool) -> io::Result<Records> {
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
    Ok(Records {
        head,
        tail,
        file,
        middle,
        modified_at: meta.modified().ok(),
    })
}

/// Collects JSON objects from `lines`. Skips malformed lines because a program may still be writing
/// the last record.
fn records<'a>(lines: impl Iterator<Item = &'a [u8]>) -> Vec<Value> {
    lines
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .filter(Value::is_object)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestFolder;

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
        fn title(records: &[Value]) -> Option<&str> {
            let mut titles =
                (records.iter().rev()).filter(|record| record["type"] == "custom-title");
            titles.find_map(|record| record["customTitle"].as_str())
        }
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
            std::fs::write(&path, &data).unwrap();
            let log = read(&path, true).unwrap().unwrap();
            assert_eq!(title(&log.head), None);
            assert_eq!(title(log.tail()), None);
            let range = log.middle.start as usize..log.middle.end as usize;
            let unfiltered = records(data[range].split(|&byte| byte == b'\n'));
            assert_eq!(title(&unfiltered), expected);
            assert_eq!(
                log.latest_middle(&path, "custom-title", "customTitle")
                    .unwrap()
                    .as_deref(),
                expected,
            );
        }
    }
}
