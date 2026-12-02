use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::Path;
use std::time::SystemTime;

use facade_base::model::error::ErrorBody;
use memchr::memmem::Finder;
use serde_json::Value;

use super::{if_present, metadata, store_error};

// Codex and Pi can put instructions and settings ahead of the first prompt.
const HEAD_BYTES: u64 = 1024 * 1024;
const TAIL_BYTES: u64 = 64 * 1024;

pub(super) struct Transcript {
    pub head: Vec<Value>,
    tail: Option<Vec<Value>>,
    file: File,
    middle: Range<u64>,
    pub modified_at: Option<SystemTime>,
}

impl Transcript {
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
        // Claude's title type is plain ASCII. A JSON spelling other than the literal
        // string requires a Unicode escape. Let the parser check both possibilities.
        let claude_title = (kind == "custom-title")
            .then(|| (Finder::new(br#""custom-title""#), Finder::new(br"\u")));
        let result = (|| {
            let mut file = &self.file;
            file.seek(SeekFrom::Start(self.middle.start))?;
            let mut reader = BufReader::new(file.take(self.middle.end - self.middle.start));
            let mut bytes = Vec::new();
            let mut name = None;
            while reader.read_until(b'\n', &mut bytes)? != 0 {
                if claude_title.as_ref().is_none_or(|(literal, escape)| {
                    literal.find(&bytes).is_some() || escape.find(&bytes).is_some()
                }) && let Ok(record) = serde_json::from_slice::<Value>(&bytes)
                    && record["type"] == kind
                    && let Some(text) = record[field].as_str()
                {
                    name = Some(text.to_owned());
                }
                bytes.clear();
            }
            Ok(name)
        })();
        result.map_err(|error: std::io::Error| store_error(path, error))
    }
}

/// Reads complete JSON records within the metadata windows of a transcript.
pub(super) fn read(path: &Path, tail: bool) -> Result<Option<Transcript>, ErrorBody> {
    let Some(meta) = metadata(path)?.filter(|meta| meta.is_file()) else {
        return Ok(None);
    };
    let Some(mut file) = if_present(path, File::open(path))? else {
        return Ok(None);
    };
    let result = (|| {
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
    })();
    result
        .map(Some)
        .map_err(|error: std::io::Error| store_error(path, error))
}

fn records<'a>(lines: impl Iterator<Item = &'a [u8]>) -> Vec<Value> {
    lines
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .filter(Value::is_object)
        .collect()
}

pub(super) fn json_file(path: &Path) -> Result<Option<Value>, ErrorBody> {
    Ok(if_present(path, fs::read(path))?.and_then(|bytes| serde_json::from_slice(&bytes).ok()))
}

pub(super) fn latest<'a>(lines: &'a [Value], kind: &str, field: &str) -> Option<&'a str> {
    lines
        .iter()
        .rev()
        .filter(|line| line["type"] == kind)
        .find_map(|line| line[field].as_str())
}

pub(super) fn prompt_text(content: &Value) -> Option<&str> {
    content
        .as_str()
        .or_else(|| {
            content
                .as_array()?
                .iter()
                .filter(|part| part["type"] == "text")
                .find_map(|part| part["text"].as_str())
        })
        .filter(|text| !text.trim().is_empty() && !text.trim_start().starts_with('<'))
}

/// Both vendors that name the session in its JSONL filename put the UUID last.
pub(super) fn filename_uuid(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    super::uuid(stem.get(stem.len().checked_sub(36)?..)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_folder::TestFolder;

    #[test]
    fn claude_middle_titles_match_an_unfiltered_scan() {
        let home = TestFolder::new("claude-middle-titles");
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
            let log = read(&path, true).unwrap().unwrap();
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
}
