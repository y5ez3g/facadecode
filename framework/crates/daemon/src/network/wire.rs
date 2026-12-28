//! The API v1 introduction and JSON-RPC lines carried by each end of a machine session.

use std::io;
use std::time::Duration;

use facade_base::api_v1::daemon::{
    self, AdvertiseParams, AgentStart, ClientKind, ConnectedMachine, ForwardParams, ForwardRequest,
    HelloParams, MachineHelloParams, methods,
};
use facade_base::api_v1::{
    ApiVersion, ApiVersions, EmptyResult, ErrorBody, ErrorData, MAX_LINE_BYTES, MachineMessage,
    MalformedRequest, Operation, Request, Response, ResponseBody, Topic, decode_arguments,
    encode_line, parse_request, read_machine_message,
};
use facade_base::model::machine::{ExecutionOutcome, MachineIdentity};
use facade_base::ssh::SshArgumentError;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::Instant;

pub(super) const INTRODUCTION_TIMEOUT: Duration = Duration::from_secs(10);
const CLOSE_GRACE: Duration = Duration::from_millis(250);
const HELLO_ID: u64 = 0;
const INITIAL_TABLE_ID: u64 = 1;
pub(super) const FIRST_REQUEST_ID: u64 = INITIAL_TABLE_ID + 1;

pub(super) const REQUEST_TIMEOUT: &str = "The request timed out.";
pub(super) const TIMEOUT_BEFORE_SEND: &str = "The request timed out before it was sent.";
pub(super) const TIMEOUT_BEFORE_TARGET: &str = "The request timed out before reaching the machine.";

pub(super) type Deadline = Option<Instant>;

#[derive(Clone, Copy)]
pub(super) enum SessionWork {
    /// The session itself, while it is open.
    Open,
    Call,
    Viewer,
    Foreground,
}

pub(crate) struct MachineGreeting {
    pub(crate) machine: ConnectedMachine,
    pub(crate) foreground: bool,
}

pub(super) fn deadline_after(left: Option<Duration>) -> Deadline {
    left.and_then(|left| Instant::now().checked_add(left))
}

pub(super) async fn expires(deadline: Deadline) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// The protocol uses the lowercase, hyphenated spelling of RFC 9562 version 4 UUIDs.
pub(crate) fn is_uuid_v4(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 36
        && bytes[14] == b'4'
        && matches!(bytes[19], b'8' | b'9' | b'a' | b'b')
        && bytes.iter().enumerate().all(|(at, &byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'),
        })
}

pub(super) fn work(forward: &ForwardParams) -> Option<SessionWork> {
    match &forward.request {
        ForwardRequest::Call(_) => Some(SessionWork::Call),
        ForwardRequest::Watch(watch) if watch.topic == daemon::AttachTopic::NAME => {
            Some(SessionWork::Viewer)
        }
        ForwardRequest::Watch(_) => None,
    }
}

/// Zero effect time on a keyed start can only recover that key's receipt.
pub(super) fn start_receipt_only(forward: &ForwardParams) -> bool {
    forward.time_left_ms == Some(0)
        && matches!(&forward.request, ForwardRequest::Call(call)
            if call.op == AgentStart::NAME && call.args["request_id"].is_string())
}

/// For a timed call, leave the frame open so the remaining time is written after the body.
pub(super) fn forward_line(id: u64, mut forward: ForwardParams, timed: bool) -> Vec<u8> {
    if timed || !start_receipt_only(&forward) {
        forward.time_left_ms = None;
    }
    let mut line = encode_line(&Request::new(Some(id), methods::FORWARD, forward));
    if timed {
        let prefix = line
            .strip_suffix(b"}}\n")
            .expect("the request ends in its params object");
        line.truncate(prefix.len());
    }
    line
}

pub(super) fn forward_end(left: u64) -> String {
    format!(",\"time_left_ms\":{left}}}}}\n")
}

