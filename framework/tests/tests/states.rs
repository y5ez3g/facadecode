//! Agent states and what was last said to an agent. The fake CLI reports its status over OSC 7501
//! with `FAKECLI_STATUS=1` and is driven by `/fake` messages; a script named `muse` draws Muse
//! Code's screen, which its rule reads.

use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;
use std::time::Instant;

/// Starts program `cli` of the test's settings with `args` as agent `name` through the protocol,
/// with `path` as its `PATH`.
fn start_program(
    wire: &mut DaemonTestClient,
    home: &TestHome,
    cli: &str,
    args: Value,
    name: &str,
    path: &str,
) {
    let args = json!({
        "cli": cli, "args": args, "name": name, "folder": home.project,
        "env": { "PATH": path, "FACADE_HOME": home.path }, "size": { "cols": 80, "rows": 24 },
    });
    let started = wire.call("agent.start", args);
    assert!(started["result"].is_object(), "{name}: {started}");
}

/// Starts a fake CLI that reports its status, with more environment variables.
fn reporting(home: &TestHome, name: &str, more: &[(&str, &str)]) -> TestAgent {
    let mut env = vec![("FAKECLI_STATUS", "1")];
    env.extend_from_slice(more);
    home.start_fake_with(name, &env)
}

/// The agent's record, from the agents topic, once its state is `state`.
fn reaches(home: &TestHome, name: &str, state: &str) -> Value {
    let mut agent = Value::Null;
    let reached = wait_until(secs(20), || {
        agent = home.agent_from_watch(name).unwrap_or_default();
        agent["state"] == state
    });
    assert!(reached, "{name} did not become {state}: {agent}");
    agent
}

/// Submits `text` with Enter, as `facade type --enter` does.
fn submit(home: &TestHome, name: &str, text: &str) {
    home.run_facade_ok(&["type", name, text, "--enter"]);
}

/// Shows the agent in an attached terminal of the agent's own size. Attaching at another size
/// resizes the agent's screen, which shows the CLI's frame moved and wrapped to fit until the CLI
/// draws again, and no input box is learned from a line whose first key goes on before that
/// (MSG-61).
fn attach(home: &TestHome, name: &str) -> TestTerminal {
    let agent = home.agent_from_watch(name).expect("a started agent");
    let size = |side: &str| {
        let size = agent["size"][side]
            .as_u64()
            .and_then(|n| u16::try_from(n).ok());
        size.expect("the agent's size")
    };
    let term = TestTerminal::spawn(
        home.command(&test_binaries().facade).args(["attach", name]),
        size("cols"),
        size("rows"),
    );
    assert!(
        term.wait_for(secs(10), |text| text.contains("❯")),
        "{}",
        term.text()
    );
    term
}

#[test]
fn an_agent_is_starting_until_its_cli_shows_what_it_does() {
    let home = TestHome::new("starting");
    // Ready only after the test ends: the CLI shows nothing until it takes a message.
    reporting(&home, "w1", &[("FAKECLI_STATUS_DELAY_MS", "600000")]);
    let agent = home.agent_from_watch("w1").unwrap();
    assert_eq!(
        (&agent["state"], agent.get("state_detail")),
        (&json!("starting"), None)
    );
    assert!(
        wait_for_screen_text(&home, "w1", "status reports taken"),
        "the daemon answers the CLI that asks whether it takes reports"
    );
    assert_eq!(
        home.agent_from_watch("w1").unwrap()["state"],
        "starting",
        "a CLI that asked is still starting"
    );
    submit(&home, "w1", "hello");
    reaches(&home, "w1", "working");
}

#[test]
fn a_turn_is_working_then_just_done_until_a_terminal_shows_the_agent() {
    let home = TestHome::new("turn");
    reporting(&home, "w1", &[("FAKECLI_TURN_MS", "3000")]);
    reaches(&home, "w1", "idle");
    assert!(
        home.agent_from_watch("w1").unwrap().get("said").is_none(),
        "nothing was said yet"
    );
    connect(&home).call_ok(
        "agent.type",
        json!({ "target": "w1", "input": { "kind": "text", "text": "fix the\nbuild", "enter": true } }),
    );
    let working = reaches(&home, "w1", "working");
    assert_eq!(
        (&working["said"]["text"], &working["said"]["from"]),
        (&json!("fix the build"), &json!("command_line")),
        "what was said is one line, from the command line"
    );
    home.run_facade_ok(&["type", "w1", "half a thought"]);
    reaches(&home, "w1", "just_done");
    assert_eq!(
        home.agent_from_watch("w1").unwrap()["said"]["text"],
        "fix the build",
        "text without Enter says nothing"
    );
    // The list's table names the state in a person's words.
    assert_eq!(home.list_state("w1").as_deref(), Some("Just finished"));
    let _term = attach(&home, "w1");
    reaches(&home, "w1", "idle");
}

#[test]
fn a_turn_that_ends_while_a_terminal_shows_the_agent_is_idle() {
    let home = TestHome::new("watched");
    reporting(&home, "w1", &[("FAKECLI_TURN_MS", "1500")]);
    let _term = attach(&home, "w1");
    submit(&home, "w1", "go");
    reaches(&home, "w1", "working");
    reaches(&home, "w1", "idle");
}

#[test]
fn waiting_for_you_says_what_for_an_error_says_the_cli_s_words_and_a_report_taken_back_is_unknown()
{
    let home = TestHome::new("waiting");
    reporting(&home, "w1", &[]);
    reaches(&home, "w1", "idle");
    submit(&home, "w1", "/fake block permission Run npm test?");
    let waiting = reaches(&home, "w1", "waiting_for_you");
    assert_eq!(
        waiting["state_detail"],
        json!({ "kind": "permission", "text": "Run npm test?" })
    );
    assert_eq!(home.list_state("w1").as_deref(), Some("Waiting for you"));
    let inspected = home.run_facade_ok(&["status", "w1"]);
    assert!(
        inspected.lines().any(|line| line.starts_with("State ")
            && line[5..].trim() == "Waiting for you (permission: Run npm test?)"),
        "{inspected}"
    );
    submit(&home, "w1", "/fake error Out of credits");
    let error = reaches(&home, "w1", "error");
    assert_eq!(error["state_detail"], json!({ "text": "Out of credits" }));
    // The list shows the state; the detail adds the CLI's words.
    assert_eq!(home.list_state("w1").as_deref(), Some("Error"));
    let inspected = home.run_facade_ok(&["status", "w1"]);
    assert!(
        inspected
            .lines()
            .any(|line| line.starts_with("State ") && line[5..].trim() == "Error (Out of credits)"),
        "{inspected}"
    );
    submit(&home, "w1", "/fake clear");
    let unknown = reaches(&home, "w1", "unknown");
    assert_eq!(unknown["state_detail"], json!({ "reason": "taken_back" }));
    let inspected = home.run_facade_ok(&["status", "w1"]);
    assert!(
        inspected
            .lines()
            .any(|line| line.starts_with("State ") && line[5..].trim_start().starts_with("Unknown")),
        "{inspected}"
    );
    assert_eq!(
        (&unknown["said"]["text"], &unknown["said"]["from"]),
        (&json!("/fake clear"), &json!("command_line"))
    );
}

