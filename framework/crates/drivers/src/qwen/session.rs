//! Qwen Code reports its session from a hook in the settings the run gives it, and keeps each session
//! in a JSONL file of its project.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use facade_base::files::{ReadError, directory_entries, folder_key};
use facade_base::jsonl;
use facade_base::model::error::ErrorBody;
use facade_base::system::{SYSTEM, System, env_var};
use facade_base::time::parse_iso_time;
use facade_kernel::interface::Env;
use facade_kernel::interface::history::{Folder, History, SavedSession, store_error, title, uuid};
use facade_kernel::interface::session::Session;
use regex::{Captures, Regex};
use serde_json::Value;

use super::launch::setting;
use super::{Driver, config_dir, folder};

impl Session for Driver {
    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        let Some(root) = runtime_folder(history.environment, history.scope.selected) else {
            return Ok(Vec::new());
        };
        list(&root.join("projects"), history.scope).map_err(store_error)
    }

    fn read_reported(
        &self,
        file: &Path,
        folder: &Folder,
    ) -> Result<Option<SavedSession>, ErrorBody> {
        conversation(file, folder).map_err(store_error)
    }
}

/// The folder that holds the person's sessions: the one `QWEN_RUNTIME_DIR` names, else the one in
/// Qwen Code's settings, else that of the person's settings.
fn runtime_folder(env: &Env, cwd: &Path) -> Option<PathBuf> {
    let named = env_var(env, "QWEN_RUNTIME_DIR").and_then(|path| folder(path, env, cwd));
    named
        .or_else(|| {
            let chosen = |settings: &Value| {
                let path = settings["advanced"]["runtimeOutputDir"].as_str()?;
                Some(filled_in(path, env))
            };
            folder(&setting(env, cwd, chosen)?, env, cwd)
        })
        .or_else(|| config_dir(env, cwd))
}

/// A variable in the text of a setting.
static VARIABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$(?:[0-9A-Za-z_]+|\{[^}]+\})").expect("Qwen Code's variable pattern is valid")
});

/// `text` with each variable in it, `$NAME` or `${NAME}`, filled in from `env`. Qwen Code leaves one
/// that is not set as it is written.
fn filled_in(text: &str, env: &Env) -> String {
    let value = |found: &Captures| {
        let name = found[0].trim_matches(['$', '{', '}']);
        env_var(env, name).unwrap_or(&found[0]).to_owned()
    };
    VARIABLE.replace_all(text, value).into_owned()
}

