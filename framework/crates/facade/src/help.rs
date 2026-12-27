//! The public Shell help pages and their usage examples.

pub(crate) struct Page {
    pub(crate) path: &'static str,
    intro: &'static str,
    pub(crate) usage: &'static str,
    examples: &'static str,
    details: &'static str,
}

impl Page {
    pub(crate) fn render(&self, machine: &str) -> String {
        let details = self.details.replace("{machine}", machine);
        format!(
            "{}\n\n{}\n\nExamples\n{}\n\n{details}\n",
            self.intro, self.usage, self.examples
        )
    }

    pub(crate) fn first_example(&self) -> &'static str {
        self.examples
            .lines()
            .next()
            .expect("help page has an example")
            .trim_start()
    }
}

pub(crate) fn page(path: &str) -> Option<&'static Page> {
    PAGES.iter().find(|page| page.path == path)
}

const START: Page = Page {
    path: "start",
    intro: r#"Start an agent with a coding CLI.

Put Facade Framework options before the CLI name. Everything after the
CLI name is passed to that CLI unchanged. Use the CLI's own options for
the model, reasoning level, and prompt.

Run 'facade status' to see the CLIs you can start."#,
    usage: r#"Usage: facade start [OPTIONS] <CLI> [CLI_ARGS]..."#,
    examples: r#"  facade start codex
  facade start grok
  facade start kiro-cli
  facade start -d -n Nova codex --model gpt-6.2-sol
  facade start --machine devbox --workdir /work/app -d codex"#,
    details: r#"Arguments
  <CLI>          Built-in CLI command or configured name (e.g. claude, codex)
  [CLI_ARGS]...  Arguments passed to the CLI unchanged

Options
  -n, --name <NAME>          Agent name (default: auto-assigned)
      --machine <MACHINE>    Machine to run on (default: {machine})
      --workdir <DIRECTORY>  Working directory (default: current directory
                             locally, login directory remotely)
      --worktree <BRANCH>    Create a Git worktree and a new branch from HEAD
  -d, --detach               Start in the background
  -h, --help                 Show help"#,
};