#[test]
fn an_ended_agent_says_whether_it_ended_normally_was_stopped_or_crashed() {
    let home = TestHome::new("ended");
    for name in ["normal", "crashed", "stopped"] {
        reporting(&home, name, &[]);
    }
    submit(&home, "normal", "/fake exit 0");
    submit(&home, "crashed", "/fake exit 3");
    home.run_facade_ok(&["stop", "stopped"]);
    for (name, how) in [
        ("normal", "normal"),
        ("crashed", "crashed"),
        ("stopped", "stopped"),
    ] {
        let ended = reaches(&home, name, "ended");
        let mut detail = json!({ "how": how });
        if how == "stopped" {
            detail["stopped_by"] = json!({ "kind": "command_line" });
        }
        assert_eq!(ended["state_detail"], detail, "{name}");
    }
    // The list shows running agents alone; inspect says how each ended.
    assert!(home.list_table().rows.is_empty(), "{:?}", home.list_table());
    for (name, said) in [
        ("normal", "Ended (code 0)"),
        ("crashed", "Ended (code 3)"),
        ("stopped", "Ended (stopped by Shell)"),
    ] {
        let inspected = home.run_facade_ok(&["status", name]);
        assert!(
            inspected
                .lines()
                .any(|line| line.starts_with("State ") && line[5..].trim() == said),
            "{name}: {inspected}"
        );
    }
}

#[test]
fn life_15_a_stopped_agent_names_who_stopped_it_after_the_daemon_restarts() {
    let home = TestHome::new("stoppers");
    let boss = home.start_named_fake("boss", &[]);
    let by_agent = reporting(&home, "by_agent", &[]);
    reporting(&home, "by_shell", &[]);
    let mut stopper = McpTestClient::open(&home, &boss.id);
    let stopped = stopper.call("stop_agent", json!({ "agent": by_agent.id }));
    assert_eq!(stopped["status"], "success", "{stopped}");
    home.run_facade_ok(&["stop", "by_shell"]);
    let machine_id = home.agent_from_watch("boss").unwrap()["reference"]["machine_id"].clone();
    let by_agent_words = format!("Ended (stopped by {})", boss.address);
    let cases = [
        (
            "by_agent",
            json!({ "kind": "agent", "machine_id": machine_id, "agent_id": boss.id }),
            by_agent_words.as_str(),
        ),
        (
            "by_shell",
            json!({ "kind": "command_line" }),
            "Ended (stopped by Shell)",
        ),
    ];
    let shows_its_stopper = |home: &TestHome| {
        for (name, stopper, words) in &cases {
            let ended = reaches(home, name, "ended");
            assert_eq!(
                ended["state_detail"],
                json!({ "how": "stopped", "stopped_by": stopper }),
                "{name}"
            );
            let status = home.run_facade_ok(&["status", name]);
            assert_eq!(status_field(&status, "State"), Some(*words), "{status}");
        }
    };
    shows_its_stopper(&home);
    // The stopper is kept beside the screen with the rest of the state; wait until it landed.
    for (name, stopper, _) in &cases {
        let agent = home.agent_from_watch(name).unwrap();
        let file = home
            .path
            .join("framework/screens")
            .join(agent["reference"]["agent_id"].as_str().unwrap())
            .join("state");
        assert!(
            wait_until(secs(10), || std::fs::read_to_string(&file).is_ok_and(
                |facts| {
                    serde_json::from_str::<Value>(&facts)
                        .is_ok_and(|facts| facts["stopped_by"] == *stopper)
                }
            )),
            "{name} keeps its stopper"
        );
    }
    let old = home.kill_daemon();
    home.wait_for_daemon_after(old, secs(20))
        .expect("a new daemon answers");
    shows_its_stopper(&home);
}

#[test]
fn states_and_said_survive_a_killed_daemon() {
    let home = TestHome::new("statekill");
    reporting(&home, "asking", &[]);
    reporting(&home, "done", &[("FAKECLI_TURN_MS", "200")]);
    reporting(&home, "stopped", &[]);
    submit(&home, "asking", "/fake block question Which branch?");
    reaches(&home, "asking", "waiting_for_you");
    submit(&home, "done", "ship it");
    reaches(&home, "done", "just_done");
    home.run_facade_ok(&["stop", "stopped"]);
    reaches(&home, "stopped", "ended");
    let before: Vec<Value> = ["asking", "done", "stopped"]
        .iter()
        .map(|name| home.agent_from_watch(name).unwrap())
        .collect();
    // The facts are written beside each screen off the actor; wait until they landed.
    for (agent, fact) in
        before
            .iter()
            .zip(["\"blocked\"", "\"just_done\":true", "\"stopped\":true"])
    {
        let file = home
            .path
            .join("framework/screens")
            .join(agent["reference"]["agent_id"].as_str().unwrap())
            .join("state");
        assert!(
            wait_until(secs(10), || std::fs::read_to_string(&file)
                .is_ok_and(|kept| kept.contains(fact))),
            "{} keeps {fact}",
            agent["name"]
        );
    }
    let old = home.kill_daemon();
    home.wait_for_daemon_after(old, secs(20))
        .expect("a new daemon answers");
    for agent in before {
        let after = home
            .agent_from_watch(agent["name"].as_str().unwrap())
            .unwrap();
        for field in ["state", "state_detail", "said"] {
            assert_eq!(
                after.get(field),
                agent.get(field),
                "{field} of {}",
                agent["name"]
            );
        }
    }
}

/// A wait for the person is published at once, while other changes wait for their batch, here held
/// back for a minute.
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "holds back the batch through a debug build's setting"
)]
fn a_wait_for_the_person_is_published_at_once() {
    let home = TestHome::new("waitatonce");
    home.start_facade_with(&[("FACADE_TEST_PUBLISH_AFTER_MS", "60000")]);
    reporting(&home, "w1", &[]);
    let mut wire = DaemonTestClient::open(&home);
    wire.hello("terminal", DAEMON_API_VERSIONS, json!({}));
    let watch = wire.request("watch", json!({ "topic": "agents", "args": {} }))["result"]["watch"]
        .as_u64()
        .unwrap();
    submit(&home, "w1", "/fake block permission Run it?");
    let waiting = |wire: &DaemonTestClient| {
        wire.changes(watch)
            .iter()
            .any(|change| change["change"]["agent"]["state"] == "waiting_for_you")
    };
    assert!(
        wait_until(secs(10), || waiting(&wire)),
        "{:?}",
        wire.changes(watch)
    );
}

