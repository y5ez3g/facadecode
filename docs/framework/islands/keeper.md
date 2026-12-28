# Keeper

## Guide

One keeper per Facade home starts the CLIs, holds a copy of each CLI's terminal, and keeps a daemon
running. Its terminal copies let a CLI survive a daemon crash or takeover. A replacement keeper can
take over the CLIs that the daemon still holds. The `facade-keeper` crate in `framework/crates/keeper`
runs as `facade keeper`.

```mermaid
flowchart LR
    S["facade command or daemon<br/>(starts it)"] -->|launcher, startup channel| K["keeper<br/>facade keeper"]
    D["daemon"] <-->|Keeper API v1 on the keeper socket| K
    K -->|parent of, holds a terminal copy| C["CLIs"]
    K -->|starts, watches| D
```

### What it owns

- **The CLI processes.** Each CLI it starts is its child and leads a session and process group of its
  own; on Windows it runs in a pseudo console of its own and in a job of its own, which does not kill
  it when the keeper ends. CLIs the daemon syncs to it after a keeper ended are held too, without
  being children.
- **One terminal per CLI.** The keeper's own copy; it never reads, writes or binds it. On Windows: the
  input pipe's write end, the output pipe's read end, the signal pipe's write end until a stop lets go
  of it, and the job (`facade_base::terminal::PtyMaster`).
- **The daemon process** it starts, and the watch on a daemon it found already running.
- **The daemon's link**: the one proved connection on the keeper's socket.
- **Files:**
  - `<home>/framework/keeper.lock`;
  - `<home>/framework/runs/<agent>/creator-stop`, the accepted process identity for a creator stop.
  - the socket `keeper-<key>.sock` in the socket folder, at the path
    `facade_base::paths::keeper_socket` gives, removed when the keeper exits; on Windows the named
    pipe at that path, `\\.\pipe\facade-framework-keeper-<key>`, which goes with the process.
- **Its log**, `<home>/framework/logs/keeper.log`: its standard error, which whoever started it opened.
  The keeper keeps the last 30 days of this log through `facade_base::log::prune`.

### Boundaries

It never does these:

- Interpret a CLI, read a screen or terminal, touch the database, or know about messages,
  rules or settings.
- Add, remove or change environment variables for a CLI.
- Replace itself with another build in place. A new keeper build runs only after the old keeper exited.
- Stop a CLI the daemon did not ask it to stop. It does kill a CLI whose start failed after the
  spawn. On SIGTERM or SIGINT, only groups already being stopped get SIGKILL.
- Wait separately for service events or deadlines. `poll` or the completion port handles both.
  A write to the daemon can wait up to `SEND_TIMEOUT` (1 second). Windows then cancels the write.
- On Windows: resize a terminal, load `conpty.dll` from anywhere but its build's ConPTY folder, or
  open a console window.
- Queue messages for a daemon that is not connected. A CLI end with nobody to tell is not reported;
  the next `hello` shows the CLI has ended.

### Who it talks to

