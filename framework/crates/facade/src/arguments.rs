//! The Shell command line. Usage errors are resolved before dispatch can open a service.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::OnceLock;

use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::{ArgMatches, CommandFactory, FromArgMatches, Parser, Subcommand};
use facade_base::address::{is_machine_name, parse_machine_selector};
use facade_base::api_v1::daemon::{InputStep, SendWait, TerminalInput};
use facade_base::key_input::{KeyProblem, MAX_INPUT_BYTES, MAX_KEYS, NAMED_KEYS, key_problems};
use facade_base::model::message::{MAX_MESSAGE_CHARS, MAX_MESSAGE_LINES, check_message_text};
use facade_base::model::space::is_space;
use facade_base::ssh::{SshArgumentError, parse_ssh_destination};

use crate::help::{self, Page};
use crate::hooks::HookEvent;

pub(crate) struct Arguments {
    pub(crate) command: Option<Command>,
}

#[derive(Parser)]
#[command(name = "facade", bin_name = "facade", disable_help_subcommand = true)]
struct LexicalArguments {
    #[command(subcommand)]
    command: Option<LexicalCommand>,
}

#[derive(Subcommand)]
enum LexicalCommand {
    Type(TypeOperands),
    Send(SendOperands),
    #[command(flatten)]
    Other(Command),
}

#[derive(clap::Args)]
struct TypeOperands {
    #[command(flatten)]
    target: Target,
    #[arg(value_name = "TEXT")]
    text: Vec<String>,
    #[arg(long)]
    enter: bool,
    #[arg(short = 'k', long = "key", value_name = "KEY")]
    keys: Vec<String>,
}

#[derive(clap::Args)]
struct SendOperands {
    #[arg(value_name = "RECIPIENT")]
    to: Option<String>,
    #[arg(value_name = "TEXT")]
    text: Option<String>,
    #[arg(short = 'w', long)]
    wait_delivery: bool,
    #[arg(short = 'r', long)]
    wait_reply: bool,
    #[arg(short, long, value_name = "SECONDS", default_value_t = 30,
        allow_negative_numbers = true, value_parser = send_timeout)]
    timeout: u16,
}

#[derive(clap::Args)]
pub(crate) struct Target {
    #[arg(value_name = "AGENT")]
    pub(crate) agent: String,
}

#[derive(clap::Args)]
pub(crate) struct StartOptions {
    #[arg(short = 'n', long, value_name = "NAME", allow_hyphen_values = true)]
    pub(crate) name: Option<String>,
    #[arg(long, value_name = "MACHINE")]
    pub(crate) machine: Option<String>,
    #[arg(long, value_name = "DIRECTORY", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub(crate) workdir: Option<String>,
    #[arg(long, value_name = "BRANCH")]
    pub(crate) worktree: Option<String>,
    #[arg(value_name = "CLI", trailing_var_arg = true, num_args = 1..)]
    pub(crate) cli_and_args: Vec<String>,
}

#[derive(Subcommand)]
pub(crate) enum Command {
    Start {
        #[command(flatten)]
        options: StartOptions,
        #[arg(short = 'd', long)]
        detach: bool,
    },
    List {
        #[arg(long)]
        local: bool,
        #[arg(long, value_name = "MACHINE")]
        machine: Option<String>,
    },
    Attach(Target),
    Stop {
        #[arg(value_name = "AGENT")]
        agents: Vec<String>,
        #[arg(long)]
        local: bool,
        #[arg(long, value_name = "MACHINE")]
        machine: Option<String>,
        #[arg(long)]
        all: bool,
    },
    Resume {
        #[arg(long)]
        local: bool,
        #[arg(long, value_name = "MACHINE")]
        machine: Option<String>,
        #[arg(short = 'd', long)]
        detach: bool,
        #[arg(value_name = "REFERENCE")]
        reference: Option<String>,
    },
    Rename {
        #[command(flatten)]
        target: Target,
        #[arg(value_name = "NAME")]
        name: String,
    },
    Screen {
        #[arg(short = 'n', long, value_name = "N", default_value_t = 50,
            allow_negative_numbers = true, value_parser = clap::value_parser!(u16).range(1..=2000))]
        lines: u16,
        #[command(flatten)]
        target: Target,
    },
    #[command(skip)]
    Type {
        target: Target,
        input: TerminalInput,
    },
    #[command(skip)]
    Send {
        to: String,
        text: String,
        wait_for: SendWait,
        timeout: u16,
    },
    #[command(disable_help_subcommand = true)]
    Machine {
        #[command(subcommand)]
        action: MachineAction,
    },
    Status {
        #[arg(value_name = "AGENT")]
        agent: Option<String>,
    },
    Upgrade {
        #[arg(long, value_name = "X.Y.Z", value_parser = upgrade_version)]
        version: Option<String>,
    },
    // Help and version are dispatch results, without subcommands of their own.
    #[command(skip)]
    Help(&'static Page),
    #[command(skip)]
    PrintVersion,
    #[command(hide = true, override_help = HOOK_HELP)]
    Hook {
        #[command(subcommand)]
        event: HookEvent,
        /// The Facade home of the run (START-67). Hooks of runs that earlier versions started
        /// leave it out.
        #[arg(long, global = true, hide = true, value_parser = absolute_path)]
        home: Option<PathBuf>,
    },
    #[command(hide = true, override_help = KEEPER_HELP)]
    Keeper,
    #[command(hide = true, override_help = DAEMON_HELP)]
    Daemon {
        #[arg(long, conflicts_with_all = ["takeover", "install_only", "await_startup"])]
        detach: bool,
        #[arg(long, conflicts_with = "install_only")]
        takeover: bool,
        #[arg(long)]
        install_only: bool,
        #[arg(long, hide = true, num_args = 0..=3, conflicts_with_all = ["takeover", "install_only"])]
        await_startup: Option<Vec<String>>,
        /// The Facade home a scheduled task starts, hex-encoded, as it inherits no environment
        /// (NET-56).
        #[arg(long, hide = true, requires = "detach")]
        home_hex: Option<String>,
    },
}