/// DAPI-13: `facade status` reads the agent's record and its stop together, once the agent has
/// answered, so a stop that settles in between shows the agent ended by that stop.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the debug inspect gate")]
fn status_shows_a_stop_that_settles_while_it_reads() {
    let home = TestHome::new("statusstop");
    home.start_facade_with(&[("FACADE_TEST_GATES", "after-agent-inspection")]);
    let agent = home.start_fake("w1");
    let status = std::thread::scope(|scope| {
        let reading = scope.spawn(|| home.run_facade_ok(&["status", "w1"]));
        // The agent has answered with its record from before the stop.
        home.wait_for_gate("after-agent-inspection");
        home.run_facade_ok(&["stop", "w1"]);
        // The stop logs this just before it settles.
        let stopped = format!("#command_line stopped #{}", agent.id);
        assert!(
            wait_until(LOADED_TIMEOUT, || home.daemon_log().contains(&stopped)),
            "{}",
            home.daemon_log()
        );
        home.release_gate("after-agent-inspection");
        reading.join().unwrap()
    });
    assert_eq!(
        status_field(&status, "State"),
        Some("Ended (stopped by Shell)"),
        "{status}"
    );
}

/// DAPI-13, DAPI-19: Once its stop is accepted, the agents watch shows the agent ended by that stop,
/// what it publishes while the stop goes on shows it so too, and its exit follows.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the debug keeper gate")]
fn an_accepted_stop_shows_the_agent_ended_until_its_exit() {
    let home = TestHome::new("stopshown");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-keeper-stop")]);
    let agent = home.start_fake("w1");
    let mut editor = DaemonTestClient::open(&home);
    editor.hello("ide", &[1], json!({}));
    let watch =
        editor.request("watch", json!({ "topic": "agents", "args": {} }))["result"]["watch"]
            .as_u64()
            .unwrap();
    let published = |editor: &DaemonTestClient| -> Vec<Value> {
        editor
            .changes(watch)
            .into_iter()
            .map(|change| change["change"]["agent"].clone())
            .filter(|record| record["reference"]["agent_id"] == agent.id)
            .collect()
    };
    home.run_facade_ok(&["stop", &agent.address]);
    assert!(
        wait_until(secs(10), || published(&editor)
            .iter()
            .any(|record| record["process"] == "ended")),
        "{:?}",
        published(&editor)
    );
    let stopped = published(&editor)
        .into_iter()
        .find(|record| record["process"] == "ended")
        .unwrap();
    assert_eq!(
        (&stopped["state"], &stopped["state_detail"]["how"]),
        (&json!("ended"), &json!("stopped")),
        "{stopped}"
    );
    assert!(stopped.get("exit").is_none(), "{stopped}");

    // The editor can still resize the real terminal; the record that follows stays ended.
    home.wait_for_gate("before-keeper-stop");
    let attached = editor.request(
        "watch",
        json!({ "topic": "attach", "args": { "target": &agent.address } }),
    );
    let view = attached["result"]["watch"]
        .as_u64()
        .expect("the editor attaches");
    editor.call_ok(
        "attach.resize",
        json!({ "watch": view, "size": { "cols": 97, "rows": 29 } }),
    );
    assert!(
        wait_until(secs(10), || published(&editor)
            .iter()
            .any(|record| record["size"]["cols"] == 97)),
        "{:?}",
        published(&editor)
    );
    home.release_gate("before-keeper-stop");
    assert!(
        wait_until(LOADED_TIMEOUT, || published(&editor)
            .iter()
            .any(|record| record.get("exit").is_some())),
        "{:?}",
        published(&editor)
    );
    let records = published(&editor);
    let from = records
        .iter()
        .position(|record| record["process"] == "ended")
        .unwrap();
    assert!(
        records[from..]
            .iter()
            .all(|record| record["process"] == "ended" && record["state"] == "ended"),
        "{records:?}"
    );
}

/// START-46: A CLI that replaces its tool connection, as Grok Build does when it starts working, or
/// that closes it and exits, as on /exit, shows no Error at any point.
#[test]
fn start_46_a_cli_that_exits_by_itself_shows_no_error() {
    let home = TestHome::new("exitnoerror");
    let agent = reporting(&home, "w1", &[]);
    let record = || home.agent_record(&agent.id).unwrap_or_default();
    assert!(
        wait_until(secs(10), || record()["tools_state"] == "available"),
        "{}",
        record()
    );
    let mut editor = DaemonTestClient::open(&home);
    editor.hello("ide", &[1], json!({}));
    let watch =
        editor.request("watch", json!({ "topic": "agents", "args": {} }))["result"]["watch"]
            .as_u64()
            .unwrap();
    let published = |editor: &DaemonTestClient| -> Vec<Value> {
        editor
            .changes(watch)
            .into_iter()
            .map(|change| change["change"]["agent"].clone())
            .filter(|record| record["reference"]["agent_id"] == agent.id)
            .collect()
    };

    submit(&home, "w1", "/fake mcp restart");
    // The replacement connects within the two seconds; past them the tools still read available.
    std::thread::sleep(secs(3));
    assert_eq!(record()["tools_state"], "available", "{}", record());

    submit(&home, "w1", "/fake exit 0 500");
    assert!(
        wait_until(LOADED_TIMEOUT, || published(&editor)
            .iter()
            .any(|record| record.get("exit").is_some())),
        "{:?}",
        published(&editor)
    );
    let records = published(&editor);
    assert!(
        records.iter().all(|record| record["state"] != "error"),
        "{records:?}"
    );
}

