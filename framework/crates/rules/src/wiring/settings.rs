//! What Facade Framework adds to a CLI's own settings for a run, merged with the person's: Antigravity's
//! `--settings` and Muse Code's `-c hooks=`, which each replace what the person's settings hold.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;

use serde_json::{Map, Value, json};

use super::config_files::{agy_settings_file, muse_settings_file};
use super::{MergedSettings, Wiring};
use crate::args::{ArgsGrammar, Found};
use crate::formats::{
    HookArg, encoded_powershell_words, facade_hook, merge_settings, parse_jsonc, shell_words,
};
use facade_base::programs::program_name;
use facade_base::system::{SYSTEM, System};

/// The values of the options `found` gives, all of them, or None where one has no value.
pub(super) fn values(found: &[Found]) -> Option<Vec<&str>> {
    found.iter().map(|found| found.value.as_deref()).collect()
}

/// `words` without the arguments `taken` gives, each its index and the number of words it spans.
pub(super) fn without(
    words: &[String],
    taken: impl Iterator<Item = (usize, usize)> + Clone,
) -> Vec<String> {
    let is_taken = |at: usize| {
        taken
            .clone()
            .any(|(index, span)| (index..index + span).contains(&at))
    };
    let kept = words.iter().enumerate().filter(|(at, _)| !is_taken(*at));
    kept.map(|(_, word)| word.clone()).collect()
}

/// The spans of the options `found` gives, for [`without`].
pub(super) fn spans(found: &[Found]) -> impl Iterator<Item = (usize, usize)> + Clone + '_ {
    found.iter().map(|found| (found.index, found.span))
}

/// The file, in the run's folder, of Antigravity's `--settings`.
const AGY_SETTINGS_FILE: &str = "settings.json";

/// Antigravity's `--settings` with what `wiring` adds merged into the person's own, and the
/// person's words without their `--settings`. The merged settings go in [`AGY_SETTINGS_FILE`] of
/// the run's `folder`, and the argument names that file, so that the person's settings, which may
/// hold keys, never show on the command line. Each key of `--settings` replaces the person's
/// settings file's for the session, so: their `--settings` arguments, each JSON or a file relative
/// to `cwd`, merged in order; their permission rules, from those or else from their settings file,
/// with Facade Framework's after them; any other setting `wiring` adds, as YOLO's trusted folders, merged the
/// same way into theirs; and their title settings, from both, with the title command of the run's
/// session report, which runs their own title command after it with the same input. None where
/// something of theirs cannot be read, or their title command cannot go through Antigravity's shell.
pub(super) fn agy_settings(
    grammar: &ArgsGrammar,
    wiring: &Wiring,
    words: &[String],
    cwd: &Path,
    folder: &Path,
    environment: &BTreeMap<String, String>,
) -> Option<MergedSettings> {
    // Read as Antigravity reads them: `-settings` too, and never another option's value.
    let given = grammar.found(words, "--settings");
    let mut overlay = Map::new();
    for value in values(&given)? {
        let text = match value.trim_start().starts_with('{') {
            true => value.to_string(),
            false => std::fs::read_to_string(cwd.join(value)).ok()?,
        };
        overlay.extend(parse_jsonc(&text).ok()?.as_object()?.clone());
    }
    let file = agy_settings_file(environment)
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| parse_jsonc(&text).ok());
    let saved = |key: &str| {
        file.as_ref()
            .and_then(|settings| settings.get(key))
            .cloned()
    };
    let saved_object = |key: &str| match saved(key) {
        Some(Value::Object(object)) => object,
        _ => Map::new(),
    };
    let ours = wiring.settings.as_ref().and_then(Value::as_object);
    for (key, value) in ours.into_iter().flatten() {
        let merged = match key.as_str() {
            "permissions" => {
                let mut permissions = match overlay.remove(key) {
                    Some(Value::Object(permissions)) => permissions,
                    _ => saved_object(key),
                };
                let mut allow = match permissions.remove("allow") {
                    Some(Value::Array(allow)) => Value::Array(allow),
                    _ => json!([]),
                };
                merge_settings(&mut allow, &value["allow"]);
                permissions.insert("allow".into(), allow);
                Value::Object(permissions)
            }
            _ => {
                let mut theirs = overlay
                    .remove(key)
                    .or_else(|| saved(key))
                    .unwrap_or_else(|| value.clone());
                merge_settings(&mut theirs, value);
                theirs
            }
        };
        overlay.insert(key.clone(), merged);
    }
    if let Some((program, session_file)) = &wiring.title {
        let mut title = saved_object("title");
        if let Some(Value::Object(given)) = overlay.remove("title") {
            title.extend(given);
        }
        let enabled = title.get("enabled") != Some(&json!(false));
        let theirs = title
            .get("command")
            .and_then(Value::as_str)
            .filter(|_| enabled);
        // A title command cmd.exe cannot carry stays with Antigravity. As with settings Facade Framework
        // cannot read, Facade Framework adds nothing to the run's settings and gets no session this way.
        if SYSTEM == System::Windows
            && theirs.is_some_and(|command| command.contains(['"', '\r', '\n']))
        {
            return None;
        }
        let session_file = session_file.to_string_lossy();
        let mut args = vec![HookArg::Literal(&session_file)];
        args.extend(theirs.map(HookArg::Literal));
        let command = facade_hook("agy", program, "title", &args, []);
        title.insert("type".into(), json!("command"));
        title.insert("enabled".into(), json!(true));
        title.insert("command".into(), json!(command));
        overlay.insert("title".into(), Value::Object(title));
    }
    let file = folder.join(AGY_SETTINGS_FILE);
    Some(MergedSettings {
        args: vec!["--settings".into(), file.to_string_lossy().into_owned()],
        files: vec![(
            AGY_SETTINGS_FILE.into(),
            format!("{:#}\n", Value::Object(overlay)),
        )],
        rest: without(words, spans(&given)),
        ..MergedSettings::default()
    })
}