/// A path that does not depend on the folder the command runs in.
fn absolute_path(text: &str) -> Result<PathBuf, &'static str> {
    let path = PathBuf::from(text);
    if path.is_absolute() {
        Ok(path)
    } else {
        Err("the path is not absolute")
    }
}

// The hidden commands' help pages, written out: clap's own would add colons to the headings.
/// `facade daemon --help`.
const DAEMON_HELP: &str = "\
Run the Facade Framework background service.

This command is used internally by Facade Framework.

Usage: facade daemon [OPTIONS]

Options
      --detach        Start the service in the background
      --takeover      Select this build and replace running services as needed
      --install-only  Select this build without starting or replacing services
  -h, --help          Show help";

/// `facade keeper --help`.
const KEEPER_HELP: &str = "\
Run the service that manages agent processes and terminals.

This command is started automatically by Facade Framework.

Usage: facade keeper

Options
  -h, --help  Show help";

/// `facade hook --help`; each hook keeps its own page.
const HOOK_HELP: &str = "\
Run a coding CLI integration hook.

Hooks read input from standard input and exit with code 0, even if the
hook cannot complete.

Usage: facade hook <COMMAND>

Commands
  session-start   Record the session selected by the CLI
  session-prompt  Record the session reported when a prompt is submitted
  title           Record Antigravity's session, then pass the same input
                  to your configured title command
  instructions    Provide the agent's startup instructions through the
                  CLI's hook when it does not read MCP instructions
  approve         Approve calls to Facade Framework's own tools when
                  the CLI cannot approve all tools from one MCP server

Options
  -h, --help  Show help";

/// `facade machine link --help`.
const LINK_HELP: &str = "\
Keep a saved SSH connection open.

This command is started by 'facade machine add' to keep the connection
open after that command returns.

Usage: facade machine link [OPTIONS] <SSH_ARGS>...

Arguments
  <SSH_ARGS>...  SSH options and destination, passed directly to ssh

Options
      --home <PATH>    Remote Facade Framework data folder
                       (default: ~/.facade; specify an absolute path)
      --bidirectional  Allow the other machine to connect back
  -h, --help           Show help";

/// `facade machine serve --help`.
const SERVE_HELP: &str = "\
Handle a Facade Framework connection over SSH.

SSH starts this command on the remote machine. It carries the connection
through standard input and standard output.

Usage: facade machine serve [OPTIONS]

Options
      --home <PATH>          Absolute path to the Facade Framework data folder
      --home-hex <HOME_HEX>  Absolute data folder path, encoded as hexadecimal
      --no-start             Use the running service without starting one
  -h, --help                 Show help";

/// `facade machine authorized-keys --help`.
const AUTHORIZED_KEYS_HELP: &str = "\
Edit one machine's lines in the SSH key file.

Facade Framework runs this command itself, with administrator permission
on Windows. Use 'facade machine add' or 'facade machine remove' instead.

Usage: facade machine authorized-keys <EDIT>...
";

/// `facade machine ssh-admin --help`.
const SSH_ADMIN_HELP: &str = "\
Handle Facade Framework SSH setup requests.

This command runs on the remote machine to manage SSH access and
saved return connections.

Usage: facade machine ssh-admin [OPTIONS]

Options
      --home-hex <HOME_HEX>  Absolute data folder path, encoded as hexadecimal
      --probe                Report that this helper is available, then exit
  -h, --help                 Show help";

fn upgrade_version(value: &str) -> Result<String, &'static str> {
    if value
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.')
        && facade_base::build::version_numbers(value).is_some()
    {
        Ok(value.to_owned())
    } else {
        Err("expected a version in X.Y.Z format, such as 0.0.4")
    }
}

const TIMEOUT_RANGE: &str = "expected a whole number between 1 and 300";

fn send_timeout(value: &str) -> Result<u16, &'static str> {
    value
        .parse::<u16>()
        .ok()
        .filter(|seconds| (1..=300).contains(seconds) && value.bytes().all(|b| b.is_ascii_digit()))
        .ok_or(TIMEOUT_RANGE)
}