/// Starts the test CLI drawn as Grok Build, whose screen Grok Build's rule reads, as agent `name`,
/// with `env` added to its environment and every other CLI off, and waits until it is idle.
/// Returns the agent's ID.
fn start_drawn_as_grok(home: &TestHome, name: &str, env: &[(&str, &str)]) -> String {
    let clis: facade_scenarios::serde_json::Map<_, _> = facade_drivers::catalog()
        .clis()
        .iter()
        .map(|cli| (cli.name().to_owned(), json!({ "enabled": false })))
        .collect();
    let mut settings = json!({ "clis": clis });
    let mut cli_env = json!({ "FAKECLI_LOOK": "grok", "FAKECLI_GROK_START_MS": "0" });
    for (key, value) in env {
        cli_env[*key] = json!(value);
    }
    settings["clis"]["grok"] = json!({
        "type": "grok", "program": test_binaries().fakecli, "env": cli_env,
    });
    std::fs::create_dir_all(&home.path).unwrap();
    std::fs::write(home.path.join("facade.json"), settings.to_string()).unwrap();
    home.run_facade_ok(&["start", "-d", "--name", name, "grok"]);
    reaches(home, name, "idle")["reference"]["agent_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The records of agent `id` that the agents topic publishes to an editor from now on, each time
/// the returned closure is called.
fn watch_records(home: &TestHome, id: String) -> impl Fn() -> Vec<Value> {
    let mut editor = DaemonTestClient::open(home);
    editor.hello("ide", &[1], json!({}));
    let watch =
        editor.request("watch", json!({ "topic": "agents", "args": {} }))["result"]["watch"]
            .as_u64()
            .unwrap();
    move || {
        editor
            .changes(watch)
            .into_iter()
            .map(|change| change["change"]["agent"].clone())
            .filter(|record| record["reference"]["agent_id"] == id)
            .collect()
    }
}

/// MSG-48: a CLI that clears its screen and exits within two seconds, as Grok Build does on
/// /exit, shows Idle until it ended, never Unknown.
#[test]
fn msg_48_a_cli_that_clears_its_screen_to_exit_shows_no_unknown() {
    let home = TestHome::new("vanish");
    let id = start_drawn_as_grok(&home, "w1", &[]);
    let published = watch_records(&home, id);
    let term = attach(&home, "w1");
    term.send(b"/fake vanish 800\r");
    assert!(
        wait_until(LOADED_TIMEOUT, || published()
            .iter()
            .any(|record| record["state"] == "ended")),
        "{:?}",
        published()
    );
    let records = published();
    assert!(
        records
            .iter()
            .all(|record| record["state"] != "unknown" && record["state"] != "error"),
        "{records:?}"
    );
    assert_eq!(
        records.last().unwrap()["state_detail"],
        json!({ "how": "normal" }),
        "{records:?}"
    );
}

/// MSG-48: a screen that stays unrecognized for more than two seconds after Idle is Unknown, two
/// seconds after it was cleared.
#[test]
fn msg_48_a_screen_unreadable_for_over_two_seconds_is_unknown() {
    let home = TestHome::new("blank");
    // The state is read from the screen: the CLI reports none.
    let id = start_drawn_as_grok(&home, "w1", &[("FAKECLI_STATUS", "0")]);
    let published = watch_records(&home, id);
    let term = attach(&home, "w1");
    let cleared = Instant::now();
    term.send(b"/fake vanish 6000\r");
    let unknown = || {
        published()
            .into_iter()
            .find(|record| record["state"] == "unknown")
    };
    assert!(
        wait_until(secs(5), || unknown().is_some()),
        "{:?}",
        published()
    );
    let held = cleared.elapsed();
    assert!(held >= secs(1) + secs(1) / 2, "Unknown after {held:?}");
    assert_eq!(
        unknown().unwrap()["state_detail"],
        json!({ "reason": "unrecognized" })
    );
    let records = published();
    let first = records
        .iter()
        .position(|record| record["state"] == "unknown")
        .unwrap();
    assert!(
        records[..first]
            .iter()
            .all(|record| record["state"] == "idle"),
        "{records:?}"
    );
}

/// The agent's CLI record once its last input is `text`.
fn said(home: &TestHome, name: &str, text: &str) -> Value {
    let mut agent = Value::Null;
    let reached = wait_until(secs(10), || {
        agent = home.agent_from_watch(name).unwrap_or_default();
        agent["said"]["text"] == text
    });
    assert!(reached, "{name} was not said {text:?}: {agent}");
    agent
}

/// What the fake CLI noted in its `FAKECLI_KEYLOG` file, in time order: `in`, `paste` or `enter`
/// for a read of its input, and `out` for the frame it drew after a read.
fn key_log(file: &std::path::Path) -> Vec<String> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let mut notes: Vec<(u64, String)> = text
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(' ');
            let what = fields.next()?.to_owned();
            Some((fields.next()?.parse().ok()?, what))
        })
        .collect();
    notes.sort();
    notes.into_iter().map(|(_, what)| what).collect()
}

/// The person types into an agent's input in an attached terminal: `keys`, then once the CLI draws
/// `drawn`, Ctrl+C, which clears the fake CLI's input. Returns once its input is empty again.
fn type_then_clear(home: &TestHome, term: &TestTerminal, keys: &[u8], drawn: &str) {
    term.send(keys);
    assert!(
        term.wait_for(secs(5), |text| text.contains(drawn)),
        "{drawn}: {}",
        term.text()
    );
    term.send(b"\x03");
    assert!(
        wait_until(secs(5), || home
            .screen("w1")
            .lines()
            .any(|line| line == "❯")),
        "{}",
        home.screen("w1")
    );
}

/// What the person submits with Enter in an attached terminal is said once the CLI takes it,
/// whether its keys came before the Enter or with it, and drawn late. Alt+Enter and an Enter inside
/// a paste submit nothing, even when the draft is cleared afterwards.
#[test]
fn the_person_s_enter_is_said_once_the_cli_takes_what_it_submits() {
    let home = TestHome::new("personenter");
    // An Enter sent with its keys waits for the CLI to draw them, 150 ms at most. This test is
    // about what is said, so it gives the CLI longer, however slow the machine.
    home.start_facade_with(&[("FACADE_TEST_ENTER_HELD_MS", "10000")]);
    let cli = home.start_named_fake("w1", &[]);
    let term = attach(&home, "w1");
    term.send(b"fix the build");
    assert!(
        term.wait_for(secs(5), |text| text.contains("❯ fix the build")),
        "{}",
        term.text()
    );
    term.send(b"\r");
    let agent = said(&home, "w1", "fix the build");
    assert_eq!(
        (&agent["said"]["from"], agent["said"].get("from_name")),
        (&json!("human"), None)
    );
    // Keys and their Enter in one write, which the CLI draws 300 ms later.
    pause_process(cli.pid);
    term.send(b"ship it\r");
    std::thread::sleep(std::time::Duration::from_millis(300));
    resume_process(cli.pid);
    said(&home, "w1", "ship it");
    type_then_clear(&home, &term, b"alt\x1b\r", "❯ alt");
    type_then_clear(
        &home,
        &term,
        b"draft \x1b[200~a\rb\x1b[201~",
        "❯ draft [Pasted text #1 +1 lines]",
    );
    assert_eq!(
        home.agent_from_watch("w1").unwrap()["said"]["text"],
        "ship it"
    );
}

/// An Enter whose keys the CLI draws only after the Enter's 150 ms hold says the line the CLI draws
/// then, not the draft it showed before those keys, also where the line ends in `\` (MSG-58).
#[test]
fn an_enter_whose_keys_are_drawn_late_says_the_line_drawn_after_it() {
    let home = TestHome::new("lateenter");
    // The CLI draws at most once a second, so keys sent with their Enter usually show only after
    // the Enter's hold. `typed_line.rs` in the daemon replays that order exactly.
    home.start_named_fake("w1", &[("FAKECLI_DRAW_INTERVAL_MS", "1000")]);
    let term = attach(&home, "w1");
    term.send(b"fix ");
    assert!(
        term.wait_for(secs(5), |text| text.contains("❯ fix")),
        "{}",
        term.text()
    );
    term.send(b"the build\r");
    let agent = said(&home, "w1", "fix the build");
    assert_eq!(agent["said"]["from"], "human", "{agent}");
    // The test CLI takes a line that ends in a backslash and empties its box, where real CLIs
    // break the line and keep it there, so the line is said as any other.
    term.send(b"line one\\\r");
    assert!(
        term.wait_for(secs(5), |text| text.contains("> line one\\")),
        "{}",
        term.text()
    );
    let agent = said(&home, "w1", "line one\\");
    assert_eq!(agent["said"]["from"], "human", "{agent}");
}

