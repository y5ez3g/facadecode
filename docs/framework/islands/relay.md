# Relay

The relay is `facade-mcp`, the program that a CLI starts as its Facade Framework MCP server. It forwards MCP messages
between the CLI and the daemon, and replays unanswered requests after a daemon takeover. A CLI keeps running the same
relay while Facade Framework is upgraded, so the relay relies on a small, stable protocol and must almost never change.
It recognizes request IDs, responses and cancellations, and does not interpret tool calls.

Read this page before you change `facade-relay` (`framework/crates/relay/`) or its contract with the daemon. SEC-15 to
SEC-17 in [security](../spec/security.md) describe how the relay checks the daemon's user account and how the daemon
identifies the relay. The [Daemon API examples](../spec/interfaces/daemon-api.md#examples) show the relay's `hello` and
how it acknowledges `closing`.

## What it owns

- **Its one link to the daemon** (`DaemonLink`): the stream, and any incomplete line from the daemon.
- **The pending requests:** each CLI request that the relay has tried to forward and that still awaits a response, with
  its JSON-RPC `id`, the time the relay first read it, its replay status and whether the CLI cancelled it.
- **The held lines:** CLI lines queued in order while the link is closing or disconnected.
- **Its standard input and output**, which carry MCP, and its standard error, where it logs.

It keeps the pending requests and the held lines in memory only.

## Boundaries

- The relay forwards MCP messages unchanged. It generates only its hello, its reply to `closing`, the envelope around
  each request, and the error for a duplicate request `id`.
- It depends on no Facade Framework crate. It compiles one source file of Base, `platform/paths/installation.rs`, to
  find the installation's home.
- It forwards its arguments in the hello. Only `--run-credential-from-env` on Windows gets special handling.
- It starts only `facade daemon --detach`.
- It sets no timeout on a request and no limit on a line's length, queues only the pending requests and the held lines,
  and names no CLI.

## Interface

### With the CLI

A CLI runs the launcher `framework/bin/facade-mcp` from its MCP settings. The [drivers](drivers.md) write that entry. A
person can write one by hand with only the program's path.

- **Standard input and output:** MCP, one JSON-RPC message per line.
- **Standard error:** one line per fact, `facade-mcp: <level>: <fact>`, with level `error`, `warn` or `info`. A
  connection problem names Facade Framework, the socket and the cause.
- **Arguments:** any. Facade Framework's entries pass words such as `--guest codex`, which the daemon reads from the
  hello. A `--socket <path>` that older entries still carry is passed on like any other word.
- **Shared project entries on Windows** pass `--run-credential-from-env` as the only argument. The relay then takes
  `FACADE_RUN_TOKEN` out of its environment before it opens the daemon's pipe, and sends the token in the hello as
  `--run-credential`. If the token is missing or malformed, or if there is another argument beside the flag, the relay
  exits with code 1 and prints nothing (SEC-21, SEC-22, SEC-43).
- **Environment:** the Facade home comes from `FACADE_HOME`, then from the installation, then from `HOME` or
  `USERPROFILE` (LIFE-44). If `FACADE_HOME` is relative, the relay exits with code 1. The hello includes each remaining
  environment variable whose name and value are both valid UTF-8.
- **Exit codes:** 0 when the input has ended and either no request is pending or the link is disconnected. 1 if no
  Facade home can be found, standard input cannot be opened, waiting for input fails or standard output cannot be
  written.

### With the daemon

- The hello carries the arguments, the environment, the working folder, and whether the relay has completed a handshake
  with a daemon before. The relay takes it as accepted when the daemon's first line has `id` 1, no `method` and no
  `error`.
- The relay wraps each individual request in a `relay_request` envelope. Relays of 0.1.0 and 0.1.1 do so only if the
  response to the hello has `request_context: true`, so the daemon still sends that flag.
- On `closing`, the relay answers `closing` and sends that daemon nothing more.

### With the `facade` program

If no daemon is listening, the relay runs `facade daemon --detach` from its own folder. On Windows it runs `facade.exe`
with `CREATE_NO_WINDOW`. It sets `FACADE_HOME` and `FACADE_STARTUP_REPORT=1`. If the home comes from the installation,
it also sets `FACADE_STARTUP_SELECT_HOME=1`. It takes two lines from the command's output,
`facade-startup-locked <ticket>` and `facade-startup-home-key <key>`, and copies the rest to standard error, because
standard output carries MCP.

### The socket

`socket.rs` derives the daemon's socket from the Facade home by DAPI-1 and DAPI-2, as `paths::home_key` and
`daemon_socket` do in [Base](base.md). Change them together. If they differ, the relay cannot connect, and only the
scenarios that go through the relay test both.

An installation's home can be spelled in more than one way, and each spelling has its own key. The relay starts from the
resolved path, or from the default home's spelling if that is the same folder. If the daemon was started with another
spelling, `facade daemon --detach` reports its key and the relay connects there. It checks that the process at the
socket holds that home's `daemon.lock`, before and after the hello.

## How it works

### The loop

`relay::run` (`relay.rs`) repeats these steps on one thread:

1. Exit with code 0 if `Relay::is_done` is true.
2. While disconnected, and once the wait is over, try to connect.
3. Handle each whole line already read from the daemon. The read that took the answer to the hello can hold more lines,
   such as `closing`.
4. Wait for the CLI's input, the daemon's link and a startup worker. While disconnected, the wait ends at the next try.
   Otherwise it has no limit.
5. Read what is ready. EOF or a read error on standard input ends the CLI's input. EOF or a read error on the daemon's
   link closes the link. If a line from the daemon cannot be written to standard output, exit with code 1.

### Daemon connection states

- `Connected`: lines from the CLI go to the daemon.
- `Closing`: the relay received `closing` and tried to acknowledge it. It holds new CLI lines and forwards the daemon's
  responses until the link closes.
- `Disconnected`: the relay tries again at `next_try`. It remembers whether it has logged why, and whether it has run
  `facade daemon --detach`, since it was last connected.

### Lines

- **From the CLI** (`handle_cli_line`). A request becomes pending with the time it was read and goes to the daemon. If
  the write fails, it stays pending for the replay. A cancellation, alone or inside a batch, marks the pending or held
  request with its ID, and the line itself is passed on unchanged. While the link is closing or disconnected, the relay
  queues CLI lines in arrival order.
- **A request whose `id` is already pending or held** gets `-32600` with a null `id` from the relay itself. Otherwise
  the relay could mistake a response to the second request for a response to the first.
- **From the daemon** (`handle_daemon_line`). A response is written to standard output and flushed before its request
  stops being pending. The relay's answer to `closing` therefore confirms every response that came before it.
- **IDs.** The relay compares string and number IDs by JSON value, and any other ID, which is invalid, by its original
  bytes. `jsonrpc::read` scans the top-level object and keeps the original bytes of `id` and `method`. The relay
  forwards a batch unchanged and only looks for cancellations in it.
- **Reads** take up to 64 KiB (`lines.rs`). A last line without a newline is dropped when the input ends.

### Connecting

`connect_when_due` connects, checks the peer's user, writes the hello and reads its answer (`OpeningLink` in
`daemon.rs`). On success:

