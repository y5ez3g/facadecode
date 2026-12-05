//! MCP-2, MCP-3: The MCP text must fit the clients' model-context limits.

use facade_base::{instructions, tools};
use serde_json::Value;

#[test]
fn model_texts_fit_client_limits() {
    let definitions: Vec<Value> = serde_json::from_str(tools::DEFINITIONS).unwrap();
    for tool in definitions {
        let name = tool["name"].as_str().unwrap();
        let description = tool["description"].as_str().unwrap();
        let first_line = description.lines().next().unwrap();
        assert!(
            first_line.encode_utf16().count() <= 120,
            "{name}'s first line exceeds 120 UTF-16 units"
        );
        assert!(
            description.len() <= 1000,
            "{name}'s description exceeds 1,000 UTF-8 bytes"
        );
    }

    let guest = instructions::for_connection();
    assert!(
        guest.len() <= 1000,
        "the Guest instructions exceed 1,000 UTF-8 bytes"
    );
    let mut guest_lines = guest.lines();
    let first = guest_lines.next().unwrap();
    assert!(first.chars().count() <= 250);
    assert!(first.contains("read_messages"));
    assert!(guest_lines.next().unwrap().contains("timeout_seconds"));

    let machine = "m🧭".repeat(3000);
    let address = format!("a3@{machine}");
    let folder = format!("/{}", "p🧭".repeat(3000));
    for (yolo, reach) in [
        (
            true,
            "YOLO is on: you can reach agents on all reachable machines.",
        ),
        (
            false,
            "YOLO is off: you can reach only your start chain: its first agent and every agent started under it.",
        ),
    ] {
        let short = instructions::for_managed(
            "a3@devbox",
            &instructions::ManagedRun {
                folder: "/work",
                machine: "devbox",
                creator: Some(instructions::Creator::CommandLine),
                yolo,
            },
        );
        let (fixed, _) = short.rsplit_once('\n').unwrap();
        // MCP-2: Keep the complete deferred first line even with native tool-name prefixes.
        for prefix in ["", "mcp__facade__", "mcp__facade_managed__"] {
            let qualified = instructions::qualify_managed_tools(&short, prefix);
            let first = qualified.lines().next().unwrap();
            assert!(first.chars().count() <= 250, "{prefix}: {first}");
            assert!(first.contains(&format!(
                "{prefix}send_message(to=<address>, reply_to=<message number>, text=<reply>)"
            )));
            assert!(first.contains("no address → reply in your terminal"));
            assert!(first.ends_with("To wait for replies, end your turn."));
        }

        let long = instructions::for_managed(
            &address,
            &instructions::ManagedRun {
                folder: &folder,
                machine: &machine,
                creator: Some(instructions::Creator::Agent {
                    address: &format!("a1@{machine}"),
                    name: Some(&"Nova🧭".repeat(3000)),
                }),
                yolo,
            },
        );
        assert!(long.encode_utf16().count() > 4096);
        let visible = String::from_utf16_lossy(&long.encode_utf16().take(4096).collect::<Vec<_>>());
        assert!(
            visible.starts_with(&format!("{fixed}\n{reach}")),
            "all fixed instructions and the full reach sentence must fit in 4,096 UTF-16 units with YOLO {yolo}"
        );
    }
}
