# Relay

## Guide

The relay is `facade-mcp`, the program a CLI starts as its Facade Framework MCP server. With the daemon's MCP server it forms
Facade API v1's MCP entry point. It passes each MCP line between the CLI's
MCP client and the daemon's MCP server, and keeps the CLI's requests alive while one daemon takes over from another. It
is its own island because it must almost never change: a CLI keeps running the same `facade-mcp` across Facade Framework upgrades,
so it knows only a small fixed contract and nothing of MCP or Facade Framework's tools. Crate `facade-relay`, folder
`framework/crates/relay/`, program `facade-mcp`.

```mermaid
flowchart LR
    C["CLI's MCP client"] <-->|MCP lines on stdin and stdout| R["relay<br/>facade-mcp"]
    R <-->|relay:1 hello, then MCP lines| D["daemon's MCP server"]
    R -.->|"only when nobody listens"| F["facade daemon --detach"]
```

### What it owns

- Its one link to the daemon, `DaemonLink`: the socket stream and what the daemon sent that is no whole line yet.
- The pending requests: each request line the CLI sent that has no response yet, with its JSON-RPC `id`.
- The held lines: lines from the CLI that wait while no daemon takes lines.
- Its standard input and output, which carry MCP, and its standard error, where it logs.
  Connection diagnostics name Facade Framework and retain the socket location and underlying cause.

It keeps nothing on disk.

### Boundaries

It never does these:

- Modify an MCP message or invent a tool result. The relay generates only its hello, its response to `closing` and
  an error if a request reuses an ID that is still pending.
- Depend on a Facade Framework crate. It uses `serde_json`, `sha2`, `nix` on Unix and `windows-sys` on Windows.
- Read its arguments. They go into the hello and nowhere else.
- Start any process other than `facade daemon --detach`.
- Time out a request, limit a line's size, or queue anything beyond the pending and held lines.
- Name a CLI.

### Who it talks to

