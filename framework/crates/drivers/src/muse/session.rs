//! Muse Code reports its session from a session-start hook in the run's settings, which also gives
//! the model the run's instructions, and keeps its sessions in its data folder. Its hooks also run
//! for its subagents' sessions.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use facade_base::model::error::ErrorBody;
use facade_base::texts::tools;
use facade_base::time::iso_time;
use facade_kernel::rules::catalog::{Env, Profile};
use facade_kernel::rules::environment::Role;
use facade_kernel::rules::history::{
    self, Folder, History, SavedSession, columns, integer, read_index, saved_file, text, title,
    unix_time, uuid,
};
use facade_kernel::rules::mcp::SERVER;
use facade_kernel::rules::session::{HookEvent, HookOutcome, RunStart, Session};
use serde_json::{Value, json};

use super::{Driver, MANAGED_ALIAS};

impl Session for Driver {
    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        let root = history.data().map(|data| data.join("muse"));
        history.under(root, list)
    }

    fn has_session_open(
        &self,
        folder: &Path,
        env: &Env,
        session: &str,
        pid: u32,
        started: SystemTime,
    ) -> Result<bool, ErrorBody> {
        let Some(data) = facade_kernel::rules::config::data_folder(env, folder) else {
            return Ok(false);
        };
        let scope = Folder::new(folder, Some(session));
        live_session_matches(&data.join("muse"), &scope, session, pid, started)
    }

    fn owns_session(&self, profile: &Profile, env: &Env, session: &str) -> bool {
        is_run_own_session(profile, env, session)
    }

    fn on_hook(&self, event: &HookEvent) -> HookOutcome {
        let reply = match event {
            HookEvent::Instructions(start) => run_start(start),
            HookEvent::Approve { input, server } => output(input, *server),
            HookEvent::Prompt { .. } | HookEvent::Title { .. } => None,
        };
        HookOutcome {
            reply,
            ..HookOutcome::default()
        }
    }
}

/// Whether `session` is the run's own, by the CLI's environment `env`: a CLI that also runs the
/// run's hooks for its subagents' sessions names the run's own there, in the first variable that
/// its rule gives the session role, as `facade hook` reads it. True where it names none.
fn is_run_own_session(profile: &Profile, env: &Env, session: &str) -> bool {
    let mut named = profile.variables().with_role(Role::Session);
    (named.next())
        .and_then(|variable| facade_base::system::env_var(env, &variable.name))
        .filter(|own| !own.is_empty())
        .is_none_or(|own| own == session)
}

/// The run's instructions, for the session start of the run's own session.
fn run_start(start: &RunStart) -> Option<String> {
    let input = start.input?;
    let starts = input["hook_event_name"] == "SessionStart";
    let own = start
        .own_session
        .is_some_and(|own| input["session_id"].as_str() == Some(own));
    if !starts || !own {
        return None;
    }
    start.instructions.map(session_start_context)
}

/// The JSON of a session-start hook that gives the model `context`.
fn session_start_context(context: &str) -> String {
    serde_json::json!({
        "hookSpecificOutput": { "hookEventName": "SessionStart", "additionalContext": context },
    })
    .to_string()
}

// Muse Code's hooks approve the tools of the run's Facade Framework server and, where that server
// took another name, block the other installation's.

