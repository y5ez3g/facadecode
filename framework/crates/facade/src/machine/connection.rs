//! Forwards the `hello` exchange that opens a machine session, then relays data between SSH and the
//! daemon in both directions. Prints a trust notice on the first connection and warns if the remote
//! machine ends the user's processes when SSH disconnects.

use std::io::{self, BufRead, BufReader, Write};
use std::net::Shutdown;
use std::sync::mpsc;

use anyhow::Context as _;
use facade_base::api_v1::daemon::{
    ClientKind, ConnectFailedParams, ConnectedMachine, ConnectedParams, ConnectionKind,
    MachineConnect, MachineConnectArgs, MachineTransport, MachineTransportInput, decode_hello,
    decode_hello_result, methods, select_version,
};
use facade_base::api_v1::daemon_client::{DaemonClient, transient_transport};
use facade_base::api_v1::{
    ApiVersions, ErrorBody, MachineMessage, RequestRead, Response, ResponseBody, decode_arguments,
    encode_line, read_machine_message, read_request,
};
use facade_base::model::terminal::display_name;
use facade_base::sockets::{ClientSocket, shutdown_write_if_supported};

use super::login::{SshSession, check_interrupted, ssh_destination, ssh_failure};
use crate::arguments::SshTarget;
use crate::errors::{self, Problem, ServeFailure, about_connection};

struct MachinePrelude {
    id: u64,
    offered: ApiVersions,
    line: Vec<u8>,
}

