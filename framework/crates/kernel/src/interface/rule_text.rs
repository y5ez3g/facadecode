//! Locates keys in CLI rule files so error messages can identify the key, line and column (SET-9).
//! Provides shared helpers for reading optional fields and checking that literal strings contain
//! neither a NUL character nor `${`.

use facade_base::settings::location_in;
use serde::{Deserialize, Deserializer};

/// What is wrong with a rule file.
#[derive(Debug)]
pub(super) enum Wrong {
    /// A value that the CLI's rule cannot use.
    Value {
        /// The whole path of its key.
        key: String,
        /// The problem, which names the key.
        problem: String,
    },
    /// Text that is not the JSON its reader needs.
    Json {
        /// The section read by itself, empty for the whole file.
        section: &'static str,
        error: serde_json::Error,
    },
}

impl Wrong {
    pub(super) fn value(key: impl Into<String>, problem: impl Into<String>) -> Self {
        let (key, problem) = (key.into(), problem.into());
        Self::Value { key, problem }
    }

    /// The problem as a person reads it: the place in `text`, the text of the file called `file`,
    /// then the key, then what is wrong.
    pub(super) fn said(&self, file: &str, text: &str) -> String {
        let keys = Keys::of(text);
        match self {
            Self::Value { key, problem } => {
                format!("{}: {problem}", location_in(text, file, keys.place(key)))
            }
            Self::Json { section, error } => {
                // An error in a section that the file leaves out is about the section itself.
                let start = match section {
                    &"" => Some(0),
                    section => keys.value_of(section),
                };
                let at = start.map_or(0, |start| start + read_until(&text[start..], error));
                let key = match keys.at(at) {
                    key if start.is_some() && !key.is_empty() => key,
                    _ => section,
                };
                // Malformed text is wrong where the reader stopped, and a wrong value at its key.
                let at = if error.is_data() { keys.place(key) } else { at };
                let whole = error.to_string();
                let position = format!(" at line {} column {}", error.line(), error.column());
                let problem = whole.strip_suffix(&position).unwrap_or(&whole);
                let place = location_in(text, file, at);
                match key {
                    "" => format!("{place}: {problem}"),
                    key => format!("{place}: {key}: {problem}"),
                }
            }
        }
    }
}

/// Reads an optional field that is there. Its value cannot be `null`: a field without a value is
/// left out.
pub(super) fn given<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

/// Text used as it is: no NUL, and nothing to fill in.
pub(super) fn is_literal(text: &str) -> bool {
    !text.contains('\0') && !text.contains("${")
}

/// The byte of `text` that `error` is about: the last one its reader took, or the start of the
/// value after it where the reader had not begun that value.
fn read_until(text: &str, error: &serde_json::Error) -> usize {
    let lines = text.split_inclusive('\n');
    let line: usize = lines
        .take(error.line().saturating_sub(1))
        .map(str::len)
        .sum();
    let mut at = (line + error.column()).saturating_sub(1).min(text.len());
    let bytes = text.as_bytes();
    if bytes.get(at).is_some_and(|byte| b":,[".contains(byte)) {
        at += 1;
    }
    while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The keys and list items of a JSON text, each before those inside it.
struct Keys<'a> {
    text: &'a str,
    at: usize,
    found: Vec<Key>,
}

struct Key {
    /// Its whole path, such as `launch.env.variables[2].name`.
    path: String,
    /// Where the key begins, or a list item's value.
    start: usize,
    value: usize,
    end: usize,
}

impl<'a> Keys<'a> {
    /// Finds what it can: in malformed text, the keys up to the mistake, whose open ones last to
    /// the end.
    fn of(text: &'a str) -> Self {
        let mut keys = Self {
            text,
            at: 0,
            found: Vec::new(),
        };
        keys.read("");
        keys
    }

    /// The innermost key around byte `at`, empty outside every key.
    fn at(&self, at: usize) -> &str {
        let around = |key: &&Key| (key.start..key.end).contains(&at);
        let key = self.found.iter().rev().find(around);
        key.map_or("", |key| &key.path)
    }

    /// Where the key at `path` begins, or the nearest one around it that the text has.
    fn place(&self, mut path: &str) -> usize {
        loop {
            if let Some(key) = self.found.iter().find(|key| key.path == path) {
                return key.start;
            }
            match path.rfind(['.', '[']) {
                Some(end) => path = &path[..end],
                None => return 0,
            }
        }
    }

