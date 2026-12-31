//! Agent identity, records and presentation state.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::process::{EndReason, ProcessExit, ProcessState};

impl ManagedAgent {
    pub fn reference(&self) -> AgentRef {
        AgentRef {
            machine_id: self.machine_id.clone(),
            agent_id: self.agent_id.clone(),
        }
    }

    pub fn creator_ref(&self) -> Option<AgentRef> {
        Some(AgentRef {
            machine_id: self
                .creator_machine_id
                .as_ref()
                .unwrap_or(&self.machine_id)
                .clone(),
            agent_id: self.creator.clone()?,
        })
    }
}

/// A CLI a start can run: an entry of Facade Framework's settings file (SET-6, SET-8, SET-17).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CliInfo {
    /// The name a start gives: a built-in's, such as `claude`, or the name of a CLI the settings
    /// file adds.
    pub cli: String,
    /// The name people know it by: a built-in's, such as `Claude Code`, or an added CLI's own.
    pub display_name: String,
    /// Whether it can be started: its entry is right and its program is found.
    pub available: bool,
    /// Why it cannot be started: what is wrong with its entry, or that its program cannot run where
    /// it would start, each said by its setting. Omitted where it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// A built-in CLI whose entry has no problem and names no program of its own, and whose
    /// program is not found where the start would run: not installed. Only with `available` false.
    /// A client may leave it out of its list instead of showing it as one that cannot start.
    /// Omitted otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_installed: bool,
    /// Whether a start can choose its model and its effort (SET-12).
    pub overrides: Overrides,
}

/// Whether a start can choose a CLI's model and its effort.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Overrides {
    pub model: bool,
    pub effort: bool,
}

/// `count` agents in words: `1 agent`, `3 agents`.
pub fn agents_word(count: usize) -> String {
    if count == 1 {
        "1 agent".into()
    } else {
        format!("{count} agents")
    }
}

/// An agent record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ManagedAgent {
    /// The stable ID is `a` followed by a number. It is unique within its Facade home while
    /// that home's SQLite database (`framework/facade.db`) retains the agent number counter.
    pub agent_id: String,
    /// The copyable address, including a machine selector. The serving daemon fills client views.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// The label in the serving client's machine view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The running machine is currently unreachable.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unreachable: bool,
    /// The display name. Names are nonempty but may repeat.
    pub name: String,
    /// The CLI: the name of its entry in Facade Framework's settings file, a built-in's such as `claude` or
    /// an added one such as `Codex · work` (SET-6, SET-8, SET-17), or the program's file name for a
    /// program started by its path or name.
    pub cli: String,
    /// The CLI's working folder at startup.
    pub cwd: String,
    /// The ID of the Facade Framework machine that runs the agent.
    pub machine_id: String,
    /// The ID of its location: the location `cwd` is, or the innermost one that contains `cwd`.
    pub location_id: String,
    /// The CLI's process ID. Omitted for a guest, whose process Facade Framework does not know.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// Whether the CLI is running or ended.
    pub process: ProcessState,
    /// Terminal width in columns. Omitted for a guest, which has no terminal of Facade Framework's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    /// Terminal height in rows. Omitted for a guest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
    /// The start time in UTC ISO 8601 format with milliseconds.
    pub created_at: String,
    /// The agent whose client started it. Omitted where the person started it, and for a guest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator: Option<String>,
    /// The creator's machine ID. Omitted when it is the record's own machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator_machine_id: Option<String>,
    /// The first agent of its creation tree: itself where it has no creator, or else its creator's
    /// root. It stays when agents of the tree end or go.
    pub root: String,
    /// The root agent's machine ID. Omitted when it is the record's own machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_machine_id: Option<String>,
    /// Whether its run has YOLO on: its CLI runs without asking, and it reaches every agent. With
    /// YOLO off, its CLI runs as it natively does, and it reaches only the agents of its creation
    /// tree. A launch takes it from Facade Framework's settings file, `facade.json`, as it is accepted; a
    /// guest as it joins.
    pub yolo: bool,
    /// The recorded exit. Omitted while the agent is running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<ProcessExit>,
    /// The ID of the CLI session the agent's CLI last reported, which `agent.resume` continues.
    /// Omitted until one is reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// What the agent is doing.
    pub state: ManagedAgentState,
    /// More about the state: what the CLI waits for, its own words, how its process ended, or why
    /// the state is unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_detail: Option<StateDetail>,
    /// The last thing that went into the agent's message input. Omitted until something has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<Said>,
    /// Whether the agent's CLI got Facade Framework's tools.
    pub tools_state: ToolsState,
    /// Why the agent's CLI has no Facade Framework tools. Omitted unless they are unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools_reason: Option<ToolsReason>,
    /// A guest: a session of a CLI the person started outside Facade Framework, which joined through the
    /// CLI's hooks. Its terminal is not Facade's: Facade cannot read its screen, type into it,
    /// resize, stop or resume it. Omitted for an agent Facade Framework started.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub guest: bool,
}