| Who | How | Where it is defined |
| --- | --- | --- |
| A CLI or an MCP client | Runs the launcher `framework/bin/facade-mcp`; MCP on standard input and output | [Interface](#interface) |
| The daemon | The relay contract, version 1: a hello, then MCP lines, and the answer to `closing` | [Daemon API](../spec/interfaces/daemon-api.md) (section "The relay") |
| The `facade` program | Runs `facade daemon --detach` beside itself when no daemon listens | [Interface](#interface) |
| Base | None at build time: it computes the socket path by the same rule | [Interface](#interface) |

#### Depends on

- `nix` (Unix only) provides `poll`, the monotonic clock and peer user verification.
- `serde_json` decodes request IDs and the optional hello capability.
- `sha2`: the hash in the socket's name.
- `windows-sys` (Windows only) provides the completion port, overlapped pipe I/O, the monotonic clock
  and the server's user SID.
- No Facade Framework crate. At run time it uses the daemon's socket and the `facade` program beside it.

### How it works

| File | What it does |
|---|---|
| `main.rs` | Works out the socket, builds the hello from the process, runs the loop; documents the exit codes. |
| `socket.rs` | `daemon_socket`: the daemon socket of the Facade home. |
| `relay.rs` | The loop: `Relay`, its `Daemon` state, the pending and held lines, reconnection. |
| `daemon.rs` | `DaemonLink::open` (connect, check the peer's user, hello), the response to `closing`, `RelayHelloParams`, `start_facade`. |
| `jsonrpc.rs` | `read`: sorts a line into `Request`, `Notification`, `Response` or `Other`; `string`: a JSON string for the hello. |
| `lines.rs` | `Lines`: cuts a stream into lines, newline included. |
| `windows.rs` | The completion port, standard-input thread, overlapped daemon pipe, user check and process creation flag. Only `windows.rs` and `unix.rs` allow unsafe code. |

**The loop.** `relay::run` repeats four steps on one thread:

1. Stop with 0 once the CLI's input has ended and no request waits on a connected daemon. Pending requests are given
   up only when the input ended while no daemon was connected.
2. While disconnected and the wait is over, try to connect.
3. `poll` the CLI's input, unless it ended, and the daemon's link, while there is one. While disconnected, `poll`
   wakes at the next try; otherwise it has no timeout.
4. Read what is ready. A read from the CLI that ends or fails ends the input. A read from the daemon that ends or
   fails ends the link. A failed write to standard output stops the relay with 1.

On Windows, the loop waits for one I/O completion at a time. A separate reader blocks on the CLI's inherited
stdin and posts up to 64 KiB or EOF per read. Inherited anonymous pipes support synchronous reads, so the
separate reader lets the loop keep handling daemon responses while stdin is empty. The line reader uses
the same 64 KiB chunk size on every platform. [Windows relay I/O](../../../framework/crates/relay/src/windows.rs) · [Win32 anonymous pipes](https://learn.microsoft.com/windows/win32/ipc/anonymous-pipe-operations)

The loop keeps one overlapped daemon read outstanding. Its buffer and `OVERLAPPED` stay in place until
completion. Dropping a link cancels its read and waits before freeing that storage. Each connection has
its own completion key, so the loop ignores cancelled read packets from earlier connections. Writes and
the hello use an event with completion-port notification suppressed and block until their overlapped I/O
finishes.

**The daemon's state** is one enum:

```mermaid
stateDiagram-v2
    [*] --> Disconnected
    Disconnected --> Connected: hello accepted, pending sent
    Disconnected --> Disconnected: try failed, wait
    Connected --> Closing: daemon said closing
    Connected --> Disconnected: read or write failed
    Closing --> Disconnected: daemon closed
```

- `Connected`: lines from the CLI go to the daemon.
- `Closing`: the relay responded to `closing`. Lines from the CLI are held; the daemon's responses still go to the
  CLI until it closes the connection.
- `Disconnected`: the relay tries again at `next_try`. It also notes whether it logged why and whether it ran
  `facade daemon --detach` since it was last connected.

`handle_cli_line` records each complete request's monotonic time. While connected, it writes the line to the
daemon and records the request as pending. A failed write keeps that request pending for replay. While closing
or disconnected, new lines wait in arrival order. A cancellation also marks the pending or held request by ID,
including a cancellation notification inside a batch. The batch itself is forwarded unchanged.

`handle_daemon_line` flushes each response to standard output before removing the pending request with that ID.
Request IDs compare by JSON value. Acknowledging `closing` confirms that the relay already flushed the preceding
responses. The relay handles `closing` itself and moves to `Closing`.

**Connecting** (`connect_when_due`). `DaemonLink::open` connects, checks the peer's user, writes the hello and waits
for the daemon's first line. The relay writes pending requests in their original order before newly held lines.
After the new daemon answers hello, the relay takes complete CLI lines up to the input boundary before it writes a
replay. Windows puts a marker after the queued stdin chunks in the completion port. Unix takes the unread stdin
byte count once. A cancellation split across chunks within that boundary still marks the original ID before its
first replay. The normal read loop takes later input and completes any partial line left at the boundary.
If the new daemon supports request context, the replay carries the request's original time and cancellation.
The prior link's capability and successful closing acknowledgement distinguish a planned replay from an
interruption. A v1 daemon without the capability receives the original request line. Any failure leaves it
disconnected.

- It logs why once for each time it is disconnected. When it logged, it logs `Connected to Facade Framework` once it connects.
- Where no one listens (the socket is missing, or the connection is refused) and it has not done so since it was last
  connected, it runs `start_facade`. Once that succeeds, it tries again at once; where it fails, it logs why and waits
  as below. `start_facade` waits for `facade daemon --detach` to return, which takes up to 10 seconds while Facade Framework
  starts. Its standard input is empty and its output goes to standard error, as standard output carries MCP.
- Otherwise it waits 0.1 seconds, doubling up to 2 seconds. The wait starts again from 0.1 seconds once a daemon took
  the hello and the pending requests.

On success the hello's `reconnect` becomes true for every later connection, and the held lines go out through
`handle_cli_line`, so requests among them become pending.

**Reading JSON** (`jsonrpc::read`). A hand-written scanner walks the top-level object, skips each value whole,
strings and nesting included, and keeps the bytes of `id` and `method` as written. A line that is not a JSON object,
such as a batch, is `Other` and only passed on.

**Lines** (`Lines`). Each read takes up to 64 KiB. A long line is searched for its newline once, not on every read. A
last line without a newline when the input ends is dropped.

## Reference

### Interface

**CLIs.** A CLI runs the launcher `framework/bin/facade-mcp` from its MCP settings. The entries Facade Framework writes come from
the wiring in [drivers](drivers.md); a person can also write one by hand with only the program's path.

Windows shared entries for Devin, Grok Build and Kiro use `--run-credential-from-env` (SEC-21,
SEC-22, SEC-43). The relay reads and clears `FACADE_RUN_TOKEN` before opening the daemon pipe.
It exits silently for an absent or malformed token. A valid token reaches the owner-only pipe
in the usual `--run-credential` hello argument, and the daemon verifies its digest.

- Standard input and output: MCP, one JSON-RPC message per line.
- Environment: `FACADE_HOME` overrides the relay's installation home. The home selection and fallback follow
  the [daemon API](../spec/interfaces/daemon-api.md). A nonempty relative `FACADE_HOME` exits 1. The whole UTF-8 environment goes into the hello.
- Arguments: any. Wiring passes words such as `--guest codex`, which the daemon reads from the hello. A `--socket
  <path>` that older entries still carry is passed on like any other word.
- Exit codes: 0 once its input ended, or could not be read any more, and every request had its response, or its
  input ended while no daemon was connected; 1 where no Facade home can be found, its standard input cannot
  be opened, or its standard output cannot be written.
- Standard error: one line per fact, `facade-mcp: <level>: <fact>`, with level `error`, `warn` or `info`.

**The daemon.** The relay contract, version 1, is part of the daemon protocol: see "The relay" in
[Daemon API](../spec/interfaces/daemon-api.md), which gives the hello and the response to `closing`. The relay takes
the hello as accepted when the daemon's first line has `id` 1, no `method` and no `error`. A daemon can advertise
`request_context:true` in that response. The relay then supplies when it first read each complete request,
whether it is a replay, and any cancellation received while the request was pending. The daemon's side is the
MCP server in [daemon](daemon.md).

**The socket.** The relay works out the daemon socket from the Facade home by the rule in "Connect to the daemon" in
[Daemon API](../spec/interfaces/daemon-api.md). [base](base.md) follows the same rule in `paths::home_key` and
`daemon_socket`. The scenario tests that go through the relay keep the two the same: the relay is given no path, so a
different result would not connect. The relay compiles Base's installation layout reader without a crate dependency.
With an implicit installation home it starts from the resolved path or the default home's spelling for the same
directory. It checks the actual connection's peer
against that installation's daemon lock before sending hello.
On Windows the socket is the named pipe
`\\.\pipe\facade-framework-daemon-<key>`, with the same home key: the first five SHA-256 bytes in hex, hashing the home as
written without changing case or slashes.

**The `facade` program.** Where no one listens, the relay runs `facade daemon --detach` from its own folder
with the selected `FACADE_HOME`. For an implicit installation home, the Shell reports the key of the daemon
holding that physical home's lock. The relay verifies the peer again when connecting to that address. On
Windows the program is `facade.exe`, started with `CREATE_NO_WINDOW`.

### Invariants

- One loop: on Unix, one thread waits in `poll`; on Windows, the loop waits on an I/O completion port and one other
  thread blocks reading standard input and posts each read to that port. Reads from the daemon use overlapped I/O.
  A temporary worker runs `facade daemon --detach` and, for a reported startup candidate, a worker completes
  the first MCP hello. Their completions wake the loop. The loop keeps reading input, including cancellations and EOF.
- Every byte it passes on goes through unchanged. Of a line it reads only the top-level `id`, `method` and `error`.
- A request stays pending until the daemon sends a line with its `id` and no `method`.
- When it connects again, it sends the pending requests first, in their order, then the held lines, then new lines.
- Before it sends the hello, it checks that the process at the socket's other end runs as its own user. The socket
  folder on Unix is under `/tmp`. On Windows it compares the named pipe server's account SID with its own.
  If Windows denies process query access, it compares its account SID with the connected pipe's owner (SEC-15). The
  hello carries the CLI's environment, which may hold keys.
- Once it has responded to `closing`, it sends that daemon nothing more.
- It runs `facade daemon --detach` when its daemon cannot be reached. An installed relay can ask again after
  the lock holder or published Shell changes while it is disconnected.
- A startup ticket names the real lock holder and startup generation. The relay reads the generation's
  deadline and the candidate's startup outcome. It checks the connected peer PID and the daemon lock's
  PID and birth before and after MCP hello. An older daemon can prove readiness through its v1 hello
  within the same deadline. Only a verified link receives queued work. A launcher without a ticket uses
  the original reconnect path.
- Code that differs by operating system stays inside the relay.

### Change guide

- **Files.** `framework/crates/relay/`; the table in [How it works](#how-it-works) says what each file does. The relay's
  side of the contract is in the [Daemon API](../spec/interfaces/daemon-api.md) (section "The relay"); the daemon's
  side is the MCP server in [daemon parts](daemon-modules.md#mcp).
- **Compatibility.** A CLI keeps running the same `facade-mcp` across upgrades, so the contract may only grow in ways
  an older relay ignores, such as the optional `request_context` capability. Wire changes follow the
  [compatibility review](engineering.md#compatibility-contracts).
- **Tests.** `cargo test --locked -p facade-relay`, and the relay scenarios
  `cargo test --locked -p facade-scenarios --test 'mcp*'` from `framework/`, which also keep the relay's socket rule the
  same as base's. See [testing](../quality/testing.md).
- **Docs.** This page, and the Daemon API's relay section when the hello or `closing` changes.

Read the code in this order:

1. `main.rs` defines `main` and documents the relay's exit codes.
2. `relay.rs`: `run`, then `Relay::connect_when_due`, `handle_cli_line` and `handle_daemon_line`.
3. `daemon.rs`: `DaemonLink::open` and `start_facade`.
4. `jsonrpc.rs`: `read`.
5. `socket.rs`: `daemon_socket`.

### Pitfalls

Two risks the relay's design guards against:

- **Two socket rules.** The relay depends on no Facade Framework crate, so it reckons the daemon's socket path
  itself. Changing `facade_base::paths::home_key` or `daemon_socket` without the relay's `socket.rs` makes every relay
  fail to connect; only the scenarios that go through the relay catch it.
- **The relay outlives upgrades.** A relay already running keeps its old code after a takeover. A daemon change that
  needs new relay behavior must still serve the older relay, as the replay without `request_context` does.