    fn value_of(&self, path: &str) -> Option<usize> {
        let key = self.found.iter().find(|key| key.path == path)?;
        Some(key.value)
    }

    /// Reads the value at `path`. None where the text is malformed.
    fn read(&mut self, path: &str) -> Option<()> {
        match self.next()? {
            b'{' => {
                self.at += 1;
                while self.next()? != b'}' {
                    let start = self.at;
                    let name: String = serde_json::from_str(self.string()?).ok()?;
                    let plain = |c: char| c.is_ascii_alphanumeric() || "_-$".contains(c);
                    let path = match path {
                        _ if !name.chars().all(plain) => format!("{path}[{name:?}]"),
                        "" => name,
                        path => format!("{path}.{name}"),
                    };
                    self.take(b':')?;
                    self.inside(path, start)?;
                }
                self.at += 1;
            }
            b'[' => {
                self.at += 1;
                let mut index = 0;
                while self.next()? != b']' {
                    self.inside(format!("{path}[{index}]"), self.at)?;
                    index += 1;
                }
                self.at += 1;
            }
            b'"' => {
                self.string()?;
            }
            _ => {
                let rest = &self.text[self.at..];
                let ends = |c: char| c.is_ascii_whitespace() || ",]}".contains(c);
                self.at += rest.find(ends).unwrap_or(rest.len()).max(1);
            }
        }
        Some(())
    }

    /// Reads the value of the key at `path`, which began at `start`, and the comma after it.
    fn inside(&mut self, path: String, start: usize) -> Option<()> {
        self.next()?;
        let index = self.found.len();
        self.found.push(Key {
            path: path.clone(),
            start,
            value: self.at,
            end: self.text.len(),
        });
        self.read(&path)?;
        self.found[index].end = self.at;
        if self.next()? == b',' {
            self.at += 1;
        }
        Some(())
    }

    /// The next byte that is not white space.
    fn next(&mut self) -> Option<u8> {
        let rest = &self.text.as_bytes()[self.at..];
        self.at += rest.iter().position(|byte| !byte.is_ascii_whitespace())?;
        Some(self.text.as_bytes()[self.at])
    }

    fn take(&mut self, byte: u8) -> Option<()> {
        (self.next()? == byte).then(|| self.at += 1)
    }

    /// The string that begins here, with its quotes.
    fn string(&mut self) -> Option<&'a str> {
        let start = self.at;
        self.take(b'"')?;
        let mut escaped = false;
        for (index, byte) in self.text.bytes().enumerate().skip(self.at) {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => {
                    self.at = index + 1;
                    return Some(&self.text[start..self.at]);
                }
                _ => {}
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = r#"{
	"one": { "two": [ "é", { "three": true } ], "a b": 1 },
	"last": "x\"}"
}"#;

    #[test]
    fn a_key_is_found_by_its_path_and_by_a_byte_in_it() {
        let keys = Keys::of(TEXT);
        let paths: Vec<_> = keys.found.iter().map(|key| key.path.as_str()).collect();
        let expected = [
            "one",
            "one.two",
            "one.two[0]",
            "one.two[1]",
            "one.two[1].three",
            "one[\"a b\"]",
            "last",
        ];
        assert_eq!(paths, expected);
        for key in &keys.found {
            assert_eq!(keys.place(&key.path), key.start);
            assert_eq!(keys.at(key.start), key.path);
        }
        assert_eq!(keys.at(TEXT.find("true").unwrap()), "one.two[1].three");
        assert_eq!(keys.at(TEXT.len() - 1), "");
        // A key that is not there is placed at the nearest one around it.
        assert_eq!(keys.place("one.two[1].four"), keys.place("one.two[1]"));
        assert_eq!(keys.place("other.key"), 0);
    }

    #[test]
    fn malformed_text_keeps_the_keys_before_the_mistake() {
        for end in 0..TEXT.len() {
            if let Some(text) = TEXT.get(..end) {
                let keys = Keys::of(text);
                assert!(keys.found.iter().all(|key| key.end <= text.len()), "{text}");
            }
        }
        let keys = Keys::of(r#"{ "one": { "two": ?, "three": 1"#);
        assert_eq!(keys.at(18), "one.two");
        for text in ["", "?", "{]", "[}", r#"{"a" 1}"#, r#"{"a":}"#, "[,]"] {
            Keys::of(text);
        }
    }
}