#[derive(Subcommand)]
pub(crate) enum MachineAction {
    Add {
        #[command(flatten)]
        target: SshTarget,
        #[arg(long)]
        bidirectional: bool,
    },
    Connect(SshTarget),
    List,
    Remove {
        #[arg(value_name = "MACHINE")]
        machine: String,
        #[arg(long)]
        bidirectional: bool,
    },
    Rename {
        #[arg(value_name = "MACHINE")]
        machine: String,
        #[arg(value_name = "NAME")]
        name: String,
    },
    // Holds the SSH session after the public add command returns.
    #[command(hide = true, override_help = LINK_HELP)]
    Link {
        #[command(flatten)]
        target: SshTarget,
        #[arg(long)]
        bidirectional: bool,
    },
    // The far end of a machine session, which SSH runs on the other machine.
    #[command(hide = true, override_help = SERVE_HELP)]
    Serve(ServeArgs),
    // SEC-47: one key file edit, which add or remove runs again with administrator permission.
    #[command(hide = true, override_help = AUTHORIZED_KEYS_HELP)]
    AuthorizedKeys {
        #[arg(value_name = "EDIT", required = true)]
        edit: Vec<String>,
        /// Asks Windows for permission where the file needs it: `remove` only (SEC-47).
        #[arg(long)]
        ask: bool,
    },
    #[command(hide = true, override_help = SSH_ADMIN_HELP)]
    SshAdmin {
        #[arg(long)]
        home_hex: Option<String>,
        #[arg(long)]
        probe: bool,
    },
}

#[derive(clap::Args)]
pub(crate) struct SshTarget {
    #[arg(long, value_name = "PATH", value_parser = remote_home)]
    pub(crate) home: Option<String>,
    #[arg(skip)]
    pub(crate) login_system: Option<facade_base::ssh::RemoteSystem>,
    #[arg(value_name = "SSH_ARGS", required = true, trailing_var_arg = true, allow_hyphen_values = true, num_args = 1..)]
    pub(crate) ssh_args: Vec<String>,
}

/// Refuses a relative `--home` before SSH runs, so the reason is the only error.
fn remote_home(home: &str) -> Result<String, String> {
    if facade_base::ssh::is_absolute_remote_home(home) {
        Ok(home.to_owned())
    } else {
        Err(
            "expected an absolute path, such as /home/you/.facade; '~' is not expanded on the \
             remote machine"
                .into(),
        )
    }
}

/// The Facade home 'machine serve' serves, as a path or, from a daemon, hex-encoded.
#[derive(clap::Args)]
pub(crate) struct ServeArgs {
    #[arg(long, value_name = "PATH", conflicts_with = "home_hex")]
    pub(crate) home: Option<std::path::PathBuf>,
    #[arg(long)]
    pub(crate) home_hex: Option<String>,
    /// A passive machine session can use a running daemon without starting one.
    #[arg(long)]
    pub(crate) no_start: bool,
    #[arg(long, hide = true)]
    pub(crate) expected_machine_id: Option<String>,
}

