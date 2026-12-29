//! `facade.json`, Facade Framework's settings file in the Facade home (SET-1 to SET-5). The editor windows
//! and the `facade` commands of the home's execution environment share it. It is JSON with comments
//! and trailing commas, read strictly:
//!
//! - a file that does not exist, or holds nothing but spaces and comments, holds every default;
//! - anything else Facade Framework cannot read as it must stops every launch, each problem said with the
//!   file's path and, where known, its line and column (SET-5, SET-9, SET-13, SET-17). Nothing is
//!   guessed, and no default stands in.
//!
//! Facade Framework validates the whole file in the same way as the extension. It keeps `yolo`, the
//! names in `names` and the entries in `clis` separate. `facade_kernel::interface::entries` reads
//! the CLI entries (SET-6 to SET-9).

use std::collections::HashSet;
use std::fmt;
use std::io::Write as _;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::model::space::is_space;

/// The settings file's name, in the Facade home.
pub const SETTINGS_FILE: &str = "facade.json";

/// The text used by [`template`], with placeholders for the parts that depend on the built-in CLIs.
const TEMPLATE: &str = include_str!("settings.jsonc");

/// A built-in CLI in [`template`].
pub struct BuiltIn<'a> {
    /// The value of `type` in the CLI's entry. Its icon has the same name.
    pub id: &'a str,
    /// The CLI's display name.
    pub name: &'a str,
    /// Whether the CLI accepts a model name.
    pub model: bool,
    /// Whether the CLI accepts a reasoning effort setting.
    pub effort: bool,
    /// Comments explaining what Facade Framework provides for each run and why, followed by the CLI's
    /// entry in `clis`.
    pub entry: &'a str,
}

/// The settings file Facade Framework writes where there is none (SET-2): YOLO on, the built-in
/// names, an entry for each CLI in `clis` and comments explaining what Facade Framework provides for
/// each CLI and why. The template contains the defaults, so writing it leaves the home's settings
/// unchanged.
pub fn template(clis: &[BuiltIn]) -> String {
    let ids: Vec<&str> = clis.iter().map(|cli| cli.id).collect();
    let names = |of: fn(&BuiltIn) -> bool| -> Vec<&str> {
        let clis = clis.iter().filter(|cli| of(cli));
        clis.map(|cli| cli.name).collect()
    };
    let refusing = |of| listed(&[vec!["custom entries"], names(of)].concat(), "or");
    let refused = |of, fields| match &names(of)[..] {
        [] => None,
        names => Some(format!("For {}, omit {fields}.", listed(names, "and"))),
    };
    let refused = [
        refused(
            |cli| !cli.model && !cli.effort,
            "both \"model\" and \"effort\"",
        ),
        refused(|cli| !cli.model && cli.effort, "\"model\""),
        refused(|cli| cli.model && !cli.effort, "\"effort\""),
    ];
    let refused: Vec<String> = refused.into_iter().flatten().collect();
    let entries: Vec<&str> = clis.iter().map(|cli| cli.entry).collect();

    let (types, icons) = (ids.join(", "), listed(&ids, "or"));
    let lines = TEMPLATE.lines().map(|line| {
        let filled = line.replace("${types}", &types).replace("${icons}", &icons);
        if filled == line {
            filled
        } else {
            wrapped(&filled)
        }
    });
    let mut text = lines.collect::<Vec<_>>().join("\n") + "\n";
    if refused.is_empty() {
        // If every CLI accepts both settings, omit the instructions about unsupported fields.
        let start = text.find(" ${refused}").expect("the sentence");
        let end = text[start..].find("\n\t//\n").expect("the next paragraph");
        text.replace_range(start..start + end, "");
    }
    let text = text
        .replace("${no_model}", &refusing(|cli| !cli.model))
        .replace("${no_effort}", &refusing(|cli| !cli.effort))
        .replace("${refused}", &refused.join("\n\t// "))
        .replace('\u{a0}', " ")
        .replace("\t\t// ${entries}\n", &entries.join("\n"));
    // The embedded text retains any CRLF line endings from the Git checkout.
    if TEMPLATE.contains("\r\n") {
        text.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        text
    }
}

/// Formats `names` as a list in a sentence. For three or more names, nonbreaking spaces keep the last
/// two together.
fn listed(names: &[&str], word: &str) -> String {
    match names {
        [] => String::new(),
        [name] => (*name).to_owned(),
        [first, last] => format!("{first} {word} {last}"),
        [names @ .., last] => format!("{},\u{a0}{word}\u{a0}{last}", names.join(", ")),
    }
}