pub(crate) const PAGES: &[Page] = &[
    Page {
        path: "",
        intro: r#"Run AI coding agents that can collaborate across your machines.

Start Claude Code, Codex, or another coding CLI. Agents can start other
agents, exchange messages, read terminal output, and type in terminals
across connected machines. They keep running in the background, and you
can attach at any time to watch or interact with them.

Agents in other applications can join through MCP as guests to exchange
messages with agents managed by Facade Framework."#,
        usage: r#"Usage: facade [OPTIONS] [COMMAND]"#,
        examples: r#"  facade start codex
  facade list
  facade attach Nova
  facade start --machine devbox -d codex"#,
        details: r#"Agents
  start     Start an agent
  stop      Stop running agents
  list      List running agents and connected guests
  resume    List or resume ended agents and saved sessions
  rename    Rename an agent or guest

Interact
  attach    Open a running agent's terminal
  send      Send a message to an agent or guest
  screen    Read an agent's terminal output
  type      Type text or press keys in an agent's terminal

System
  status    Show Facade Framework or agent status
  machine   Connect and manage machines over SSH
  upgrade   Upgrade Facade Framework

Options
  -h, --help     Show help
  -V, --version  Show version

Run 'facade <COMMAND> --help' for examples and options.
Learn more at https://facadecode.com"#,
    },
    START,
    Page {
        path: "stop",
        intro: r#"Stop one or more running agents.

Stopping an agent keeps its record, final screen, and any saved session.
Use 'facade screen' to read its final output or 'facade resume' to
resume a saved session.

Facade Framework cannot stop guests. They are skipped when stopping
all agents on a machine or across machines."#,
        usage: r#"Usage:
  facade stop <AGENT>...
  facade stop --local
  facade stop --machine <MACHINE>
  facade stop --all"#,
        examples: r#"  facade stop Nova
  facade stop a1 a2@devbox
  facade stop --local
  facade stop --machine devbox
  facade stop --all"#,
        details: r#"Arguments
  <AGENT>...  Agent addresses (e.g. a1@devbox), IDs, or unique names

Options
      --local              Stop all running agents on this machine
      --machine <MACHINE>  Stop all running agents on the specified machine
      --all                Stop all running agents across reachable machines
  -h, --help               Show help"#,
    },
    Page {
        path: "list",
        intro: r#"List running agents and connected guests.

By default, the list includes agents and guests across reachable
machines, newest first. Facade Framework connects as needed without
waking sleeping machines.

Use 'facade resume' to find ended agents and saved sessions."#,
        usage: r#"Usage: facade list [--local | --machine <MACHINE>]"#,
        examples: r#"  facade list
  facade list --local
  facade list --machine devbox"#,
        details: r#"Options
      --local              List local agents and guests without using SSH
      --machine <MACHINE>  List agents and guests on the specified machine
  -h, --help               Show help"#,
    },
    Page {
        path: "resume",
        intro: r#"List or resume ended agents and saved sessions.

With no arguments, the command lists resumable ended agents across
reachable machines and saved CLI sessions in the current directory.
Pass an agent address or session ID from the list to resume it in this
terminal. Add '-d' to resume in the background.

Press Ctrl+] to detach and leave the agent running in the background."#,
        usage: r#"Usage:
  facade resume [--local | --machine <MACHINE>]
  facade resume [-d|--detach] <REFERENCE>"#,
        examples: r#"  facade resume
  facade resume --local
  facade resume --machine devbox
  facade resume a5@laptop
  facade resume 7f3e9a1c
  facade resume -d a5@laptop"#,
        details: r#"Arguments
  <REFERENCE>  Ended agent address, agent ID, unique name, or session ID

Options
      --local              List resumable agents and sessions on this machine
      --machine <MACHINE>  List resumable agents on the specified machine
  -d, --detach             Resume in the background
  -h, --help               Show help"#,
    },
    Page {
        path: "rename",
        intro: r#"Rename an agent or connected guest.

You can rename running or ended agents. Only the display name changes;
the address stays the same.

Running agents and connected guests take priority over ended agents
with the same name."#,
        usage: r#"Usage: facade rename <AGENT> <NAME>"#,
        examples: r#"  facade rename Nova review
  facade rename a5@laptop "Shell review""#,
        details: r#"Arguments
  <AGENT>  Agent or guest address, ID, or unique name
  <NAME>   New name

Options
  -h, --help  Show help"#,
    },
    Page {
        path: "attach",
        intro: r#"Open a running agent's terminal.

You can watch the output and type directly in this terminal. Attached
terminals share a screen size, using the smallest width and height
among them. The size updates when an attached terminal is resized.

Press Ctrl+] to detach and leave the agent running in the background."#,
        usage: r#"Usage: facade attach <AGENT>"#,
        examples: r#"  facade attach Nova
  facade attach a5@laptop"#,
        details: r#"Arguments
  <AGENT>  Running agent address, ID, or unique name