/// The sessions of `scope`. Those that the person archived are in a folder below and stay out.
fn list(projects: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ReadError> {
    let key = |name: &str| folder_key(Path::new(name));
    let names: Vec<_> = scope.forms().map(|form| key(&project_name(form))).collect();
    let mut sessions = Vec::new();
    for project in directory_entries(projects, |name| names.contains(&key(name)))? {
        for file in directory_entries(&project.join("chats"), |name| name.ends_with(".jsonl"))? {
            sessions.extend(conversation(&file, scope)?);
        }
    }
    // A session can stand in two projects. Its last change counts.
    sessions.sort_by(|a, b| (&a.id, b.modified_at).cmp(&(&b.id, a.modified_at)));
    sessions.dedup_by(|a, b| a.id == b.id);
    Ok(sessions)
}

/// The name of a project's folder: its path with a dash for each UTF-16 unit outside ASCII
/// alphanumerics, in lowercase on Windows.
fn project_name(path: &Path) -> String {
    let path = path.to_string_lossy();
    let path = match SYSTEM {
        System::Unix => path.into_owned(),
        System::Windows => path.to_lowercase(),
    };
    path.encode_utf16()
        .map(|unit| {
            (u8::try_from(unit).ok())
                .filter(u8::is_ascii_alphanumeric)
                .map_or('-', char::from)
        })
        .collect()
}

/// The session in `file`, if it belongs to `scope` and the person sent it a prompt. Qwen Code also
/// keeps a file for a session with slash commands alone.
fn conversation(file: &Path, scope: &Folder<'_>) -> Result<Option<SavedSession>, ReadError> {
    let stem = file.file_stem().and_then(|name| name.to_str());
    let Some(id) = stem.filter(|stem| uuid(stem).as_deref() == Some(stem)) else {
        return Ok(None);
    };
    if !scope.includes_id(id) {
        return Ok(None);
    }
    let Some(log) = jsonl::read(file, true)? else {
        return Ok(None);
    };
    let tail = log.tail();
    let latest = || tail.iter().rev().chain(log.head.iter().rev());
    let mut records = log.head.iter().chain(tail);
    let here = (records.clone())
        .find_map(|record| record["cwd"].as_str())
        .is_some_and(|cwd| scope.matches(Path::new(cwd)));
    let Some(prompt) = records.find_map(prompt).filter(|_| here) else {
        return Ok(None);
    };
    // Qwen Code writes the title again once 32 KiB follow it, so the end of a long file has it.
    let named = latest()
        .filter(|record| record["type"] == "system" && record["subtype"] == "custom_title")
        .find_map(|record| record["systemPayload"]["customTitle"].as_str());
    let modified_at = latest()
        .find_map(|record| parse_iso_time(record["timestamp"].as_str()?))
        .or(log.modified_at);
    Ok(Some(scope.session(
        id.to_owned(),
        title(named, Some(prompt)),
        modified_at,
    )))
}

/// The text of a prompt that the person sent. Records of Qwen Code's own have a subtype.
fn prompt(record: &Value) -> Option<&str> {
    if record["type"] != "user" || !record["subtype"].is_null() {
        return None;
    }
    let mut parts = record["message"]["parts"].as_array()?.iter();
    parts.find_map(|part| part["text"].as_str())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use facade_base::jsonc;
    use serde_json::json;

    use super::*;
    use crate::test_support::{ID, built_in, home_environment, replays, scratch, write};

    const OTHER: &str = "15cf782b-f01d-4725-ae82-acbc533080b3";

    /// Names the administrator's settings, which are outside the home.
    const SYSTEM_SETTINGS: &str = "QWEN_CODE_SYSTEM_SETTINGS_PATH";

    /// Every place that can hold the sessions, and each kind of file beside them.
    #[test]
    fn the_history_holds_each_session_of_the_folder_with_a_prompt() {
        let scratch = scratch("qwen-history");
        let here = &*scratch;
        let record = |kind: &str, cwd: &Path, more: Value| {
            let mut record = json!({
                "type": kind,
                "cwd": cwd,
                "timestamp": "2026-12-30T22:43:40.244Z",
            });
            jsonc::merge(&mut record, &more);
            format!("{record}\n")
        };
        let said = |cwd: &Path, text: &str| {
            record(
                "user",
                cwd,
                json!({ "message": { "parts": [{ "text": text }] } }),
            )
        };
        let named = |name: &str| {
            let title =
                json!({ "subtype": "custom_title", "systemPayload": { "customTitle": name } });
            record("system", here, title)
        };
        let slash = record("system", here, json!({ "subtype": "slash_command" }));
        // Longer than what is read at the start of a file.
        let long = said(here, &"x".repeat(1024 * 1024));
        let third = "00000000-0000-4000-8000-000000000003";
        let save = |root: &Path| {
            let chats = root.join("projects").join(project_name(here)).join("chats");
            let file = |name: &str| chats.join(name);
            write(
                file(&format!("{ID}.jsonl")),
                &[
                    said(here, "Asked"),
                    named("Old"),
                    long.clone(),
                    named("New"),
                ]
                .concat(),
            );
            write(
                file(&format!("{OTHER}.jsonl")),
                &[
                    slash.clone(),
                    said(here, "First\nline"),
                    said(here, "Second"),
                ]
                .concat(),
            );
            write(file(&format!("{ID}.title.json")), "{}");
            // One with slash commands alone, another folder's, an archived one and no ID.
            write(file(&format!("{third}.jsonl")), &slash);
            let fourth = third.replace('3', "4");
            write(
                file(&format!("{fourth}.jsonl")),
                &said(&here.join("other"), "Other"),
            );
            write(
                file(&format!("archive/{third}.jsonl")),
                &said(here, "Archived"),
            );
            write(file("notes.jsonl"), &said(here, "Notes"));
        };
        for root in [".qwen", "home", "set", "set/$UNSET", "runtime"] {
            save(&here.join(root));
        }
        for (home, chosen) in [
            ("home-with-setting", "~/set"),
            ("home-with-variables", "$PERSON/${SET}/$UNSET"),
        ] {
            let settings = json!({ "advanced": { "runtimeOutputDir": chosen } });
            write(here.join(home).join("settings.json"), &settings.to_string());
        }

        let time = parse_iso_time("2026-12-30T22:43:40.244Z");
        assert!(time.is_some());
        let person = here.display().to_string();
        let runtime = here.join("runtime").display().to_string();
        for more in [
            &[][..],
            &[("QWEN_HOME", "home")],
            &[("QWEN_HOME", "home-with-setting")],
            &[
                ("QWEN_HOME", "home-with-variables"),
                ("PERSON", &person),
                ("SET", "set"),
            ],
            &[("QWEN_HOME", "missing"), ("QWEN_RUNTIME_DIR", &runtime)],
        ] {
            let mut env = home_environment(here, more);
            env.insert(SYSTEM_SETTINGS.into(), "/nowhere/settings.json".into());
            let mut found: Vec<_> = (built_in("qwen").saved_sessions(here, &env, &[]).unwrap())
                .into_iter()
                .map(|session| (session.id, session.title, session.modified_at))
                .collect();
            found.sort();
            let expected = [(OTHER, "First"), (ID, "New")]
                .map(|(id, title)| (id.to_owned(), Some(title.to_owned()), time));
            assert_eq!(found, expected, "{more:?}");
        }
        fs::remove_dir_all(here.join(".qwen")).unwrap();
    }

    /// Every scope of Qwen Code's settings can name the folder, and the strongest that does decides.
    #[test]
    fn the_strongest_settings_name_the_folder_of_the_sessions() {
        let root = scratch("qwen-runtime-folder");
        let (project, home) = (root.join("project"), root.join("home"));
        let scopes = [
            root.join("settings.json"),
            project.join(".qwen/settings.json"),
            home.join(".qwen/settings.json"),
            root.join("system-defaults.json"),
        ];
        let env = home_environment(&home, &[(SYSTEM_SETTINGS, scopes[0].to_str().unwrap())]);
        assert_eq!(runtime_folder(&env, &project), Some(home.join(".qwen")));
        // From the weakest scope up, each in turn is the strongest that names one.
        for (scope, file) in scopes.iter().enumerate().rev() {
            let named = root.join(format!("sessions-{scope}"));
            let settings = json!({ "advanced": { "runtimeOutputDir": named } });
            write(file.clone(), &settings.to_string());
            let found = runtime_folder(&env, &project);
            assert_eq!(found, Some(named), "{}", file.display());
        }
        let relative = json!({ "advanced": { "runtimeOutputDir": "of-the-project" } });
        write(scopes[0].clone(), &relative.to_string());
        let found = runtime_folder(&env, &project);
        assert_eq!(found, Some(project.join("of-the-project")));
    }

    /// START-64: a start's words keep all but the CLI's own choice of a session and the prompt.
    #[test]
    fn start_64_resume_drops_the_old_prompt_and_session() {
        replays(
            "qwen",
            &[
                (&["--resume", ID, "--model", "m"], &["--model", "m"]),
                (&["-c", "--fork-session", "--debug"], &["--debug"]),
                (&["Fix the bug"], &[]),
            ],
        );
    }
}