/// Wraps a comment at 100 characters and indents continuation lines by two extra spaces.
fn wrapped(comment: &str) -> String {
    let text = comment.trim_start_matches(['\t', '/', ' ']);
    let indent = &comment[..comment.len() - text.len()];
    let (mut lines, mut line) = (String::new(), indent.to_owned());
    for word in text.split(' ') {
        if line.chars().count() + word.chars().count() > 100 {
            lines += &format!("{}\n", line.trim_end());
            line = format!("{indent}  ");
        }
        line += &format!("{word} ");
    }
    lines + line.trim_end()
}

/// The settings a launch takes from the file.
#[derive(Clone)]
pub struct Settings {
    /// Whether a launch runs with YOLO on (SEC-1, SEC-8, SET-4, LIFE-9): true unless the file says
    /// false.
    pub yolo: bool,
    /// The names an agent started without one is named from (SET-4, SEC-1, LIFE-9, LIFE-19),
    /// each trimmed: None where the file gives none, for the built-in names.
    pub names: Option<Vec<String>>,
    /// The members of `clis` in the file's order: each CLI entry's name, and its value as the file
    /// holds it (SET-6, SET-8, SET-17).
    pub clis: Vec<Member>,
    source: Option<Source>,
}

#[derive(Clone)]
struct Source {
    file: String,
    text: String,
}

/// A position in the settings file, with a 1-based line and UTF-16 column.
#[derive(Debug, PartialEq, Eq)]
pub struct SourceLocation<'a> {
    /// The path of the settings file, as shown in error messages.
    pub file: &'a str,
    /// The line number, starting at 1.
    pub line: usize,
    /// The column number in UTF-16 code units, starting at 1.
    pub column: usize,
}

impl fmt::Display for SourceLocation<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.file, self.line, self.column)
    }
}

impl Settings {
    /// Locates a [`Member::at`] or [`Node::at`] from this file's CLI entries.
    /// Returns `None` when there are no parsed CLI entries.
    pub fn source_location(&self, at: usize) -> Option<SourceLocation<'_>> {
        let source = self.source.as_ref()?;
        Some(location_in(&source.text, &source.file, at))
    }
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings")
            .field("yolo", &self.yolo)
            .field("names", &self.names)
            .field("clis", &self.clis)
            .finish()
    }
}

impl PartialEq for Settings {
    fn eq(&self, other: &Self) -> bool {
        self.yolo == other.yolo && self.names == other.names && self.clis == other.clis
    }
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            yolo: true,
            names: None,
            clis: Vec::new(),
            source: None,
        }
    }
}

/// Each setting the file may hold, with what its value must be as a problem says it.
const SETTINGS: [(&str, &str); 4] = [
    ("yolo", "yolo must be true or false"),
    ("names", NAMES_ARE_STRINGS),
    ("clis", CLIS_ARE_OBJECTS),
    ("$schema", "$schema must be a string"),
];

/// The settings whose values are a fixed list, whose problem shows a string received
/// ([`Json::shown_choice`]).
const FIXED_CHOICES: [&str; 1] = ["yolo"];

const NAMES_ARE_STRINGS: &str = "names must be an array of strings";

const CLIS_ARE_OBJECTS: &str = "clis must be an object mapping CLI names to configurations";

/// The path to the settings file of the Facade home, even before the file exists.
pub fn settings_file() -> anyhow::Result<PathBuf> {
    Ok(crate::platform::paths::facade_home()?.join(SETTINGS_FILE))
}

/// The settings the file holds now, or every problem that keeps them from being read, as one text.
/// If the file is missing, creates it from [`template`] first.
pub fn read(template: impl FnOnce() -> String) -> Result<Settings, String> {
    let file = settings_file().map_err(|err| format!("{err:#}"))?;
    create_missing(&file, template);
    read_file(&file)
}

/// Writes the entire [`template`] to `file` or nothing at all. Only the current user can read the new
/// file. Never overwrites a file that another process created first. If the write fails, the defaults
/// it holds still apply.
pub fn create_missing(file: &Path, template: impl FnOnce() -> String) {
    if std::fs::symlink_metadata(file).is_ok() {
        return;
    }
    let Some(folder) = file.parent() else {
        return;
    };
    if crate::platform::files::create_private_folder_all(folder).is_err() {
        return;
    }
    // Each call stages its own file: two at once in one daemon must not take each other's.
    static STAGED: AtomicU64 = AtomicU64::new(0);
    let staged = folder.join(format!(
        ".{SETTINGS_FILE}.{}.{}.tmp",
        std::process::id(),
        STAGED.fetch_add(1, Ordering::Relaxed)
    ));
    let Ok(mut staging) = crate::platform::files::private_options()
        .write(true)
        .create_new(true)
        .open(&staged)
    else {
        return;
    };
    // The final name appears only with the whole file, and never replaces one.
    if staging
        .write_all(template().as_bytes())
        .and_then(|()| staging.sync_all())
        .is_ok()
    {
        let _ = std::fs::hard_link(&staged, file);
    }
    let _ = std::fs::remove_file(&staged);
}

