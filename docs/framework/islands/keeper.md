# Keeper

One keeper per Facade home starts the CLIs, holds a copy of each CLI's terminal, and keeps a daemon running. It is a
separate process, small and rarely changed, so that the CLIs and their terminals survive a daemon crash, a watchdog kill
or a takeover by a newer build.

Read this page before you change `facade-keeper` (`framework/crates/keeper/`, run as `facade keeper`) or code that
relies on how it starts, stops or hands over a CLI. The [Keeper API](../spec/interfaces/keeper-api.md) defines the
protocol.

## What it owns

- **The CLI processes.** On macOS and Linux each CLI it starts is its child and leads a session and process group of its
  own. On Windows each runs in a pseudo console and a job of its own, and the job does not kill the CLI when the keeper
  ends. A replacement keeper can take over running CLIs through `agent.sync`. They are not its children.
- **One terminal copy per CLI**, which it never reads, writes or binds to a completion port. On Windows the copy is the
  input pipe's write end, the output pipe's read end, the job, and the signal pipe's write end until a stop lets go of
  it (`facade_base::terminal::PtyMaster`).
- **The daemon process** it starts, or the watch on a daemon it found running.
- **The daemon's link**, the only authenticated connection on the keeper's socket.
- **Files in the Facade home.** `framework/keeper.lock` identifies the keeper. For each stop that a creator requested,
  `framework/runs/<agent>/creator-stop` records the identity of the CLI that the keeper agreed to stop.
- **Its socket**, `keeper-<key>.sock` in the socket folder (`facade_base::paths::keeper_socket`), which it removes as it
  exits. On Windows it is the named pipe `\\.\pipe\facade-framework-keeper-<key>`, which goes with the process.
- **Its log**, `framework/logs/keeper.log`. It is the keeper's standard error, opened by whoever started it. The keeper
  keeps the last 30 days of it.

## Boundaries

- The keeper does not interpret what a CLI does, read screens or terminals, access the database, or handle messages,
  rules or settings.
- It passes a CLI's environment through unchanged.
- A new keeper build can start only after the old keeper exits.
- The keeper stops a running CLI only when the daemon asks. If a start fails after the keeper spawned the CLI, it kills
  that CLI. On SIGTERM or SIGINT, it sends SIGKILL only to the groups that are already being stopped.
- It queues no messages while the daemon is disconnected. If a CLI exits then, the next `hello` response leaves it out.
- On Windows, it never resizes a terminal, loads `conpty.dll` from outside its build's ConPTY folder or opens a console
  window.

## Interface

- **`facade keeper`** calls `facade_keeper::serve() -> anyhow::Result<()>`, the crate's only public item.
- **Whoever starts it.** A command that finds neither a daemon nor a keeper running calls
  `facade_base::service::start_keeper` (`crates/facade/src/daemon_client.rs`). A daemon whose keeper is gone calls
  `facade_base::service::start_keeper_for_daemon` (`crates/kernel/src/runtime/runs/keeper_link/mod.rs`). Both read the
  keeper's report on the startup channel: `started`, `contention` or `failed <reason>`.
- **The daemon** uses one connection and the [Keeper API](../spec/interfaces/keeper-api.md), typed in
  `facade_base::api_v1::keeper`.
- **What it starts.** The CLIs that `agent.start` names, and the selected daemon build through
  `facade_base::service::start_daemon`. [Base](base.md) selects the build and its launcher.
- **Environment it reads**, through Base: `FACADE_HOME`, `FACADE_STARTUP_CHANNEL`, `FACADE_STARTUP_GENERATION` and
  `FACADE_STARTUP_LEASE`.
- **The ConPTY package.** `build.rs` puts `conpty.dll` and `OpenConsole.exe` beside the Windows programs.
  [Vendored crates](../../../framework/vendor/README.md) says which files, for which architectures, and how to update
  them.

## How it works

### Startup

1. `serve` takes the startup channel and, on macOS and Linux, the startup lease. It closes every other inherited
   descriptor. A Windows keeper inherits only what its launcher chose.
2. It creates the private home and takes `keeper.lock`. If another keeper holds the lock, it reports `contention` and
   exits.
3. `Keeper::bind` opens the keeper's socket, replacing a stale socket file, and looks for a daemon that already runs. On
   macOS and Linux, it first raises the limit on open files, because each CLI needs a terminal and inherits the limit.
   It also ignores SIGHUP and SIGPIPE and sets up two pipes, one for SIGCHLD and one for SIGTERM and SIGINT.
4. `serve` reports `started`. A failure before that is reported as `failed`.
5. `Keeper::run` starts a daemon unless one already holds `daemon.lock`, which is the case when a daemon started this
   keeper after the previous one ended.

### The loop

`Keeper::turn` (`keeper/mod.rs`, on Windows `windows/mod.rs`) repeats these steps:

1. Wait until something is ready or the nearest deadline passes. The deadlines are for forced stops, the daemon
   watchdog, daemon restarts and pruning the log.
