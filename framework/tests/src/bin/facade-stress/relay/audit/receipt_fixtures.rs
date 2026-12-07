//! Receipt evidence from synthetic native stores, without installed CLIs (ENG-24, MSG-11).

use super::*;
use facade_scenarios::{TestHome, serde_json::json};

const INPUT: &str = "📨 Message m22 from a1@fixture\nFLOWER fixture 1";
const OUTSIDE: &str = "📨 Message m23 from a2@fixture\nFLOWER fixture 2";
const SESSION: &str = "96da4482-2bae-4a45-b193-a5664c19826c";

#[test]
fn jsonl_receipts_count_user_inputs_but_not_assistant_copies() -> Result<()> {
    let home = TestHome::new("flower-native-jsonl");
    let records = [
        (
            "claude",
            json!({"type":"user", "message":{"role":"user", "content":INPUT}}),
            json!({"type":"assistant", "message":{"role":"assistant", "content":OUTSIDE}}),
            "user",
        ),
        (
            "codex",
            json!({"type":"response_item", "payload":{"type":"message", "role":"user",
                "content":[{"type":"input_text", "text":INPUT}]}}),
            json!({"type":"response_item", "payload":{"type":"message", "role":"assistant",
                "content":[{"type":"output_text", "text":OUTSIDE}]}}),
            "response_item/message/user",
        ),
        (
            "pi",
            json!({"type":"message", "message":{"role":"user",
                "content":[{"type":"text", "text":INPUT}]}}),
            json!({"type":"message", "message":{"role":"assistant",
                "content":[{"type":"text", "text":OUTSIDE}]}}),
            "message/user",
        ),
    ];
    let numbers = HashSet::from([22, 23]);
    for (cli, input, assistant, kind) in records {
        let file = home.folder().join(format!("{cli}.jsonl"));
        // Two actual user inputs are two receipts, even when their contents are identical.
        // The assistant's copy is evidence outside user inputs, never an acknowledgement.
        fs::write(&file, format!("{input}\n{assistant}\n{input}\n"))?;
        let session = NativeSession::Jsonl {
            file,
            cli: cli.into(),
        };
        let found = session.receipts(&numbers)?;
        assert_eq!(found.inputs, HashMap::from([(22, 2)]), "{cli}");
        assert_eq!(
            found.input_records,
            BTreeMap::from([(kind.into(), 2)]),
            "{cli}"
        );
        assert_eq!(found.outside_inputs, BTreeSet::from([23]), "{cli}");
        assert_eq!(found.other_records.values().sum::<usize>(), 1, "{cli}");
    }
    Ok(())
}

#[test]
fn opencode_receipts_join_body_and_parts_once_per_message_and_session() -> Result<()> {
    let home = TestHome::new("flower-native-opencode");
    let file = home.folder().join("opencode.db");
    let db = Connection::open(&file)?;
    db.execute_batch(
        "CREATE TABLE session_message (id TEXT, session_id TEXT, type TEXT, data TEXT);
         CREATE TABLE session_part (message_id TEXT, data TEXT);",
    )?;
    let input = json!({"text":INPUT}).to_string();
    let outside = json!({"text":OUTSIDE}).to_string();
    for (id, session, role, body) in [
        ("one", "ses_test", "user", &input),
        ("two", "ses_test", "user", &input),
        ("copy", "ses_test", "assistant", &outside),
        ("unrelated", "ses_other", "user", &outside),
    ] {
        db.execute(
            "INSERT INTO session_message VALUES (?1, ?2, ?3, ?4)",
            [id, session, role, body],
        )?;
        db.execute("INSERT INTO session_part VALUES (?1, ?2)", [id, body])?;
    }
    let session = NativeSession::OpenCode {
        file: file.clone(),
        id: "ses_test".into(),
    };
    let numbers = HashSet::from([22, 23]);
    let found = session.receipts(&numbers)?;
    assert_eq!(found.inputs, HashMap::from([(22, 2)]));
    assert_eq!(found.outside_inputs, BTreeSet::from([23]));
    assert_eq!(
        found.input_records,
        BTreeMap::from([("message/user".into(), 2), ("part/user".into(), 2)])
    );
    let absent = NativeSession::OpenCode {
        file,
        id: "ses_absent".into(),
    };
    assert!(
        absent.receipts(&numbers).is_err(),
        "an absent session is not zero receipts"
    );
    Ok(())
}

#[test]
fn missing_unknown_and_truncated_jsonl_are_unavailable_not_zero_receipts() -> Result<()> {
    let home = TestHome::new("flower-native-unavailable");
    let file = home.folder().join("session.jsonl");
    let session = NativeSession::Jsonl {
        file: file.clone(),
        cli: "codex".into(),
    };
    let numbers = HashSet::from([22]);
    assert!(session.receipts(&numbers).is_err());
    for text in [
        String::new(),
        json!({"unknown":{"content":INPUT}}).to_string(),
        format!(
            "{}\n{{",
            json!({"type":"response_item", "payload":{
            "type":"message", "role":"user", "content":INPUT}})
        ),
    ] {
        fs::write(&file, text)?;
        assert!(session.receipts(&numbers).is_err());
    }
    Ok(())
}

#[test]
fn native_lookup_uses_only_the_recorded_session_in_the_selected_stage() -> Result<()> {
    let home = TestHome::new("flower-native-selection");
    let stage = home.folder().canonicalize()?.join("seat with spaces");
    let framework = home.path.join("framework");
    fs::create_dir_all(&framework)?;
    let db = Connection::open(framework.join("facade.db"))?;
    db.execute_batch(
        "CREATE TABLE machine (machine_id TEXT); INSERT INTO machine VALUES ('fixture');
         CREATE TABLE messages (number INTEGER); CREATE TABLE send_routes (sender TEXT);
         CREATE TABLE agents (agent_id TEXT, rule TEXT, cli TEXT, session TEXT);",
    )?;
    db.execute(
        "INSERT INTO agents VALUES ('a1', 'codex', 'flower-codex', ?1)",
        [SESSION],
    )?;
    let reader = Reader::open(&home.path)?;
    let folder = stage.join("codex/sessions/2026/12/05");
    fs::create_dir_all(&folder)?;
    let file = folder.join(format!("rollout-2026-12-05-{SESSION}.jsonl"));
    let input = json!({"type":"response_item", "payload":{
        "type":"message", "role":"user", "content":INPUT}});
    fs::write(&file, format!("{input}\n"))?;
    // Another session under the same stage must never supply this seat's receipts.
    fs::write(
        folder.join("rollout-other-session.jsonl"),
        "{\"unrelated\":true}\n",
    )?;
    let session = NativeSession::in_stage(&stage, &reader, "a1")?;
    assert_eq!(
        session.receipts(&HashSet::from([22]))?.inputs,
        HashMap::from([(22, 1)])
    );
    assert!(NativeSession::in_stage(&stage, &reader, "unrecorded").is_err());
    fs::copy(&file, folder.join(format!("duplicate-{SESSION}.jsonl")))?;
    assert!(
        NativeSession::in_stage(&stage, &reader, "a1").is_err(),
        "ambiguous sessions are unavailable"
    );
    let other_stage = home.folder().canonicalize()?.join("different seat");
    fs::create_dir_all(&other_stage)?;
    assert!(
        within(&other_stage, &file).is_err(),
        "another seat cannot supply native evidence"
    );
    Ok(())
}
