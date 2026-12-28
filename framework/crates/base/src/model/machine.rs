//! Machine identity, routes and location data.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::agent::CliInfo;

/// A place an agent can work: a window's folder, or a checkout of a Git repository one of its
/// folders is in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkingLocation {
    /// `loc-` followed by 16 hexadecimal digits of the SHA-256 of the location's path: the same in
    /// every window that lists it.
    pub location_id: String,
    /// The checkout's branch, or else the folder's name.
    pub label: String,
    /// The absolute path, with symbolic links resolved.
    pub path: String,
    /// What the location is: a folder, a repository's main checkout, or a linked worktree.
    pub kind: LocationKind,
}

/// The ID of the location at `path`: `loc-` followed by the first 16 hexadecimal digits of the
/// SHA-256 of the path.
pub fn location_id(path: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest: String = Sha256::digest(path.as_bytes())
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("loc-{digest}")
}

/// What a location is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LocationKind {
    /// A folder outside any Git checkout, or one inside a checkout that is not its root.
    Folder,
    /// A repository's main checkout.
    #[serde(rename = "main")]
    MainCheckout,
    /// A linked worktree of a repository.
    Worktree,
    /// A kind this build does not recognize.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}

/// What a worktree creation that failed partway made, which stays: its branch, its folder, or both.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Kept {
    /// The branch it made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The folder it made, an absolute path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// A machine's persistent identity and current display name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MachineIdentity {
    pub machine_id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MachineQueryStatus {
    Answered,
    Unavailable,
    TimedOut,
    Error,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct CliListResult {
    pub clis: Vec<CliInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings_problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MachineIdConflict {
    pub machine_id: String,
    /// Both conflicting connection paths, including their sources.
    pub paths: [String; 2],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SshInteraction {
    pub reason: String,
    /// The complete command and arguments with which to repair the saved connection.
    pub command: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionOutcome {
    NotExecuted,
    OutcomeUnknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Unavailable {
    pub execution: ExecutionOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<MachineIdentity>,
    /// Complete addresses returned before a name lookup could finish.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub matches: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unanswered: Vec<MachineIdentity>,
}

/// Why a machine that is not connected could not be reached, where the error's message names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Unreached {
    /// This machine has no saved connection to it, and no saved route to it through another.
    NoSavedConnection,
    /// The saved connection to the first machine on its route failed.
    SavedHop,
    /// Facade Framework is not installed there, and the request, which only wakes, installed
    /// nothing.
    NotInstalled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MachineState {
    Online,
    Connecting,
    /// A saved connection without an active session or an observed failure.
    Disconnected,
    Sleeping,
    Unreachable,
    SshInteractionRequired,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MachineQueryResult {
    pub machine_id: String,
    pub short_id: String,
    pub name: String,
    pub selector: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    pub state: MachineState,
    /// Whether this query obtained the machine's contribution.
    pub status: MachineQueryStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh_error: Option<String>,
    /// The reason this query failed, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Why Facade Framework on the agent's machine runs on Windows in a login without a desktop, where
/// some CLIs cannot find their programs or sign-ins (START-65).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutsideDesktop {
    // Its account had no signed-in desktop session when it started.
    SignedOut,
    // The scheduled task that would have started it in the desktop failed.
    TaskFailed,
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}