#[derive(Debug)]
pub(crate) enum ParseError {
    Usage(String),
    /// A command that needs arguments, run without any: the path of the help page it shows on
    /// stderr, as a usage error.
    UsageHelp(&'static str),
    Internal(clap::Error),
}

pub(crate) fn parse() -> Result<Arguments, ParseError> {
    parse_from(&std::env::args_os().collect::<Vec<_>>())
}

/// Parses argv, including the program name. Neither parsing nor help selection opens a socket.
pub(crate) fn parse_from(argv: &[OsString]) -> Result<Arguments, ParseError> {
    let words = argv.get(1..).unwrap_or_default();
    match words {
        [help, rest @ ..] if help == "help" => return requested_help("", rest),
        [machine, help, rest @ ..] if machine == "machine" && help == "help" => {
            return requested_help("machine", rest);
        }
        [command] if command == "machine" => return requested_help("", words),
        [command]
            if matches!(
                command.to_str(),
                Some("start" | "attach" | "stop" | "screen" | "rename" | "send" | "type")
            ) =>
        {
            return usage_help(words);
        }
        [machine, action]
            if machine == "machine"
                && matches!(
                    action.to_str(),
                    Some("add" | "connect" | "remove" | "rename")
                ) =>
        {
            return usage_help(words);
        }
        _ => {}
    }

    let scope = public_scope(words);
    if let Some(page) = scope.filter(|page| page.path == "type") {
        for word in words.iter().skip(1).take_while(|word| *word != "--") {
            if let Some(option @ ("-key" | "--Key")) = word.to_str() {
                return Err(option_error(
                    page,
                    &format!(
                        "Unknown option '{option}'.\n  Tip: Use '-k' or '--key' to press a key."
                    ),
                ));
            }
        }
    }
    static VERSION: OnceLock<String> = OnceLock::new();
    let parsed = LexicalArguments::command()
        .version(VERSION.get_or_init(facade_base::build::id).as_str())
        .try_get_matches_from(argv)
        .and_then(|matches| Ok((LexicalArguments::from_arg_matches(&matches)?, matches)));
    let (lexical, matches) = match parsed {
        Ok(parsed) => parsed,
        Err(error) => match (scope, error.kind()) {
            (Some(page), ErrorKind::DisplayHelp) => return selected(Command::Help(page)),
            (Some(_), ErrorKind::DisplayVersion) => return selected(Command::PrintVersion),
            (Some(page), _) => return Err(public_error(page, words, &error)),
            (None, _) => return Err(ParseError::Internal(error)),
        },
    };

    let command = match lexical.command {
        None => return Ok(Arguments { command: None }),
        Some(LexicalCommand::Type(operands)) => operands.validate(
            scope.expect("type help page"),
            matches.subcommand_matches("type").expect("type arguments"),
        )?,
        Some(LexicalCommand::Send(operands)) => {
            operands.validate(scope.expect("send help page"))?
        }
        Some(LexicalCommand::Other(mut command)) => {
            if let Command::Machine { action } = &mut command {
                keep_ssh_separator(action, &words[2..]);
            }
            if let Some(page) = scope {
                validate(page, &command)?;
            }
            command
        }
    };
    selected(command)
}

fn keep_ssh_separator(action: &mut MachineAction, mut words: &[OsString]) {
    let (target, bidirectional) = match action {
        MachineAction::Add {
            target,
            bidirectional,
        }
        | MachineAction::Link {
            target,
            bidirectional,
        } => (target, *bidirectional),
        MachineAction::Connect(target) => (target, false),
        _ => return,
    };
    loop {
        words = match words {
            [option, _, rest @ ..] if option == "--home" => rest,
            [option, rest @ ..]
                if option
                    .to_str()
                    .is_some_and(|word| word.starts_with("--home="))
                    || (bidirectional && option == "--bidirectional") =>
            {
                rest
            }
            _ => break,
        };
    }
    // The leading -- is for SSH. Clap only keeps it after the first trailing argument.
    if words.first().is_some_and(|word| word == "--") {
        target.ssh_args.insert(0, "--".into());
    }
}

fn selected(command: Command) -> Result<Arguments, ParseError> {
    Ok(Arguments {
        command: Some(command),
    })
}

/// A command that needs arguments, run without any, shows its page as a usage error.
fn usage_help(words: &[OsString]) -> Result<Arguments, ParseError> {
    match requested_help("", words)?.command {
        Some(Command::Help(page)) => Err(ParseError::UsageHelp(page.path)),
        command => Ok(Arguments { command }),
    }
}

fn requested_help(parent: &'static str, words: &[OsString]) -> Result<Arguments, ParseError> {
    let mut page = help::page(parent).expect("public help group");
    for word in words {
        if word == "-h" || word == "--help" {
            return selected(Command::Help(page));
        }
        let word = word.to_string_lossy();
        if word.starts_with('-') {
            return Err(unknown_option(page, &word));
        }
        let path = match page.path {
            "" => word.to_string(),
            "machine" => format!("machine {word}"),
            _ => {
                return Err(usage(format!(
                    "Error: Unexpected argument {word:?}.\n  Tip: {}",
                    help_tip(page)
                )));
            }
        };
        page = help::page(&path)
            .filter(|_| !word.is_empty() && !word.contains(' '))
            .ok_or_else(|| unknown_command(page, &word))?;
    }
    selected(Command::Help(page))
}

/// Identifies the public page whose syntax applies. Hidden invocations retain their own errors.
fn public_scope(words: &[OsString]) -> Option<&'static Page> {
    let command = words.first().and_then(|word| word.to_str()).unwrap_or("");
    match command {
        "daemon" | "keeper" | "hook" => None,
        "machine" => match words.get(1).and_then(|word| word.to_str()) {
            Some("link" | "serve" | "ssh-admin" | "authorized-keys") => None,
            Some(action) => {
                help::page(&format!("machine {action}")).or_else(|| help::page("machine"))
            }
            None => help::page("machine"),
        },
        _ => help::page(command).or_else(|| help::page("")),
    }
}

fn usage(message: impl Into<String>) -> ParseError {
    ParseError::Usage(message.into())
}

fn help_tip(page: &Page) -> String {
    match page.path {
        "" => "Run 'facade --help' to see available commands.".into(),
        "machine" => "Run 'facade machine --help' to see available commands.".into(),
        command => format!("Run 'facade {command} --help' for examples and options."),
    }
}

fn unknown_command(page: &Page, given: &str) -> ParseError {
    usage(format!(
        "Error: Unknown command {given:?}.\n  Tip: {}",
        help_tip(page)
    ))
}

fn unknown_option(page: &Page, given: &str) -> ParseError {
    option_error(page, &format!("Unknown option '{given}'."))
}

/// A usage error with the command's syntax; the general tip follows unless the message has a tip
/// of its own, which replaces it.
fn option_error(page: &Page, message: &str) -> ParseError {
    if message.contains(TIP) {
        return usage(format!("Error: {message}\n{}", page.usage));
    }
    usage(format!(
        "Error: {message}\n{}\n  Tip: {}",
        page.usage,
        help_tip(page)
    ))
}

/// How a tip line begins.
const TIP: &str = "\n  Tip: ";

fn context(error: &clap::Error, kind: ContextKind) -> Option<&str> {
    match error.get(kind) {
        Some(ContextValue::String(text)) => Some(text),
        _ => None,
    }
}