/// Whether an agent's CLI got Facade Framework's tools: `facade-mcp`, the MCP server that a CLI started
/// by its rule is given for its run (START-46).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolsState {
    /// The CLI was not given the tools: it has no rule, or its rule does not give them.
    NotInjected,
    /// The tools had not connected yet. Only Facade Framework 0.1.1 and earlier send this.
    Connecting,
    /// The CLI was given the tools for the run in progress.
    Available,
    /// The CLI has no tools to use; `tools_reason` says why.
    Unavailable,
    /// A state this build does not recognize. The daemon never sends it.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}

/// Why an agent's CLI has no Facade Framework tools to use.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolsReason {
    /// Facade Framework could not give them to this run's CLI; the daemon's log says why.
    NotGiven,
    /// Its Facade Framework server did not connect in time. Only Facade Framework 0.1.1 and earlier
    /// send this.
    NotConnected,
    /// Startup did not confirm Facade Framework's tools before the CLI's first turn. Only Facade
    /// Framework 0.1.1 and earlier send this.
    NotStarted,
    /// Its Facade Framework server's last connection closed while the run went on. Only Facade
    /// Framework 0.1.1 and earlier send this.
    Disconnected,
    /// The CLI ended.
    Ended,
    /// A reason this build does not recognize. The daemon never sends it.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}

impl ToolsReason {
    /// The reason as words a person reads after the tools' state:
    /// `its connection to the Facade Framework server closed`.
    pub fn words(self) -> &'static str {
        match self {
            ToolsReason::NotGiven => {
                "Facade Framework tools were not provided to its CLI; its launch notes explain why"
            }
            ToolsReason::NotConnected => {
                "its Facade Framework tools did not connect within 30 seconds of startup"
            }
            ToolsReason::NotStarted => "its first turn may run without Facade Framework tools",
            ToolsReason::Disconnected => "its connection to the Facade Framework server closed",
            ToolsReason::Ended => "its CLI ended",
            ToolsReason::Unknown => "a reason this version does not recognize",
        }
    }
}

/// What an agent is doing, from its CLI's own status reports, from its screen where its CLI's rule
/// reads it, and from Facade Framework's own facts. The first state that holds, in this order, is the
/// agent's: `waiting_for_you`, `error`, `just_done`, `working`, `idle`, `starting`, then `unknown`;
/// `ended` once its process ended.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ManagedAgentState {
    /// The daemon is waiting for the CLI or its tools to become ready after start or resume.
    Starting,
    /// The CLI is working or stopped working less than two seconds ago.
    Working,
    /// The CLI waits for the person; `state_detail.kind` says for what. A menu or question it draws
    /// in place of its input counts, with `kind` `unknown` where it did not say, also while it
    /// starts.
    WaitingForYou,
    /// A turn ended while no terminal showed the agent. It stays so until one does. Work before the
    /// CLI is asked to do anything is no turn: an Enter typed into it asks, unless it answers a
    /// question the CLI shows. Words after the CLI's name at its start are the CLI's own and ask
    /// nothing.
    JustDone,
    /// The CLI is not working and waits for nothing.
    Idle,
    /// The CLI reported an error, its screen shows a failed turn, or it missed its startup deadline.
    Error,
    /// The CLI's process ended; `state_detail.how` says how, where that is known.
    Ended,
    /// Nothing shows what the CLI is doing; `state_detail.reason` says why.
    Unknown,
    /// A state this build does not recognize. The daemon never sends it.
    #[serde(other)]
    #[schemars(skip)]
    Unrecognized,
}

