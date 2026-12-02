/*! Grok's Windows prompt editor. Only the run's editor child sees its private files. */

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use facade_base::files::private_options;
use facade_base::system::env_var;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(crate) const DIRECTORY: &str = "grok-editor";
pub(crate) const ENVIRONMENT: &str = "FACADE_GROK_EDITOR";
pub(crate) const CONFIG: &str = "launch.json";
const ENTRY: &str = "--grok-prompt-editor";
const REQUEST: &str = "request";
const LIMIT: u64 = 4 * 1024 * 1024;

/// Installs the editor only in this Windows Grok run. Launch restoration carries the user's
/// settings to a subsequent Facade start, and the helper restores them for a person's editor.
pub(crate) fn configure(
    env: &BTreeMap<String, String>,
    run: &Path,
    added: &mut Vec<(String, String)>,
    launch_env: &mut BTreeMap<String, String>,
    files: &mut Vec<(String, String)>,
) {
    let Some(command) = std::env::current_exe()
        .ok()
        .as_deref()
        .and_then(Launch::command)
    else {
        return;
    };
    let directory = run.join(DIRECTORY);
    let temp = directory.join("tmp");
    let Some((directory, temp)) = directory.to_str().zip(temp.to_str()) else {
        return;
    };
    files.push((
        format!("{DIRECTORY}/{CONFIG}"),
        serde_json::to_string(&Launch::capture(env)).expect("editor settings are strings"),
    ));
    // RunFiles creates each private parent directory before the keeper launches the CLI.
    files.push((format!("{DIRECTORY}/tmp/.run"), String::new()));
    added.push((ENVIRONMENT.into(), directory.to_owned()));
    launch_env.insert("VISUAL".into(), command);
    for name in ["TMP", "TEMP", "TMPDIR"] {
        launch_env.insert(name.into(), temp.to_owned());
    }
}

