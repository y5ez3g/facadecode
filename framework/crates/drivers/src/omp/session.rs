//! Oh My Pi keeps its sessions as Pi does, in JSONL files that can begin with an editable title slot
//! before the session header.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use facade_base::files::{ReadError, directory_entries, file_url, folder_key, real_path};
use facade_base::jsonl;
use facade_base::model::error::ErrorBody;
use facade_base::system::{SYSTEM, System, env_var};
use facade_kernel::interface::history::{Folder, History, SavedSession, store_error, title, uuid};
use facade_kernel::interface::session::Session;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::Driver;

impl Session for Driver {
    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        list(history).map_err(store_error)
    }

    fn read_reported(
        &self,
        file: &Path,
        folder: &Folder,
    ) -> Result<Option<SavedSession>, ErrorBody> {
        conversation(file, folder).map_err(store_error)
    }
}

fn list(history: &History) -> Result<Vec<SavedSession>, ReadError> {
    let (scope, home, env) = (history.scope, history.home, history.environment);
    let value = |name| env_var(env, name).filter(|value| !value.is_empty());
    let resolve = |value| resolve_dir(value, scope.selected, home);
    let option = |name| {
        history
            .profile
            .arguments()
            .found(history.args, name)
            .pop()
            .and_then(|found| found.value)
    };
    let overridden = option("--session-dir");
    let folders = match overridden
        .as_deref()
        .or_else(|| value("PI_CODING_AGENT_SESSION_DIR"))
        .and_then(resolve)
    {
        Some(folder) => vec![folder],
        None => {
            let Some(home) = home else {
                return Ok(Vec::new());
            };
            let profile_option = option("--profile");
            let profile = profile_option
                .as_deref()
                .or_else(|| env_var(env, "OMP_PROFILE"))
                .or_else(|| env_var(env, "PI_PROFILE"))
                .unwrap_or_default()
                .trim();
            let profile = match profile {
                "" | "default" => None,
                name if valid_profile(name) => Some(name),
                _ => return Ok(Vec::new()),
            };
            let config = home.join(value("PI_CONFIG_DIR").unwrap_or(".omp"));
            let default = profile.map_or_else(
                || config.join("agent"),
                |name| config.join("profiles").join(name).join("agent"),
            );
            let agent = if profile.is_none() {
                value("PI_CODING_AGENT_DIR")
                    .and_then(resolve)
                    .unwrap_or_else(|| default.clone())
            } else {
                default.clone()
            };
            let sessions = if SYSTEM == System::Unix && agent == default {
                value("XDG_DATA_HOME")
                    .and_then(resolve)
                    .map(|root| root.join("omp"))
                    .map(|root| {
                        profile.map_or(root.clone(), |name| root.join("profiles").join(name))
                    })
                    .filter(|root| root.is_dir())
                    .unwrap_or(agent)
            } else {
                agent
            }
            .join("sessions");
            let tmp = if SYSTEM == System::Windows {
                value("TEMP").or_else(|| value("TMP")).and_then(resolve)
            } else {
                value("TMPDIR")
                    .or_else(|| value("TMP"))
                    .or_else(|| value("TEMP"))
                    .and_then(resolve)
                    .or_else(|| Some(PathBuf::from("/tmp")))
            };
            let names = project_names(scope, home, tmp.as_deref());
            directory_entries(&sessions, |name| {
                names.contains(&folder_key(Path::new(name)))
            })?
        }
    };
    let mut sessions = Vec::new();
    for folder in folders {
        for file in directory_entries(&folder, |name| name.ends_with(".jsonl"))? {
            sessions.extend(conversation(&file, scope)?);
        }
    }
    Ok(sessions)
}

fn conversation(path: &Path, scope: &Folder<'_>) -> Result<Option<SavedSession>, ReadError> {
    if path
        .extension()
        .is_none_or(|extension| extension != "jsonl")
    {
        return Ok(None);
    }
    let Some(log) = jsonl::read(path, true)? else {
        return Ok(None);
    };
    let mut records = log.head.iter();
    let Some(first) = records.next() else {
        return Ok(None);
    };
    let (slot, header) = if first["type"] == "title" {
        (first["title"].as_str(), records.next())
    } else {
        (None, Some(first))
    };
    let Some(header) = header.filter(|record| record["type"] == "session") else {
        return Ok(None);
    };
    let (Some(id), Some(cwd)) = (header["id"].as_str().and_then(uuid), header["cwd"].as_str())
    else {
        return Ok(None);
    };
    if !scope.includes_id(&id) || !scope.matches(Path::new(cwd)) {
        return Ok(None);
    }

    let middle;
    let name = if slot.is_some() {
        slot
    } else if let Some(name) = latest(log.tail(), "title_change", "title") {
        Some(name)
    } else {
        middle = log.latest_middle(path, "title_change", "title")?;
        middle
            .as_deref()
            .or_else(|| latest(&log.head, "title_change", "title"))
            .or_else(|| header["title"].as_str())
            .or_else(|| latest(log.tail(), "session_info", "name"))
            .or_else(|| latest(&log.head, "session_info", "name"))
    };
    Ok(Some(scope.session(
        id,
        title(name, first_prompt(&log.head)),
        log.modified_at,
    )))
}