/// More about an agent's state.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
pub struct StateDetail {
    /// What the CLI waits for, on `waiting_for_you`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<WaitKind>,
    /// The CLI's words on a wait or error, or Facade's explanation of its startup error.
    /// Untrusted text on one line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// How the process ended, on `ended`. Omitted when its exit status is unavailable and no stop
    /// ended it; `exit.reason` says what is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how: Option<HowEnded>,
    /// Who asked for the stop, with `how` `stopped`. Omitted when the daemon does not know: a stop
    /// accepted before the daemon was replaced, or one saved by an earlier build (LIFE-15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<Stopper>,
    /// Why nothing shows what the CLI is doing, on `unknown`, or what Facade Framework found wrong, on an
    /// `error` it found: a start that showed nothing, or tools the CLI cannot use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<StateReason>,
}

/// Why nothing shows what an agent's CLI is doing, or what Facade Framework found wrong with it.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StateReason {
    /// `unknown`: a program without a rule has shown nothing of what it is doing since it started.
    NotShown,
    /// `unknown`: the CLI asked to report what it is doing and has not reported since.
    Asked,
    /// `unknown`: the CLI took back what it reported, or a full reset or a shell's new prompt ended
    /// it.
    TakenBack,
    /// `unknown`: the CLI's screen shows nothing its rule recognizes.
    Unrecognized,
    /// `error`: a CLI started by its rule's name showed nothing of what it is doing within 30
    /// seconds of its start or resume.
    NotReady,
    /// `error`: the CLI cannot use the Facade Framework tools it was given; `tools_reason` says why.
    ToolsUnavailable,
    /// A reason this build does not recognize. The daemon never sends it.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}

impl StateReason {
    /// The reason as words a person reads after the state: `its CLI's previous status no longer
    /// applies`.
    pub fn words(self) -> &'static str {
        match self {
            StateReason::NotShown => "its CLI's activity has not been determined since startup",
            StateReason::Asked => {
                "its CLI checked for status reporting support but has not reported its status since then"
            }
            StateReason::TakenBack => "its CLI's previous status no longer applies",
            StateReason::Unrecognized => {
                "its CLI's activity could not be determined from its screen"
            }
            StateReason::NotReady => {
                "its CLI's activity could not be determined within 30 seconds of startup"
            }
            StateReason::ToolsUnavailable => {
                "its CLI cannot use the Facade Framework tools it was given"
            }
            StateReason::Unknown => "a reason this version does not recognize",
        }
    }
}

/// What a CLI waits for.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WaitKind {
    /// The person's permission to go on.
    Permission,
    /// The person's answer to a question.
    Question,
    /// The person to sign in.
    Auth,
    /// The CLI did not say.
    Unknown,
    /// A kind this build does not recognize. The daemon never sends it.
    #[serde(other)]
    #[schemars(skip)]
    Unrecognized,
}

impl WaitKind {
    /// What the CLI waits for and, on a second line, what its creator can do about it. Only a sign-in
    /// is not for another agent to answer.
    pub fn waiting_for(self) -> &'static str {
        match self {
            Self::Auth => {
                "The CLI is waiting for the user to sign in.\n\
                 Use `read_screen` to review the prompt. Ask the user to sign in."
            }
            _ => {
                "The CLI is waiting for a response.\n\
                 Use `read_screen` to review the prompt. Respond with `press_keys` or `type_text`."
            }
        }
    }
}