/// The settings `file` holds now, or every problem that keeps them from being read, as one text:
/// every default where it does not exist.
fn read_file(file: &Path) -> Result<Settings, String> {
    let shown = shown(file);
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(err) => return Err(format!("Could not read {shown}: {err}")),
    };
    parse(&String::from_utf8_lossy(&bytes), &shown).map_err(|problems| problems.join("; "))
}

/// `file` as a problem names it: under the person's home folder as `~/…`, as the editor shows it,
/// and otherwise whole.
pub fn shown(file: &Path) -> String {
    let home = std::env::var_os("HOME");
    match home.and_then(|home| file.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(inside) if !inside.as_os_str().is_empty() => {
            format!("~{MAIN_SEPARATOR}{}", inside.display())
        }
        _ => file.display().to_string(),
    }
}

/// The settings `text`, the file `shown`, holds: empty, blank or only comments for every default;
/// otherwise one object whose `yolo` is true or false, whose `names` is a list of names that are
/// not blank, whose `clis` is an object, and whose `$schema`, where present, is a string. Anything
/// else is a problem, said with where it is.
pub fn parse(text: &str, shown: &str) -> Result<Settings, Vec<String>> {
    // Editors read a JSON file without its byte order mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let place = |at| location_in(text, shown, at);
    // Past the first place the text stops being JSON with comments, it reads wrong: that place is
    // said alone.
    let document = Cursor { text, at: 0 }.document();
    let root = document.map_err(|at| vec![format!("{}: Invalid JSON with comments", place(at))])?;
    let Some(root) = root else {
        return Ok(Settings::default());
    };
    let mut problems = Vec::new();
    for_each_repeated_key(&root, &mut |member| {
        problems.push(format!(
            "{}: Duplicate key {} in the same object",
            place(member.at),
            quoted(&member.key)
        ));
    });
    if !problems.is_empty() {
        return Err(problems);
    }
    let Json::Object(members) = root.json else {
        return Err(vec![format!(
            "{shown} must contain a JSON object, such as {{}}; received {}",
            root.json.shown()
        )]);
    };
    let mut settings = Settings::default();
    for Member { key, at, value } in members {
        match (key.as_str(), value.json) {
            ("yolo", Json::Bool(yolo)) => settings.yolo = yolo,
            ("names", Json::Array(names)) => {
                settings.names = Some(read_names(names, &place, &mut problems));
            }
            ("clis", Json::Object(clis)) => settings.clis = clis,
            ("$schema", Json::String(_)) => {}
            (key, other) => problems.push(match SETTINGS.iter().find(|(name, _)| *name == key) {
                Some((_, must)) => {
                    let received = if FIXED_CHOICES.contains(&key) {
                        other.shown_choice()
                    } else {
                        other.shown()
                    };
                    format!("{}: {must}; received {received}", place(at))
                }
                None => format!(
                    "{}: {} is not a Facade Framework setting. Valid keys: yolo, names, clis and $schema",
                    place(at),
                    quoted(key)
                ),
            }),
        }
    }
    if problems.is_empty() {
        if !settings.clis.is_empty() {
            settings.source = Some(Source {
                file: shown.to_owned(),
                text: text.to_owned(),
            });
        }
        Ok(settings)
    } else {
        Err(problems)
    }
}

/// The names of `names`, each trimmed; each one that is not a string, or is only spaces, is a
/// problem placed by `place`.
fn read_names<'a>(
    names: Vec<Node>,
    place: &impl Fn(usize) -> SourceLocation<'a>,
    problems: &mut Vec<String>,
) -> Vec<String> {
    let mut kept = Vec::new();
    for (index, name) in names.into_iter().enumerate() {
        match name.json {
            Json::String(text) if !text.chars().all(is_space) => {
                kept.push(text.trim_matches(is_space).to_owned());
            }
            Json::String(_) => problems.push(format!(
                "{}: The name at position {} must not be empty or contain only whitespace",
                place(name.at),
                index + 1
            )),
            other => problems.push(format!(
                "{}: {NAMES_ARE_STRINGS}; received {}",
                place(name.at),
                other.shown()
            )),
        }
    }
    kept
}

/// `key` as a problem quotes it: as a JSON string.
fn quoted(key: &str) -> String {
    serde_json::Value::from(key).to_string()
}

/// Locates byte `at` in `text` as an editor does. Lines end with CR LF, LF or CR alone.
/// `at` is where a character begins or where the text ends.
pub fn location_in<'a>(text: &str, file: &'a str, at: usize) -> SourceLocation<'a> {
    let before = &text[..at.min(text.len())];
    let (mut line, mut line_begins) = (1, 0);
    for (index, char) in before.char_indices() {
        // CR LF is one line break, counted at its LF.
        let ends_line = match char {
            '\n' => true,
            '\r' => !text[index + 1..].starts_with('\n'),
            _ => false,
        };
        if ends_line {
            line += 1;
            line_begins = index + 1;
        }
    }
    SourceLocation {
        file,
        line,
        column: before[line_begins..].encode_utf16().count() + 1,
    }
}