/// Reads the exact first frame and checks that it can open a machine session.
fn read_machine_hello(
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> anyhow::Result<Option<MachinePrelude>> {
    const EXPECTED: ServeFailure = ServeFailure::NotMachineHello;
    let mut line = Vec::new();
    let request = match read_request(input, &mut line)? {
        RequestRead::Request(request) => request,
        RequestRead::Malformed(malformed) => {
            return write_machine_refusal(output, malformed.id, malformed.error);
        }
        RequestRead::LineTooLong(error) => return write_machine_refusal(output, None, error),
        RequestRead::Eof => anyhow::bail!(EXPECTED),
    };
    anyhow::ensure!(
        line.ends_with(b"\n") && request.method == methods::HELLO,
        EXPECTED
    );
    let id = request.id.context(EXPECTED)?;
    let hello = match decode_hello(request.params) {
        Ok(hello) => hello,
        Err(error) => return write_machine_refusal(output, Some(id), error),
    };
    anyhow::ensure!(
        hello.kind == ClientKind::Machine && hello.machine.is_some(),
        EXPECTED
    );
    if let Err(error) = select_version(&hello.api_versions) {
        return write_machine_refusal(output, Some(id), error);
    }
    Ok(Some(MachinePrelude {
        id,
        offered: hello.api_versions,
        line,
    }))
}

fn write_machine_refusal(
    output: &mut impl Write,
    id: Option<u64>,
    error: ErrorBody,
) -> anyhow::Result<Option<MachinePrelude>> {
    output.write_all(&encode_line(&Response::failed(id, error)))?;
    output.flush()?;
    Ok(None)
}

/// Forwards the daemon's reply verbatim, then carries the session after a successful hello.
pub(super) fn serve_stdio(
    mut input: impl BufRead + Send + 'static,
    mut output: impl Write,
    wake: bool,
    expected_machine_id: Option<&str>,
    serve_socket: &dyn Fn(bool) -> anyhow::Result<Option<ClientSocket>>,
) -> anyhow::Result<i32> {
    let Some(MachinePrelude { id, offered, line }) = read_machine_hello(&mut input, &mut output)?
    else {
        return Ok(0);
    };
    facade_base::perf_mark!("c6.serve.hello", "");
    let Some(mut socket) = serve_socket(wake)? else {
        return Ok(3);
    };
    facade_base::perf_mark!("c6.serve.daemon", "");
    socket.write_all(&line)?;
    let mut from_daemon = BufReader::new(socket.try_clone()?);
    let mut reply = Vec::new();
    let Some(MachineMessage::Response(response)) =
        read_machine_message(&mut from_daemon, &mut reply)?
    else {
        anyhow::bail!(ServeFailure::NoHelloAnswer);
    };
    anyhow::ensure!(
        reply.ends_with(b"\n") && response.id == Some(id),
        ServeFailure::InvalidHelloAnswer
    );
    let accepted = if let ResponseBody::Result(result) = response.body {
        let hello = decode_hello_result(result, &offered, ClientKind::Machine)
            .context(ServeFailure::NoSession)?;
        // NET-6, NET-53: leave a prefetched table unread when this is a different Facade home.
        expected_machine_id.is_none_or(|expected| expected == hello.machine_id)
    } else {
        false
    };
    output.write_all(&reply)?;
    output.flush()?;
    facade_base::perf_mark!("c6.serve.answered", "");
    if !accepted {
        return Ok(0);
    }

    let input_result = copy_to_daemon(socket.try_clone()?, None, move |to_daemon| {
        copy_serve(input, to_daemon, true)
    });
    let result = copy_serve(from_daemon, output, false);
    let _ = socket.shutdown(Shutdown::Both);
    let input_failed = input_result.try_recv().is_ok_and(|result| result.is_err());
    Ok(i32::from(result.is_err() || input_failed))
}

fn copy_serve(source: impl BufRead, destination: impl Write, to_daemon: bool) -> io::Result<()> {
    let result = copy_stream(source, destination);
    if let Err(error) = &result {
        eprintln!("{}", errors::serve_copy_ended(to_daemon, error));
    }
    result
}

/// Keeps both sides moving while the session is open. Forward any bytes already buffered, then
/// flush each new chunk as it arrives.
fn copy_stream(mut source: impl BufRead, mut destination: impl Write) -> io::Result<()> {
    loop {
        let chunk = match source.fill_buf() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if chunk.is_empty() {
            return Ok(());
        }
        destination.write_all(chunk)?;
        destination.flush()?;
        let copied = chunk.len();
        source.consume(copied);
    }
}

/// Runs the input copy on its own thread. During a foreground handshake, leave the read side
/// open until it receives the daemon's outcome, even if SSH has already closed.
fn copy_to_daemon(
    mut to_daemon: ClientSocket,
    handshake_end: Option<mpsc::Receiver<()>>,
    copy: impl FnOnce(&mut ClientSocket) -> io::Result<()> + Send + 'static,
) -> mpsc::Receiver<io::Result<()>> {
    let (input_done, input_result) = mpsc::channel();
    std::thread::spawn(move || {
        let result = copy(&mut to_daemon);
        let _ = input_done.send(result);
        if let Some(handshake_end) = handshake_end {
            // The daemon's handshake deadline also bounds the wait on Windows.
            let _ = shutdown_write_if_supported(&to_daemon);
            let _ = handshake_end.recv();
        }
        let _ = to_daemon.shutdown(Shutdown::Both);
    });
    input_result
}

pub(super) fn is_full_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(at, byte)| {
            if matches!(at, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

pub(super) fn save_ssh(
    target: &SshTarget,
    daemon: DaemonClient,
    session: SshSession,
    expected: Option<String>,
) -> anyhow::Result<(ConnectedParams, std::thread::JoinHandle<()>)> {
    let target = SshTarget {
        home: target.home.clone(),
        login_system: target.login_system,
        ssh_args: target.ssh_args.clone(),
    };
    let (report, result) = mpsc::sync_channel(1);
    let runner = std::thread::spawn(move || {
        let sent = relay_machine(
            &target,
            ConnectionKind::Saved,
            expected,
            daemon,
            session,
            |connected| {
                let _ = report.send(Ok(connected));
                Ok(())
            },
        );
        if let Err(error) = sent {
            let _ = report.send(Err(error));
        }
    });
    Ok((
        result
            .recv()
            .context("The machine connection ended before returning a result")??,
        runner,
    ))
}

pub(super) fn relay_machine(
    target: &SshTarget,
    kind: ConnectionKind,
    expected_machine_id: Option<String>,
    mut daemon: DaemonClient,
    session: SshSession,
    report: impl FnOnce(ConnectedParams) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    // MachineConnect starts the daemon's handshake clock. SSH is ready to carry the hello now.
    let streams = (|| -> anyhow::Result<_> {
        let given = ssh_destination(target)?;
        daemon.disable_auto_reconnect();
        let authorized = daemon
            .call::<MachineConnect>(MachineConnectArgs {
                transport: MachineTransportInput::Ssh {
                    ssh_destination: given.to_owned(),
                    ssh_args: Some(target.ssh_args.clone()),
                    remote_home: target.home.clone(),
                },
                kind,
                expected_machine_id: expected_machine_id.clone(),
            })
            .map_err(|error| about_connection(given, error))?;
        if let Some(expected) = &expected_machine_id {
            anyhow::ensure!(
                authorized.expected_machine_id.as_ref() == Some(expected),
                "Facade Framework did not confirm the expected machine ID"
            );
        }
        let MachineTransport::Ssh(transport) = authorized.transport else {
            anyhow::bail!(Problem::NoSshDestination);
        };
        let (from_daemon, to_daemon) = daemon.into_stream();
        let connection = to_daemon.try_clone()?;
        Ok((
            transport.ssh_destination,
            authorized.expected_machine_id,
            from_daemon,
            to_daemon,
            connection,
        ))
    })();
    let (destination, expected_machine_id, mut from_daemon, to_daemon, connection) = match streams {
        Ok(streams) => streams,
        Err(error) => {
            session.finish(true)?;
            return Err(error);
        }
    };
    let SshSession {
        mut child,
        input: mut to_ssh,
        output: from_ssh,
        stderr: ssh_said,
        until: _,
    } = session;
    let (handshake_end, handshake_pending) = mpsc::channel();
    let input_result = copy_to_daemon(to_daemon, Some(handshake_pending), move |socket| {
        copy_stream(from_ssh, socket)
    });

    let result = (|| -> anyhow::Result<bool> {
        let connected = forward_hello(&mut from_daemon, &mut to_ssh);
        drop(handshake_end);
        let Some(connected) = connected.map_err(|error| about_connection(&destination, error))?
        else {
            return Ok(false);
        };
        let machine_id = &connected.machine.machine_id;
        anyhow::ensure!(
            is_full_id(machine_id)
                && expected_machine_id
                    .as_ref()
                    .is_none_or(|expected| expected == machine_id),
            "The connected machine ID did not match the expected machine ID"
        );
        report(connected)?;
        copy_to_ssh(from_daemon, to_ssh)?;
        Ok(true)
    })();

    let ssh_closed = matches!(input_result.try_recv(), Ok(Ok(_)));
    let _ = connection.shutdown(Shutdown::Both);
    if !ssh_closed {
        let _ = child.kill();
    }
    let status = child.wait()?;
    check_interrupted(status)?;
    let end = match result {
        // If the peer disappeared without a specific protocol error, explain what SSH reported.
        Err(error)
            if ssh_closed
                && error.downcast_ref::<ErrorBody>().is_some_and(|body| {
                    body.data.reason == "unavailable"
                        && body
                            .data
                            .details
                            .as_ref()
                            .is_none_or(serde_json::Map::is_empty)
                }) =>
        {
            false
        }
        result => result?,
    };
    if end {
        Ok(())
    } else {
        let why = ssh_said.join().unwrap_or_default().reason(status);
        Err(ssh_failure(&destination, &target.ssh_args, &why))
    }
}

/// Passes machine frames unchanged and handles the local daemon's handshake outcome.
fn forward_hello(
    from_daemon: &mut impl BufRead,
    to_ssh: &mut impl Write,
) -> anyhow::Result<Option<ConnectedParams>> {
    let mut line = Vec::new();
    let mut to_ssh = Some(to_ssh);
    while let Some(frame) = read_machine_message(from_daemon, &mut line)? {
        anyhow::ensure!(line.ends_with(b"\n"), ServeFailure::InvalidHelloAnswer);
        if let MachineMessage::Request(request) = frame
            && request.id.is_none()
        {
            match request.method.as_str() {
                methods::CONNECTED => return Ok(Some(decode_arguments(request.params)?)),
                methods::CONNECT_FAILED => {
                    let failure: ConnectFailedParams = decode_arguments(request.params)?;
                    return Err(failure.error.into());
                }
                _ => {}
            }
        }
        if let Some(writer) = to_ssh.as_mut()
            && let Err(error) = writer.write_all(&line).and_then(|()| writer.flush())
        {
            if !transient_transport(&error) {
                return Err(error.into());
            }
            to_ssh = None;
        }
    }
    Ok(None)
}

fn copy_to_ssh(from_daemon: impl BufRead, to_ssh: impl Write) -> io::Result<()> {
    match copy_stream(from_daemon, to_ssh) {
        Ok(()) => Ok(()),
        Err(error) if transient_transport(&error) => Ok(()),
        Err(error) => Err(error),
    }
}

pub(super) fn print_trust(machine: &ConnectedMachine) {
    eprintln!(
        "Note: While connected, {} and any machine with a route from it can control agents on this \
         machine and start new ones, even with YOLO off. Only connect to machines you trust.",
        display_name(&machine.name)
    );
}

/// Warns where systemd on the other machine ends this user's processes when SSH disconnects.
pub(super) fn print_logout_cleanup(machine: &ConnectedMachine) {
    if let Some(warning) = logout_cleanup_warning(machine) {
        eprintln!("{warning}");
    }
}

fn logout_cleanup_warning(machine: &ConnectedMachine) -> Option<String> {
    (machine.ssh_cleans_processes == Some(true)).then(|| {
        format!(
            "Warning: systemd on {} ends this user's processes when SSH disconnects.\n  \
             Tip: Please add the user to KillExcludeUsers in logind.conf on that machine.",
            display_name(&machine.name)
        )
    })
}

#[cfg(test)]
mod tests {
    use std::io::{self, BufReader, Write};

    use facade_base::api_v1::{ErrorBody, encode_line};
    use serde_json::json;

    use super::{
        copy_stream, forward_hello, logout_cleanup_warning, read_machine_hello, serve_stdio,
    };

    const MACHINE_ID: &str = "67cafe12-9a12-4b73-8e9f-cc2d44289832";
    const BOOT_ID: &str = "833b79e1-0fca-44f9-b480-1d8072f3d975";

    #[test]
    fn machine_serve_refuses_bad_offers_before_opening_a_socket() {
        let invalid = [
            (None, None),
            (None, Some(json!([3, 3]))),
            (Some(json!([])), None),
            (Some(json!(null)), None),
            (Some(json!("1")), None),
            (Some(json!([0])), None),
            (Some(json!([-1])), None),
        ];
        let run = |offer: Option<serde_json::Value>, protocol: Option<serde_json::Value>| {
            let mut params = json!({
                "kind": "machine", "build": "test",
                "machine": { "machine_id": MACHINE_ID, "boot_id": BOOT_ID, "name": "peer" },
            });
            if let Some(offer) = offer {
                params["api_versions"] = offer;
            }
            if let Some(protocol) = protocol {
                params["protocol"] = protocol;
            }
            let input = encode_line(&json!({
                "jsonrpc": "2.0", "id": 42, "method": "hello", "params": params,
            }));
            let mut output = Vec::new();
            let exit = serve_stdio(io::Cursor::new(input), &mut output, true, None, &|_| {
                panic!("a refused hello must not open a daemon socket")
            })
            .unwrap();
            assert_eq!(exit, 0);
            assert_eq!(output.iter().filter(|&&byte| byte == b'\n').count(), 1);
            serde_json::from_slice::<serde_json::Value>(&output).unwrap()
        };
        for (offer, protocol) in invalid {
            assert_eq!(
                run(offer, protocol),
                json!({
                    "jsonrpc": "2.0", "id": 42,
                    "error": {
                        "code": -32602,
                        "message": "Provide hello.params.api_versions as a non-empty array of positive integers. Use a Facade API v1 build.",
                        "data": { "reason": "invalid_argument" },
                    },
                })
            );
        }
        let disjoint = run(Some(json!([2, 2])), None);
        assert_eq!(disjoint["id"], 42);
        assert_eq!(disjoint["error"]["code"], -32000);
        assert_eq!(disjoint["error"]["data"]["reason"], "protocol_incompatible");
        assert_eq!(
            disjoint["error"]["data"]["details"]["supported_api_versions"],
            json!([1])
        );
    }

    #[test]
    fn machine_serve_keeps_the_hello_and_buffered_continuation_bytes() {
        let first = format!(
            r#"{{"method":"hello", "jsonrpc":"2.0","id":7,"params":{{"kind":"machine","api_versions":[1],"build":"test","machine":{{"machine_id":"{MACHINE_ID}","boot_id":"{BOOT_ID}","name":"peer"}}}}}}"#
        ) + "\r\n";
        let continuation =
            b"{ \"jsonrpc\":\"2.0\", \"method\":\"machine.sleeping\", \"params\":{} }\r\n";
        let mut frames = first.as_bytes().to_vec();
        frames.extend_from_slice(continuation);
        let mut input = BufReader::new(frames.as_slice());
        let mut reply = Vec::new();
        let hello = read_machine_hello(&mut input, &mut reply).unwrap().unwrap();
        assert_eq!(hello.id, 7);
        assert_eq!(hello.line, first.as_bytes());
        assert!(reply.is_empty());
        assert_eq!(input.buffer(), continuation);
        let mut copied = Vec::new();
        copy_stream(input, &mut copied).unwrap();
        assert_eq!(copied, continuation);
    }

    #[test]
    fn ssh_closing_during_the_handshake_preserves_the_daemon_conflict() {
        struct ClosedSsh;
        impl Write for ClosedSsh {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let conflict = json!({
            "jsonrpc": "2.0", "method": "connect_failed",
            "params": { "error": {
                "code": -32000, "message": "Conflicting machine ID.",
                "data": { "reason": "machine_id_conflict" },
            }},
        });
        let mut frames = encode_line(&json!({ "jsonrpc": "2.0", "id": 1, "result": {} }));
        frames.extend(encode_line(&conflict));

        let error = forward_hello(&mut frames.as_slice(), &mut ClosedSsh).unwrap_err();
        assert_eq!(
            error.downcast::<ErrorBody>().unwrap().data.reason,
            "machine_id_conflict"
        );
    }

    #[test]
    fn forward_hello_preserves_peer_frames_and_uses_the_confirmed_logout_flag() {
        // The peer's hello is a request, and its logout flag must not drive the local warning.
        let hello = format!(
            r#"{{"method":"hello", "jsonrpc":"2.0","id":7,"params":{{"kind":"machine","api_versions":[1],"build":"test","machine":{{"machine_id":"{MACHINE_ID}","boot_id":"{BOOT_ID}","name":"peer","ssh_cleans_processes":true}}}}}}"#
        ) + "\r\n";
        let reply = b"{ \"jsonrpc\":\"2.0\", \"id\":7, \"result\":{} }\r\n";
        let mut peer = hello.into_bytes();
        peer.extend_from_slice(reply);
        for flag in [Some(true), Some(false), None] {
            let mut machine = json!({
                "machine_id": MACHINE_ID, "boot_id": BOOT_ID, "name": "peer", "build": "test",
            });
            if let Some(flag) = flag {
                machine["ssh_cleans_processes"] = json!(flag);
            }
            let mut frames = peer.clone();
            frames.extend(encode_line(&json!({
                "jsonrpc": "2.0", "method": "connected",
                "params": { "machine": machine, "first_connection": false },
            })));
            let after =
                b"{ \"jsonrpc\":\"2.0\", \"method\":\"machine.sleeping\", \"params\":{} }\n";
            frames.extend_from_slice(after);
            let mut input = BufReader::new(frames.as_slice());
            let mut forwarded = Vec::new();
            let connected = forward_hello(&mut input, &mut forwarded).unwrap().unwrap();
            assert_eq!(forwarded, peer);
            assert_eq!(input.buffer(), after);
            assert_eq!(connected.machine.ssh_cleans_processes, flag);
            assert_eq!(
                logout_cleanup_warning(&connected.machine).as_deref(),
                (flag == Some(true)).then_some(
                    "Warning: systemd on peer ends this user's processes when SSH disconnects.\n  \
                     Tip: Please add the user to KillExcludeUsers in logind.conf on that machine."
                ),
            );
        }
    }
}