2. On macOS and Linux, reap the children that exited: first CLIs, then daemons that the keeper started and no longer
   watches, then the current daemon if the keeper started it.
3. On macOS and Linux, after SIGTERM or SIGINT, kill the groups being stopped and exit. The daemon has already heard of
   the exits collected in step 2.
4. Handle new connections, incoming messages and exit notifications. On macOS and Linux, these notifications are only
   for processes that the keeper did not start. On Windows, they are for every process.
5. Act on the stop and daemon deadlines that passed.
6. Prune the keeper's log on the first turn and then once an hour. If that fails, the keeper logs it and continues.

SIGCHLD, SIGTERM and SIGINT reach `poll` as bytes that their handlers write to two pipes (`wake.rs`).

### How the Unix keeper detects CLI exits

In `cli.rs`, each CLI's `Tie` determines how the keeper detects its exit:

- `Parent`: the keeper started the CLI. On SIGCHLD, it reads the exit code or signal.
- `Observed`: the keeper took over the CLI through `agent.sync`. A pidfd on Linux or a kqueue on macOS signals its exit,
  without an exit code.
- `Blind`: the keeper took over the CLI through `agent.sync`, but the system offers no such descriptor or refused it.
  The keeper logs a warning with the CLI's PID. Only a later stop or sync from the daemon deals with this CLI.

A Windows keeper refuses to take over a CLI that it cannot watch and answers `unavailable`.

### Requests

`requests::admit`, shared by all platforms, checks the order of `hello` and calls, the API version, the operation and
whether it may carry a terminal. Each platform then does the native work.

- **`agent.start`** opens a terminal, spawns the CLI and reads its birth. If the birth cannot be read, the keeper kills
  the CLI and the start fails. On macOS, the keeper immediately retries `openpty` once after `ENXIO`, because XNU can
  reuse a PTY slot during allocation (`terminal.rs`).
- **`agent.stop`** writes the receipt of a creator's stop before it stops the CLI (KAPI-9). The daemon retires the
  receipt with the run's folder on resume or removal. If SIGKILL on Unix or `TerminateJobObject` on Windows fails, the
  keeper retries after 100 ms.