/// Gives `found` each member of `node` whose key its object already has, at any depth, in file
/// order.
fn for_each_repeated_key(node: &Node, found: &mut impl FnMut(&Member)) {
    match &node.json {
        Json::Object(members) => {
            let mut keys = HashSet::new();
            for member in members {
                if !keys.insert(&member.key) {
                    found(member);
                }
                for_each_repeated_key(&member.value, found);
            }
        }
        Json::Array(items) => {
            for item in items {
                for_each_repeated_key(item, found);
            }
        }
        _ => {}
    }
}

/// A JSON value, as far as the settings read it.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    /// The members of a JSON object in file order.
    Object(Vec<Member>),
    /// The elements of a JSON array in file order.
    Array(Vec<Node>),
    /// A string with its escape sequences decoded.
    String(String),
    /// A number, as the file writes it.
    Number(String),
    /// `true` or `false`.
    Bool(bool),
    /// `null`.
    Null,
}

/// The longest string, in characters, that a problem shows whole.
const SHOWN_STRING: usize = 40;

impl Json {
    /// The value as a problem shows what the file holds, so that the person finds it: a number,
    /// true, false and null as written; a string, an array or an object by its kind. A string can
    /// be a key or a token, and a problem reaches models through `start_agent`, so no string of
    /// the file shows but [`Json::shown_choice`]'s.
    pub fn shown(&self) -> String {
        match self {
            Json::String(_) => "a string".into(),
            other => other.shown_choice(),
        }
    }

    /// The value of a setting whose values are a fixed list, such as a CLI's `type`, as a problem
    /// shows it: as [`Json::shown`], but a string quoted, cut with an ellipsis past
    /// [`SHOWN_STRING`] characters, as the person wrote a choice there.
    pub fn shown_choice(&self) -> String {
        match self {
            Json::Object(_) => "an object".into(),
            Json::Array(_) => "an array".into(),
            Json::String(text) if text.chars().count() > SHOWN_STRING => {
                let cut: String = text.chars().take(SHOWN_STRING).collect();
                quoted(&format!("{cut}…"))
            }
            Json::String(text) => quoted(text),
            Json::Number(written) => written.clone(),
            Json::Bool(value) => value.to_string(),
            Json::Null => "null".into(),
        }
    }
}

/// A value and the byte where it begins.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// The JSON value at this node.
    pub json: Json,
    /// The byte offset where the value begins.
    pub at: usize,
}

/// An object's member, with the byte where its key begins.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    /// The member's key.
    pub key: String,
    /// The byte offset where the key begins.
    pub at: usize,
    /// The member's value.
    pub value: Node,
}