/// A CLI that draws the keys before an Enter inside a synchronized update has its draft read once
/// it ends the update, as its screen shows the keys only then: the draft is said. Its prompt
/// stands on the second row, as a box on the first is not learned (MSG-61).
#[test]
fn an_enter_s_draft_is_read_once_the_synchronized_update_that_draws_it_ends() {
    let home = TestHome::new("syncenter");
    // The held Enter's bound is long here, so that the draft is read when the update ends, however
    // slow the machine.
    home.start_facade_with(&[("FACADE_TEST_ENTER_HELD_MS", "10000")]);
    let programs = home.project.parent().unwrap().join("bin");
    std::fs::create_dir_all(&programs).unwrap();
    // The test CLI's input, its keys drawn inside a synchronized update that stays open half a
    // second; Enter empties it.
    let script = r#"#!/bin/sh
stty raw -echo
draft=''
printf '\033[2H❯ '
while :; do
	keys=$(dd bs=64 count=1 2>/dev/null)
	case "$keys" in
	*"$(printf '\r')"*) draft=''; printf '\033[2;3H\033[K'; continue ;;
	esac
	draft="$draft$keys"
	# Keep the prompt in place and draw the draft before erasing any cells.
	printf '\033[?2026h\033[2;3H%s\033[K' "$draft"
	sleep 0.5
	printf '\033[?2026l'
done
"#;
    install_script(&programs, "facade-fakecli", script);
    let mut wire = connect(&home);
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        programs.display(),
        SYSTEM_PATH.as_str()
    );
    start_program(&mut wire, &home, "fake", json!([]), "sync", &path);
    let term = attach(&home, "sync");
    assert!(
        term.wait_for(secs(5), |text| text.contains("❯")),
        "{}",
        term.text()
    );
    term.send(b"ship it\r");
    said(&home, "sync", "ship it");
}

/// A long paste that the CLI shows as its placeholder is said as that placeholder, with what was
/// typed around it, as the box shows it (MSG-56).
#[test]
fn a_pasted_text_is_said_as_its_placeholder() {
    let home = TestHome::new("pastesaid");
    let cli = home.start_named_fake("w1", &[]);
    let term = attach(&home, "w1");
    term.send(b"look at \x1b[200~first line\rsecond line\x1b[201~");
    assert!(
        term.wait_for(secs(5), |text| text
            .contains("❯ look at [Pasted text #1 +1 lines]")),
        "{}",
        term.text()
    );
    term.send(b"\r");
    said(&home, "w1", "look at [Pasted text #1 +1 lines]");
    // A second Enter before the CLI takes the line goes on over the same line and its paste.
    term.send(b"then \x1b[200~third line\rfourth line\x1b[201~");
    assert!(
        term.wait_for(secs(5), |text| text
            .contains("❯ then [Pasted text #2 +1 lines]")),
        "{}",
        term.text()
    );
    pause_process(cli.pid);
    term.send(b"\r\r");
    std::thread::sleep(std::time::Duration::from_millis(650));
    resume_process(cli.pid);
    said(&home, "w1", "then [Pasted text #2 +1 lines]");
}

/// A line the CLI did not take, which the person pastes into again and enters, is said as the box
/// shows it, with each paste's placeholder where it went (MSG-58). Cleared, with a new paste of the
/// same size: with the Enter sent once the CLI drew the new line, and with its keys, which the CLI
/// usually draws only after the Enter's hold. And with a paste of the same size after the line. An
/// Enter after keys the CLI drew comes at least 6 seconds after the CLI got the first, past the 4
/// seconds in which a frame can say the first Enter's line, as a person's does.
#[test]
fn a_line_pasted_into_again_is_said_with_each_paste_where_it_went() {
    const NEW: &[u8] = b"\x03then \x1b[200~third line\rfourth line\x1b[201~";
    const MORE: &[u8] = b" and \x1b[200~third line\rfourth line\x1b[201~";
    let runs: [(&[u8], bool, &str, &str); 3] = [
        (
            NEW,
            false,
            "❯ then [Pasted text #2 +1 lines]",
            "then [Pasted text #2 +1 lines]",
        ),
        (NEW, true, "", "then [Pasted text #2 +1 lines]"),
        (
            MORE,
            false,
            "❯ [Pasted text #1 +1 lines] and [Pasted text #2 +1 lines]",
            "[Pasted text #1 +1 lines] and [Pasted text #2 +1 lines]",
        ),
    ];
    for (keys_sent, with_enter, drawn, line) in runs {
        let home = TestHome::new("pastedagain");
        let keys = home.folder().join("key-log");
        home.start_named_fake(
            "w1",
            &[
                ("FAKECLI_IGNORE_FIRST_ENTER", "1"),
                ("FAKECLI_DRAW_INTERVAL_MS", "1000"),
                ("FAKECLI_KEYLOG", keys.to_str().unwrap()),
            ],
        );
        let term = attach(&home, "w1");
        term.send(b"\x1b[200~first line\rsecond line\x1b[201~");
        assert!(
            term.wait_for(secs(5), |text| text.contains("❯ [Pasted text #1 +1 lines]")),
            "{}",
            term.text()
        );
        term.send(b"\r");
        // The CLI ignores the Enter and draws again. Keys sent then usually reach it well before
        // it can draw them.
        assert!(
            wait_until(secs(5), || key_log(&keys)
                .ends_with(&["enter".into(), "out".into()])),
            "{:?}",
            key_log(&keys)
        );
        let ignored = Instant::now();
        if with_enter {
            term.send(&[keys_sent, b"\r"].concat());
        } else {
            term.send(keys_sent);
            assert!(
                term.wait_for(secs(5), |text| text.contains(drawn)),
                "{}",
                term.text()
            );
            std::thread::sleep((ignored + secs(6)).saturating_duration_since(Instant::now()));
            term.send(b"\r");
        }
        said(&home, "w1", line);
    }
}

/// A line the person clears is not said, nor what they pasted into it (MSG-58). Ctrl+C or
/// Backspace after an Enter the CLI did not take ends that line, and the input they empty says
/// nothing. Ctrl+C before an Enter takes what was pasted before it out of that Enter's line. Grok
/// Build shows each paste of five lines the same way, and a new one with text typed after it is
/// said as the box shows it, also when Ctrl+C, the paste and the text come at once and the CLI
/// draws no empty input between them.
#[test]
fn a_line_the_person_clears_is_not_said_nor_its_paste() {
    const FIRST: &[u8] = b"\x1b[200~a1\ra2\ra3\ra4\ra5\x1b[201~";
    const NEW: &[u8] = b"\x1b[200~b1\rb2\rb3\rb4\rb5\x1b[201~ explain";
    // Whether the person enters the first paste, which the CLI ignores; the key that clears it;
    // and whether the new paste comes with that key.
    let runs: [(bool, &[u8], bool); 4] = [
        (true, b"\x03", false),
        (true, b"\x7f", false),
        (true, b"\x03", true),
        (false, b"\x03", false),
    ];
    for (entered, clear, at_once) in runs {
        let home = TestHome::new("clearedline");
        let keys = home.folder().join("grok-keys");
        std::fs::write(&keys, []).unwrap();
        let mut env = vec![("FAKECLI_KEYS", keys.to_str().unwrap())];
        if entered {
            env.push(("FAKECLI_IGNORE_FIRST_ENTER", "1"));
        }
        start_drawn_as_grok(&home, "g1", &env);
        let term = attach(&home, "g1");
        term.send(FIRST);
        assert!(
            term.wait_for(secs(5), |text| text.contains("❯ [Pasted: 5 lines]")),
            "{}",
            term.text()
        );
        if entered {
            term.send(b"\r");
            // The CLI has read the Enter, which it ignores.
            let read = || std::fs::read(&keys).unwrap_or_default();
            assert!(
                wait_until(secs(5), || read().ends_with(b"\r")),
                "{:?}",
                String::from_utf8_lossy(&read())
            );
        }
        if at_once {
            term.send(&[clear, NEW].concat());
        } else {
            term.send(clear);
            assert!(
                term.wait_for(secs(5), |text| !text.contains("[Pasted: 5 lines]")),
                "{}",
                term.text()
            );
            let said = || home.agent_from_watch("g1").unwrap()["said"].clone();
            assert!(!wait_until(secs(2), || !said().is_null()), "{}", said());
            term.send(NEW);
        }
        assert!(
            term.wait_for(secs(5), |text| text.contains("❯ [Pasted: 5 lines] explain")),
            "{}",
            term.text()
        );
        term.send(b"\r");
        said(&home, "g1", "[Pasted: 5 lines] explain");
    }
}