pub(super) struct Reader<R> {
    read: R,
    line: Vec<u8>,
    parsed_line: Vec<u8>,
}

impl<R: AsyncBufRead + Unpin> Reader<R> {
    pub(super) fn new(read: R) -> Self {
        Self {
            read,
            line: Vec::new(),
            parsed_line: Vec::new(),
        }
    }

    /// Keeps the original buffered reader intact across the handshake.
    pub(super) async fn next(&mut self) -> Result<Option<MachineMessage>, MalformedRequest> {
        self.line.clear();
        let count = (&mut self.read)
            .take(MAX_LINE_BYTES as u64 + 1)
            .read_until(b'\n', &mut self.line)
            .await
            .map_err(|error| MalformedRequest {
                id: None,
                error: io_error(error),
            })?;
        if count == 0 {
            return Ok(None);
        }
        if count > MAX_LINE_BYTES {
            return Err(MalformedRequest {
                id: None,
                error: ErrorBody::line_too_long(),
            });
        }
        if !self.line.ends_with(b"\n") {
            return Err(MalformedRequest {
                id: None,
                error: ErrorBody::invalid_request("Incomplete machine protocol line."),
            });
        }
        read_machine_message(&mut self.line.as_slice(), &mut self.parsed_line).map_err(|_| {
            parse_request(&self.line)
                .err()
                .unwrap_or_else(|| MalformedRequest {
                    id: None,
                    error: ErrorBody::invalid_request("Invalid machine protocol line."),
                })
        })
    }

    async fn initial(&mut self) -> Result<MachineMessage, ErrorBody> {
        self.next()
            .await
            .map_err(|malformed| malformed.error)?
            .ok_or_else(|| {
                error(
                    "unavailable",
                    "The machine session closed during its handshake.",
                )
            })
    }
}

pub(super) fn error(reason: &str, message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code: -32000,
        message: message.into(),
        data: ErrorData {
            reason: reason.to_owned(),
            details: None,
        },
    }
}

pub(super) fn detail(error: &mut ErrorBody, name: &str, value: Value) {
    error
        .data
        .details
        .get_or_insert_default()
        .insert(name.to_owned(), value);
}

pub(super) fn io_error(error: io::Error) -> ErrorBody {
    self::error(
        "unavailable",
        format!("Machine session I/O failed: {error}"),
    )
}

pub(super) fn unavailable(
    machine: MachineIdentity,
    execution: ExecutionOutcome,
    detail: &str,
) -> ErrorBody {
    let message = unavailable_message(&machine, execution, detail);
    let mut error = error("unavailable", message);
    error.data.details = Some(serde_json::Map::from_iter([
        ("execution".to_owned(), json!(execution)),
        ("machine".to_owned(), json!(machine)),
    ]));
    error
}

fn unavailable_message(
    machine: &MachineIdentity,
    execution: ExecutionOutcome,
    detail: &str,
) -> String {
    let outcome = match execution {
        ExecutionOutcome::NotExecuted => "The request did not run.",
        ExecutionOutcome::OutcomeUnknown => "The result is unknown.",
    };
    format!("{}: {detail} {outcome}", machine.name)
}

pub(super) fn reports_timeout(error: &ErrorBody) -> bool {
    let Some(details) = &error.data.details else {
        return false;
    };
    let Some(machine) = details
        .get("machine")
        .and_then(|value| serde_json::from_value::<MachineIdentity>(value.clone()).ok())
    else {
        return false;
    };
    let Some(execution) = details
        .get("execution")
        .and_then(|value| serde_json::from_value::<ExecutionOutcome>(value.clone()).ok())
    else {
        return false;
    };
    [REQUEST_TIMEOUT, TIMEOUT_BEFORE_SEND, TIMEOUT_BEFORE_TARGET]
        .into_iter()
        .any(|detail| error.message == unavailable_message(&machine, execution, detail))
}