/// The folder that a setting names: `~` is the home folder, and a file URL is a path too.
fn resolve_dir(value: &str, cwd: &Path, home: Option<&Path>) -> Option<PathBuf> {
    if value == "~" {
        return home.map(Path::to_path_buf);
    }
    let tilde = if SYSTEM == System::Windows {
        ['/', '\\'].as_slice()
    } else {
        ['/'].as_slice()
    };
    if let Some(rest) = value
        .strip_prefix('~')
        .and_then(|rest| rest.strip_prefix(tilde))
    {
        return Some(home?.join(rest));
    }
    if value.starts_with("file://") {
        return file_url(value);
    }
    Some(cwd.join(value))
}

/// Returns the last string value of `field` in records of type `kind`.
fn latest<'a>(records: &'a [Value], kind: &str, field: &str) -> Option<&'a str> {
    (records.iter().rev())
        .filter(|record| record["type"] == kind)
        .find_map(|record| record[field].as_str())
}

fn first_prompt(lines: &[Value]) -> Option<&str> {
    lines
        .iter()
        .filter(|line| line["type"] == "message" && line["message"]["role"] == "user")
        .find_map(|line| first_text(&line["message"]["content"]))
}

/// Returns the first nonblank text in the message's `content`, either the string itself or one of
/// its text parts.
fn first_text(content: &Value) -> Option<&str> {
    let filled = |text: &&str| !text.trim().is_empty();
    let parts = content.as_array().into_iter().flatten();
    let mut texts =
        (parts.filter(|part| part["type"] == "text")).filter_map(|part| part["text"].as_str());
    (content.as_str().filter(filled)).or_else(|| texts.find(filled))
}

fn valid_profile(name: &str) -> bool {
    let good_first = name
        .as_bytes()
        .first()
        .is_some_and(|char| char.is_ascii_lowercase() || char.is_ascii_digit());
    good_first
        && name.len() <= 64
        && !name.ends_with('.')
        && name.bytes().all(|char| {
            char.is_ascii_lowercase() || char.is_ascii_digit() || b"._-".contains(&char)
        })
}

fn project_names(scope: &Folder<'_>, home: &Path, tmp: Option<&Path>) -> BTreeSet<String> {
    let home_key = real_path(home).ok();
    let tmp_key = tmp.and_then(|path| real_path(path).ok());
    let mut names = BTreeSet::new();
    let mut add = |name: String| {
        names.insert(folder_key(Path::new(&name)));
    };
    for folder in scope.forms() {
        add(project_name(folder));
        let mut relative = false;
        for (kind, prefix, bases) in [
            ("home", "-", [Some(home), home_key.as_deref()]),
            ("tmp", "-tmp", [tmp, tmp_key.as_deref()]),
        ] {
            for base in bases.into_iter().flatten() {
                if let Ok(rest) = folder.strip_prefix(base) {
                    let rest = rest.to_string_lossy().replace(['/', '\\', ':'], "-");
                    let gap = if prefix.ends_with('-') || rest.is_empty() {
                        ""
                    } else {
                        "-"
                    };
                    add(format!("{prefix}{gap}{rest}"));
                    add(hashed_name(kind, folder));
                    relative = true;
                }
            }
        }
        if !relative {
            add(hashed_name("abs", folder));
        }
    }
    names
}

/// The folder of a project by its whole path.
fn project_name(path: &Path) -> String {
    let path = path.to_string_lossy();
    let path = path.strip_prefix(['/', '\\']).unwrap_or(&path);
    format!("--{}--", path.replace(['/', '\\', ':'], "-"))
}

/// The short-lived hashed directory spelling that newer Oh My Pi migrates on launch.
fn hashed_name(kind: &str, folder: &Path) -> String {
    let name = folder
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let mut readable = String::new();
    for char in name.chars() {
        if char.is_ascii_alphanumeric() || ".-_".contains(char) {
            readable.push(char);
        } else if !readable.ends_with('-') {
            readable.push('-');
        }
    }
    let readable = readable.trim_matches('-');
    let readable = if readable.is_empty() {
        "project"
    } else {
        readable
    };
    let digest = Sha256::digest(folder.to_string_lossy().replace('\\', "/").as_bytes());
    format!(
        "{kind}-{}-{digest:x}",
        &readable[readable.len().saturating_sub(80)..]
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::first_text;
    use crate::test_support::replays;

    /// The first text is the nonblank `content` string or the first nonblank text part.
    #[test]
    fn the_first_text_of_a_message_is_not_blank() {
        let part = |kind: &str, text: &str| json!({ "type": kind, "text": text });
        let parts = [
            part("image", "x"),
            part("text", " "),
            part("text", "b"),
            part("text", "c"),
        ];
        for (content, first) in [
            (json!("a prompt"), Some("a prompt")),
            (json!("  "), None),
            (json!(parts), Some("b")),
            (json!([]), None),
            (json!(null), None),
        ] {
            assert_eq!(first_text(&content), first, "{content}");
        }
    }

    /// START-64: a start's words keep all but the CLI's own choice of a session.
    #[test]
    fn a_session_the_words_choose_is_left_out_as_its_cli_reads_it() {
        replays("omp", &[(&["--continue", "What did we discuss?"], &[])]);
    }

    /// START-64: a start prompt is left out in the form the CLI takes it, the words that are no
    /// option.
    #[test]
    fn a_start_prompt_is_left_out_in_the_form_its_cli_takes_it() {
        replays("omp", &[(&["Fix the bug"], &[])]);
    }
}