/// How an agent's process ended.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HowEnded {
    /// It exited with code 0.
    Normal,
    /// A stop that a person or an agent asked for ended it; `stopped_by` says who, where known.
    Stopped,
    /// It exited with another code, or a signal ended it.
    Crashed,
    /// A value this build does not recognize. The daemon never sends it.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}

/// What a notice says of how a run ended.
pub fn exit_words(exit: &ProcessExit, how: Option<HowEnded>) -> String {
    let signal = exit
        .signal
        .as_deref()
        .map(crate::model::terminal::display_name);
    let closed = exit.reason == Some(EndReason::TerminalClosed);
    let words = match (exit.code, signal, how == Some(HowEnded::Stopped)) {
        (Some(code), _, false) => format!("exited with code {code}"),
        (Some(code), _, true) => format!("exited with code {code} after a stop request"),
        (None, Some(signal), false) => format!("was terminated by signal {signal}"),
        (None, Some(signal), true) => format!("was stopped by signal {signal}"),
        (None, None, false) if closed => "exited after its terminal closed".into(),
        (None, None, true) if closed => "was stopped after its terminal closed".into(),
        (None, None, false) => "ended without a recorded exit status".into(),
        (None, None, true) => "was stopped without a recorded exit status".into(),
    };
    format!("The CLI {words}.")
}

/// What a notice says of an agent in Error: its CLI's own words, else what is known of the cause.
pub fn error_words(detail: Option<&StateDetail>, tools: Option<ToolsReason>) -> String {
    // Where the detail has a reason, its text is Facade's.
    let said = detail.filter(|detail| detail.reason.is_none());
    match (said.and_then(|detail| detail.text.as_deref()), tools) {
        (Some(text), _) => {
            let text = crate::model::terminal::display_name(text);
            format!("The CLI reported “{text}”.")
        }
        (None, Some(ToolsReason::NotGiven)) => {
            "The CLI started without Facade Framework tools.".into()
        }
        (None, Some(ToolsReason::NotConnected)) => {
            "The CLI did not connect to the Facade Framework server within 30 seconds of startup."
                .into()
        }
        (None, _) => "The CLI reported an error without further details.".into(),
    }
}

/// The latest submission through an agent's terminal, from a person, an `agent.type` call with
/// `enter`, or a message Facade Framework delivered.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
pub struct Said {
    /// The text on one line, at most 1,024 characters.
    pub text: String,
    /// Who said it: an agent ID, or `human` for the person.
    pub from: String,
    /// The agent's name when it said it. Omitted for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_name: Option<String>,
    /// When, in UTC ISO 8601 format with milliseconds.
    pub at: String,
}

/// A change in the daemon's agent view before choosing a client representation.
#[derive(Clone, Debug)]
pub enum AgentsUpdate {
    Updated {
        agent: Box<ManagedAgent>,
    },
    Removed {
        machine_id: String,
        agent_id: String,
    },
}

/// Whether `text` can be a CLI's session ID, or a CLI's name: 1 to 128 letters, digits, `_`, `.`,
/// `:` and `-`. Claude Code, Codex, Muse Code and Pi give UUIDs, OpenCode IDs such as
/// `ses_e3274d49fffen6SKUCQGgsRrNF`.
pub fn is_session_id(text: &str) -> bool {
    (1..=128).contains(&text.len())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-'))
}

/// An agent's durable identity, independently of names and routes.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct AgentRef {
    pub machine_id: String,
    pub agent_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    Managed,
    Guest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CreatorKind {
    Agent,
    CommandLine,
    VsCode,
}

/// The source of an agent's start, as displayed to the caller.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentCreator {
    Agent { address: String },
    CommandLine,
    VsCode,
}

/// Who asked for the stop that ended an agent: an agent, or a person in the Shell or in the Facade
/// Extension (LIFE-15).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Stopper {
    Agent {
        machine_id: String,
        agent_id: String,
    },
    CommandLine,
    VsCode,
    /// A kind this build does not recognize, kept by a later build.
    #[serde(other)]
    #[schemars(skip)]
    Unrecognized,
}