/// Muse Code's `-c hooks=` with Facade Framework's hooks `ours`, each an event and its command, after the
/// person's own: those of their own `-c hooks=` argument, or else their settings file's. Facade Framework's
/// guest hooks among them are left out: Muse Code would run them in the run without its
/// `FACADE_AGENT`, and they would take the run's session for a guest's. None where the person's
/// hooks cannot be read.
pub(super) fn muse_hooks(
    grammar: &ArgsGrammar,
    ours: &[(String, String)],
    words: &[String],
    environment: &BTreeMap<String, String>,
) -> Option<MergedSettings> {
    // Read as Muse Code reads them: `-chooks=` and `--config=hooks=` too, and never another
    // option's value.
    let given: Vec<_> = grammar
        .overrides(words)?
        .into_iter()
        .filter(|given| given.key == "hooks")
        .collect();
    let mut hooks = match given.as_slice() {
        [] => match muse_settings_file(environment).map(std::fs::read_to_string) {
            Some(Ok(text)) => parse_jsonc(&text)
                .ok()?
                .get("hooks")
                .cloned()
                .unwrap_or(json!({})),
            Some(Err(err)) if err.kind() != ErrorKind::NotFound => return None,
            _ => json!({}),
        },
        [given] => serde_json::from_str(given.value.as_deref()?).ok()?,
        _ => return None,
    };
    let events = hooks.as_object_mut()?;
    events.retain(|_, groups| {
        let Some(list) = groups.as_array_mut().filter(|list| !list.is_empty()) else {
            return true;
        };
        list.retain(|group| !muse_guest_group(group));
        !list.is_empty()
    });
    for (event, command) in ours {
        let group = json!({ "hooks": [{ "type": "command", "command": command, "timeout": 5 }] });
        let groups = events.entry(event.as_str()).or_insert_with(|| json!([]));
        groups.as_array_mut()?.push(group);
    }
    let rest = without(words, given.iter().map(|given| (given.index, given.span)));
    Some(MergedSettings {
        args: vec!["-c".into(), format!("hooks={hooks}")],
        files: Vec::new(),
        rest,
        ..MergedSettings::default()
    })
}

/// START-29. Keep a group intact if even one command belongs to the person.
fn muse_guest_group(group: &Value) -> bool {
    group["hooks"].as_array().is_some_and(|hooks| {
        !hooks.is_empty()
            && hooks
                .iter()
                .all(|hook| hook["command"].as_str().is_some_and(muse_guest_hook))
    })
}

/// Earlier installations used a shell command or encoded PowerShell, with an optional Facade home.
fn muse_guest_hook(command: &str) -> bool {
    let Some(words) = encoded_powershell_words(command).or_else(|| shell_words(command)) else {
        return false;
    };
    let words = match words.as_slice() {
        [first, rest @ ..] if first.starts_with("FACADE_HOME=") => rest,
        other => other,
    };
    let command: Vec<_> = words.iter().map(String::as_str).collect();
    match command.as_slice() {
        [program, "hook", "approve", "muse"]
        | [
            program,
            "hook",
            "session-start" | "prompt" | "turn-end" | "idle" | "session-end",
            "--cli",
            "muse",
        ] => program_name(Path::new(program)) == "facade",
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_29_only_whole_groups_of_old_muse_hooks_are_removed() {
        let guest = json!({"command": "FACADE_HOME='/h' '/a b/facade' hook turn-end --cli muse"});
        let approve = json!({"command": "'/opt/facade' hook approve muse"});
        let cmd = json!({"command": r#"set "FACADE_HOME=/h" && @"/new/facade" hook turn-end --cli muse"#});
        assert!(muse_guest_group(&json!({"hooks": [guest, approve, cmd]})));
        assert!(!muse_guest_group(&json!({"hooks": []})));
        for other in [
            "/opt/facade hook prompt --cli claude",
            "/opt/notfacade hook prompt --cli muse",
            "/opt/facade hook prompt --cli muse; echo x",
            "/opt/facade hook prompt --cli muse extra",
            "/opt/facade hook other --cli muse",
            "/opt/facade hook approve --cli muse",
            "/opt/facade hook approve claude",
        ] {
            assert!(
                !muse_guest_group(&json!({"hooks": [guest, {"command": other}]})),
                "{other}"
            );
        }
    }
}