pub(crate) fn generated_setting(directory: &Path, name: &str, value: &str) -> bool {
    if directory.file_name() != Some(OsStr::new(DIRECTORY)) {
        return false;
    }
    match name {
        "VISUAL" => value.ends_with(&format!(" {ENTRY}")),
        "TMP" | "TEMP" | "TMPDIR" => directory.join("tmp") == Path::new(value),
        _ => false,
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Launch {
    original: BTreeMap<String, Option<String>>,
}

impl Launch {
    pub(crate) fn capture(env: &BTreeMap<String, String>) -> Self {
        let original = ["VISUAL", "EDITOR", "TMP", "TEMP", "TMPDIR"]
            .into_iter()
            .map(|name| (name.to_owned(), env_var(env, name).map(str::to_owned)))
            .collect();
        Self { original }
    }

    /// Grok splits VISUAL with shlex, including on Windows.
    pub(crate) fn command(exe: &Path) -> Option<String> {
        let executable = exe.to_str()?;
        Some(format!("{} {ENTRY}", shlex::try_quote(executable).ok()?))
    }

    pub(crate) fn original(&self, name: &str) -> Option<&str> {
        self.original.get(name)?.as_deref()
    }

    fn user_editor(&self, arguments: impl IntoIterator<Item = OsString>) -> io::Result<Command> {
        let editor = ["VISUAL", "EDITOR"]
            .into_iter()
            .filter_map(|name| self.original(name))
            .find(|value| !value.trim().is_empty())
            .unwrap_or("vi");
        let words = shlex::split(editor)
            .filter(|words| words.first().is_some_and(|word| !word.is_empty()))
            .ok_or_else(|| io::Error::other("Grok's editor command is invalid"))?;
        let mut command = Command::new(&words[0]);
        command.args(&words[1..]).args(arguments);
        command.env_remove(ENVIRONMENT);
        for (name, original) in &self.original {
            if let Some(value) = original {
                command.env(name, value);
            } else {
                command.env_remove(name);
            }
        }
        Ok(command)
    }

    fn edit(&self, arguments: Vec<OsString>) -> io::Result<i32> {
        self.user_editor(arguments)?
            .status()
            .map(|status| status.code().unwrap_or(1))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Operation {
    Import,
    ReadBack,
    Erase,
}

#[derive(Serialize, Deserialize)]
struct Request {
    ticket: u64,
    expires: u64,
    operation: Operation,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ResultKind {
    Imported,
    Exact(DraftProof),
    Erased,
    Refused,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DraftProof {
    len: usize,
    sha: [u8; 32],
}

impl DraftProof {
    fn of(text: &str) -> Self {
        Self {
            len: text.len(),
            sha: Sha256::digest(text).into(),
        }
    }

    /// Grok inserts text under its configured fixed tab width. Infer that width from the length
    /// and then require the digest of the corresponding complete draft. Width zero preserves tabs.
    pub(crate) fn projection<'a>(&self, text: &'a str) -> Option<std::borrow::Cow<'a, str>> {
        use std::borrow::Cow;
        if self.len == text.len() && *self == Self::of(text) {
            return Some(Cow::Borrowed(text));
        }
        let tabs = text.bytes().filter(|&byte| byte == b'\t').count();
        let extra = self.len.checked_sub(text.len())?;
        if tabs == 0 || !extra.is_multiple_of(tabs) {
            return None;
        }
        let width = u8::try_from(1 + extra / tabs).ok()?;
        let expanded = text.replace('\t', &" ".repeat(usize::from(width)));
        (*self == Self::of(&expanded)).then_some(Cow::Owned(expanded))
    }
}

/// A same-user folder in the run's own directory. The request is consumed once by an editor.
#[derive(Clone, Debug)]
pub(crate) struct Editor {
    directory: PathBuf,
}

impl Editor {
    pub(crate) fn for_run(run: &Path) -> Option<Self> {
        let directory = run.join(DIRECTORY);
        directory
            .join(CONFIG)
            .is_file()
            .then_some(Self { directory })
    }

    #[cfg(test)]
    pub(crate) fn test_editor(run: &Path) -> Self {
        let directory = run.join(DIRECTORY);
        fs::create_dir_all(directory.join("tmp")).unwrap();
        write_json(&directory.join(CONFIG), &Launch::capture(&BTreeMap::new())).unwrap();
        Self::for_run(run).unwrap()
    }

    #[cfg(test)]
    pub(crate) fn test_invocation(&self, draft: &str) -> String {
        assert!(self.directory.join(REQUEST).is_file());
        let path = self.directory.join("tmp").join("grok-prompt-test.md");
        fs::write(&path, draft).unwrap();
        assert_eq!(self.invoke(vec![path.as_os_str().to_owned()]).unwrap(), 0);
        read_draft(&path).unwrap()
    }

    pub(crate) fn recover(&self) {
        // A restarted daemon has no live editor intent. Remove any old body and receipt, but
        // an already queued key can still bring the old request to the helper for refusal.
        if let Ok(files) = fs::read_dir(&self.directory) {
            for file in files.filter_map(Result::ok) {
                if file
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with("body-") || name.starts_with("result-"))
                {
                    let _ = fs::remove_file(file.path());
                }
            }
        }
    }

    fn response(&self, ticket: u64) -> PathBuf {
        self.directory.join(format!("result-{ticket:016x}"))
    }

    fn body(&self, ticket: u64) -> PathBuf {
        self.directory.join(format!("body-{ticket:016x}"))
    }

    pub(crate) fn offer(
        &self,
        ticket: u64,
        operation: Operation,
        draft: &str,
        remaining: Duration,
    ) -> io::Result<()> {
        let expires =
            epoch_ms().saturating_add(remaining.as_millis().try_into().unwrap_or(u64::MAX));
        let body = self.body(ticket);
        let publish = || {
            let mut file = private_options().write(true).create_new(true).open(&body)?;
            file.write_all(draft.as_bytes())?;
            drop(file);
            write_json(
                &self.directory.join(REQUEST),
                &Request {
                    ticket,
                    expires,
                    operation,
                },
            )
        };
        let result = publish();
        if result.is_err() {
            let _ = fs::remove_file(body);
        }
        result
    }

    pub(crate) fn take_result(&self, ticket: u64) -> io::Result<Option<ResultKind>> {
        let path = self.response(ticket);
        let Some(result) = read_json_if_present(&path)? else {
            return Ok(None);
        };
        fs::remove_file(path)?;
        Ok(Some(result))
    }

    pub(crate) fn revoke(&self, ticket: u64, key_issued: bool) {
        let _ = fs::remove_file(self.body(ticket));
        let path = self.directory.join(REQUEST);
        // If the key already went, its delayed editor invocation must consume this request
        // without opening the user's editor. The canceled request no longer has any draft bytes.
        if !key_issued
            && read_json_if_present::<Request>(&path)
                .ok()
                .flatten()
                .is_some_and(|request| request.ticket == ticket)
        {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_file(self.response(ticket));
    }

    fn take_request(&self) -> io::Result<Option<Request>> {
        let path = self.directory.join(REQUEST);
        let taken = self
            .directory
            .join(format!("claimed-{:016x}", facade_base::random_u64()));
        match fs::rename(&path, &taken) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        }
        let request = read_json_if_present::<Request>(&taken);
        fs::remove_file(taken)?;
        request
    }

    fn draft_file(&self, file: &Path) -> bool {
        let name_matches = file
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| name.starts_with("grok-prompt-") && name.ends_with(".md"));
        name_matches
            && self
                .directory
                .join("tmp")
                .canonicalize()
                .ok()
                .zip(file.canonicalize().ok())
                .is_some_and(|(temp, file)| file.parent() == Some(temp.as_path()))
    }

    fn invoke(&self, arguments: Vec<OsString>) -> io::Result<i32> {
        let launch = read_json_if_present::<Launch>(&self.directory.join(CONFIG))?
            .ok_or_else(|| io::Error::other("Grok's editor launch data is missing"))?;
        let Some(path) = arguments
            .first()
            .map(Path::new)
            .filter(|path| arguments.len() == 1 && self.draft_file(path))
        else {
            return launch.edit(arguments);
        };
        let Some(request) = self.take_request()? else {
            return launch.edit(arguments);
        };
        let body = self.body(request.ticket);
        let expected = match read_draft(&body) {
            Ok(text) if epoch_ms() < request.expires => text,
            Ok(_) => return Ok(1),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(1),
            Err(error) => return Err(error),
        };
        let response = apply_request(path, request.operation, &expected)?;
        if !body.is_file() || epoch_ms() >= request.expires {
            return Ok(1);
        }
        write_json(&self.response(request.ticket), &response)?;
        Ok(0)
    }
}

fn apply_request(path: &Path, operation: Operation, expected: &str) -> io::Result<ResultKind> {
    let mut file = private_options()
        .read(true)
        .write(operation != Operation::ReadBack)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other(
            "Grok's prompt editor did not supply a file",
        ));
    }
    let current = read_text(&mut file)?;
    match operation {
        Operation::Import if current.is_empty() => {
            file.write_all(expected.as_bytes())?;
            // Grok removes the last newline when a prompt editor replaces an empty draft.
            if expected.ends_with('\n') {
                file.write_all(b"\n")?;
            }
            Ok(ResultKind::Imported)
        }
        Operation::ReadBack => {
            let proof = DraftProof::of(&current);
            Ok(if proof.projection(expected).is_some() {
                ResultKind::Exact(proof)
            } else {
                ResultKind::Refused
            })
        }
        Operation::Erase if DraftProof::of(&current).projection(expected).is_some() => {
            file.rewind()?;
            file.set_len(0)?;
            Ok(ResultKind::Erased)
        }
        _ => Ok(ResultKind::Refused),
    }
}