| Who | How | Where it is defined |
| --- | --- | --- |
| The `facade` program | Calls `facade_keeper::serve` for `facade keeper` | [Interface](#interface) |
| A command or the daemon that starts it | The launcher and the startup report on `FACADE_STARTUP_CHANNEL` | [Interface](#interface) |
| The daemon | One proved link on the keeper socket: Keeper API v1 calls, exit changes, terminal copies | [Keeper API](../spec/interfaces/keeper-api.md) |
| The CLIs | Their parent: starts each in a PTY or pseudo console and signals its group | [How it works](#how-it-works) |
| Base | Platform, protocol and log helpers | [Depends on](#depends-on) |

#### Depends on

- **`facade-base`:**
  - protocol uses `api_v1` for JSON-RPC and errors and `api_v1::keeper` for version negotiation and typed
    operations;
  - bootstrap provides `service` for locks, peer proof, `StartupChannel`, inherited descriptors, the
    private home and `start_daemon`;
  - platform:
    - `terminal_lines` (lines with descriptors);
    - `process` (birth, group signals, process observation, child exits);
    - `system::raise_open_files`, `paths`;
  - `log` (writes a line and prunes the service's own log), `time`.
- **On Windows:** `sockets::server_pipe`, `service::authenticate_client`,
  `terminal_lines::{PeerProcess, add_terminal, take_terminal, PreparedTerminal}`,
  `terminal::PtyMaster`,
  `process::WaitPacket`, `programs::quoted_command`, `install::conpty_folder`,
  `service::clean_end_left_newer_build`.
- **Third party:** `serde`, `serde_json`, `anyhow`; on Unix `nix`, `libc`, `signal-hook`; on Windows
  `windows-sys`.
- **The ConPTY package** (`framework/vendor/conpty/`): `build.rs` selects `win-x64` for Windows
  `x86_64` targets and `win-arm64` for Windows `aarch64` targets, and rejects other Windows architectures.
  It copies `conpty.dll` and `OpenConsole.exe` into `<target dir>[/<triple>]/<profile>/conpty/`, and installation
  copies them into `framework/bin/<build>/conpty/`. Both architectures use the package folder's `LICENSE`.

### How it works

#### Startup

`serve` takes the startup channel, closes every other inherited descriptor, creates the private
home and takes `keeper.lock`. It then calls `Keeper::bind`, which:

1. raises the open-files limit (each CLI holds a terminal, and the CLIs inherit the limit);
2. ignores SIGHUP and SIGPIPE;
3. installs the SIGCHLD and SIGTERM/SIGINT pipes;
4. replaces any stale socket file and binds;
5. finds the daemon.

Then `serve` reports `started`. Any failure before that is reported as `failed`. `Keeper::run`
starts a daemon unless one already holds `daemon.lock`. That happens when a daemon started this
keeper after the previous one ended.

#### The loop

```mermaid
flowchart TD
    D[nearest deadline:<br/>SIGKILL deadlines, watchdog, next daemon start, log maintenance] --> P[poll]
    P --> C[SIGCHLD: forked CLIs that exited, then the forked daemon]
    C --> T[SIGTERM / SIGINT: kill groups being stopped, exit]
    T --> R[ready descriptors: new connections, link lines,<br/>ends of adopted CLIs, end of an adopted daemon]
    R --> X[CLI stop and daemon supervision deadlines that passed]
    X --> L[prune the keeper log when due]
    L --> D
```

SIGCHLD and SIGTERM/SIGINT reach `poll` as bytes their handlers write to two pipes (`wake.rs`). Exits
are collected before a shutdown is handled, so the daemon still hears of them.

The keeper prunes its log on its first turn after startup, then once an hour. The same deadline
mechanism schedules it on Unix and Windows. Each turn handles its events and service deadlines
before pruning. A prune failure is logged and the keeper continues.

#### What it holds

`Keeper` (`keeper/mod.rs`) holds the listener, the link, the supervisor, and the CLIs by agent ID.

A `Cli` (`cli.rs`) holds the leader's PID and start time, recorded group members, the PTY master, its
`Tie` and, during a stop, the SIGKILL deadline. The `Tie` says how the keeper learns of the CLI's end:

- `Parent`: the keeper forked it, and SIGCHLD tells, with the exit code or signal.
- `Observed`: synced to the keeper by `agent.sync`, and a pidfd (Linux) or kqueue (macOS) descriptor tells,
  without an exit code.
- `Blind`: synced where the system gives no such descriptor. Only a later stop or sync
  from the daemon deals with it.

If opening the process watch fails on Unix, the keeper logs a warning naming the CLI and its PID
and retains a blind tie. Windows returns the corresponding error instead.

#### Requests

The link reads complete lines and takes ownership of their resources. Both platform handlers use
`requests::admit` for hello order, API selection and operation decoding. It also checks which operations
can carry a terminal. Each platform handler owns the native effects, writes the response and attaches
its terminal copy when the operation calls for one. When an input line exceeds
64 MiB including its newline, the keeper sends `capacity_exceeded` with a null ID and closes the link.

- **`agent.start`:** opens the PTY (`terminal.rs`), spawns the CLI and reads its birth. A CLI
  whose birth cannot be read is killed and the start fails. On macOS, the keeper retries `openpty` once
  immediately after `ENXIO` because XNU can reuse a PTY slot during allocation. [PTY allocation](../../../framework/crates/keeper/src/terminal.rs)
- **`agent.stop`:**
  1. A caller that uses `creator_stop` supplies the held process identity. The Keeper persists the
     acceptance of that first stop before it signals the CLI. The daemon retires it with the run
     folders on resume or removal.
  2. SIGHUP to the group, then SIGKILL after `STOP_TIMEOUT` (3 seconds) or as soon as the CLI ends,
     whichever comes first.
  3. A repeated stop keeps the first deadline.
  4. A SIGKILL that fails is tried again after 100 ms.
- **`agent.sync`:** checks the CLI's PID and birth. It gives a copy of the master to whichever side
  lacks it, closes a redundant incoming copy, and returns `not_found` when neither side has one.
  For a live CLI being adopted, an identifier mismatch is reported as a saved start identifier that
  does not match the process.
  When the daemon gives the keeper a terminal for a CLI that already ended, the keeper acknowledges
  the sync and then reports `changed`.

#### Ends

When a CLI exits for any reason, the keeper kills the rest of its group (LIFE-16). For a CLI it forked,
the keeper verifies the group through the leader before reaping it. The system reaps an `Observed` CLI on
exit, so the keeper records group members at takeover and at each signal. The keeper can then verify the
group through a recorded member that still belongs to it. Processes in separate groups keep running. The
keeper closes the PTY master, drops the `Cli` and sends `changed` if the daemon has completed `hello`.

#### The daemon

`Supervisor` (`supervisor.rs`) is either watching a daemon or waiting to start the next one.
On both Unix and Windows, `due(now)` tells the loop whether to start a daemon, act on a timeout or do nothing.
`DaemonWatch` detects daemon exits and handles requests to kill a silent daemon. Its implementation is in
`daemon_watch.rs` on Unix and `windows/daemon_watch.rs` on Windows.

- **Watchdog:** a daemon started in a known startup attempt has its shared startup budget until
  its first authenticated ping within that budget. A daemon without a recognized startup record has the usual
  `PING_TIMEOUT` (15 seconds) from the start of watching. After its first ping the same process
  stays on the 15-second watchdog, including across reconnects. The daemon pings once a second.
- **Restart:** after retaining the startup result of the daemon that ended, a keeper holding CLIs
  schedules the next daemon from the complete selected program set. The usual delay starts at
  0.5 seconds and doubles up to 30 seconds. It starts over after a daemon that ran 60 seconds.
  A daemon that cannot be started counts as one that ended at once. A keeper holding no CLI exits.
- **How the end is seen:** SIGCHLD for a daemon the Unix keeper forked and a process descriptor for one it
  found already running. The Windows keeper uses a wait packet. When it has no exit notification for the
  daemon, the keeper relies on the ping watchdog.

#### When the daemon changes

- **The daemon crashes or is killed by the watchdog.** The CLIs keep running on the keeper's
  masters. The next daemon says hello, learns from the response which CLIs the keeper holds, and
  gets each master back with `agent.sync`.
- **A new build takes over.** The old daemon installs the new build, points the launcher at it,
  drains and exits. A keeper holding CLIs schedules the selected daemon build. A keeper holding
  none exits, and the next command starts a keeper from the selected build. A keeper keeps running
  its own build until it exits.
- The macOS and Linux keepers schedule a takeover with the existing restart backoff, starting at
  500 ms after a daemon that ran for at least 60 seconds. The Windows keeper waits for the old process to
  end before the next daemon can take over its terminal pipes. It starts the selected build immediately when an exit code
  of 0 follows an authenticated first ping and the clean-end note identifies an older build. This
  check ties the immediate restart to a published takeover. Other Windows exits use the shared backoff.
  [Scheduling](../../../framework/crates/keeper/src/supervisor.rs)
- **Another proved daemon connects.** It becomes the daemon being watched, and its connection
  replaces the old one. A daemon the keeper forked and no longer watches is still reaped when it
  exits.
- **The keeper itself ended.** The daemon retains every master, its client connections and their
  Attach subscriptions. It starts a replacement keeper through the launcher, proves its PID and
  birth, and syncs each CLI with `agent.sync`. When an adopted CLI later ends, the Unix keeper reports
  the observation time. The Windows keeper reads the exit code through the held process handle.

#### On Windows

The same keeper, in `src/windows/`; the Unix modules are not built there.

- **The loop** (`windows/mod.rs`, `port.rs`) waits with `GetQueuedCompletionStatusEx` on one I/O
  completion port, up to 64 completions at a time, with the nearest deadline as its timeout.
  A single thread handles the port. Each operation or process end completes with a key that tells
  the keeper where it belongs. Keys are never reassigned, so late completions for dropped resources are ignored.
- **The listener and the link** (`link.rs`): each instance of the keeper's pipe
  (`sockets::server_pipe`, owner only) waits in an overlapped `ConnectNamedPipe`; once one connects,
  the next instance waits. The client is proved with `service::authenticate_client` before a byte is
  read. The link keeps one overlapped read under way and cancels and waits for it when it closes.
  `take_terminal` strips the top-level member as each complete line is assembled. Each assembled
  line owns its copies until it is handled or dropped. If the read completes as the link closes,
  the keeper closes the duplicate handles from its complete frames. If `terminal` is malformed, the keeper
  closes the handles listed in that member, logs a warning and closes the link without replying.
- **Writes with a terminal** use `add_terminal` in `link.rs` to prepare duplicates in the daemon process.
  After `SEND_TIMEOUT` the link cancels an outstanding write and checks its final completion. The
  receiver owns the duplicates once the complete line, including the newline, has been written.
  An incomplete write closes the link and reclaims the undelivered duplicates. A failure to prepare
  duplicates returns `unavailable` before sending a success response.
- **A start** (`console.rs`): the package's `conpty.dll` is loaded once, from
  `framework/bin/<build>/conpty/`, with its search limited to that folder and System32; without it a start
  fails with an error naming the folder. Then:
  1. two owner-only named pipes, each requesting 128 KiB as in node-pty. The pseudo console uses
     the synchronous server ends and Facade Framework uses the overlapped client ends.
     [Console pipe setup](../../../framework/crates/keeper/src/windows/console.rs) · [ConPTY input and output](https://learn.microsoft.com/en-us/windows/console/createpseudoconsole)
  2. a pseudo console on them (`CreatePseudoConsole`), and a copy of the signal pipe's write end,
     the first of the three handles behind the `HPCON`;
  3. the CLI, created suspended with `PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE`, no standard handles of
     the keeper's, its command line from `programs::quoted_command`, exactly the environment and
     folder `agent.start` gave. The CLI's console starts with an empty title.
  4. a job without kill on close; the CLI joins it, then runs;
  5. `ReleasePseudoConsole`, so the pseudo console ends with its last program and the output reaches its
     end, then `ClosePseudoConsole`, which frees the `HPCON` and closes the package's own copies
     without waiting for the console host: the pseudo console lives on through the copies of the signal
     pipe the services hold.
     - Closing the `HPCON` releases the package's signal pipe copy. The two services can then hang
       up the console by closing the copies they hold.
- **Ends** (`cli.rs`, `daemon_watch.rs`): a wait completion packet (`WaitPacket`) for each CLI and the
  daemon, on the process handle the keeper holds, so a CLI's exit always has its code, whether the
  keeper started it or took it over through `agent.sync`. A CLI that cannot be watched is refused
  with an error. When a CLI exits for any reason, the keeper calls `TerminateJobObject` to end the rest
  of its job (LIFE-16).
- **A stop**: hang up by closing the keeper's copy of the signal pipe, after the daemon closed its
  own; the console host then closes its programs. `TerminateJobObject` at `STOP_TIMEOUT` or once the
  CLI ends, whichever comes first, tried again after 100 ms if it fails.
- **The watchdog** ends a silent daemon with `TerminateProcess` and waits for its end to arrive
  before the backoff starts the next one.

## Reference

### Interface

**The `facade` program** (`crates/facade`):

- `facade keeper` calls `facade_keeper::serve() -> anyhow::Result<()>`. This is the crate's only
  public item.

**Whoever starts it**

- A command that cannot reach the daemon and finds no daemon or keeper running
  uses `facade_base::service::start_keeper()` (`crates/facade/src/daemon_client.rs`).
- When the daemon needs a keeper and none is running, it calls
  `facade_base::service::start_keeper_for_daemon(home)`
  (`crates/kernel/src/runtime/runs/keeper_link`).
- Both read the startup report on `FACADE_STARTUP_CHANNEL`: `started`, `contention` or
  `failed <reason>`.

**The daemon** uses the [keeper protocol](../spec/interfaces/keeper-api.md), typed in
`facade_base::api_v1::keeper`.

- `hello {api_versions:[1]}` selects version `1` from the keeper's own support set. The result
  gives the selected `api_version`, software `build` and held `agents`. A valid offer with no
  common version returns `protocol_incompatible` with `details.supported_api_versions`.
- The daemon sends `call {op,args}` to run `agent.start`, `agent.stop`, `agent.sync` or `daemon.ping`.
  The response echoes the request ID and contains a result or a shared `ErrorBody`.
  An unknown top-level method without a terminal returns code `-32601` with reason `invalid_argument`
  and names the supported methods, `hello` and `call`; terminal admission remains a separate check.
- The keeper sends `changed {kind:"exit",agent_id,exit}` when a CLI ends, using the shared `ProcessExit`.
- A successful `agent.start` response returns one terminal copy. An `agent.sync` request or successful
  response can carry one copy. On macOS and Linux, `SCM_RIGHTS` carries a PTY master descriptor with
  the first byte of the line. On Windows, the top-level `terminal` member names handles already
  duplicated into the authenticated receiver's process. The receiver closes unused copies.

**Programs it starts**

- The selected daemon build through `facade_base::service::start_daemon(framework, attempt)`.
- The CLIs named by `agent.start`.

**Environment it reads:** `FACADE_STARTUP_CHANNEL`, and `FACADE_HOME` through
`facade_base::paths`.

### Invariants

- One thread, one wait: `poll` on Unix, an I/O completion port on Windows. No tokio, no locks, no
  other threads, and no thread per CLI.
- Only the process holding `keeper.lock` serves; a second keeper reports `contention` and exits.
- The keeper accepts a connection after proving the daemon's user, PID and birth against
  `framework/daemon.lock`. The daemon checks `framework/keeper.lock` before sending `hello`. A newly proved
  connection replaces the previous one and starts a new handshake.
- `hello` and each `call` require a JSON-RPC `id`. The first successful `hello` fixes the API version
  for that connection. A call before hello or another hello after success returns `invalid_argument`.
- A CLI starts with every signal at its default, no signal blocked, exactly the environment
  `agent.start` gave, in its own session with the PTY as its controlling terminal.
- Before signaling a group, the keeper verifies that it belongs to the CLI by checking the PID, start time
  and group ID of the leader or a previously recorded member. A forked CLI stays unreaped until its group
  is dealt with, so its IDs cannot be reused.
- The keeper sends `changed` after the associated start, stop or sync response, and only on a link
  that completed `hello`.
- Base starts the selected daemon build. On Windows it can use the stable launcher after
  verifying that it holds that build's bytes.
- On Windows the keeper starts a published takeover immediately when it still holds a CLI, has
  authenticated the departing daemon's first ping, observes its process exit with code 0, and
  Base confirms a published build newer than the one in the clean-end note. Other restarts
  follow the usual backoff.
- The keeper exits when no daemon runs and it holds no CLI, and never otherwise except on
  SIGTERM or SIGINT. On Windows it has no console, so nothing asks it to end; it is ended only by
  `TerminateProcess`.
- On Windows a daemon is started only once the one before it has ended, including one the
  watchdog ended: only then may the next daemon take the terminals' pipe ends from it.

### Change guide

- **Files.** The crate is `framework/crates/keeper/`; the Windows keeper is `src/windows/`. The wire types are
  `facade_base::api_v1::keeper` in [base](base.md); request admission is `src/requests.rs` `admit`, shared by both
  platforms.
- **Tests.** `cargo test --locked -p facade-keeper` and the scenarios
  `cargo test --locked -p facade-scenarios --test keeper` from `framework/`, through `scripts/test-all.sh` as
  [testing](../quality/testing.md) describes. A change to custody or replacement also runs the takeover scenarios in
  `framework/tests/tests/takeover.rs`.
- **Docs.** The [Keeper API](../spec/interfaces/keeper-api.md) for wire changes, which follow the
  [compatibility review](engineering.md#compatibility-contracts); this page for ownership, loop or platform changes.

Read the code in this order:

1. `src/lib.rs`: `serve`, from startup to `Keeper::run`.
2. `src/keeper/mod.rs`: `Keeper::turn`, the loop, then `collect_children`, `cli_ended` and
   `on_deadlines`.
3. `src/requests.rs` checks daemon requests, handles `hello` and `agent.stop`, and defines the resolved launch
   arguments and the stop timeout. On Unix, `src/keeper/requests.rs` reads request lines and handles `agent.start`
   and `agent.sync`.
4. `src/cli.rs`: `Cli::spawn`, `own_terminal`, `begin_stop` and `kill_group`.
5. In `src/supervisor.rs`, read `Supervisor::due`, `launch`, `kill` and `ended`. Then see `src/daemon_watch.rs`
   for how the Unix keeper detects daemon exits and kills a silent daemon.
6. On Unix, `src/link.rs` handles the connection to the daemon and `src/wake.rs` waits for events
   with `poll`. On both platforms, `src/log.rs` writes and prunes the keeper's log.
7. On Windows, `src/windows/`: `mod.rs` (`Keeper::turn`, `completed`), `requests.rs`,
   `console.rs` (`ConPty::start`), `cli.rs`, `daemon_watch.rs`, `link.rs` and `port.rs`.

### Pitfalls

- **Windows services ended with the SSH session that woke them.** Windows OpenSSH ends every process left in the
  session's job, so the keeper, daemon and agents ended when that session closed. Services now start with
  `CREATE_BREAKAWAY_FROM_JOB`, and again without it only on access denied (#124 `aa9cd5ad0`, `616f849dc`, `f9d225a45`;
  [FW-83](../changes/0.0.2.md#fw-83--keep-services-woken-over-ssh-running-after-the-session-closes)).
- **macOS group signals.** A process group whose members had all exited could return a permission error to the
  signal call, so a normal stop recorded an error. `signal_group` now verifies the group and its exited members
  first (#122 `c27abb6e0`).
