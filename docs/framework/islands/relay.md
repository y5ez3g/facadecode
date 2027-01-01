# Relay

The CLI's `facade-mcp` process outlives a daemon upgrade. Keep the relay independent of
other Framework crates and let the daemon interpret tools. Use the
[daemon examples](../spec/interfaces/daemon-api.md#examples) for the wire format.

## What can a CLI rely on?

Use the [MCP launcher](../spec/interfaces/mcp.md) with one JSON-RPC message per line.
Keep stdout free of diagnostics. An incomplete final line without a newline is dropped.
A relative `FACADE_HOME` fails startup. Forward legacy arguments such as `--socket`
in the hello even though the home determines the socket.

## With the daemon

Verify the peer's user **before** sending hello (SEC-15). The Unix socket lives under
`/tmp`. The hello carries arguments, the working folder when available and the
environment entries whose keys and values are valid UTF-8. These can include secrets.

For a shared Windows entry, accept `--run-credential-from-env` only on its own.
Remove `FACADE_RUN_TOKEN` from the environment before starting a child or forming
the hello. Pass it as `--run-credential`. A missing or invalid token must cause a
silent exit with code 1 before opening the pipe (SEC-21, SEC-22, SEC-43).

The socket key depends on the spelling of the home. Match Base on both
platforms (DAPI-1, DAPI-2). An installation may have started under another spelling.
Use the reported home key and verify the lock holder before and after hello. With a
startup ticket, check PID, birth and generation again before sending the first line.
Lock acquisition alone does not mean the daemon is ready.

A successful hello reply has `id` 1 and neither `method` nor `error`. Process any complete
lines that came with it before waiting. One can already be `closing`. Later hellos set
`reconnect: true`. Keep returning `request_context: true` so relays from 0.1.0 and 0.1.1
wrap requests. Every addition must be safe for an old relay to ignore. Review
[compatibility](../engineering.md#compatibility-contracts) before changing this contract.

## Which response completes a request?

A request ID can belong to only one pending or held request. Reject a duplicate with
`-32600` and a null ID. Echoing the duplicate ID could retire the first request. Match
strings and numbers by JSON value and invalid IDs by original bytes.

Send diagnostics and startup output to stderr. A response must have the matching ID
and no method. Flush it to stdout before retiring the request. Acknowledging `closing`
confirms that the relay has flushed every earlier response to stdout.

## What survives a disconnect?

Requests and held lines live only in the relay's memory. A failed write can have
reached the daemon. Keep that request pending without adding a relay timeout. Keep
its original identity so the daemon recognizes a retry (MCP-7).
On `closing`, keep forwarding responses but send nothing more to the old daemon
after the acknowledgement. Hold new CLI lines in order.

1. On reconnect, apply cancellations in complete CLI lines already waiting, including
   those in batches. Forward batches unchanged. Never wait for a partial line to finish.
2. Replay unanswered requests in order with their original timestamps and cancellation
   flags. Use `planned` only after a successful acknowledgement of `closing`. Otherwise
   use `interrupted`. Once interrupted, a request stays interrupted even across a later
   clean takeover.
3. Forward the held lines in arrival order. The CLI may already have closed its input.
   End of input alone cannot discard a reply still due over a live connection.

## What must keep running while the CLI is quiet?

Keep one loop responsive to both peers. On Windows a synchronous stdin read needs its
own thread or a silent CLI can stall daemon recovery. Complete cancellation before freeing
a pipe buffer and keep completion keys distinct across links. Only the platform adapters
may use unsafe code.

Run `facade daemon --detach` using only the `facade` executable beside the relay.
Run startup and a ticketed handshake off the loop so CLI input can still be collected. Keep reading while
disconnected. Test socket selection and takeover through the relay in the
MCP scenarios (`framework/tests/`). A Base test alone cannot catch drift between
the two socket implementations.