/// Two long pastes before one Enter are said as their placeholders, in order, as the box shows
/// them, and the next Enter's paste as its own (MSG-56).
#[test]
fn two_pasted_texts_before_one_enter_are_said_as_their_placeholders() {
    let home = TestHome::new("pastestwo");
    home.start_named_fake("w1", &[]);
    let term = attach(&home, "w1");
    term.send(
        b"look at \x1b[200~first line\rsecond line\x1b[201~ and \x1b[200~third line\rfourth \
          line\x1b[201~",
    );
    let shown = "❯ look at [Pasted text #1 +1 lines] and [Pasted text #2 +1 lines]";
    assert!(
        term.wait_for(secs(5), |text| text.contains(shown)),
        "{}",
        term.text()
    );
    term.send(b"\r");
    said(
        &home,
        "w1",
        "look at [Pasted text #1 +1 lines] and [Pasted text #2 +1 lines]",
    );
    // The next Enter's line is its own paste, though the ones before were of its size.
    term.send(b"\x1b[200~fifth line\rsixth line\x1b[201~");
    assert!(
        term.wait_for(secs(5), |text| text.contains("❯ [Pasted text #3 +1 lines]")),
        "{}",
        term.text()
    );
    term.send(b"\r");
    said(&home, "w1", "[Pasted text #3 +1 lines]");
}

/// Once the CLI has drawn an empty composer after Enter, a subsequent question keeps the
/// submitted draft as what was said.
// Its stand-in is a sh script that reads keys, which MSYS sh under a pseudo console does not get.
#[cfg(unix)]
#[test]
fn an_enter_the_cli_answers_with_a_question_is_said() {
    let home = TestHome::new("enterquestion");
    let programs = home.project.parent().unwrap().join("bin");
    std::fs::create_dir_all(&programs).unwrap();
    // Enter draws a complete empty composer, then the CLI replaces it with its question.
    let script = r#"#!/bin/sh
stty raw -echo
draw() {
	printf '\033[2J\033[H  Muse Code 1.4.14\r\n\r\nRULE\r\n❯ %s\r\nRULE\r\n  model · effort · folder' "$1"
	printf '\033[4;%dH' $((3 + ${#1}))
}
draft=''
draw ''
while :; do
	c=$(dd bs=1 count=1 2>/dev/null)
	[ "$c" = "$(printf '\r')" ] && break
	draft="$draft$c"
	draw "$draft"
done
printf '\033[?2026h'
draw ''
printf '\033[?2026l'
printf '\033[2J\033[H  Muse Code 1.4.14\r\n\r\nWhich one?\r\n⟩ 1  Yes\r\n  2  No\r\n'
exec sleep 600
"#.replace("RULE", &"─".repeat(80));
    install_script(&programs, "muse", &script);
    let mut wire = connect(&home);
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        programs.display(),
        SYSTEM_PATH.as_str()
    );
    start_program(&mut wire, &home, "muse", json!([]), "muse", &path);
    let term = attach(&home, "muse");
    term.send(b"ship it");
    assert!(
        term.wait_for(secs(5), |text| text.contains("❯ ship it")),
        "{}",
        term.text()
    );
    term.send(b"\r");
    assert!(
        term.wait_for(secs(5), |text| text.contains("⟩ 1  Yes")),
        "{}",
        term.text()
    );
    said(&home, "muse", "ship it");
}

/// An Enter the CLI does not take, its draft still there when the time to take it ends, says
/// nothing.
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "uses the test markers of debug builds"
)]
fn an_enter_the_cli_does_not_take_says_nothing() {
    let home = TestHome::new("untaken");
    home.start_facade_with(&[("FACADE_TEST_GATES", "submission-untaken")]);
    home.start_named_fake("w1", &[("FAKECLI_IGNORE_ENTER", "1")]);
    let term = attach(&home, "w1");
    term.send(b"kept");
    assert!(
        term.wait_for(secs(5), |text| text.contains("❯ kept")),
        "{}",
        term.text()
    );
    // Sent once its draft shows, the Enter's submission is followed to its end. Sent with the text,
    // it waits for the CLI to draw it for 150 ms at most, and under load its draft then goes unread.
    term.send(b"\r");
    home.wait_for_gate("submission-untaken");
    assert!(home.agent_from_watch("w1").unwrap().get("said").is_none());
}

/// Text an agent types with Enter, and a message it sends, through Facade Framework's tools, are said by that
/// agent, also right after the person pressed Enter on an empty input. A `facade` command acts for
/// no agent, also in an agent's terminal: what it types or sends is said by the command line.
#[test]
fn what_an_agent_types_or_sends_is_said_by_that_agent() {
    let home = TestHome::new("saidby");
    let ada = home.start_named_fake("ada", &[]);
    let bob = home.start_named_fake("bob", &[]);
    let mut tools = McpTestClient::open(&home, &ada.id);
    // The person's Enter on Bob's empty input, after the terminal reported its focus, which the CLI
    // reads only after the Enter's hold.
    let term = attach(&home, "bob");
    pause_process(bob.pid);
    term.send(b"\x1b[I\r");
    std::thread::sleep(std::time::Duration::from_millis(500));
    resume_process(bob.pid);
    std::thread::sleep(std::time::Duration::from_millis(300));
    let typed = tools.call(
        "type_text",
        json!({ "agent": "bob", "text": "from ada", "enter": true }),
    );
    assert_eq!(typed["status"], "success", "{typed}");
    std::thread::sleep(std::time::Duration::from_millis(400));
    let typed = said(&home, "bob", "from ada");
    assert_eq!(
        (&typed["said"]["from"], &typed["said"]["from_name"]),
        (&json!(ada.id), &json!("ada"))
    );
    let sent = tools.call(
        "send_message",
        json!({
            "to": "bob", "text": "run the tests",
        }),
    );
    assert_eq!(sent["status"], "success", "{sent}");
    let sent = said(&home, "bob", "run the tests");
    assert_eq!(
        (&sent["said"]["from"], &sent["said"]["from_name"]),
        (&json!(ada.id), &json!("ada"))
    );
    let in_ada_s_terminal = |args: &[&str]| {
        let output = home
            .command(&test_binaries().facade)
            .args(args)
            .env("FACADE_AGENT", &ada.id)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {}", stderr(&output));
    };
    for (args, text) in [
        (
            ["type", "bob", "typed in a terminal", "--enter"].as_slice(),
            "typed in a terminal",
        ),
        (["send", "bob", "hello", "-w"].as_slice(), "hello"),
    ] {
        in_ada_s_terminal(args);
        let said = said(&home, "bob", text);
        assert_eq!(
            (&said["said"]["from"], said["said"].get("from_name")),
            (&json!("command_line"), None),
            "{text}"
        );
    }
}

