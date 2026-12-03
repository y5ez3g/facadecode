//! Facade's MCP instructions for a Guest or a known managed run.

use crate::model::terminal::display_name;

// MSG-11, MCP-2, MCP-11, MCP-12: Codex shows the first line when it defers the tool group.
const MANAGED: &str = r#"Facade managed agent. To answer a 📨 message whose sender shows an address in parentheses, call send_message(to=that address, reply_to=its message number, text=your answer): only send_message reaches the sender.
A 📨 from plain "command line", with no address, is answered in your terminal.
A 🔔 line is a Facade notice: use it for your task and never reply to it. It says a delivery failed, or that an agent you started needs input, is in Error, or ended. An ended agent sends no more replies; judge its result from its work.
To start a conversation, call send_message without reply_to. When you have sent a message or started an agent and need the answer, end your turn: replies arrive as input and resume the same task. Do not call read_messages to wait. Keep track of the replies you expect and finish when all have arrived.
Call read_messages only after a notice says a message could not be typed into your input. send_message returns once the message is queued; start_agent returns at launch. If your client has tool search, load the Facade tools you need in one search."#;

/// MCP-2, MCP-12: The instructions for a Guest at initialization.
pub fn for_connection() -> String {
    r#"You are a Facade Guest. Nothing is typed into your input: read_messages is the only way you receive replies and messages.
- After you send messages, call read_messages({"timeout_seconds":30}) to get the replies, and call it again until every reply has arrived.
- To receive messages sent to you, call read_messages({"timeout_seconds":30}), then answer each with send_message(to=<its from>, reply_to=<its id>, text=<your answer>).
Your first tool call gives this connection its own address and inbox. Follow the managed instructions for calls through a managed agent's server. send_message returns once the message is queued. An unread message is withdrawn after about 30 seconds; notices stay.
If a reply is slow, read_screen shows what that agent is doing. If your client has tool search, load the Facade tools you need in one search."#
        .to_owned()
}

/// The known facts of a managed run that its instructions give.
pub struct ManagedRun<'a> {
    pub folder: &'a str,
    pub machine: &'a str,
    pub creator: Option<Creator<'a>>,
    pub yolo: bool,
}

/// Who started the managed agent, when known.
pub enum Creator<'a> {
    Agent {
        address: &'a str,
        name: Option<&'a str>,
    },
    CommandLine,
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

    /// MCP-2: Codex shows at most 250 characters of the first line before it loads the tools.
    #[test]
    fn the_first_line_gives_codex_the_addressed_reply_rule() {
        let mut lines = MANAGED.lines();
        let first = lines.next().unwrap();
        assert!(first.chars().count() <= 250, "{first}");
        assert!(first.contains(
            "call send_message(to=that address, reply_to=its message number, text=your answer): only send_message reaches the sender."
        ));
        assert_eq!(
            lines.next().unwrap(),
            r#"A 📨 from plain "command line", with no address, is answered in your terminal."#
        );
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
        assert!(lines.next().unwrap().contains(
            r#"call read_messages({"timeout_seconds":30}) to get the replies, and call it again until every reply has arrived."#
        ));
        assert!(lines.next().unwrap().contains(
            r#"call read_messages({"timeout_seconds":30}), then answer each with send_message(to=<its from>, reply_to=<its id>, text=<your answer>)."#
        ));
    }

    #[test]
    fn qualifying_managed_tools_keeps_run_facts_verbatim() {
        let instructions = format!("{MANAGED}\nThe working directory is /tmp/send_message.");
        let text = qualify_managed_tools(&instructions, "mcp__facade_managed__");
        assert!(text.contains(
            "call mcp__facade_managed__send_message(to=that address, reply_to=its message number, text=your answer): only mcp__facade_managed__send_message reaches the sender."
        ));
        assert!(text.contains("mcp__facade_managed__read_messages"));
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
                "A 🔔 line is a Facade notice: use it for your task and never reply to it. It says a delivery failed, or that an agent you started needs input, is in Error, or ended. An ended agent sends no more replies; judge its result from its work."
            )
        );
    }
}