fn public_error(page: &Page, words: &[OsString], error: &clap::Error) -> ParseError {
    let arg = context(error, ContextKind::InvalidArg).unwrap_or_default();
    let value = context(error, ContextKind::InvalidValue);
    let is_group = matches!(page.path, "" | "machine");
    match error.kind() {
        ErrorKind::MissingRequiredArgument => missing_argument(page, words, error),
        ErrorKind::InvalidSubcommand => unknown_command(
            page,
            context(error, ContextKind::InvalidSubcommand).unwrap_or(arg),
        ),
        ErrorKind::UnknownArgument if arg == "-v" && page.path.is_empty() => usage(
            "Error: Unknown option '-v'.\n  Tip: Run 'facade --version' to show the CLI version.",
        ),
        ErrorKind::UnknownArgument if page.path == "start" && arg.starts_with('-') => {
            unknown_start_option(words, arg)
        }
        ErrorKind::UnknownArgument if arg.starts_with('-') && !passed_separator(words, arg) => {
            unknown_option(page, arg)
        }
        ErrorKind::UnknownArgument if is_group => unknown_command(page, arg),
        ErrorKind::UnknownArgument => extra_argument(page, arg),
        ErrorKind::ValueValidation | ErrorKind::InvalidValue
            if page.path == "screen" && arg.starts_with("--lines") && value.is_some() =>
        {
            usage(format!(
                "Error: Invalid value {:?} for '--lines <N>': expected a whole number from 1 to 2,000.\n  Tip: {}",
                value.unwrap_or_default(),
                help_tip(page)
            ))
        }
        ErrorKind::ValueValidation if page.path == "send" && arg.starts_with("--timeout") => {
            usage(format!(
                "Error: Invalid value {:?} for '--timeout <SECONDS>': {TIMEOUT_RANGE}.\n  Tip: {}",
                value.unwrap_or_default(),
                help_tip(page)
            ))
        }
        ErrorKind::InvalidValue if value == Some("") => {
            option_error(page, &format!("'{arg}' requires a value."))
        }
        // Keep clap's details for malformed option values, repeated options and invalid UTF-8.
        _ => {
            let detail = error.to_string();
            let detail = detail.lines().next().unwrap_or(&detail);
            let detail = detail.strip_prefix("error: ").unwrap_or(detail);
            usage(format!(
                "Error: {detail}\n{}\n  Tip: {}",
                page.usage,
                help_tip(page)
            ))
        }
    }
}

fn passed_separator(words: &[OsString], arg: &str) -> bool {
    words
        .iter()
        .take_while(|word| *word != arg)
        .any(|word| word == "--")
}

fn unknown_start_option(words: &[OsString], option: &str) -> ParseError {
    let has_following_word = words
        .iter()
        .skip_while(|word| {
            word.to_str()
                .is_none_or(|word| word.split('=').next() != Some(option))
        })
        .skip(1)
        .any(|word| word.to_str().is_some_and(|word| !word.starts_with('-')));
    let example = if has_following_word {
        help::page("start")
            .expect("start help page")
            .first_example()
    } else {
        "facade start <CLI>"
    };
    usage(format!(
        "Error: Unknown option '{option}' before <CLI>.\n  \
         Tip: Put Facade Framework options before the CLI name and CLI options after it.\n\
         Example: {example} {option} ...\n\
         Run 'facade start --help' for examples and options."
    ))
}

fn missing_argument(page: &Page, words: &[OsString], error: &clap::Error) -> ParseError {
    let mut operands = words.iter().skip(page.path.split_whitespace().count());
    let given = operands
        .next()
        .and_then(|word| {
            if word == "--" {
                operands.next()
            } else {
                Some(word)
            }
        })
        .map(|word| word.to_string_lossy())
        .unwrap_or_default();
    let missing_first = match error.get(ContextKind::InvalidArg) {
        Some(ContextValue::Strings(missing)) => {
            missing.iter().any(|arg| arg != "<NAME>" && arg != "<TEXT>")
        }
        _ => true,
    };
    let find_agent = "Run 'facade list' to find an agent.";
    let (message, tip) = match page.path {
        "attach" | "screen" => ("No agent was specified.".into(), find_agent),
        "type" => ("An agent and text or keys are required.".into(), find_agent),
        "rename" if missing_first => ("An agent and a new name are required.".into(), find_agent),
        "rename" => (format!("No new name was specified for {given:?}."), ""),
        "machine add" | "machine connect" => return missing_ssh_destination(page),
        "machine remove" => (
            "No machine was specified.".into(),
            "Run 'facade machine list' to find a saved SSH connection.",
        ),
        "machine rename" if missing_first => (
            "A machine and a new name are required.".into(),
            "Run 'facade machine list' to find a machine.",
        ),
        "machine rename" => (
            format!("No new name was specified for machine {given:?}."),
            "",
        ),
        _ => return usage(error.to_string().trim_end()),
    };
    let example = if page.path == "type" {
        TYPE_TEXT_EXAMPLE
    } else {
        page.first_example()
    };
    example_error(page, &message, example, tip)
}