/// A line the person entered that the CLI did not take is not said once an agent typed text and
/// entered it: the frame that shows the agent's text taken does not say the person's line (MSG-58).
#[test]
fn a_line_the_cli_did_not_take_is_not_said_after_what_an_agent_typed() {
    let home = TestHome::new("untakentyped");
    let keys = home.folder().join("bob-keys");
    std::fs::write(&keys, []).unwrap();
    let ada = home.start_named_fake("ada", &[]);
    home.start_named_fake(
        "bob",
        &[
            ("FAKECLI_IGNORE_FIRST_ENTER", "1"),
            ("FAKECLI_KEYS", keys.to_str().unwrap()),
        ],
    );
    let mut tools = McpTestClient::open(&home, &ada.id);
    let term = attach(&home, "bob");
    term.send(b"kept");
    assert!(
        term.wait_for(secs(5), |text| text.contains("❯ kept")),
        "{}",
        term.text()
    );
    term.send(b"\r");
    // The CLI has read the person's Enter, which it ignores, before Ada types.
    let read = || std::fs::read(&keys).unwrap_or_default();
    assert!(
        wait_until(secs(5), || read().windows(5).any(|keys| keys == b"kept\r")),
        "{:?}",
        String::from_utf8_lossy(&read())
    );
    let typed = tools.call(
        "type_text",
        json!({ "agent": "bob", "text": "from ada", "enter": true }),
    );
    assert_eq!(typed["status"], "success", "{typed}");
    said(&home, "bob", "from ada");
    assert!(
        wait_until(secs(5), || home
            .screen("bob")
            .lines()
            .any(|line| line == "❯")),
        "{}",
        home.screen("bob")
    );
    let last = || home.agent_from_watch("bob").unwrap()["said"].clone();
    assert!(
        !wait_until(secs(2), || last()["text"] != "from ada"),
        "{}",
        last()
    );
    assert_eq!(last()["from"], json!(ada.id), "{}", last());
}

/// An agent whose daemon ends while it stops it, before the exit is saved, is listed as ended by
/// the next daemon: the keeper let go of the CLI as it ended, so its terminal closed (the accepted
/// degrade).
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "uses the test pause hook of debug builds"
)]
fn an_agent_stopped_while_its_daemon_failed_is_listed_as_ended() {
    let home = TestHome::new("stoppedlost");
    let marker = home.path.join("framework/paused-at-before-exit-commit");
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    std::fs::write(&marker, "").unwrap();
    home.start_facade_with(&[("FACADE_TEST_PAUSE_AT", "before-exit-commit")]);
    reporting(&home, "w1", &[]);
    std::fs::remove_file(&marker).unwrap();
    let daemon = home.lock_record("daemon").unwrap().0;
    let mut wire = connect(&home);
    wire.send(
        "call",
        json!({ "op": "agent.stop", "args": { "selection": { "kind": "targets", "targets": ["w1"] } } }),
    );
    assert!(
        wait_until(secs(10), || stopped(daemon)),
        "the daemon did not stop before saving the exit"
    );
    kill_process(daemon);
    // With no CLI left to hold, the keeper may end with the daemon: the next client starts Facade Framework.
    drop(connect(&home));
    reaches(&home, "w1", "ended");
}

/// OpenCode reports a turn whose model call failed as a turn that ended, and draws the error on its
/// screen: the agent shows the error, in OpenCode's words.
#[test]
fn opencode_s_failed_model_call_is_an_error() {
    let home = TestHome::new("opencodeerror");
    let programs = home.project.parent().unwrap().join("bin");
    std::fs::create_dir_all(&programs).unwrap();
    let turn = " • New session\\r\\n\\r\\n  ┃\\r\\n  ┃  say hi\\r\\n  ┃\\r\\n\\r\\n     Error: \
                stand-in model: recorded, not answered\\r\\n\\r\\n     Build · m1 · \
                113ms\\r\\n\\r\\n  ┃\\r\\n  ┃  Build · m1 Stand-in\\r\\n  \
                ╹▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀\\r\\n  /work/probe  ctrl+p commands";
    let script = format!(
        "#!/bin/sh\nprintf '\\033]7501;state=working\\007'\nsleep 1\nprintf \
         '\\033[2J\\033[H{turn}\\033]7501;state=done\\007'\nexec sleep 600\n"
    );
    install_script(&programs, "opencode", &script);
    let mut wire = connect(&home);
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        programs.display(),
        SYSTEM_PATH.as_str()
    );
    start_program(&mut wire, &home, "opencode", json!([]), "opencode", &path);
    let agent = reaches(&home, "opencode", "error");
    assert_eq!(
        agent["state_detail"]["text"], "stand-in model: recorded, not answered",
        "{agent}"
    );
}

/// Turns YOLO off in Facade Framework's settings file, `facade.json`, for the launches after it: the
/// questions their CLIs ask on their screens, Claude Code's trust question among them, are then the
/// person's to answer.
fn yolo_off(home: &TestHome) {
    std::fs::create_dir_all(&home.path).unwrap();
    std::fs::write(home.path.join("facade.json"), r#"{"yolo": false}"#).unwrap();
}

/// A question of the CLI's own on its screen, in place of its input, waits for the person, also
/// while the CLI starts and its tools have not connected: Claude Code's trust question, behind a
/// hidden cursor, in a run with YOLO off.
#[test]
fn a_question_on_the_screen_waits_for_the_person_while_the_cli_starts() {
    let home = TestHome::new("trustquestion");
    yolo_off(&home);
    let programs = home.project.parent().unwrap().join("bin");
    std::fs::create_dir_all(&programs).unwrap();
    let question = " Accessing workspace:\\r\\n\\r\\n /work/probe\\r\\n\\r\\n Quick safety check: \
                    Is this a project you created or one you trust?\\r\\n\\r\\n ❯ No, exit\\r\\n   \
                    Yes, I trust this folder\\r\\n\\r\\n Enter to confirm · Esc to cancel";
    let script = format!(
        "#!/bin/sh\nprintf '\\033[2J\\033[H{question}\\033[?25l\\033[7;2H'\nexec sleep 600\n"
    );
    install_script(&programs, "claude", &script);
    let mut wire = connect(&home);
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        programs.display(),
        SYSTEM_PATH.as_str()
    );
    start_program(&mut wire, &home, "claude", json!([]), "claude", &path);
    let agent = reaches(&home, "claude", "waiting_for_you");
    assert_eq!(
        (
            agent["state_detail"]["kind"].as_str(),
            agent["tools_state"].as_str()
        ),
        (Some("unknown"), Some("connecting")),
        "{agent}"
    );
}