1. If any requests are pending or lines are held, the relay first processes the complete lines already queued on
   standard input, so that it applies cancellations before the replay. On Unix, it samples the number of unread bytes
   once. On Windows, it queues a marker after the chunks already received. Later input and the rest of a partial line
   wait for the loop.
2. It replays the pending requests in order, each with its original timestamp and cancellation flag. The replay status
   is `planned` if the relay successfully acknowledged the old daemon's `closing`, and `interrupted` otherwise. Once a
   request is `interrupted`, it keeps that status.
3. It sends the held lines. The requests among them become pending.
4. Every later hello says `reconnect: true`.

If a step fails, the relay stays disconnected. It logs why once, and `Connected to Facade Framework` when it is back.
After a failed attempt, it waits 100 ms before the next one. The delay doubles after each failure, up to 2 seconds, and
goes back to 100 ms after a successful connection.

### Starting Facade Framework

If the socket is missing or refuses the connection, a worker thread runs `facade daemon --detach` once per
disconnection. The loop goes on reading the CLI's input. An installed relay also runs the command when the process at
the socket does not hold its home's lock, and runs it again when the lock holder or the published `facade` program has
changed.

The command returns once a running daemon holds the lock. Its ticket gives the startup's generation, the lock holder's
PID and birth, and the deadlines. The relay then follows that startup (`startup.rs`):

- While the daemon is `starting`, the relay waits. It logs `Facade Framework is still starting (…)` after 10 seconds,
  and then every 10 seconds.
- If the daemon is `ready`, or publishes no status as an older daemon does, a worker thread connects and completes the
  hello before the startup's deadline.
- If the startup fails or its deadline passes, the relay logs that once and looks for a replacement daemon every 2
  seconds.
- When another daemon holds the lock, the relay follows that one.

With a ticket, the relay checks that the process at the socket holds `daemon.lock`, by PID and birth, and that the
startup's generation is the current one. It checks this before the hello, after it and again before the first line. If
the command fails, the relay logs why and goes on with ordinary connection attempts.

### On Windows

`windows.rs` waits on one I/O completion port.

- A second thread, `relay-stdin`, blocks on standard input and posts each read of up to 64 KiB, or the end, to the port.
  The CLI's pipe allows only
  [synchronous reads](https://learn.microsoft.com/windows/win32/ipc/anonymous-pipe-operations), and the loop must keep
  handling the daemon while the CLI is silent.
- One overlapped read of the daemon's pipe is under way at a time. Dropping a link cancels its read and waits for it
  before the buffer is freed. Each connection has its own completion key, so a late packet of an earlier one is ignored.
- Writes and the hello wait for an event of their own, and their completions do not reach the port.

## Invariants

- One loop on one thread, around `poll` or a completion port. On Windows a second thread only reads standard input. A
  temporary worker thread runs `facade daemon --detach` or a hello under a ticket, and its end wakes the loop.
- Of a line it forwards, the relay inspects only the top-level `id`, `method` and `error`, and the request IDs in
  cancellations.
- A request stays pending until the relay has written and flushed a response with the same `id` and no `method` to
  standard output.
- The hello carries the CLI's environment, which may hold keys. So the relay first checks that the process at the other
  end runs under the same account as the relay (SEC-15). The socket's folder on Unix is under `/tmp`.
- Code that differs by operating system stays inside the relay. Only `windows.rs` and `unix.rs` allow unsafe code.

## Change guide

- **Compatibility.** A relay that is already running keeps its old code after a takeover. Older relays must be able to
  ignore every addition to the contract, and the daemon must go on serving them even when a new feature needs a newer
  relay. Wire changes follow the [compatibility review](engineering.md#compatibility-contracts).
- **Tests.** From `framework/`: `scripts/test-all.sh target/relay.log -- --locked -p facade-relay`, then
  `scripts/test-all.sh target/relay-scenarios.log -- --locked -p facade-scenarios --test 'mcp*'`.
- **Docs.** This page, and “The relay” in the [Daemon API](../spec/interfaces/daemon-api.md) when the hello, the
  envelope or `closing` changes.