fn read_draft(path: &Path) -> io::Result<String> {
    read_text(File::open(path)?)
}

fn read_text(file: impl Read) -> io::Result<String> {
    let mut text = String::new();
    file.take(LIMIT + 1).read_to_string(&mut text)?;
    if text.len() as u64 > LIMIT {
        return Err(io::Error::other("Grok's prompt editor draft is too large"));
    }
    Ok(text)
}

fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let temporary = path.with_extension(format!("tmp-{:016x}", facade_base::random_u64()));
    let write = || {
        let mut file = private_options()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        serde_json::to_writer(&mut file, value).map_err(io::Error::other)?;
        drop(file);
        fs::rename(&temporary, path)
    };
    let result = write();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn read_json_if_present<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match File::open(path) {
        Ok(file) => serde_json::from_reader(file.take(LIMIT + 1))
            .map(Some)
            .map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

/// Private entry invoked by Grok through its run's VISUAL setting (MSG-33).
#[doc(hidden)]
pub fn entry() -> Option<i32> {
    let mut arguments = std::env::args_os().skip(1);
    if arguments.next()?.as_os_str() != ENTRY {
        return None;
    }
    let directory = PathBuf::from(std::env::var_os(ENVIRONMENT).filter(|value| !value.is_empty())?);
    if !directory.is_absolute() || directory.file_name() != Some(OsStr::new(DIRECTORY)) {
        return Some(1);
    }
    match (Editor { directory }).invoke(arguments.collect()) {
        Ok(status) => Some(status),
        Err(_) => {
            eprintln!("Facade could not run Grok's prompt editor.");
            Some(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grok_preserves_the_editors_original_arguments_and_path() {
        let program = Path::new(r"C:\Program Files\Facade's tools\facade.exe");
        let generated = Launch::command(program).unwrap();
        assert_eq!(
            shlex::split(&generated).unwrap(),
            [program.to_str().unwrap(), ENTRY]
        );
        let launch = Launch::capture(&BTreeMap::from([
            ("VISUAL".into(), r#""custom editor" --wait"#.into()),
            ("EDITOR".into(), "fallback".into()),
        ]));
        assert_eq!(launch.original("VISUAL"), Some(r#""custom editor" --wait"#));
        assert_eq!(launch.original("EDITOR"), Some("fallback"));
        assert_eq!(launch.original("TMP"), None);
        let draft = OsString::from("people edit this draft.md");
        let editor = launch.user_editor([draft.clone()]).unwrap();
        assert_eq!(editor.get_program(), OsStr::new("custom editor"));
        assert_eq!(
            editor.get_args().collect::<Vec<_>>(),
            [OsStr::new("--wait"), &draft]
        );
    }

    #[test]
    fn grok_import_and_readback_keep_every_byte_except_its_tab_expansion() {
        let test = crate::test_folder::TestFolder::new("grok-editor");
        let path = test.join("draft");
        fs::write(&path, "").unwrap();
        let draft = "重复行\twords e\u{301} 🌍\n".repeat(180);
        assert_eq!(
            apply_request(&path, Operation::Import, &draft).unwrap(),
            ResultKind::Imported
        );
        assert_eq!(read_draft(&path).unwrap(), format!("{draft}\n"));
        // The real editor removes the newline an editor added and expands tabs at its configured width.
        let expanded = draft.replace('\t', "    ");
        fs::write(&path, &expanded).unwrap();
        assert_eq!(
            apply_request(&path, Operation::ReadBack, &draft).unwrap(),
            ResultKind::Exact(DraftProof::of(&expanded))
        );
        let prefix = &expanded[..expanded.len() - 1];
        fs::write(&path, prefix).unwrap();
        for operation in [Operation::ReadBack, Operation::Erase] {
            assert_eq!(
                apply_request(&path, operation, &draft).unwrap(),
                ResultKind::Refused
            );
            assert_eq!(read_draft(&path).unwrap(), prefix);
        }
        assert_eq!(
            apply_request(&path, Operation::Import, &draft).unwrap(),
            ResultKind::Refused
        );
        assert_eq!(read_draft(&path).unwrap(), prefix);
    }

    #[test]
    fn grok_a_revoked_editor_cannot_import_or_leave_its_body_on_disk() {
        let test = crate::test_folder::TestFolder::new("grok-editor-revoke");
        let directory = test.join(DIRECTORY);
        fs::create_dir_all(directory.join("tmp")).unwrap();
        let config = Launch::capture(&BTreeMap::new());
        write_json(&directory.join(CONFIG), &config).unwrap();
        let editor = Editor::for_run(&test).unwrap();
        let prompt = directory.join("tmp").join("grok-prompt-test.md");
        fs::write(&prompt, "").unwrap();
        editor
            .offer(1, Operation::Import, "my draft", Duration::from_secs(1))
            .unwrap();
        assert!(editor.body(1).is_file());
        editor.revoke(1, true);
        assert!(!editor.body(1).exists());
        assert_eq!(
            editor.invoke(vec![prompt.as_os_str().to_owned()]).unwrap(),
            1
        );
        assert!(read_draft(&prompt).unwrap().is_empty());
        assert!(!editor.directory.join(REQUEST).exists());
        assert!(editor.take_result(1).unwrap().is_none());
    }
}
