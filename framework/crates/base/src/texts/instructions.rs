//! Facade Code Framework's MCP instructions for a Guest or a known managed run.

use crate::model::terminal::display_name;

const MANAGED: &str = r##"Facade managed agent. Reply to 📨 with send_message(to=parenthesized address, reply_to=message number, text=answer). With no address, answer in the terminal. Omit reply_to on new sends. Replies arrive as input. End your turn to wait without reading.
"📨 Message m42 from Ada (a2@devbox) · in reply to m17" is Ada's m42, answering your m17. A waiting Shell request shows "from command line (c44@devbox)". Copy that address into to exactly as shown. Plain "from command line" has no reply address. Use the message number or its full address for reply_to.
A 🔔 Facade notice cannot be replied to. It says a delivery failed, or that an agent you started needs input, is in Error, or ended. An ended agent sends no more replies. Judge its result from its work. A notice that could not be typed in can still be read with read_messages.
send_message returns once the message is queued. start_agent returns at launch. If your next step depends on replies, end this turn. The incoming replies resume the same task. Keep track of replies across turns and finish when they have all arrived. Use read_messages to recover messages Facade Code Framework could not type into your input. If your client has tool search, load the Facade Code Framework tools you need in one search."##;

/// The instructions for a connection that receives the Guest text at initialization.
pub fn for_connection() -> String {
    r#"You are a Facade Code Framework Guest. send_message returns once queued. Send all your messages first. Receive replies only with read_messages({"timeout_seconds":30}). If replies are still pending, call it again.
Your first tool call gives this connection its own address and inbox. Follow the managed instructions for calls through a managed agent's server. send_message returns the inbox receipt. read_messages returns replies and notices. An unread message is withdrawn after about 30 seconds; notices stay.
If a reply is slow, read_screen shows what that agent is doing. If your client has tool search, load the Facade Code Framework tools you need in one search."#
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

    #[test]
    fn the_first_line_gives_each_role_the_complete_message_flow() {
        let managed = MANAGED.lines().next().unwrap();
        for text in [
            "send_message(to=parenthesized address, reply_to=message number",
            "answer in the terminal",
            "Omit reply_to on new sends",
            "Replies arrive as input",
            "End your turn to wait without reading",
        ] {
            assert!(managed.contains(text), "{text}");
        }

        let guest = for_connection();
        let guest = guest.lines().next().unwrap();
        for text in [
            "send_message returns once queued",
            "Send all your messages first",
            r#"only with read_messages({"timeout_seconds":30})"#,
            "still pending, call it again",
        ] {
            assert!(guest.contains(text), "{text}");
        }
    }

    #[test]
    fn qualifying_managed_tools_keeps_run_facts_verbatim() {
        let instructions = format!("{MANAGED}\nThe working directory is /tmp/send_message.");
        let text = qualify_managed_tools(&instructions, "mcp__facade_managed__");
        assert!(text.contains("mcp__facade_managed__send_message(to="));
        assert!(text.contains("mcp__facade_managed__read_messages"));
        assert!(text.contains("mcp__facade_managed__start_agent"));
        assert!(!text.contains("with send_message("));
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
                "A 🔔 Facade notice cannot be replied to. It says a delivery failed, or that an agent you started needs input, is in Error, or ended. An ended agent sends no more replies. Judge its result from its work. A notice that could not be typed in can still be read with read_messages."
            )
        );
    }
}