fn missing_ssh_destination(page: &Page) -> ParseError {
    example_error(
        page,
        "No SSH destination was specified.",
        page.first_example(),
        "",
    )
}

fn example_error(page: &Page, message: &str, example: &str, tip: &str) -> ParseError {
    let mut text = format!("Error: {message}\n{}\nExample: {example}", page.usage);
    if !tip.is_empty() {
        text.push_str(TIP);
        text.push_str(tip);
    }
    usage(text)
}

fn extra_argument(page: &Page, given: &str) -> ParseError {
    let command = page.path;
    let message = match command {
        "attach" | "screen" => format!("'facade {command}' accepts only one agent."),
        "status" | "resume" => {
            format!("'facade {command}' accepts at most one positional argument.")
        }
        "list" => "'facade list' does not accept positional arguments.".into(),
        "machine list" => {
            return usage(format!(
                "Error: 'facade {command}' does not accept positional arguments.\n{}",
                page.usage
            ));
        }
        "upgrade" => {
            return usage(format!(
                "Error: 'facade upgrade' does not accept positional arguments.\n{}",
                page.usage
            ));
        }
        "machine remove" => "'facade machine remove' accepts only one machine.".into(),
        "machine rename" => "'facade machine rename' accepts one machine and one new name.".into(),
        "rename" => "'facade rename' accepts one agent and one new name.\n  \
                     Tip: Put names that contain spaces in quotes."
            .into(),
        "send" => "'facade send' accepts one recipient and one message.\n  \
                   Tip: Put messages that contain spaces in quotes."
            .into(),
        _ => format!("Unexpected argument {given:?}."),
    };
    match command {
        "list" => usage(format!(
            "Error: {message}\n{}\n  Tip: {}",
            page.usage,
            help_tip(page)
        )),
        "status" => example_error(page, &message, "facade status a3@devbox", ""),
        "rename" => example_error(page, &message, r#"facade rename Nova "Shell review""#, ""),
        "attach" | "machine remove" | "machine rename" | "send" => {
            example_error(page, &message, page.first_example(), "")
        }
        _ => example_error(page, &message, page.first_example(), &help_tip(page)),
    }
}

fn validate(page: &Page, command: &Command) -> Result<(), ParseError> {
    match command {
        Command::Start {
            options:
                StartOptions {
                    machine: Some(machine),
                    ..
                },
            ..
        } => validate_machine_selector(page, machine)?,
        Command::List {
            local,
            machine: Some(machine),
        } => {
            if *local {
                return Err(local_machine_conflict(page, page.usage));
            }
            validate_machine_selector(page, machine)?;
        }
        Command::Stop {
            agents,
            local,
            machine,
            all,
        } => {
            let mut scopes = [
                (*all, "'--all'"),
                (*local, "'--local'"),
                (machine.is_some(), "'--machine'"),
                (!agents.is_empty(), "<AGENT> targets"),
            ]
            .into_iter()
            .filter_map(|(given, name)| given.then_some(name));
            match (scopes.next(), scopes.next()) {
                (None, _) => {
                    return Err(example_error(
                        page,
                        "No agents were specified.",
                        page.first_example(),
                        "Run 'facade list' to find an agent.",
                    ));
                }
                (Some(first), Some(second)) => {
                    return Err(usage(format!(
                        "Error: Cannot combine {first} with {second}."
                    )));
                }
                _ => {}
            }
            if let Some(machine) = machine {
                validate_machine_selector(page, machine)?;
            }
        }
        Command::Resume {
            local,
            machine,
            detach,
            reference,
        } => {
            if *local && machine.is_some() {
                let listing = page.usage.lines().nth(1).expect("resume listing syntax");
                return Err(local_machine_conflict(
                    page,
                    &format!("Usage: {}", listing.trim_start()),
                ));
            }
            if (*detach || reference.is_some()) && (*local || machine.is_some()) {
                let option = if *local { "--local" } else { "--machine" };
                return Err(usage(format!(
                    "Error: '{option}' is only available when listing resumable agents and saved sessions.\n  \
                     Tip: Use it without '-d' or <REFERENCE>.\n{}\n{}",
                    page.usage,
                    help_tip(page)
                )));
            }
            if *detach && reference.is_none() {
                return Err(usage(
                    "Error: '-d' requires an agent or saved session to resume.\n\
                     Usage: facade resume [-d|--detach] <REFERENCE>\n\
                     Example: facade resume -d a5@laptop\n  \
                     Tip: Run 'facade resume' to find resumable agents and saved sessions.",
                ));
            }
            if let Some(machine) = machine {
                validate_machine_selector(page, machine)?;
            }
        }
        Command::Rename { name, .. } if name.chars().all(is_space) => {
            return Err(example_error(
                page,
                "The agent name cannot be blank.",
                page.first_example(),
                "",
            ));
        }
        Command::Machine {
            action: MachineAction::Rename { name, .. },
        } if !is_machine_name(name) => {
            return Err(usage(format!(
                "Error: Invalid machine name {name:?}.\n  Tip: Use lowercase letters, digits, and hyphens ('-')."
            )));
        }
        Command::Machine {
            action: MachineAction::Remove { machine, .. } | MachineAction::Rename { machine, .. },
        } => validate_machine_selector(page, machine)?,
        Command::Machine {
            action: MachineAction::Add { target, .. } | MachineAction::Connect(target),
        } => {
            if target.home.as_deref() == Some("") {
                return Err(usage(format!(
                    "Error: No path was provided for '--home <PATH>'.\n{}\n  Tip: {}",
                    page.usage,
                    help_tip(page)
                )));
            }
            if page.path == "machine add" {
                for word in target.ssh_args.iter().take_while(|word| *word != "--") {
                    let option = match word.as_str() {
                        "--bidirectional" => "--bidirectional",
                        "--home" => "--home",
                        word if word.starts_with("--home=") => "--home",
                        _ => continue,
                    };
                    return Err(usage(format!(
                        "Error: '{option}' was placed after the SSH arguments.\n  \
                         Tip: Put Facade Framework options before SSH options and the destination.\n{}\n{}",
                        page.usage,
                        help_tip(page)
                    )));
                }
            }
            if let Err(error) = parse_ssh_destination(&target.ssh_args) {
                return Err(match error {
                    SshArgumentError::Destination => missing_ssh_destination(page),
                    _ => usage(format!(
                        "Error: Invalid SSH arguments: {error}.\n  Tip: {}",
                        help_tip(page)
                    )),
                });
            }
        }
        _ => {}
    }
    Ok(())
}

fn local_machine_conflict(page: &Page, syntax: &str) -> ParseError {
    usage(format!(
        "Error: Cannot combine '--local' with '--machine'.\n{syntax}\n  Tip: {}",
        help_tip(page)
    ))
}

fn validate_machine_selector(page: &Page, machine: &str) -> Result<(), ParseError> {
    parse_machine_selector(machine).map_err(|_| {
        usage(format!(
            "Error: Invalid machine name or ID {machine:?}.\n  \
             Tip: Run 'facade machine list' to find a machine name or ID.\n{}",
            help_tip(page)
        ))
    })?;
    Ok(())
}

fn quantity(value: usize) -> String {
    if value < 1_000 {
        return value.to_string();
    }
    format!("{},{:03}", quantity(value / 1_000), value % 1_000)
}

fn validate_message(text: &str) -> Result<(), ParseError> {
    if let Err(problem) = check_message_text(text) {
        if text.trim().is_empty() {
            return Err(usage("Error: Message text cannot be blank."));
        }
        let characters = text.chars().count();
        let lines = text.replace("\r\n", "\n").split(['\n', '\r']).count();
        if characters > MAX_MESSAGE_CHARS || lines > MAX_MESSAGE_LINES {
            return Err(usage(format!(
                "Error: The message is too long ({} characters, {} lines).\n  \
                 Tip: Limit the message to {} characters and {} lines.",
                quantity(characters),
                quantity(lines),
                quantity(MAX_MESSAGE_CHARS),
                quantity(MAX_MESSAGE_LINES)
            )));
        }
        return Err(usage(format!("Error: Invalid message text: {problem}.")));
    }
    Ok(())
}

impl SendOperands {
    fn validate(self, page: &Page) -> Result<Command, ParseError> {
        let wait_for = match (self.wait_delivery, self.wait_reply) {
            (true, true) => {
                return Err(option_error(
                    page,
                    "Cannot combine '--wait-delivery' with '--wait-reply'.",
                ));
            }
            (true, false) => SendWait::Delivery,
            (false, true) => SendWait::Result,
            (false, false) => SendWait::Inbox,
        };
        let Some(to) = self.to else {
            return Err(example_error(
                page,
                "A recipient and message are required.",
                page.first_example(),
                "Run 'facade list' to find an agent or guest.",
            ));
        };
        let Some(text) = self.text else {
            return Err(example_error(
                page,
                &format!("No message was specified for {to:?}."),
                page.first_example(),
                "",
            ));
        };
        validate_message(&text)?;
        Ok(Command::Send {
            to,
            text,
            wait_for,
            timeout: self.timeout,
        })
    }
}

const TYPE_TEXT_EXAMPLE: &str = r#"facade type Nova "hello" -k Enter"#;
const TYPE_KEY_EXAMPLE: &str = "facade type Nova -k Enter";

impl TypeOperands {
    fn validate(self, page: &Page, matches: &ArgMatches) -> Result<Command, ParseError> {
        let Self {
            target,
            mut text,
            enter,
            keys,
        } = self;
        if enter {
            if text.is_empty() {
                return Err(usage(format!(
                    "Error: '--enter' requires <TEXT>.\n  \
                     Tip: Use '-k Enter' to press Enter without typing text.\n\
                     Example: {TYPE_KEY_EXAMPLE}"
                )));
            }
            if text.len() != 1 || !keys.is_empty() {
                return Err(option_error(
                    page,
                    "'--enter' requires a single <TEXT> value with no key options.\n  \
                     Tip: Use '-k Enter' when combining text and keys.",
                ));
            }
        }
        if text.is_empty() && keys.is_empty() {
            return Err(example_error(
                page,
                &format!("No text or keys were specified for {:?}.", target.agent),
                TYPE_TEXT_EXAMPLE,
                "",
            ));
        }
        for segment in &text {
            validate_type_text(page, segment)?;
        }
        if !keys.is_empty() {
            validate_type_keys(page, &keys)?;
        }

        let input = match (text.len(), keys.is_empty()) {
            (1, true) => TerminalInput::Text {
                text: text.pop().expect("single text operand"),
                enter,
            },
            (0, false) => TerminalInput::Keys { keys },
            _ => {
                let text_steps = matches
                    .indices_of("text")
                    .into_iter()
                    .flatten()
                    .zip(text.into_iter().map(|text| InputStep::Text { text }));
                let key_steps = matches
                    .indices_of("keys")
                    .into_iter()
                    .flatten()
                    .zip(keys.into_iter().map(|key| InputStep::Key { key }));
                let mut indexed: Vec<_> = text_steps.chain(key_steps).collect();
                indexed.sort_unstable_by_key(|(index, _)| *index);
                TerminalInput::Sequence {
                    steps: indexed.into_iter().map(|(_, step)| step).collect(),
                }
            }
        };
        if input.typing_bytes().expect("validated text and keys") > MAX_INPUT_BYTES {
            return Err(usage(format!(
                "Error: Input exceeds the {} KiB limit for 'facade type'.\n  \
                 Tip: Split the input into smaller commands.",
                MAX_INPUT_BYTES / 1024
            )));
        }
        Ok(Command::Type { target, input })
    }
}

fn validate_type_text(page: &Page, text: &str) -> Result<(), ParseError> {
    if text.is_empty() {
        return Err(example_error(
            page,
            "Text to type cannot be empty.",
            TYPE_TEXT_EXAMPLE,
            "",
        ));
    }
    if let Some(control) = text.chars().find(|ch| ch.is_control()) {
        return Err(usage(format!(
            "Error: Text contains the control character U+{:04X}.\n  \
             Tip: Use '-k' or '--key' to press a key.\n\
             Example: {TYPE_KEY_EXAMPLE}",
            u32::from(control)
        )));
    }
    Ok(())
}

fn validate_type_keys(page: &Page, keys: &[String]) -> Result<(), ParseError> {
    match key_problems(keys).next() {
        Some(KeyProblem::Unknown { given, .. }) => Err(usage(format!(
            "Error: Unknown key {given:?}.\n  \
             Tip: Use one of these keys: {}, Ctrl+A to Ctrl+Z, or a single character.\n\
             Example: {TYPE_KEY_EXAMPLE}",
            NAMED_KEYS.join(", ")
        ))),
        Some(KeyProblem::Count(count)) => Err(usage(format!(
            "Error: 'facade type' accepts at most {MAX_KEYS} keys, but received {count}.\n  \
             Tip: Split the key presses into smaller commands.\n{}",
            help_tip(page)
        ))),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_rejects_return_as_an_unknown_key() {
        let words = ["facade", "type", "Nova", "--key", "Return"].map(OsString::from);
        let Err(ParseError::Usage(message)) = parse_from(&words) else {
            panic!("Return should be a Shell usage error");
        };
        assert_eq!(
            message,
            concat!(
                "Error: Unknown key \"Return\".\n",
                "  Tip: Use one of these keys: Enter, Esc, Tab, Shift+Tab, Backspace, Delete, Up, Down, Left, Right, Home, End, PageUp, PageDown, Space, Ctrl+A to Ctrl+Z, or a single character.\n",
                "Example: facade type Nova -k Enter"
            )
        );

        for key in ["eNtEr", "ctrl+m", "界"] {
            let words = ["facade", "type", "Nova", "--key", key].map(OsString::from);
            assert!(
                matches!(
                    parse_from(&words).map(|parsed| parsed.command),
                    Ok(Some(Command::Type {
                        input: TerminalInput::Keys { keys },
                        ..
                    })) if keys == [key]
                ),
                "{key}"
            );
        }
    }

    #[test]
    fn public_machine_selectors_are_checked_before_dispatch() {
        for command in [
            &["start", "--machine", "user@devbox", "codex"][..],
            &["list", "--machine", "user@devbox"],
            &["resume", "--machine", "user@devbox"],
            &["stop", "--machine", "user@devbox"],
            &["machine", "remove", "user@devbox"],
            &["machine", "remove", "--bidirectional", "user@devbox"],
            &["machine", "rename", "user@devbox", "lab"],
        ] {
            let words: Vec<_> = std::iter::once("facade")
                .chain(command.iter().copied())
                .map(OsString::from)
                .collect();
            let Err(ParseError::Usage(message)) = parse_from(&words) else {
                panic!("expected an invalid machine selector in {command:?}");
            };
            assert!(message.starts_with("Error: Invalid machine name or ID \"user@devbox\"."));
        }

        for selector in ["devbox", "9A0D44B2", "9a0d44b2-b6bf-46ab-840c-c23191867395"] {
            let words = ["facade", "list", "--machine", selector].map(OsString::from);
            assert!(parse_from(&words).is_ok(), "{selector}");
        }
    }
}