/// An Enter that answers a question the CLI shows, Claude Code's trust question here in a run with
/// YOLO off, asks it for nothing: its start-up work after the answer is no turn, and it goes on
/// starting, its tools not yet connected. An Enter once the question went asks it.
#[test]
fn an_enter_that_answers_the_cli_s_question_asks_for_nothing() {
    let home = TestHome::new("answered");
    yolo_off(&home);
    let programs = home.project.parent().unwrap().join("bin");
    std::fs::create_dir_all(&programs).unwrap();
    let question = " Accessing workspace:\\r\\n\\r\\n /work/probe\\r\\n\\r\\n Quick safety check: \
                    Is this a project you created or one you trust?\\r\\n\\r\\n ❯ No, exit\\r\\n   \
                    Yes, I trust this folder\\r\\n\\r\\n Enter to confirm · Esc to cancel";
    let work = "printf '\\033]7501;state=working\\033\\\\'\nsleep 1\nprintf \
                '\\033]7501;state=idle\\033\\\\'";
    let script = format!(
        "#!/bin/sh\nprintf '\\033[2J\\033[H{question}\\033[?25l\\033[7;2H'\nread answer\nprintf \
         '\\033[2J\\033[H\\033[?25h'\n{work}\nread line\n{work}\nexec sleep 600\n"
    );
    install_script(&programs, "claude", &script);
    let mut wire = connect(&home);
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        programs.display(),
        SYSTEM_PATH.as_str()
    );
    start_program(&mut wire, &home, "claude", json!([]), "claude", &path);
    reaches(&home, "claude", "waiting_for_you");
    home.run_facade_ok(&["type", "claude", "--key", "Enter"]);
    reaches(&home, "claude", "working");
    reaches(&home, "claude", "starting");
    home.run_facade_ok(&["type", "claude", "--key", "Enter"]);
    reaches(&home, "claude", "just_done");
}

/// Muse Code's screen shows what it does: working while it starts. That work is no turn, also with
/// words after its name, which are the CLI's own: once it rests, each run reads starting again,
/// never just done, as Muse Code is given Facade Framework's tools, which this script never connects.
#[test]
fn muse_code_s_screen_shows_what_it_does() {
    let home = TestHome::new("musescreen");
    let programs = home.project.parent().unwrap().join("bin");
    std::fs::create_dir_all(&programs).unwrap();
    let frame = "────────\\r\\n❯ \\r\\n────────\\r\\n  model · effort · folder";
    let script = format!(
        "#!/bin/sh\nprintf '\\033[2J\\033[H◈ Thinking (3s · esc to interrupt)\\r\\n{frame}'\nsleep \
         3\nprintf '\\033[2J\\033[H  Muse Code 1.4.14\\r\\n\\r\\n{frame}'\nexec sleep 600\n"
    );
    install_script(&programs, "muse", &script);
    let mut wire = connect(&home);
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        programs.display(),
        SYSTEM_PATH.as_str()
    );
    for (name, args) in [("muse", json!([])), ("words", json!(["hello"]))] {
        start_program(&mut wire, &home, "muse", args, name, &path);
    }
    reaches(&home, "muse", "working");
    reaches(&home, "words", "working");
    for name in ["muse", "words"] {
        let agent = reaches(&home, name, "starting");
        assert_eq!(agent["tools_state"], "connecting", "no turn: {agent}");
    }
}

/// Work a CLI does before it is asked to do anything is no turn, also after it first rested, as
/// Codex 0.167.0 works on after its first idle when it starts slowly. An Enter typed through
/// Facade Framework, alone, asks it to do something.
#[test]
fn work_no_one_asked_for_is_no_turn() {
    let home = TestHome::new("unasked");
    let programs = home.project.parent().unwrap().join("bin");
    std::fs::create_dir_all(&programs).unwrap();
    let script = "#!/bin/sh\nr() { printf '\\033]7501;state=%s\\033\\\\' \"$1\"; }\nr idle\n\
                  sleep 1\nr working\nsleep 1\nr idle\nread line\nr working\nsleep 1\nr idle\n\
                  exec sleep 600\n";
    // A program of the test's settings: a custom program runs without a rule.
    let starter = install_script(&programs, "starter", script);
    home.add_custom_cli("starter", &starter);
    let mut wire = connect(&home);
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        programs.display(),
        SYSTEM_PATH.as_str()
    );
    start_program(&mut wire, &home, "starter", json!([]), "starter", &path);
    reaches(&home, "starter", "working");
    reaches(&home, "starter", "idle");
    home.run_facade_ok(&["type", "starter", "--key", "Enter"]);
    reaches(&home, "starter", "just_done");
}

/// A child waiting on permission for 30 seconds is reported once with the tools to respond.
#[test]
fn a_child_waiting_for_30_seconds_is_reported_once_with_actions() {
    let home = TestHome::new("waitingtold");
    // The agents boss starts report their status as boss does: they get boss's environment.
    let boss = home.start_named_fake("boss", &[("FAKECLI_STATUS", "1")]);
    let cwd = home.agent_from_watch("boss").unwrap()["cwd"].clone();
    let mut server = McpTestClient::open(&home, &boss.id);
    let started = server.call(
        "start_agent",
        json!({ "name": "child", "cli": "fake", "folder": cwd }),
    );
    assert_eq!(started["status"], "success", "{started}");
    // Facade Framework names an agent by its address, such as `a2@host`.
    let child = home.agent_from_watch("child").unwrap()["address"]
        .as_str()
        .unwrap()
        .to_string();
    reaches(&home, "child", "idle");
    let since = Instant::now();
    submit(&home, "child", "/fake block permission Run npm test?");
    reaches(&home, "child", "waiting_for_you");
    let told = || -> Vec<String> {
        home.submitted_messages()
            .into_iter()
            .filter(|text| text.starts_with("🔔") && text.contains(&format!("({child})")))
            .collect()
    };
    assert!(
        wait_until(secs(40), || !told().is_empty()),
        "boss was not told: {:?}",
        home.submitted_messages()
    );
    assert!(
        since.elapsed() >= secs(30),
        "reported too soon: {:?}",
        told()
    );
    assert!(told()[0].contains("permission"), "{:?}", told());
    assert!(told()[0].contains("read_screen"), "{:?}", told());
    assert!(
        told()[0].contains("press_keys") || told()[0].contains("type_text"),
        "{:?}",
        told()
    );
    assert!(!wait_until(secs(31), || told().len() > 1), "{:?}", told());
}