/// Reads JSON with comments and trailing commas strictly. Its error is the byte where the text
/// stops being that; a string that is not one is placed at its opening quote, as the editor places
/// it.
struct Cursor<'a> {
    text: &'a str,
    at: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<u8> {
        self.peek_after(0)
    }

    fn peek_after(&self, bytes: usize) -> Option<u8> {
        self.text.as_bytes().get(self.at + bytes).copied()
    }

    /// Whether `byte` is next, which is then read.
    fn eat(&mut self, byte: u8) -> bool {
        let next = self.peek() == Some(byte);
        if next {
            self.at += 1;
        }
        next
    }

    /// The document's one value, or none where it holds only spaces and comments.
    fn document(mut self) -> Result<Option<Node>, usize> {
        self.skip()?;
        if self.peek().is_none() {
            return Ok(None);
        }
        let root = self.value()?;
        self.skip()?;
        match self.peek() {
            None => Ok(Some(root)),
            Some(_) => Err(self.at),
        }
    }

    /// Skips spaces, line breaks and comments. An unfinished comment is an error where it begins.
    fn skip(&mut self) -> Result<(), usize> {
        loop {
            let rest = &self.text[self.at..];
            match (self.peek(), self.peek_after(1)) {
                (Some(b' ' | b'\t' | b'\n' | b'\r'), _) => self.at += 1,
                (Some(b'/'), Some(b'/')) => {
                    self.at += rest.find(['\n', '\r']).unwrap_or(rest.len())
                }
                (Some(b'/'), Some(b'*')) => match rest[2..].find("*/") {
                    Some(end) => self.at += 2 + end + 2,
                    None => return Err(self.at),
                },
                _ => return Ok(()),
            }
        }
    }

    fn value(&mut self) -> Result<Node, usize> {
        let at = self.at;
        let json = match self.peek() {
            Some(b'{') => Json::Object(self.items(b'}', Self::member)?),
            Some(b'[') => Json::Array(self.items(b']', Self::value)?),
            Some(b'"') => Json::String(self.string()?),
            Some(b'-' | b'0'..=b'9') => self.number()?,
            Some(b't') => self.word("true", Json::Bool(true))?,
            Some(b'f') => self.word("false", Json::Bool(false))?,
            Some(b'n') => self.word("null", Json::Null)?,
            _ => return Err(at),
        };
        Ok(Node { json, at })
    }

    /// The items of the object or array whose bracket is next, up to its `close`: each read by
    /// `item` after the spaces before it and followed by a comma, which the last may leave out.
    fn items<T>(
        &mut self,
        close: u8,
        item: impl Fn(&mut Self) -> Result<T, usize>,
    ) -> Result<Vec<T>, usize> {
        self.at += 1;
        let mut items = Vec::new();
        loop {
            self.skip()?;
            if self.eat(close) {
                return Ok(items);
            }
            items.push(item(self)?);
            self.skip()?;
            if !self.eat(b',') && self.peek() != Some(close) {
                return Err(self.at);
            }
        }
    }

    fn member(&mut self) -> Result<Member, usize> {
        let at = self.at;
        if self.peek() != Some(b'"') {
            return Err(at);
        }
        let key = self.string()?;
        self.skip()?;
        if !self.eat(b':') {
            return Err(self.at);
        }
        self.skip()?;
        let value = self.value()?;
        Ok(Member { key, at, value })
    }

    /// A string, from its opening quote. One left open, holding a control character or a line
    /// break, or with an escape JSON does not have, is an error where it begins.
    fn string(&mut self) -> Result<String, usize> {
        let begins = self.at;
        self.at += 1;
        let mut string = String::new();
        loop {
            let rest = &self.text[self.at..];
            let plain = rest
                .find(|char: char| matches!(char, '"' | '\\' | '\0'..='\u{1f}'))
                .unwrap_or(rest.len());
            string.push_str(&rest[..plain]);
            self.at += plain;
            match self.peek() {
                Some(b'"') => {
                    self.at += 1;
                    return Ok(string);
                }
                Some(b'\\') => string.push(self.escape().ok_or(begins)?),
                _ => return Err(begins),
            }
        }
    }

    /// The character the escape at the backslash next stands for: None where JSON has no such
    /// escape. Two `\u` escapes that form a surrogate pair stand for one character. An unpaired
    /// surrogate stands for the replacement character.
    fn escape(&mut self) -> Option<char> {
        let (char, length) = match self.peek_after(1)? {
            b'"' => ('"', 2),
            b'\\' => ('\\', 2),
            b'/' => ('/', 2),
            b'b' => ('\u{8}', 2),
            b'f' => ('\u{c}', 2),
            b'n' => ('\n', 2),
            b'r' => ('\r', 2),
            b't' => ('\t', 2),
            b'u' => {
                let first = self.utf16_escape(self.at)?;
                let second = self.utf16_escape(self.at + 6);
                let char = char::decode_utf16(std::iter::once(first).chain(second))
                    .next()?
                    .unwrap_or(char::REPLACEMENT_CHARACTER);
                (char, 6 * char.len_utf16())
            }
            _ => return None,
        };
        self.at += length;
        Some(char)
    }

    /// Returns the UTF-16 code unit encoded by the `\u` escape at byte offset `at`, or `None` if
    /// `at` does not point to `\u` followed by four hexadecimal digits.
    fn utf16_escape(&self, at: usize) -> Option<u16> {
        let hex = self.text.get(at..at + 6)?.strip_prefix("\\u")?;
        // `from_str_radix` accepts a leading plus sign, which JSON forbids in a `\u` escape.
        if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        u16::from_str_radix(hex, 16).ok()
    }

    /// A number as JSON writes one: an optional minus, an integer with no leading zero, a fraction
    /// and an exponent. One that is not is an error where it begins.
    fn number(&mut self) -> Result<Json, usize> {
        let begins = self.at;
        self.eat(b'-');
        if !self.eat(b'0') && self.digits() == 0 {
            return Err(begins);
        }
        if self.eat(b'.') && self.digits() == 0 {
            return Err(begins);
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if self.digits() == 0 {
                return Err(begins);
            }
        }
        Ok(Json::Number(self.text[begins..self.at].to_owned()))
    }

    /// How many digits come next, which are then read.
    fn digits(&mut self) -> usize {
        let from = self.at;
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.at += 1;
        }
        self.at - from
    }

    /// `word`, which must stand alone, as `json`.
    fn word(&mut self, word: &str, json: Json) -> Result<Json, usize> {
        let rest = &self.text[self.at..];
        let joined = rest
            .as_bytes()
            .get(word.len())
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_');
        if !rest.starts_with(word) || joined {
            return Err(self.at);
        }
        self.at += word.len();
        Ok(json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestFolder;

    const FILE: &str = "~/.facade/facade.json";

    fn read(text: &str) -> Result<Settings, Vec<String>> {
        parse(text, FILE)
    }

    /// The settings of a file that gives `yolo` alone.
    fn yolo(yolo: bool) -> Settings {
        Settings {
            yolo,
            ..Settings::default()
        }
    }

    /// Checks that the template lists the supplied CLIs and identifies those without a model setting
    /// and those without an effort setting.
    #[test]
    fn the_template_names_the_clis_it_is_given() {
        let cli = |id, name, model, effort| BuiltIn {
            id,
            name,
            model,
            effort,
            entry: "\t\t\"x\": {},\n",
        };
        let long = "l".repeat(63);
        let text = template(&[
            cli("one", "One", true, true),
            cli("two", "Two", false, false),
            cli(&long, "Three", true, false),
        ]);
        let text = text.replace("\r\n", "\n");
        for expected in [
            format!("\t// - type: CLI to run (one, two, {long},\n\t//   custom). Required"),
            format!("\t//   A CLI's own icon: one,\n\t//     two, or {long}.\n"),
            "take one. Not supported for custom entries or Two.\n".into(),
            "take it. Not supported for custom entries, Two, or Three.\n".into(),
            concat!(
                "its own default. For Two, omit both \"model\" and \"effort\".\n",
                "\t// For Three, omit \"effort\".\n",
                "\t// Setting an unsupported field in a CLI's entry is an error. ",
                "Use the CLI's own settings instead.\n",
            )
            .into(),
            "\t\t\"x\": {},\n\n\t\t\"x\": {},\n\n\t\t\"x\": {},\n\n\t\t// Adding".into(),
        ] {
            assert!(text.contains(&expected), "{expected}");
        }
        assert!(!text.replace("${env:NAME}", "").contains("${"));
        let text = template(&[cli("one", "One", true, true)]).replace("\r\n", "\n");
        assert!(text.contains("its own default.\n\t//\n\t// Your custom arguments"));
    }

    /// A file of nothing, or only spaces and comments, or `{}`, holds every default: YOLO on.
    #[test]
    fn a_file_of_nothing_holds_every_default() {
        for text in [
            "",
            "  \n\t",
            "// only a comment\n/* and another */",
            "\u{feff}",
            "{}",
            "\u{feff}{ }",
        ] {
            assert_eq!(read(text), Ok(yolo(true)), "{text:?}");
        }
    }

    /// `yolo` reads as the file says, with comments and trailing commas; `names` gives its names
    /// trimmed, and `clis` its members in the file's order, each entry as it is, for its own
    /// reading; `$schema` is taken as it is.
    #[test]
    fn the_settings_read_as_the_file_says_with_comments_and_trailing_commas() {
        assert_eq!(read(r#"{"yolo": false}"#), Ok(yolo(false)));
        let text = "{\n  // Ask for the CLI's normal approvals on future starts.\n  \"yolo\": \
                    true,\n  /* names */ \"names\": [\"Ada\", \" Bo \",],\n}";
        assert_eq!(
            read(text),
            Ok(Settings {
                names: Some(vec!["Ada".into(), "Bo".into()]),
                ..yolo(true)
            })
        );
        assert_eq!(
            read(r#"{"names": []}"#),
            Ok(Settings {
                names: Some(Vec::new()),
                ..yolo(true)
            }),
            "a list of none is a list"
        );
        // Spaces as JavaScript has them: a byte order mark is one, a next-line character is not
        let names = |text: &str| read(text).map(|settings| settings.names.unwrap());
        assert_eq!(
            names(r#"{"names": ["\u0085", "\u0085Ada", "\ufeffBo"]}"#),
            Ok(vec!["\u{85}".into(), "\u{85}Ada".into(), "Bo".into()])
        );
        assert_eq!(
            names(r#"{"names": ["\uD83D\uDE00 Bo", "\ud83d", "\ude00\ud83dx"]}"#),
            Ok(vec![
                "😀 Bo".into(),
                "\u{fffd}".into(),
                "\u{fffd}\u{fffd}x".into()
            ]),
            "a surrogate pair is one character"
        );
        assert!(
            names(r#"{"names": ["\ufeff"]}"#).unwrap_err()[0]
                .ends_with("The name at position 1 must not be empty or contain only whitespace")
        );
        let text = concat!(
            "\u{feff}{\"clis\": {\"y\": [\"😀\", 1],\r\n",
            "  \"x\": 42},\r",
            r#"  "yolo": false, "$schema": "https://example.invalid/facade.json"}"#,
        );
        let settings = read(text).unwrap();
        assert!(!settings.yolo && settings.names.is_none());
        let members: Vec<(&str, String)> = settings
            .clis
            .iter()
            .map(|member| (member.key.as_str(), member.value.json.shown()))
            .collect();
        assert_eq!(
            members,
            [("y", "an array".to_string()), ("x", "42".to_string())],
            "each entry as it is, in the file's order"
        );
        let y = &settings.clis[0];
        let Json::Array(items) = &y.value.json else {
            panic!("y must be an array");
        };
        assert_eq!(
            settings.source_location(items[1].at),
            Some(SourceLocation {
                file: FILE,
                line: 1,
                column: 23,
            })
        );
        let x = settings.source_location(settings.clis[1].at).unwrap();
        assert_eq!(x.to_string(), format!("{FILE}:2:3"));
    }

    /// Each whole-file problem is said with the file's path, and the line and column of where it
    /// is, in the words the editor uses (SET-5, SET-9, SET-13, SET-17); every problem of a file is
    /// said.
    #[test]
    fn each_whole_file_problem_is_said_with_where_it_is() {
        let said = |text: &str| read(text).unwrap_err();
        assert_eq!(
            said(r#"{"yolo": "false"}"#),
            [format!(
                r#"{FILE}:1:2: yolo must be true or false; received "false""#
            )]
        );
        assert_eq!(
            said(r#"{"yolo": null}"#),
            [format!(
                "{FILE}:1:2: yolo must be true or false; received null"
            )]
        );
        assert_eq!(
            said("[]"),
            [format!(
                "{FILE} must contain a JSON object, such as {{}}; received an array"
            )]
        );
        assert_eq!(
            said("7"),
            [format!(
                "{FILE} must contain a JSON object, such as {{}}; received 7"
            )]
        );
        assert_eq!(
            said(r#"{"color": 1}"#),
            [format!(
                r#"{FILE}:1:2: "color" is not a Facade Framework setting. Valid keys: yolo, names, clis and $schema"#
            )]
        );
        assert_eq!(
            said(r#"{"names": "Ada"}"#),
            [format!(
                "{FILE}:1:2: names must be an array of strings; received a string"
            )]
        );
        assert_eq!(
            said(r#"{"names": ["Ada", 3, " "]}"#),
            [
                format!("{FILE}:1:19: names must be an array of strings; received 3"),
                format!(
                    "{FILE}:1:22: The name at position 3 must not be empty or contain only whitespace"
                )
            ]
        );
        assert_eq!(
            said(r#"{"clis": []}"#),
            [format!(
                "{FILE}:1:2: clis must be an object mapping CLI names to configurations; received an array"
            )]
        );
        assert_eq!(
            said(r#"{"$schema": 1}"#),
            [format!("{FILE}:1:2: $schema must be a string; received 1")]
        );
        assert_eq!(said(r#"{"yolo": 1, "x": 2}"#).len(), 2, "every problem");
        // A value is shown as written, a long string cut, an object by its kind.
        assert_eq!(
            said(r#"{"yolo": -1.5e3}"#),
            [format!(
                "{FILE}:1:2: yolo must be true or false; received -1.5e3"
            )]
        );
        let long = "y".repeat(60);
        assert_eq!(
            said(&format!(r#"{{"yolo": "{long}"}}"#)),
            [format!(
                "{FILE}:1:2: yolo must be true or false; received \"{}…\"",
                "y".repeat(40)
            )]
        );
        assert_eq!(
            said(r#"{"yolo": {"on": true}}"#),
            [format!(
                "{FILE}:1:2: yolo must be true or false; received an object"
            )]
        );
        // A free-form setting's string can be a key: a problem names its kind alone.
        assert_eq!(
            said(r#"{"clis": "sk-live-secret"}"#),
            [format!(
                "{FILE}:1:2: clis must be an object mapping CLI names to configurations; received a string"
            )]
        );
    }

    /// A key twice in the same object is a problem at its second place, at any depth; the same key
    /// in another object is not.
    #[test]
    fn a_key_twice_in_one_object_is_a_problem_at_any_depth() {
        assert_eq!(
            read(r#"{"yolo": false, "yolo": true}"#).unwrap_err(),
            [format!(
                r#"{FILE}:1:17: Duplicate key "yolo" in the same object"#
            )]
        );
        let nested = r#"{"clis": {"a": {"x": 1}, "b": {"x": 1, "x": 2}}}"#;
        assert_eq!(
            read(nested).unwrap_err(),
            [format!(
                r#"{FILE}:1:40: Duplicate key "x" in the same object"#
            )]
        );
    }

    /// Text that is not JSON with comments is said where it stops being so: an unfinished comment,
    /// a missing comma, a word JSON does not have, a string left open, an empty member, or more
    /// after the one value. Lines end with CR LF, LF or CR, and columns count UTF-16 code units, as
    /// an editor counts them.
    #[test]
    fn text_that_is_not_json_with_comments_is_said_where_it_stops() {
        let syntax = |text: &str| read(text).unwrap_err();
        let at = |line: usize, column: usize| {
            [format!(
                "{FILE}:{line}:{column}: Invalid JSON with comments"
            )]
        };
        assert_eq!(syntax("/* unfinished"), at(1, 1));
        assert_eq!(syntax(r#"{"yolo": true "names": []}"#), at(1, 15));
        assert_eq!(syntax(r#"{"yolo": tru}"#), at(1, 10));
        assert_eq!(syntax(r#"{"yolo": "open}"#), at(1, 10));
        assert_eq!(syntax(r#"{"yolo": true,,}"#), at(1, 15));
        assert_eq!(syntax("{} {}"), at(1, 4));
        assert_eq!(syntax(r#"{"yolo": 01}"#), at(1, 11));
        assert_eq!(syntax("{\r\n\"yolo\": true\r\n,,}"), at(3, 2));
        assert_eq!(syntax("{\r\"yolo\": true\n\r,,}"), at(4, 2));
        assert_eq!(
            syntax("{\"names\": [\"😀\" 1]}"),
            at(1, 17),
            "an emoji is two UTF-16 units"
        );
    }

    /// The problems are placed as an editor places them: a string that is not one, with a control
    /// character, a line break or an escape JSON does not have, at its opening quote. Where the text
    /// stops being JSON with comments is said alone, and a key counts as decoded.
    #[test]
    fn problems_are_placed_as_the_editor_places_them() {
        let at_quote = [format!("{FILE}:1:10: Invalid JSON with comments")];
        for text in [
            "{\"yolo\": \"a\u{1}b\"}",
            "{\"yolo\": \"a\nb\"}",
            r#"{"yolo": "\q"}"#,
            r#"{"yolo": "\u12"}"#,
            r#"{"yolo": "\u+061"}"#,
            r#"{"yolo": "\ud83d\u+e00"}"#,
        ] {
            assert_eq!(read(text).unwrap_err(), at_quote, "{text:?}");
        }
        assert_eq!(
            read(r#"{"yolo": tru, "yolo": true}"#).unwrap_err(),
            at_quote,
            "the repeated key is not said yet"
        );
        assert_eq!(
            read(r#"{"a\u0062": 1, "ab": 2}"#).unwrap_err(),
            [format!(
                r#"{FILE}:1:16: Duplicate key "ab" in the same object"#
            )],
            "as decoded"
        );
        assert_eq!(
            read(r#"{"clis": {"😀": 1, "\uD83D\uDE00": 2}}"#).unwrap_err(),
            [format!(
                r#"{FILE}:1:20: Duplicate key "😀" in the same object"#
            )]
        );
        let keys = |text: &str| -> Vec<String> {
            let clis = read(text).unwrap().clis;
            clis.into_iter().map(|member| member.key).collect()
        };
        assert_eq!(
            keys(r#"{"clis": {"\uD83D\uDE00": 1, "\uD83D\uDE01": 2}}"#),
            ["😀", "😁"]
        );
        // The parser decodes an unpaired surrogate as U+FFFD before comparing keys.
        // A double backslash decodes to a single literal backslash.
        assert_eq!(
            read(r#"{"clis": {"x\ud800": 1, "x\ufffd": 2}}"#).unwrap_err(),
            [format!(
                "{FILE}:1:25: Duplicate key \"x\u{fffd}\" in the same object"
            )]
        );
        assert_eq!(
            keys(r#"{"clis": {"x\ud800": 1, "x\\ud800": 2}}"#),
            ["x\u{fffd}", r"x\ud800"]
        );
        // The `+` in `\u+061` is a syntax error, so the parser never compares these keys.
        assert_eq!(
            read(r#"{"clis": {"x\u+061": 1, "x\\u+061": 2}}"#).unwrap_err(),
            [format!("{FILE}:1:11: Invalid JSON with comments")]
        );
    }

    /// The file is read from the Facade home: a missing file holds every default, and one that
    /// cannot be read says why.
    #[test]
    fn a_missing_file_holds_every_default_and_an_unreadable_one_says_why() {
        let folder = TestFolder::new("settings");
        let file = folder.join(SETTINGS_FILE);
        let missing = read_file(&file).unwrap();
        assert_eq!(missing, yolo(true));
        assert_eq!(missing.source_location(0), None);
        std::fs::write(&file, r#"{"yolo": false}"#).unwrap();
        assert_eq!(read_file(&file), Ok(yolo(false)));
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        let unreadable = read_file(&file).unwrap_err();
        assert!(
            unreadable.starts_with(&format!("Could not read {}: ", shown(&file))),
            "{unreadable}"
        );
    }
}