Options
  -h, --help  Show help"#,
    },
    Page {
        path: "send",
        intro: r#"Send a message to a running agent or connected guest.

By default, the command returns after the message is saved in the
recipient's inbox. Use '-w' to wait until the message is submitted in
the agent's terminal or read by the guest. Use '-r' to wait for a reply,
and '-t' to set the total wait time in seconds.

Messages can contain up to 8,000 characters and 540 lines."#,
        usage: r#"Usage: facade send [OPTIONS] <RECIPIENT> <TEXT>"#,
        examples: r#"  facade send Nova "Check the build"
  facade send -w Nova "Check the build"
  facade send -r -t 120 a5@laptop "Run the tests and reply""#,
        details: r#"Arguments
  <RECIPIENT>  Running agent or connected guest address, ID, or unique name
  <TEXT>       Message text

Options
  -w, --wait-delivery      Wait for delivery
  -r, --wait-reply         Wait for a reply and print its text
  -t, --timeout <SECONDS>  Total wait time, from 1 to 300 seconds (default: 30)
  -h, --help               Show help"#,
    },
    Page {
        path: "screen",
        intro: r#"Read an agent's recent terminal output.

The output includes the last lines of the screen and scrollback as
plain text. You can read output from running or ended agents.

Running agents take priority over ended agents with the same name."#,
        usage: r#"Usage: facade screen [-n|--lines <N>] <AGENT>"#,
        examples: r#"  facade screen Nova
  facade screen -n 200 a5@laptop"#,
        details: r#"Arguments
  <AGENT>  Agent address, ID, or unique name

Options
  -n, --lines <N>  Number of lines, from 1 to 2,000 (default: 50)
  -h, --help       Show help"#,
    },
    Page {
        path: "type",
        intro: r#"Type text or press keys in a running agent's terminal.

Use '-k' to press a key. Text and keys are sent in the order you specify.
Put text that contains spaces in quotes.

Use 'facade send' to send a complete message without overwriting a draft.
Use 'facade type' to edit a draft, navigate menus, or answer prompts."#,
        usage: r#"Usage: facade type <AGENT> (<TEXT> | -k <KEY>)..."#,
        examples: r#"  facade type Nova "hello world"
  facade type Nova -k Down -k Enter
  facade type Nova "hello" -k Enter "again" -k Enter"#,
        details: r#"Arguments
  <AGENT>  Running agent address, ID, or unique name
  <TEXT>   Text to type

Options
  -k, --key <KEY>  Press a key (up to 100 keys per command): Enter, Esc,
                   Tab, Shift+Tab, Backspace, Delete, Up, Down, Left,
                   Right, Home, End, PageUp, PageDown, Space, Ctrl+A to
                   Ctrl+Z, or a single character
  -h, --help       Show help"#,
    },
    Page {
        path: "status",
        intro: r#"Show Facade Framework or agent status.

With no arguments, the command shows this machine, your saved machines,
and the CLIs each can start. Facade Framework starts on those machines
if it is not already running.

Pass an agent address, ID, or name to see its status, working directory,
and launch details. Running agents and connected guests take priority
over ended agents with the same name."#,
        usage: r#"Usage: facade status [AGENT]"#,
        examples: r#"  facade status
  facade status Nova
  facade status a5@laptop"#,
        details: r#"Arguments
  [AGENT]  Agent or guest address, ID, or unique name

Options
  -h, --help  Show help"#,
    },
    Page {
        path: "machine",
        intro: r#"Connect and manage machines over SSH."#,
        usage: r#"Usage: facade machine <COMMAND>"#,
        examples: r#"  facade machine add --bidirectional devbox
  facade machine connect devbox
  facade machine list"#,
        details: r#"Commands
  add      Connect to a machine over SSH and save the connection
  connect  Connect over SSH while this command runs
  list     List this machine and known remote machines
  remove   Remove a saved SSH connection
  rename   Rename a machine

Options
  -h, --help  Show help

Run 'facade machine <COMMAND> --help' for examples and options."#,
    },
    Page {
        path: "machine add",
        intro: r#"Connect to a remote machine over SSH and save the connection.

SSH runs in this terminal so you can confirm the host key or enter a
password. Facade Framework installs a dedicated SSH key when needed
for passwordless reconnection, and installs or upgrades itself on the
remote machine.

Add '--bidirectional' to let the other machine connect back to this
machine. Facade Framework authorizes, verifies, and saves that connection.

Put Facade Framework options before SSH options and the destination.
The SSH options and destination are passed to ssh unchanged.

If the machine's address changes, run this command again with its new
address. If you used '--home' before, use it again with the same path.
The path must be absolute; '~' is not expanded on the remote machine."#,
        usage: r#"Usage: facade machine add [OPTIONS] <SSH_ARGS>..."#,
        examples: r#"  facade machine add --bidirectional devbox
  facade machine add devbox
  facade machine add user@devbox
  facade machine add -p 2222 -i ~/.ssh/work user@devbox"#,
        details: r#"Arguments
  <SSH_ARGS>...  SSH options and destination, passed directly to ssh

Options
      --home <PATH>    Remote Facade Framework data folder
                       (default: ~/.facade; specify an absolute path)
      --bidirectional  Allow the other machine to connect back
  -h, --help           Show help"#,
    },
    Page {
        path: "machine connect",
        intro: r#"Connect to a remote machine temporarily over SSH.

SSH runs in this terminal, and the connection stays open while this
command runs. Press Ctrl+C to disconnect. The connection is not saved.

This command does not install or upgrade Facade Framework.
Use 'facade machine add' to install it and save the connection.

Put '--home' before SSH options and the destination. The SSH options
and destination are passed to ssh unchanged. If you specify '--home',
use an absolute path; '~' is not expanded on the remote machine."#,
        usage: r#"Usage: facade machine connect [--home <PATH>] <SSH_ARGS>..."#,
        examples: r#"  facade machine connect devbox
  facade machine connect -p 2222 user@devbox"#,
        details: r#"Arguments
  <SSH_ARGS>...  SSH options and destination, passed directly to ssh

Options
      --home <PATH>  Remote Facade Framework data folder
                     (default: ~/.facade; specify an absolute path)
  -h, --help         Show help"#,
    },
    Page {
        path: "machine list",
        intro: r#"List this machine and known remote machines.

The list shows each machine's name, ID, connection status,
Facade Framework version, connection route, and whether its SSH
connection is saved."#,
        usage: r#"Usage: facade machine list"#,
        examples: r#"  facade machine list"#,
        details: r#"Options
  -h, --help  Show help"#,
    },
    Page {
        path: "machine remove",
        intro: r#"Remove a saved SSH connection.

This removes the saved connection and the Facade Framework SSH key
this machine installed on the other machine.

Add '--bidirectional' to also remove the return connection and the
other machine's Facade Framework SSH access to this machine.
Agents on both machines keep running."#,
        usage: r#"Usage: facade machine remove [--bidirectional] <MACHINE>"#,
        examples: r#"  facade machine remove devbox
  facade machine remove 9a0d44b2
  facade machine remove --bidirectional devbox"#,
        details: r#"Arguments
  <MACHINE>  Machine name or ID from 'facade machine list'

Options
      --bidirectional  Remove the saved connection and Facade Framework
                       SSH access on both machines
  -h, --help           Show help"#,
    },
    Page {
        path: "machine rename",
        intro: r#"Rename a machine.

Names can contain lowercase letters, digits, and hyphens ('-')."#,
        usage: r#"Usage: facade machine rename <MACHINE> <NAME>"#,
        examples: r#"  facade machine rename devbox lab
  facade machine rename 9a0d44b2 devbox-east"#,
        details: r#"Arguments
  <MACHINE>  Machine name or ID from 'facade machine list'
  <NAME>     New machine name

Options
  -h, --help  Show help"#,
    },
    Page {
        path: "upgrade",
        intro: r#"Upgrade Facade Framework.

By default, the command checks for the latest stable release and
installs it if it is newer than your installed version. Otherwise,
nothing is downloaded.

Use '--version' to choose a release; it must also be newer than your
installed version. Running agents keep running during the upgrade."#,
        usage: r#"Usage: facade upgrade [--version X.Y.Z]"#,
        examples: r#"  facade upgrade
  facade upgrade --version 0.0.4"#,
        details: r#"Options
      --version X.Y.Z  Upgrade to this release if it is newer
  -h, --help           Show help"#,
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Command, ParseError, parse_from};
    use std::ffi::OsString;

    const MACHINE: &str = "laptop";

    fn asking_for(words: &[&str]) -> &'static Page {
        let argv: Vec<_> = std::iter::once("facade")
            .chain(words.iter().copied())
            .map(OsString::from)
            .collect();
        let parsed = parse_from(&argv).unwrap_or_else(|error| panic!("{words:?}: {error:?}"));
        let Some(Command::Help(page)) = parsed.command else {
            panic!("{words:?}: expected a help page");
        };
        page
    }

    /// Splits the documented examples at spaces outside double quotes.
    fn words(line: &str) -> Vec<String> {
        let (mut words, mut word, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
        for c in line.chars() {
            match c {
                '"' => (quoted, any) = (!quoted, true),
                ' ' if !quoted => {
                    if any {
                        words.push(std::mem::take(&mut word));
                    }
                    any = false;
                }
                c => {
                    word.push(c);
                    any = true;
                }
            }
        }
        if any {
            words.push(word);
        }
        words
    }

    #[test]
    fn every_visible_root_command_is_in_exactly_one_group() {
        let rendered = page("").unwrap().render(MACHINE);
        let groups = rendered.split_once("\nAgents\n").unwrap().1;
        let groups = groups.split_once("\nOptions\n").unwrap().0;
        let names: Vec<_> = groups
            .lines()
            .filter_map(|line| {
                let item = line.strip_prefix("  ")?;
                let (name, summary) = item.split_once("  ")?;
                let summary = summary.trim();
                assert!(
                    !summary.is_empty()
                        && summary.chars().count() <= 50
                        && !summary.ends_with('.')
                        && !summary.contains('`')
                        && summary.starts_with(char::is_uppercase),
                    "{name}: {summary:?}"
                );
                Some(name)
            })
            .collect();
        let commands: Vec<_> = PAGES
            .iter()
            .map(|page| page.path)
            .filter(|path| !path.is_empty() && !path.contains(' '))
            .collect();
        assert_eq!(names.len(), commands.len(), "{names:?}");
        assert_eq!(names[..5], ["start", "stop", "list", "resume", "rename"]);
        for command in commands {
            assert_eq!(names.iter().filter(|name| **name == command).count(), 1);
        }
    }

    #[test]
    fn every_page_has_examples_that_parse() {
        for page in PAGES {
            let rendered = page.render(MACHINE);
            let examples = rendered
                .split_once("\nExamples\n")
                .unwrap_or_else(|| panic!("missing examples in {rendered}"))
                .1
                .split_once("\n\n")
                .unwrap()
                .0;
            let first = examples.lines().next().unwrap().trim();
            assert_eq!(first, page.first_example(), "{rendered}");
            for example in examples.lines() {
                let argv: Vec<_> = words(example.trim())
                    .into_iter()
                    .map(OsString::from)
                    .collect();
                assert_eq!(argv.first().unwrap(), "facade", "{example}");
                assert!(
                    !example.contains("--json"),
                    "an example uses the retired JSON option: {example}"
                );
                let parsed =
                    parse_from(&argv).unwrap_or_else(|error| panic!("{example}: {error:?}"));
                assert!(
                    !matches!(
                        parsed.command,
                        None | Some(Command::Help(_) | Command::PrintVersion)
                    ),
                    "{example}: expected a command"
                );
            }
        }
    }

    #[test]
    fn every_way_of_asking_prints_one_page() {
        for page in PAGES {
            let parts: Vec<_> = page.path.split_whitespace().collect();
            let expected = page.render(MACHINE);
            for option in ["-h", "--help"] {
                let args = [parts.as_slice(), &[option]].concat();
                assert_eq!(asking_for(&args).render(MACHINE), expected, "{args:?}");
            }
            let args = [&["help"][..], parts.as_slice()].concat();
            assert_eq!(asking_for(&args).render(MACHINE), expected, "{args:?}");
        }
        let bare = parse_from(&[OsString::from("facade"), OsString::from("stop")]);
        assert!(
            matches!(bare, Err(ParseError::UsageHelp("stop"))),
            "bare stop is a usage error that shows its page"
        );
        assert_eq!(asking_for(&["machine"]).path, "machine");
        assert_eq!(
            asking_for(&["machine", "help", "list"]).path,
            "machine list"
        );
        for hidden in ["link", "serve", "ssh-admin"] {
            assert!(page(&format!("machine {hidden}")).is_none());
        }
    }

    #[test]
    fn help_uses_public_terms_and_spellings() {
        for page in PAGES {
            let rendered = page.render(MACHINE);
            let forbidden = [
                "typist",
                "island",
                "islands",
                "protocol",
                "submission",
                "facade.exe",
            ];
            let found: Vec<_> = rendered
                .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.')))
                .map(|word| word.trim_end_matches('.'))
                .filter(|word| {
                    forbidden.contains(word)
                        || (word.contains('_')
                            && word.chars().all(|c| c == '_' || c.is_ascii_lowercase()))
                })
                .collect();
            assert!(found.is_empty(), "{}: {found:?}", page.path);
        }
    }

    #[test]
    fn the_shell_splits_example_lines_as_written() {
        assert_eq!(
            words(r#"facade rename a3 " ""#),
            ["facade", "rename", "a3", " "]
        );
        assert_eq!(
            words(r#"facade send a5@laptop "Run the tests and reply" -r -t 120"#),
            [
                "facade",
                "send",
                "a5@laptop",
                "Run the tests and reply",
                "-r",
                "-t",
                "120"
            ]
        );
    }
}