impl Stopper {
    pub fn agent(agent: &AgentRef) -> Self {
        Self::Agent {
            machine_id: agent.machine_id.clone(),
            agent_id: agent.agent_id.clone(),
        }
    }

    /// The stopping agent, for a stop an agent asked for.
    pub fn agent_ref(&self) -> Option<AgentRef> {
        match self {
            Self::Agent {
                machine_id,
                agent_id,
            } => Some(AgentRef {
                machine_id: machine_id.clone(),
                agent_id: agent_id.clone(),
            }),
            _ => None,
        }
    }
}

/// Who asked for an agent's stop, as displayed to the caller.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentStopper {
    Agent { address: String },
    CommandLine,
    VsCode,
}

/// A saved session that matched the requested session ID.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionMatch {
    /// The full CLI session ID.
    pub id: String,
    pub cli: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// The identity and state of the reachable agent selected by an operation or offered as a match.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentLabel {
    pub reference: AgentRef,
    /// The agent's address in the requesting daemon's machine view.
    pub address: String,
    pub name: String,
    pub cli: String,
    pub state: AgentState,
    /// The managed agent has a recorded session that Facade Framework can resume.
    pub resumable: bool,
}

/// The agent's current state.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    /// The daemon is waiting for the CLI or its tools to become ready after start or resume.
    Starting,
    /// The CLI is working or stopped working less than two seconds ago.
    Working,
    /// The CLI waits for the person; `state_detail.kind` says for what. A menu or question it draws
    /// in place of its input counts, with `kind` `unknown` where it did not say, also while it
    /// starts.
    WaitingForYou,
    /// A turn ended while no terminal showed the agent. It stays so until one does. Work before the
    /// CLI is asked to do anything is no turn: an Enter typed into it asks, unless it answers a
    /// question the CLI shows. Words after the CLI's name at its start are the CLI's own and ask
    /// nothing.
    JustDone,
    /// The CLI is not working and waits for nothing.
    Idle,
    /// The CLI reported an error, its screen shows a failed turn, or it missed its startup deadline.
    Error,
    /// The CLI's process ended; `state_detail.how` says how, where that is known.
    Ended,
    /// Nothing shows what the CLI is doing; `state_detail.reason` says why.
    Unknown,
    /// A Guest is connected and can take messages.
    Online,
    /// A state this build does not recognize. The daemon never sends it.
    #[serde(other)]
    #[schemars(skip)]
    Unrecognized,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    Shell,
    VsCode,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttachmentInfo {
    pub kind: AttachmentKind,
    pub machine_id: String,
}

/// The program, arguments and working folder for a CLI run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchCommand {
    /// The program to start.
    pub program: String,
    /// The arguments to pass to the program.
    pub args: Vec<String>,
    /// The working folder.
    pub folder: String,
}

impl LaunchCommand {
    /// Splits a legacy command vector. An empty vector leaves an empty program for the
    /// receiving operation to refuse.
    pub fn from_words(command: Vec<String>, folder: String) -> Self {
        let mut words = command.into_iter();
        let program = words.next().unwrap_or_default();
        Self {
            program,
            args: words.collect(),
            folder,
        }
    }

    /// The old wire formats put the program before the CLI's arguments.
    pub fn into_words(self) -> (Vec<String>, String) {
        let command = std::iter::once(self.program).chain(self.args).collect();
        (command, self.folder)
    }
}

#[cfg(test)]
mod tests {
    use super::super::message::TextWritten;
    use super::*;
    use serde_json::json;

