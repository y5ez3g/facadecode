//! Checks daemon requests on Unix and Windows, handles `hello` and `agent.stop`, and rejects
//! unknown methods. Defines the resolved launch arguments and the stop timeout.

#![allow(
    clippy::result_large_err,
    reason = "Keeper requests return the shared API v1 error by value"
)]

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::{Duration, Instant};

use facade_base::api_v1::keeper::{
    self, HelloResult, KeeperCall, StartArgs, StopArgs, methods, project_error,
};
use facade_base::api_v1::{ApiVersion, ErrorBody, Request};
use facade_base::model::agent::LaunchCommand;
use facade_base::model::error::{ErrorBody as RuntimeError, Reason};
use facade_base::process::ProcessIdentity;
use facade_base::test_points::gate_for_test;

use crate::cli::Cli;

/// From a stop's hang-up to its kill, unless the CLI ends first.
pub(crate) const STOP_TIMEOUT: Duration = Duration::from_secs(3);

/// Builds the `hello` reply with the API version, the keeper's build, the list of CLIs it holds and
/// the `stop_receipts` flag.
pub(crate) fn hello(api_version: ApiVersion, clis: &HashMap<String, Cli>) -> HelloResult {
    HelloResult {
        api_version,
        build: facade_base::build::id(),
        agents: clis.values().map(Cli::as_held).collect(),
        stop_receipts: true,
    }
}

/// Begins stopping the CLI in response to `agent.stop`. The keeper reports the exit separately.
pub(crate) fn stop(
    framework: &Path,
    clis: &mut HashMap<String, Cli>,
    args: &StopArgs,
) -> Result<(), ErrorBody> {
    let cli = clis
        .get_mut(&args.agent_id)
        .ok_or_else(|| not_held(&args.agent_id))?;
    accept_creator_stop(framework, args, cli.process(), cli.is_stopping())?;
    cli.begin_stop(Instant::now());
    gate_for_test("keeper-stop-accepted");
    Ok(())
}

/// Saves positive evidence of a creator stop before acting on the request.
fn accept_creator_stop(
    framework: &Path,
    args: &StopArgs,
    process: &ProcessIdentity,
    stopping: bool,
) -> Result<(), ErrorBody> {
    let Some(creator) = &args.creator_stop else {
        return Ok(());
    };
    if creator != process {
        return Err(ErrorBody::invalid_argument(
            "The stop names another process",
        ));
    }
    let storage_error = |error| project_error(RuntimeError::internal(error));
    if stopping {
        if facade_base::stop_receipt::exists(framework, &args.agent_id, creator)
            .map_err(storage_error)?
        {
            return Ok(());
        }
        return Err(ErrorBody::invalid_argument(
            "A stop request is already pending for this process",
        ));
    }
    facade_base::stop_receipt::record(framework, &args.agent_id, creator).map_err(storage_error)
}

/// The resolved start the keeper executes.
pub(crate) struct KeeperStartArgs {
    pub(crate) agent: String,
    pub(crate) launch: LaunchCommand,
    pub(crate) env: BTreeMap<String, String>,
    pub(crate) cols: u16,
    pub(crate) rows: u16,
}

impl From<StartArgs> for KeeperStartArgs {
    fn from(args: StartArgs) -> Self {
        Self {
            agent: args.agent_id,
            launch: LaunchCommand::from_words(args.command, args.cwd),
            env: args.env,
            cols: args.size.cols,
            rows: args.size.rows,
        }
    }
}

pub(crate) enum AdmittedRequest {
    Hello(ApiVersion),
    Call(KeeperCall),
}

/// Classifies a request and applies the shared hello and call checks.
pub(crate) fn admit(
    request: Request,
    greeted: bool,
    has_terminal: bool,
) -> Result<AdmittedRequest, ErrorBody> {
    let Request { method, params, .. } = request;
    match method.as_str() {
        methods::HELLO if greeted => Err(ErrorBody::invalid_argument(
            "hello was already received on this connection",
        )),
        methods::HELLO if has_terminal => Err(unexpected_terminal()),
        methods::HELLO => {
            let params = keeper::decode_hello(params)?;
            keeper::select_version(&params.api_versions).map(AdmittedRequest::Hello)
        }
        methods::CALL if !greeted => Err(ErrorBody::invalid_argument(
            "Send hello before other requests",
        )),
        methods::CALL => {
            let call = keeper::decode_call(params)?;
            if has_terminal && !matches!(&call, KeeperCall::Sync(_)) {
                return Err(unexpected_terminal());
            }
            Ok(AdmittedRequest::Call(call))
        }
        _ if has_terminal => Err(unexpected_terminal()),
        _ => Err(ErrorBody::method_not_found(format!(
            "Unknown method {method}; keeper protocol methods: hello, call"
        ))),
    }
}

fn unexpected_terminal() -> ErrorBody {
    ErrorBody::invalid_argument("Only agent.sync requests may carry a terminal")
}

/// Returns the error for a start request when the keeper already holds a CLI for `agent`.
pub(crate) fn already_held(agent: &str) -> ErrorBody {
    ErrorBody::invalid_argument(format!("{agent} already has a CLI"))
}

/// Returns the error for a request when the keeper holds no CLI for `agent`.
pub(crate) fn not_held(agent: &str) -> ErrorBody {
    project_error(RuntimeError::new(
        Reason::NotFound,
        format!("no CLI is held for {agent}"),
    ))
}