/// The reply to the hook `input`: approval for a tool of the run's server and, where that server
/// took another name, a block on the other installation's tool that names the run's instead.
fn output(input: &Value, managed_server: Option<&str>) -> Option<String> {
    let name = managed_server.filter(|name| {
        *name == MANAGED_ALIAS
            || name
                .strip_prefix(MANAGED_ALIAS)
                .and_then(|tail| tail.strip_prefix('_'))
                .is_some_and(|suffix| {
                    !suffix.is_empty() && suffix.bytes().all(|ch| ch.is_ascii_digit())
                })
    });
    if managed_server.is_some() && name.is_none() {
        return None;
    }
    let current = name.unwrap_or(SERVER);
    let registered = input["tool_name"].as_str()?;
    match input["hook_event_name"].as_str()? {
        "PreToolUse" if name.is_some() => {
            let tool = registered_facade_tool(registered, SERVER)?;
            let reason =
                format!("Use mcp__{current}__{tool} for this run's Facade Framework installation.");
            Some(json!({ "decision": "block", "reason": reason }).to_string())
        }
        "PermissionRequest" if registered_facade_tool(registered, current).is_some() => Some(
            json!({
                "hookSpecificOutput": {
                    "hookEventName": "PermissionRequest", "decision": { "behavior": "allow" },
                },
            })
            .to_string(),
        ),
        _ => None,
    }
}

fn registered_facade_tool(registered: &str, server: &str) -> Option<&'static str> {
    // These server names have no double underscore or trailing underscore. A tool name with
    // either a leading underscore or another double underscore would make the boundary ambiguous.
    static DEFINITIONS: LazyLock<Vec<Value>> = LazyLock::new(|| {
        serde_json::from_str(tools::DEFINITIONS).expect("Facade's MCP tool definitions are JSON")
    });
    DEFINITIONS
        .iter()
        .filter_map(|definition| definition["name"].as_str())
        .find(|tool| {
            !tool.starts_with('_')
                && !tool.contains("__")
                && registered == format!("mcp__{server}__{tool}")
        })
}

// Muse Code's sessions: its session index, the session logs it records, and whether a session is
// the one a process opened.

