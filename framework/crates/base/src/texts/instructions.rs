//! Facade's MCP instructions for a Guest or a known managed run.

use crate::model::terminal::display_name;

// MSG-11, MCP-2, MCP-11: Codex shows only the first line, cut at 250 characters, when it defers the
// tool group, so that line holds the whole reply rule.
const MANAGED: &str = r#"Facade Framework: reply to a 📨 whose sender shows an address in parentheses, like (a3@pc), only with send_message(to=<address>, reply_to=its message number); with no address, reply in your terminal. After sending, end your turn.
Omit reply_to to start a new conversation.
🔔 is a notice, not a message to answer. It reports delivery failure or that an agent you started needs input, is in Error, or ended. For an ended agent, assess its work instead of waiting for another reply.
send_message returns when queued, not when delivered; start_agent returns at launch. When you need a reply, end your turn; incoming messages resume the same task. Track required replies; do not complete the task while any are pending.
Do not wait within a turn in any way, such as rereading your inbox, listing agents, rereading a screen, sleeping, or setting a timer. If tool search is available, load the Facade Framework tools you need in one search."#;

/// MCP-2, MCP-12: The instructions for a Guest at initialization.
pub fn for_connection() -> String {
    r#"You are a Facade Guest. Nothing is typed into your input: read_messages is the only way you receive replies and messages.
Call read_messages({"timeout_seconds":30}) to wait. Repeat until required replies arrive. Reply with send_message(to=<row.from>, reply_to=<row.id>, text=<reply>).
Your first tool call creates this connection's address and inbox. Calls through a managed agent's server follow the managed instructions instead.
send_message returns when queued, not when delivered. Unread messages are withdrawn after about 30 seconds; notices remain. If a reply is delayed, use read_screen to inspect the agent.
If tool search is available, load the Facade Framework tools you need in one search."#
        .to_owned()
}

/// The known facts of a managed run that its instructions give.
pub struct ManagedRun<'a> {
    /// The agent's working folder.
    pub folder: &'a str,
    /// The name of the agent's machine.
    pub machine: &'a str,
    /// The agent or person who started this agent, if known.
    pub creator: Option<Creator<'a>>,
    /// Whether YOLO is on for the agent.
    pub yolo: bool,
}

/// Who started the managed agent, when known.
pub enum Creator<'a> {
    /// Another agent.
    Agent {
        /// The address of the agent that started this one.
        address: &'a str,
        /// The name of the agent that started this one, if known.
        name: Option<&'a str>,
    },
    /// A person using the Shell.
    CommandLine,
    /// A person using VS Code.
    VsCode,
}

/// The instructions for a managed agent whose current run is known.
pub fn for_managed(address: &str, run: &ManagedRun<'_>) -> String {
    let reach = if run.yolo {
        "YOLO is on: you can reach agents on all reachable machines."
    } else {
        "YOLO is off: you can reach only your start chain: its first agent and every agent started under it."
    };
    let creator = match &run.creator {
        Some(Creator::Agent {
            address,
            name: Some(name),
        }) => format!(" by {} ({address})", display_name(name)),
        Some(Creator::Agent {
            address,
            name: None,
        }) => format!(" by {address}"),
        Some(Creator::CommandLine) => " from the command line".into(),
        Some(Creator::VsCode) => " from VS Code".into(),
        None => String::new(),
    };
    format!(
        "{MANAGED}\n{reach} Your address is {address}. You were started{creator} in {} on {}.",
        run.folder, run.machine
    )
}

/// Names the tools in the standard managed instructions using this MCP server's native prefix.
pub fn qualify_managed_tools(instructions: &str, prefix: &str) -> String {
    let Some(facts) = instructions.strip_prefix(MANAGED) else {
        return instructions.to_owned();
    };
    let qualified = ["send_message", "read_messages", "start_agent"]
        .into_iter()
        .fold(MANAGED.to_owned(), |text, tool| {
            text.replace(tool, &format!("{prefix}{tool}"))
        });
    qualified + facts
}

#[cfg(test)]
mod tests {
    use super::*;