pub(super) async fn introduce(
    read: &mut Reader<impl AsyncBufRead + Unpin>,
    write: &mut (impl AsyncWrite + Unpin),
    local: &ConnectedMachine,
    foreground: bool,
    initial_sent: bool,
) -> Result<MachineGreeting, ErrorBody> {
    in_time(async {
        let offered = machine_versions();
        if !initial_sent {
            send(write, &hello_request(local, foreground, offered.clone())).await?;
        }
        let response = read.initial().await.map_err(|error| {
            // Treat invalid JSON-RPC input during the handshake as output from the remote shell's
            // startup files.
            if matches!(error.code, -32700 | -32600) {
                ErrorBody::invalid_argument(SshArgumentError::Probe.to_string())
            } else {
                error
            }
        })?;
        let MachineMessage::Response(response) = response else {
            return Err(unexpected_response());
        };
        if response.id != Some(HELLO_ID) {
            return Err(unexpected_response());
        }
        let result = match response.body {
            ResponseBody::Result(result) => result,
            ResponseBody::Error(error) => return Err(error),
        };
        let hello = daemon::decode_hello_result(result, &offered, ClientKind::Machine)?;
        let remote = hello.machine.ok_or_else(unexpected_response)?;
        Ok(MachineGreeting {
            machine: ConnectedMachine {
                machine_id: hello.machine_id,
                boot_id: remote.boot_id,
                name: remote.name,
                build: hello.build,
                ssh_cleans_processes: remote.ssh_cleans_processes,
            },
            foreground: false,
        })
    })
    .await
}

fn machine_versions() -> ApiVersions {
    ApiVersions::new(vec![ApiVersion::MIN]).expect("the machine API v1 offer")
}

fn hello_request(local: &ConnectedMachine, foreground: bool, offered: ApiVersions) -> Request {
    let hello = HelloParams {
        api_versions: offered,
        build: local.build.clone(),
        kind: ClientKind::Machine,
        machine: Some(MachineHelloParams {
            machine_id: local.machine_id.clone(),
            boot_id: local.boot_id.clone(),
            name: local.name.clone(),
            ssh_cleans_processes: local.ssh_cleans_processes,
        }),
        foreground,
    };
    Request::new(Some(HELLO_ID), methods::HELLO, hello)
}

/// NET-53: the ordinary v1 introduction and table are both available when serve starts.
pub(super) fn initial_frames(
    local: &ConnectedMachine,
    table: AdvertiseParams,
) -> Result<Vec<u8>, ErrorBody> {
    let mut initial = checked_line(&hello_request(local, false, machine_versions()))?;
    initial.extend(checked_line(&table_request(table))?);
    Ok(initial)
}

fn table_request(table: AdvertiseParams) -> Request {
    Request::new(Some(INITIAL_TABLE_ID), methods::ADVERTISE, table)
}

/// Each peer reserves admission before accepting the other's initial table. Later tables are
/// notifications. The returned reservation is only usable after both peers accepted.
pub(super) async fn exchange_tables<T>(
    read: &mut Reader<impl AsyncBufRead + Unpin>,
    write: &mut (impl AsyncWrite + Unpin),
    table: Option<AdvertiseParams>,
    reserve: impl FnOnce(AdvertiseParams) -> Result<T, ErrorBody>,
) -> Result<T, ErrorBody> {
    let received = in_time(async {
        let sending = async {
            if let Some(table) = table {
                send(write, &table_request(table)).await?;
            }
            Ok(())
        };
        let receiving = async {
            match read.initial().await? {
                MachineMessage::Request(request)
                    if request.id == Some(INITIAL_TABLE_ID)
                        && request.method == methods::ADVERTISE =>
                {
                    decode_arguments(request.params)
                }
                _ => Err(ErrorBody::invalid_argument(
                    "Expected the peer's machine table.",
                )),
            }
        };
        let (_, table) = tokio::try_join!(sending, receiving)?;
        Ok(table)
    })
    .await;
    let admission = match received.and_then(reserve) {
        Ok(admission) => admission,
        Err(error) => {
            reject(write, Some(INITIAL_TABLE_ID), &error).await;
            return Err(error);
        }
    };
    in_time(async {
        let accepted = Response::ok(INITIAL_TABLE_ID, EmptyResult {});
        let sending = send(write, &accepted);
        let receiving = async {
            let MachineMessage::Response(response) = read.initial().await? else {
                return Err(bad_confirmation());
            };
            if response.id != Some(INITIAL_TABLE_ID) {
                return Err(bad_confirmation());
            }
            match response.body {
                ResponseBody::Result(result) => decode_arguments::<EmptyResult>(result)
                    .map(|_| ())
                    .map_err(|_| bad_confirmation()),
                ResponseBody::Error(error) => Err(error),
            }
        };
        tokio::try_join!(sending, receiving).map(|_| ())
    })
    .await?;
    Ok(admission)
}