    #[test]
    fn a_state_s_reason_is_a_value_with_its_words_and_one_this_build_does_not_know_reads_as_unknown()
     {
        let reasons = [
            (StateReason::NotShown, "not_shown"),
            (StateReason::Asked, "asked"),
            (StateReason::TakenBack, "taken_back"),
            (StateReason::Unrecognized, "unrecognized"),
            (StateReason::NotReady, "not_ready"),
        ];
        for (reason, name) in reasons {
            assert_eq!(serde_json::to_value(reason).unwrap(), json!(name));
            assert_eq!(
                serde_json::from_value::<StateReason>(json!(name)).unwrap(),
                reason
            );
            assert!(
                reason.words().starts_with("its "),
                "{reason:?} reads after the state"
            );
        }
        assert_eq!(
            serde_json::from_value::<StateReason>(json!("asleep")).unwrap(),
            StateReason::Unknown
        );
        let detail = StateDetail {
            reason: Some(StateReason::NotReady),
            ..StateDetail::default()
        };
        assert_eq!(
            serde_json::to_value(detail).unwrap(),
            json!({ "reason": "not_ready" })
        );
    }

    /// LIFE-31. The first fact that was recorded says how a run ended.
    #[test]
    fn a_notice_tells_an_exit_by_its_code_else_its_signal_else_its_terminal() {
        let told = |code, signal: Option<&str>, reason| {
            let exit = ProcessExit {
                code,
                signal: signal.map(Into::into),
                reason,
                at: "2026-12-30T00:00:00.000Z".into(),
            };
            [HowEnded::Crashed, HowEnded::Stopped].map(|how| exit_words(&exit, Some(how)))
        };
        let closed = Some(EndReason::TerminalClosed);
        assert_eq!(
            told(Some(1), None, closed),
            [
                "The CLI exited with code 1.",
                "The CLI exited with code 1 after a stop request."
            ]
        );
        assert_eq!(
            told(None, Some("SIGKILL"), closed),
            [
                "The CLI was terminated by signal SIGKILL.",
                "The CLI was stopped by signal SIGKILL."
            ]
        );
        assert_eq!(
            told(None, None, closed),
            [
                "The CLI exited after its terminal closed.",
                "The CLI was stopped after its terminal closed."
            ]
        );
        assert_eq!(
            told(None, None, None),
            [
                "The CLI ended without a recorded exit status.",
                "The CLI was stopped without a recorded exit status."
            ]
        );
    }

    /// LIFE-31. Only what a CLI said itself is quoted. Facade's own words for a reason are not.
    #[test]
    fn a_notice_quotes_a_cli_s_own_error_and_names_only_a_known_cause() {
        let detail = |reason, text: Option<&str>| StateDetail {
            reason,
            text: text.map(Into::into),
            ..StateDetail::default()
        };
        let tools = Some(StateReason::ToolsUnavailable);
        for (detail, tools, words) in [
            (
                detail(None, Some("out of credits")),
                None,
                "The CLI reported “out of credits”.",
            ),
            (
                detail(tools, None),
                Some(ToolsReason::NotGiven),
                "The CLI started without Facade Framework tools.",
            ),
            (
                detail(tools, Some("its tools did not connect")),
                Some(ToolsReason::NotConnected),
                "The CLI did not connect to the Facade Framework server within 30 seconds of startup.",
            ),
            (
                detail(tools, Some("its connection closed")),
                Some(ToolsReason::Disconnected),
                "The CLI reported an error without further details.",
            ),
        ] {
            assert_eq!(error_words(Some(&detail), tools), words);
        }
        assert_eq!(
            error_words(None, None),
            "The CLI reported an error without further details."
        );
    }

    #[test]
    fn values_this_build_does_not_know_read_as_unknown() {
        assert_eq!(
            serde_json::from_str::<ProcessState>("\"hibernating\"").unwrap(),
            ProcessState::Unknown
        );
        // `unknown` is a value of its own where a type has `Unrecognized`.
        assert_eq!(
            serde_json::from_str::<TextWritten>("\"unknown\"").unwrap(),
            TextWritten::Unknown
        );
        assert_eq!(
            serde_json::from_str::<TextWritten>("\"most\"").unwrap(),
            TextWritten::Unrecognized
        );
        // LIFE-15: a stopper of a kind a later build adds, with fields of its own.
        assert_eq!(
            serde_json::from_str::<Stopper>(r#"{"kind":"timer","after_ms":5}"#).unwrap(),
            Stopper::Unrecognized
        );
    }
}