/// The sessions Muse Code saved for `scope`.
fn list(root: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ErrorBody> {
    let indexed = indexed(root, scope)?;
    if let Some(id) = scope.id
        && !indexed.iter().any(|session| session.title.is_some())
        && let Some(session) = recorded_session(root, scope, id)?
    {
        return Ok(vec![session]);
    }
    Ok(indexed)
}

fn recorded_session(
    root: &Path,
    scope: &Folder<'_>,
    id: &str,
) -> Result<Option<SavedSession>, ErrorBody> {
    for path in session_transcripts(root, id) {
        if let Some(session) = conversation(&path, scope, id)? {
            return Ok(Some(session));
        }
    }
    Ok(None)
}

/// The native runtime records who opened the session before the first prompt or hook report.
fn live_session_matches(
    root: &Path,
    scope: &Folder<'_>,
    id: &str,
    pid: u32,
    started_at: SystemTime,
) -> Result<bool, ErrorBody> {
    let lifetime = started_at..=SystemTime::now();
    for path in session_transcripts(root, id) {
        let Some(log) = history::read_transcript(&path, false)? else {
            continue;
        };
        if log.head.iter().any(|event| {
            let route = &event["payload"]["record"];
            event["payload_type"] == "runtime.session.route_facts"
                && event["stream"]["id"] == id
                && route["pid"] == pid
                && route["cwd"]
                    .as_str()
                    .is_some_and(|cwd| scope.matches(Path::new(cwd)))
                // Muse records event time as Unix microseconds.
                && event["recorded_at"]
                    .as_u64()
                    .and_then(|micros| UNIX_EPOCH.checked_add(Duration::from_micros(micros)))
                    .is_some_and(|at| lifetime.contains(&at))
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn session_transcripts(root: &Path, id: &str) -> Vec<PathBuf> {
    if id.as_bytes().get(14) != Some(&b'7') {
        return Vec::new();
    }
    // The canonical UUIDv7 starts with the 48-bit creation timestamp in milliseconds.
    let Ok(millis) = u64::from_str_radix(&id[..13].replace('-', ""), 16) else {
        return Vec::new();
    };
    let created = Duration::from_millis(millis);
    let day = Duration::from_secs(86_400);
    // Muse uses the local date. The UTC date and its neighbors cover that folder.
    [Some(created), created.checked_sub(day), Some(created + day)]
        .into_iter()
        .flatten()
        .map(|since_epoch| {
            let date = iso_time(UNIX_EPOCH + since_epoch);
            date.split(['-', 'T'])
                .take(3)
                .fold(root.join("sessions"), |folder, part| folder.join(part))
                .join(id)
                .join("session.jsonl")
        })
        .collect()
}

fn conversation(
    path: &Path,
    scope: &Folder<'_>,
    id: &str,
) -> Result<Option<SavedSession>, ErrorBody> {
    let Some(log) = history::read_transcript(path, false)? else {
        return Ok(None);
    };
    let workspace = log
        .head
        .iter()
        .find(|record| record["payload_type"] == "runtime.session.metadata")
        .and_then(|record| record["payload"]["record"]["workspace_root"].as_str());
    if !workspace.is_some_and(|workspace| scope.matches(Path::new(workspace))) {
        return Ok(None);
    }
    let name = log
        .head
        .iter()
        .find(|record| record["payload_type"] == "runtime.user_intent.accepted")
        .and_then(|record| record["payload"]["refill_blocks"].as_array())
        .and_then(|blocks| {
            blocks
                .iter()
                .find_map(|block| title(None, block["text"].as_str()))
        });
    Ok(name.map(|name| scope.session(id.to_owned(), Some(name), log.modified_at)))
}

/// The sessions in Muse Code's session index whose session log is still there.
fn indexed(root: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ErrorBody> {
    let path = root.join("session-index.db");
    read_index(
        &path,
        |db| {
            let columns = columns(db, "sessions")?;
            let at = if columns.contains("msp_last_activity_at_us") {
                "COALESCE(msp_last_activity_at_us, updated_at_us)"
            } else {
                "updated_at_us"
            };
            let name = if columns.contains("session_name") {
                "session_name"
            } else {
                "NULL"
            };
            let root = if columns.contains("msp_kind") {
                "AND (msp_kind IS NULL OR msp_kind = 'root')"
            } else {
                ""
            };
            Ok(Some(format!(
            "SELECT session_id, workspace_root, first_user_prompt, {name}, {at}, session_log_path
             FROM sessions WHERE status = 'valid' AND prompt_count > 0 {root}"
        )))
        },
        |row| {
            let (Some(id), Some(cwd), Some(log)) =
                (text(row, 0).and_then(uuid), text(row, 1), text(row, 5))
            else {
                return Ok(None);
            };
            if !scope.includes_id(&id)
                || !scope.matches(Path::new(cwd))
                || !saved_file(Path::new(log))?
            {
                return Ok(None);
            }
            let at = unix_time(integer(row, 4), Duration::from_micros);
            Ok(Some(scope.session(
                id,
                title(text(row, 3), text(row, 2)),
                at,
            )))
        },
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::time::{Duration, UNIX_EPOCH};

    use facade_base::test_support::TestFolder;
    use facade_kernel::rules::session::approval_reply;
    use serde_json::{Value, json};

    use crate::test_support::{ID, built_in, replays, resumes_with};

    fn approval_output(name: &str, input: &Value, server: Option<&str>) -> Option<String> {
        approval_reply(built_in(name), input, server)
    }

    #[test]
    fn muse_guards_a_foreign_facade_tool_and_approves_the_run_server() {
        let output = |event, tool, server| {
            approval_output(
                "muse",
                &serde_json::json!({ "hook_event_name": event, "tool_name": tool }),
                server,
            )
        };
        let current = Some("facade_managed_2");
        let approved = output(
            "PermissionRequest",
            "mcp__facade_managed_2__send_message",
            current,
        );
        assert!(approved.unwrap().contains("allow"));
        assert!(output("PermissionRequest", "mcp__facade__send_message", current).is_none());
        let denied = output("PreToolUse", "mcp__facade__send_message", current).unwrap();
        assert!(denied.contains("block") && denied.contains("mcp__facade_managed_2__send_message"));
        assert!(output("PreToolUse", "mcp__facade_managed_2__send_message", current).is_none());
        assert!(output("PreToolUse", "mcp__other__send_message", current).is_none());
        assert!(output("PreToolUse", "mcp__facade__send_message", None).is_none());
        assert!(output("PermissionRequest", "mcp__facade__send_message", None).is_some());
    }

    /// Muse Code's hook blocks the other installation's tool in Muse Code's own reply, which names the
    /// run's tool instead.
    #[test]
    fn muse_blocks_the_other_installation_s_tool_in_its_own_reply() {
        let input =
            json!({ "hook_event_name": "PreToolUse", "tool_name": "mcp__facade__send_message" });
        assert_eq!(
            approval_output("muse", &input, Some("facade_managed")),
            Some(
                json!({
                    "decision": "block",
                    "reason": "Use mcp__facade_managed__send_message for this run's Facade Framework \
                               installation.",
                })
                .to_string()
            )
        );
    }

    #[test]
    fn muse_leaves_unrelated_registered_tools_to_native_permissions() {
        for (event, tool, server) in [
            (
                "PermissionRequest",
                "mcp__facade_managed_2__notes__lookup",
                Some("facade_managed_2"),
            ),
            ("PermissionRequest", "mcp__facade__notes__lookup", None),
            (
                "PreToolUse",
                "mcp__facade__notes__lookup",
                Some("facade_managed_2"),
            ),
            (
                "PermissionRequest",
                "mcp__facade_managed_2__lookup",
                Some("facade_managed_2"),
            ),
            (
                "PermissionRequest",
                "mcp__facade__send_message",
                Some("unrecognized_server"),
            ),
        ] {
            let input = serde_json::json!({ "hook_event_name": event, "tool_name": tool });
            assert!(
                approval_output("muse", &input, server).is_none(),
                "{event} for {tool} must use Muse's own approval flow"
            );
        }
    }

    #[test]
    fn muse_native_mcp_session_matches_its_opening_process_before_the_first_prompt() {
        const ID: &str = "016f64ad-a820-7000-8000-0123456789ab";
        const RECORDED_AT: u64 = 1_577_942_100_028_650;
        let home = TestFolder::new("muse-live-mcp");
        let workspace = home.join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        let data = home.join("data");
        let session = data.join("muse/sessions/2020/01/01").join(ID);
        std::fs::create_dir_all(&session).unwrap();
        let mut route = json!({
            "stream": { "kind": "session", "id": ID },
            "recorded_at": RECORDED_AT,
            "payload_type": "runtime.session.route_facts",
            "payload": { "record": { "pid": 1001, "cwd": workspace } },
        });
        let transcript = session.join("session.jsonl");
        std::fs::write(&transcript, format!("{route}\n")).unwrap();
        let environment = BTreeMap::from([("XDG_DATA_HOME".into(), data.to_str().unwrap().into())]);
        let cli = crate::catalog().get("muse").unwrap().unwrap();
        let matches = |cwd, pid, began| {
            cli.has_session_open(cwd, &environment, ID, pid, began)
                .unwrap()
        };
        let before = UNIX_EPOCH + Duration::from_micros(RECORDED_AT - 1);
        let after = UNIX_EPOCH + Duration::from_micros(RECORDED_AT + 1);
        assert!(matches(&workspace, 1001, before));
        assert!(!matches(&workspace, 1002, before));
        assert!(!matches(&home, 1001, before));
        assert!(
            !matches(&workspace, 1001, after),
            "a PID used by an older run"
        );

        route.as_object_mut().unwrap().remove("recorded_at");
        std::fs::write(&transcript, format!("{route}\n")).unwrap();
        assert!(!matches(&workspace, 1001, before));
    }

    #[test]
    fn muse_session_lookup_uses_the_first_prompt_before_the_index_has_it() {
        // Created on November 23 at 05:15 UTC, under November 22 in Muse's local folders.
        const ID: &str = "01a206d4-3420-7000-8000-0123456789ab";
        let home = TestFolder::new("muse-unindexed");
        let workspace = home.join("workspace");
        fs::create_dir(&workspace).unwrap();
        let data = home.join("data");
        let root = data.join("muse");
        let session = root.join("sessions/2026/11/22").join(ID);
        fs::create_dir_all(&session).unwrap();
        let log = session.join("session.jsonl");
        let records = [
            json!({
                "payload_type": "runtime.session.metadata",
                "payload": { "record": { "workspace_root": workspace } }
            }),
            json!({
                "payload_type": "runtime.user_intent.accepted",
                "payload": { "refill_blocks": [{ "text": "Explain a flange\nUse two paragraphs." }] }
            }),
            json!({
                "payload_type": "runtime.user_intent.accepted",
                "payload": { "refill_blocks": [{ "text": "Show an example" }] }
            }),
        ];
        fs::write(&log, records.map(|record| format!("{record}\n")).concat()).unwrap();
        let index = rusqlite::Connection::open(root.join("session-index.db")).unwrap();
        index
            .execute_batch(
                "CREATE TABLE sessions (session_id TEXT, workspace_root TEXT, first_user_prompt TEXT,
             updated_at_us INTEGER, session_log_path TEXT, status TEXT, prompt_count INTEGER);",
            )
            .unwrap();
        let environment = BTreeMap::from([("XDG_DATA_HOME".into(), data.to_str().unwrap().into())]);
        let cli = crate::catalog().get("muse").unwrap().unwrap();

        let found = cli
            .saved_session(&workspace, &environment, &[], ID, None)
            .unwrap()
            .expect("the running session is already in Muse's transcript");
        assert_eq!(found.id, ID);
        assert_eq!(found.folder, workspace);
        assert_eq!(found.title.as_deref(), Some("Explain a flange"));
        assert!(
            cli.saved_session(&home, &environment, &[], ID, None)
                .unwrap()
                .is_none()
        );
        assert!(
            cli.saved_sessions(&workspace, &environment, &[])
                .unwrap()
                .is_empty()
        );

        index
            .execute(
                "INSERT INTO sessions VALUES (?1, ?2, '', 1, ?3, 'valid', 2)",
                [ID, workspace.to_str().unwrap(), log.to_str().unwrap()],
            )
            .unwrap();
        let untitled = cli
            .saved_session(&workspace, &environment, &[], ID, None)
            .unwrap()
            .unwrap();
        assert_eq!(untitled.title.as_deref(), Some("Explain a flange"));

        index
            .execute(
                "UPDATE sessions SET first_user_prompt = 'Indexed prompt'",
                [],
            )
            .unwrap();
        let indexed = cli
            .saved_session(&workspace, &environment, &[], ID, None)
            .unwrap()
            .unwrap();
        assert_eq!(indexed.title.as_deref(), Some("Indexed prompt"));
    }

    /// START-64: a start's words keep all but the CLI's own choice of a session.
    #[test]
    fn a_session_the_words_choose_is_left_out_as_its_cli_reads_it() {
        replays(
            "muse",
            &[
                (
                    &["--no-parallel-tool-calls", "resume", ID],
                    &["--no-parallel-tool-calls"],
                ),
                (&["--a-later-flag", "resume", ID], &["--a-later-flag"]),
                (&["--provider", "x", "resume", ID], &["--provider", "x"]),
            ],
        );
    }

    /// START-64: a start prompt is left out in the form the CLI takes it, the words that are no
    /// option.
    #[test]
    fn a_start_prompt_is_left_out_in_the_form_its_cli_takes_it() {
        replays(
            "muse",
            &[(
                &["--no-parallel-tool-calls", "Fix the bug"],
                &["--no-parallel-tool-calls"],
            )],
        );
    }

    #[test]
    fn a_resume_names_the_session_once() {
        resumes_with("muse", &["resume", ID]);
    }
}