    /// MCP-2: Codex shows only the first line, at most 250 characters, before it loads the tools.
    #[test]
    fn the_first_line_gives_codex_the_whole_reply_rule() {
        let first = MANAGED.lines().next().unwrap();
        assert!(first.chars().count() <= 250, "{first}");
        for rule in [
            "reply to a 📨 whose sender shows an address in parentheses, like (a3@pc), only with send_message(to=<address>, reply_to=its message number)",
            "with no address, reply in your terminal",
            "After sending, end your turn.",
        ] {
            assert!(first.contains(rule), "{rule}");
        }
    }

    /// MCP-2, MCP-12: The Guest learns to use its inbox both to wait for replies and to answer.
    #[test]
    fn the_guest_instructions_give_both_inbox_flows() {
        let guest = for_connection();
        let mut lines = guest.lines();
        assert!(
            lines
                .next()
                .unwrap()
                .contains("only way you receive replies and messages")
        );
        let flows = lines.next().unwrap();
        assert!(flows.contains(
            r#"Call read_messages({"timeout_seconds":30}) to wait. Repeat until required replies arrive."#
        ));
        assert!(
            flows.contains(
                "Reply with send_message(to=<row.from>, reply_to=<row.id>, text=<reply>)."
            )
        );
    }

    #[test]
    fn qualifying_managed_tools_keeps_run_facts_verbatim() {
        let instructions = format!("{MANAGED}\nThe working directory is /tmp/send_message.");
        let text = qualify_managed_tools(&instructions, "mcp__facade_managed__");
        assert!(text.contains(
            "mcp__facade_managed__send_message(to=<address>, reply_to=its message number)"
        ));
        assert!(text.contains("mcp__facade_managed__start_agent"));
        assert!(text.ends_with("The working directory is /tmp/send_message."));
    }

    /// The last line gives the agent's address, creator, folder and machine.
    #[test]
    fn the_instructions_say_where_the_agent_works_and_who_started_it_where_that_is_known() {
        for (creator, expected) in [
            (
                Some(Creator::Agent {
                    address: "a1@devbox",
                    name: Some("Nova"),
                }),
                "You were started by Nova (a1@devbox) in /work/app on devbox.",
            ),
            (
                Some(Creator::Agent {
                    address: "a1@devbox",
                    name: None,
                }),
                "You were started by a1@devbox in /work/app on devbox.",
            ),
            (
                Some(Creator::CommandLine),
                "You were started from the command line in /work/app on devbox.",
            ),
            (
                Some(Creator::VsCode),
                "You were started from VS Code in /work/app on devbox.",
            ),
            (None, "You were started in /work/app on devbox."),
        ] {
            let text = for_managed(
                "a3@devbox",
                &ManagedRun {
                    folder: "/work/app",
                    machine: "devbox",
                    creator,
                    yolo: true,
                },
            );
            assert_eq!(
                text.lines().last().unwrap(),
                format!(
                    "YOLO is on: you can reach agents on all reachable machines. \
                     Your address is a3@devbox. {expected}"
                )
            );
        }
    }

    /// The instructions say what the agent's tools reach, which its run's YOLO decides.
    #[test]
    fn the_instructions_say_what_the_run_s_yolo_reaches() {
        let mut run = ManagedRun {
            folder: "/work/app",
            machine: "devbox",
            creator: None,
            yolo: true,
        };
        assert!(
            for_managed("a3@devbox", &run)
                .lines()
                .last()
                .unwrap()
                .starts_with("YOLO is on: you can reach agents on all reachable machines.")
        );
        run.yolo = false;
        assert!(
            for_managed("a3@devbox", &run)
                .lines()
                .last()
                .unwrap()
                .starts_with(
                    "YOLO is off: you can reach only your start chain: \
                     its first agent and every agent started under it."
                )
        );
    }

    /// The managed instructions explain what the bell reports.
    #[test]
    fn the_instructions_say_a_bell_is_a_facade_notice() {
        let run = ManagedRun {
            folder: "/work/app",
            machine: "devbox",
            creator: None,
            yolo: false,
        };
        assert_eq!(
            for_managed("a3@devbox", &run).lines().nth(2),
            Some(
                "🔔 is a notice, not a message to answer. It reports delivery failure or that an agent you started needs input, is in Error, or ended. For an ended agent, assess its work instead of waiting for another reply."
            )
        );
    }
}