fn bad_confirmation() -> ErrorBody {
    ErrorBody::invalid_argument("Expected the peer's machine table confirmation.")
}

/// A rejection is best effort when the link is about to close.
pub(super) async fn reject(
    write: &mut (impl AsyncWrite + Unpin),
    id: Option<u64>,
    error: &ErrorBody,
) {
    let response = Response::failed(id, error.clone());
    let _ = tokio::time::timeout(CLOSE_GRACE, send(write, &response)).await;
}

pub(super) async fn in_time<T>(
    work: impl Future<Output = Result<T, ErrorBody>>,
) -> Result<T, ErrorBody> {
    tokio::time::timeout(INTRODUCTION_TIMEOUT, work)
        .await
        .unwrap_or_else(|_| Err(error("unavailable", "The machine handshake timed out.")))
}

fn unexpected_response() -> ErrorBody {
    ErrorBody::invalid_argument(facade_base::texts::UNEXPECTED_HANDSHAKE)
}

pub(super) async fn send(
    write: &mut (impl AsyncWrite + Unpin),
    frame: &impl Serialize,
) -> Result<(), ErrorBody> {
    let line = checked_line(frame)?;
    write.write_all(&line).await.map_err(io_error)?;
    write.flush().await.map_err(io_error)
}

fn checked_line(frame: &impl Serialize) -> Result<Vec<u8>, ErrorBody> {
    let line = encode_line(frame);
    if line.len() > MAX_LINE_BYTES {
        return Err(ErrorBody::line_too_long());
    }
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only invalid JSON-RPC input is attributed to the remote shell's startup files. A
    /// notification or a response with the wrong ID counts as an unexpected reply to `hello`.
    #[tokio::test]
    async fn a_handshake_blames_the_remote_shell_only_for_what_is_not_json_rpc() {
        let local = ConnectedMachine {
            machine_id: "00000000-0000-4000-8000-000000000001".into(),
            boot_id: "00000000-0000-4000-8000-000000000002".into(),
            name: "laptop".into(),
            build: "0.1.2".into(),
            ssh_cleans_processes: None,
        };
        let shell = SshArgumentError::Probe.to_string();
        let other = facade_base::texts::UNEXPECTED_HANDSHAKE;
        for (sent, expected) in [
            ("Welcome to gpu\n", &*shell),
            ("{}\n", &*shell),
            (
                "{\"jsonrpc\":\"2.0\",\"method\":\"advertise\",\"params\":{}}\n",
                other,
            ),
            ("{\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{}}\n", other),
        ] {
            let mut read = Reader::new(sent.as_bytes());
            let answer = introduce(&mut read, &mut Vec::<u8>::new(), &local, false, true).await;
            let Err(error) = answer else {
                panic!("{sent} is no hello");
            };
            assert_eq!(
                (&*error.data.reason, &*error.message),
                ("invalid_argument", expected),
                "{sent}"
            );
        }
    }
}