- **`agent.sync`** follows the [sync table](../spec/interfaces/keeper-api.md#sync).

### When a CLI exits on Unix

The keeper checks that the process group is still the CLI's and then kills the members that remain, whatever ended the
CLI (LIFE-16). It closes its terminal copy and, if the daemon has completed `hello`, sends `changed`. Processes in other
groups keep running. How it proves the group depends on the CLI's `Tie`:

- For a `Parent` CLI, the keeper leaves the group's leader unreaped until it has tried to kill the group. This prevents
  ID reuse.
- The system reaps an `Observed` CLI as it exits. The keeper therefore records the group's members at the takeover and
  at each signal, and proves the group by a recorded member that is still in it.

### The daemon

`Supervisor` (`supervisor.rs`) either watches a daemon or waits to start the next one (KAPI-11). `DaemonWatch` sees the
daemon's end and kills a silent daemon (`daemon_watch.rs`, on Windows `windows/daemon_watch.rs`).

- **First ping.** If the daemon has a startup record, the deadline in that record applies, even if the keeper changes.
  Otherwise, the daemon has 15 seconds from the time the keeper starts watching it. After the first ping, the 15-second
  timeout applies across reconnects.
- **How the end is seen:** SIGCHLD for a daemon that the keeper started, a process descriptor for one that it found
  running, a wait packet on Windows. Without any of these, only missing pings show the end.
- **A silent daemon.** On Unix, the keeper sends SIGKILL. If the keeper started the daemon, SIGCHLD then reports its
  end; any other daemon counts as ended at once. On Windows, the keeper calls `TerminateProcess` and waits for the
  process to end before it schedules the next daemon, because only then may the next daemon take over the terminals'
  pipe ends. If it cannot watch the daemon (KAPI-11), it schedules the next one without that wait.
- **The next daemon.** The keeper records how the previous startup ended and then starts a daemon from the selected set
  of programs. A start that fails counts as a daemon that exited at once.

### When the daemon changes

- **The daemon crashes, or the watchdog kills it.** The CLIs keep running. The next daemon learns from `hello` which
  CLIs the keeper holds and gets each terminal back with `agent.sync`.
- **A newer build takes over.** The old daemon installs the new build, points the launchers at it, drains and exits. A
  keeper that holds CLIs starts the selected daemon build and keeps running its own build until it exits. A keeper that
  holds none exits, and the next command starts a keeper from the selected build.
  - On macOS and Linux, the next daemon waits for the usual backoff: 500 ms if the keeper watched the previous daemon
    for at least 60 seconds.
  - On Windows, the next daemon starts immediately after a clean takeover. A takeover is clean if the old daemon exited
    with code 0 after its first ping was accepted and the clean-end note names a build older than the selected build.
    Otherwise, the usual backoff applies.
- **The keeper authenticates a different daemon.** That daemon becomes the watched one, and its connection replaces the
  old one. A daemon that the keeper started and no longer watches is still reaped when it exits.
- **The keeper itself ended.** The daemon keeps every terminal, its client connections and their Attach subscriptions.
  It starts another keeper through the launcher, proves its PID and birth, and syncs each CLI to it.

### On Windows

The Windows keeper is `src/windows/`. It shares `requests.rs`, `supervisor.rs` and `log.rs` with the Unix keeper.

- **The loop** (`port.rs`) waits on one I/O completion port with `GetQueuedCompletionStatusEx`, for up to 64 completions
  at a time. Each operation and each process's end completes under a key of its own. Keys are never reassigned, so a
  late completion for something already dropped is ignored.
- **The listener and the link** (`link.rs`). Each instance of the keeper's pipe (`sockets::server_pipe`, owner only)
  waits in an overlapped `ConnectNamedPipe`. Once a client connects, the next instance waits. The keeper authenticates
  the client with `service::authenticate_client` before it reads any bytes. The link keeps one overlapped read in
  progress. When it closes, it cancels the read and waits for its completion.
- **Receiving a terminal.** `take_terminal` strips the top-level `terminal` member from each complete line. The line
  owns the handles until the keeper processes or drops it, even if the link closes. If the member is malformed, the
  keeper closes the handles it lists, logs a warning and closes the link without a reply.
- **Sending a terminal.** `add_terminal` duplicates the handles into the daemon's process before the keeper answers. If
  that fails, the answer is `unavailable`. The daemon owns the duplicates once the complete line, newline included, has
  been written. An incomplete write closes the link and takes the duplicates back.
- **A start** (`console.rs`) loads the package's `conpty.dll` once, from `framework/bin/<build>/conpty/`, with its
  search limited to that folder and System32. If the DLL cannot be loaded, the start fails with an error that names the
  folder. The keeper uses `process::without_error_dialog` throughout CLI startup. If Windows cannot load the DLL, start
  the console host (`OpenConsole.exe`) or launch the CLI, the start fails immediately without opening a dialog. The CLI
  still inherits the keeper process's error mode. Once the DLL is loaded, the keeper takes the following steps.
  1. Create two owner-only named pipes, each asking for 128 KiB as node-pty does. The pseudo console gets the
     synchronous server ends, as
     [ConPTY requires](https://learn.microsoft.com/en-us/windows/console/createpseudoconsole), and Facade Framework the
     overlapped client ends.
  2. Call `CreatePseudoConsole` on them, and duplicate the signal pipe's write end, the first of the three handles
     behind the `HPCON`.
  3. Create the CLI suspended, with `PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE`, none of the keeper's standard handles, its
     command line from `programs::quoted_command`, and an empty console title.
  4. Assign the CLI to a job without kill on close, and then resume it.
  5. Call `ReleasePseudoConsole`, so that the pseudo console ends with its last program and the output reaches its end.
     Then call `ClosePseudoConsole`, which frees the `HPCON` and closes the package's own copies without waiting for the
     console host. The pseudo console lives on through the signal pipe copies of the keeper and the daemon, and hangs up
     when both have closed theirs.
- **A CLI's end** (`cli.rs`) arrives as a wait packet on the process handle, which also gives the exit code, whether the
  keeper started the CLI or took it over. Only a CLI that had already ended when it was synced can lack a code.
  `TerminateJobObject` then ends the rest of the job (LIFE-16), and the keeper closes its terminal copy and sends
  `changed` as on Unix.

## Invariants

- The keeper runs on one thread and waits in one place: `poll`, or an I/O completion port on Windows. It uses no Tokio,
  no other threads and no locks between threads. Only a write to the daemon can block, for up to `SEND_TIMEOUT` (1
  second); the link is dropped after that.
- A CLI starts with exactly the environment and folder that `agent.start` gave. On Unix, it also starts with every
  signal at its default, no signal blocked, and in a session of its own with the PTY as its controlling terminal.
- On Unix, the keeper signals a process group only after the PID, birth and group of the leader, or of a recorded
  member, prove that the group belongs to the CLI.
- The keeper exits when no daemon runs and it holds no CLI. Otherwise it exits only on SIGTERM or SIGINT, or on Windows
  when it cannot open the next instance of its pipe. A Windows keeper has no console and receives no console control
  events.

## Change guide

- **Tests.** From `framework/`: `scripts/test-all.sh target/keeper.log -- --locked -p facade-keeper`, then
  `scripts/test-all.sh target/keeper-scenarios.log -- --locked -p facade-scenarios --test keeper`. A change to who holds
  a terminal, or to replacement, also needs `--test takeover`.
- **Docs.** A wire change goes to the [Keeper API](../spec/interfaces/keeper-api.md) and follows the
  [compatibility review](engineering.md#compatibility-contracts). A change to ownership, the loop or a platform goes
  here.
