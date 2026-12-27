# Base

## Guide

Base is what Facade Framework's programs share: both protocols, everything that differs between operating
systems, the settings file, and the texts a model reads. It is a library with no state of its own
to speak of, so every other crate can depend on it and it depends on none of them. Crate
`facade-base`, folder `framework/crates/base/`.

### What it owns

- The daemon and keeper protocol types, operations, framing and error envelope. `framework/protocol/`
  contains the two generated guides and endpoint schemas. The generator writes `protocol.ts` and
  the extension's `src/base/frameworkProtocol.ts` together from the daemon registrations.
- The Facade home's location and the key that names its sockets. The Shell selects `FACADE_HOME` when set
  to a nonempty value, then its installation home, then `~/.facade`. A nonempty relative value is refused,
  and the error shows the path received. An implicit installation uses the
  default spelling when it names that same directory. If it already has a daemon, the Shell can use the
  v1 spelling supplied by the process named in that home's lock.
- The services' sockets. On macOS and Linux, `/tmp/facade-framework-<uid>/` contains `keeper-<key>.sock`
  and `daemon-<key>.sock`. Its `ssh-<key>/` subfolder holds the control sockets for shared SSH
  connections (NET-58). On Windows, the named pipes `\\.\pipe\facade-framework-keeper-<key>` and
  `\\.\pipe\facade-framework-daemon-<key>` let in the service's account alone, across Windows logon
  sessions (SEC-14).
- `framework/keeper.lock` and `framework/daemon.lock`, and the record in each. Both services use the same
  30-day retention policy for their own log in `framework/logs/`.
- `framework/startup/` holds local startup attempts, with progress and outcomes tied to a generation and
  the PID and birth of the service. Startup order verifies the live candidates, seals the previous
  attempt and issues a claim. A separate inherited file reference keeps the claim until the Keeper
  takes its lock, even if the launcher ends first. The `programs.lock` section selects and publishes
  the program set after the claim. After restoring the saved agent records, the daemon asks Base to
  delete obsolete startup folders (LIFE-49).
- `framework/clean-end` holds the departing daemon's build ID after a clean takeover drain.
  Base owns the note's path, format and access. Daemon Lifecycle determines when the terminal
  output has drained and when recovery consumes the note.
- `framework/bin/`: each build's `facade` and `facade-mcp` in a folder named after the build, with the
  ConPTY package in its `conpty/` on Windows, and the two launchers that point at the current
  build: symbolic links on Unix, copies on Windows. On macOS, `.keeper/facade` is the program
  every keeper starts from (START-66).
  Windows starts the daemon through the published launcher when it holds the selected image's
  bytes. Base pins the launcher under the programs lock and compares the open files. Its hold
  lasts through process creation. If the launcher is unavailable or cannot start, Base tries
  the pinned versioned image.
- The process-wide `FORK_LOCK`, under which children start.
- Reading `facade.json` and atomically creating its initial template when it is missing (SET-2).
- The instructions and tool definitions a model reads.

### Boundaries

It never does these:

- Depends on another Facade Framework crate.
- Names a CLI in non-test code, or branches by CLI, outside the texts a model reads.
- Starts a thread, opens the store, or keeps runtime state beyond `FORK_LOCK`, the build a test
  plays, on Linux whether process descriptors work, found once, and on Windows the terminal I/O
  thread with its completion port, started on first use.
- Edits the person's existing `facade.json`.

### Who it talks to

Every other crate but the relay calls base; base calls none of them.

| Caller | What it takes from base |
| --- | --- |
| The Shell and Facade Framework MCP | Key names, key batches and the one MiB input limit |
| The Shell and the daemon | The private launch context that carries terminal colors |
| Every program | Builds and versions, paths and sockets, system, log, time, process identity, random numbers |
| The keeper and the daemon | Program selection and startup, service locks and launch, process observation, terminals and terminal lines, sockets, the open-file limit, the Keeper API |
| The daemon | Addresses, SSH bootstrap, the shared model, the Daemon API, programs, files, settings, instructions and tool definitions |
| The `facade` program | The blocking daemon client, installed programs, SSH preparation, installer commands, the console, clipboard and desktop keys |
| The kernel | Settings entries, shared input types and session identifiers |
| The relay | Nothing: see [relay](relay.md) |

The [Interface](#interface) lists each item by caller.

#### Depends on

No Facade Framework crate. `serde`, `serde_json` and `schemars` for the protocol types; `tokio` for the
daemon's terminals, socket and process ends; on Unix `nix`, `libc` and `signal-hook`, on Windows
`windows-sys`, for the platform; `sha2` for the home key; `base64` for terminal bytes; `unicode-segmentation` for
display text.

### How it works

The crate root holds what all four parts use: which build this is (`build.rs`), the process types
both protocols carry (`process.rs`), the home and its key (`paths.rs`), the line limit
(`line.rs`), timestamps (`time.rs`) and service logs (`log.rs`). It declares the four parts as
private modules and re-exports their modules at the root, so callers see one flat
`facade_base::<module>` namespace.

```mermaid
graph TD
  texts --> protocol
  protocol --> root[crate root]
  platform --> root
  settings --> root
  root -. "pub use socket paths, ClientSocket" .-> platform
  protocol -. "paths::ClientSocket, connect_client_until, is_connection_lost" .-> root
```

The root re-exports the socket paths, the client's socket, its bounded open helper and
`is_connection_lost` from platform under `paths`. Protocol's daemon client reaches the socket
through the root.

There are no handles or events: each part is plain functions and types, and a part reaches
another only by the one-way imports above. The one thread is platform's terminal I/O thread on
Windows.

### Native I/O parameters

- On Windows, one completion thread serves all the daemon's terminal handles. Its I/O completion port
  allows one active waiter and returns up to 64 completions per wait. The daemon uses Tokio's descriptor
  reactor directly on macOS and Linux. [Terminal I/O thread](../../../framework/crates/base/src/platform/io_thread.rs)
- The daemon uses up to 64 KiB for one terminal read or write on all three platforms. Base also caps a Windows
  overlapped terminal operation at 64 KiB. A Unix write that would block waits 5 ms because a full PTY can
  still be reported as writable. A Windows read waits 1 ms if the zero-byte readiness operation completes
  and the pipe has no bytes to read. [Unix terminal](../../../framework/crates/base/src/platform/terminal/unix.rs) · [Windows terminal](../../../framework/crates/base/src/platform/terminal/windows.rs)
- An established Unix socket reports peer closure as a readiness event. When waiting for peer closure on a
  Windows server pipe, Base checks its state every 100 ms and leaves the input bytes for the reader. Windows
  requests 64 KiB per direction for these pipes, while the kernel supplies the Unix socket queues.
  [Windows sockets](../../../framework/crates/base/src/platform/sockets/windows.rs) · [Win32 pipe buffer sizes](https://learn.microsoft.com/en-us/windows/win32/api/namedpipeapi/nf-namedpipeapi-createnamedpipew)
- A macOS client creating a Unix socket retries a busy fork lock at intervals of up to 1 ms, within the
  connection deadline. The lock protects the new descriptor from inheritance during a concurrent fork.
  For a startup report, Unix waits for readiness on the report pipe. Windows checks its inherited anonymous
  pipe for data or EOF at 10 ms intervals, capped by the caller's deadline. A background reaper waits for a
  Unix service child to exit. Windows releases the process handle.
  [Client sockets](../../../framework/crates/base/src/platform/socket_paths.rs) · [Startup report and child reaping](../../../framework/crates/base/src/platform/service.rs) · [Windows report pipe](../../../framework/crates/base/src/platform/service/windows.rs)
- Keeper link lines use 64 KiB read chunks on all three platforms. The Unix ancillary receive buffer holds
  up to 253 descriptors on Linux and 512 on macOS, sized by the respective kernel's rights limits. This
  gives Base room to close excess descriptors. Windows transfers duplicates of the terminal's native handles.
  The Unix open-file limit attempts are 65,536, 10,240 and 4,096, bounded by the hard limit.
  [Descriptor receiver](../../../framework/crates/base/src/platform/descriptors.rs) · [Linux rights limit](https://github.com/torvalds/linux/blob/master/include/net/scm.h) · [XNU rights limit](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/uipc_usrreq.c) · [Open-file limit](../../../framework/crates/base/src/platform/limits.rs)
- Base's process observation helpers share a 250 ms check interval. A Unix helper checks process state
  between descriptor waits or checks the process record when Linux has no pidfd. The asynchronous Windows
  helper checks the process handle at that interval if its wait packet fails. Keeper uses its own native
  exit notifications and watchdog. [Base process observation](../../../framework/crates/base/src/platform/unix_process.rs) · [Windows process observation](../../../framework/crates/base/src/platform/unix_process/windows.rs) · [Keeper loop](keeper.md#the-loop)
- Local startup deadlines use `CLOCK_MONOTONIC_RAW` on macOS, `CLOCK_MONOTONIC` on Linux and
  `QueryPerformanceCounter` on Windows. The relay reads the same clock as Base on each system. The raw
  Darwin clock gives startup records the editor's time base. Performance records use `CLOCK_UPTIME_RAW`
  on macOS to match Rust's `Instant` and keep the same Linux and Windows clocks.
  [Startup clock](../../../framework/crates/base/src/platform/startup.rs) · [Performance clock](../../../framework/crates/base/src/platform/clock.rs)

## Reference

### Interface

The public paths are `facade_base::<module>`. Grouped by who calls them:

**The Shell and Facade Framework MCP**

- `key_input` defines the public key names and batch limit. `key_problems` checks a batch and gives the current
  spelling for a recognized alias. The shared key encoder and paste delimiters give Shell's preflight and
  the daemon's typist the same one MiB input limit. `TerminalInput::typing_bytes` counts typed input with
  the bytes for each paste and key.

**The Shell and the daemon**

- `start::LaunchColors` holds the reported foreground, background, cursor and ANSI colors 0–15 as
  optional 8-bit sRGB triples. `carry_terminal_colors` writes a nonempty sample into a private launch
  context in the existing v1 `env` field. `take_terminal_colors` removes the reserved entry before
  decoding it and returns only a valid, nonempty sample. The daemon also uses `start::LAUNCH_CONTEXT`
  to strip that entry from inherited CLI environments. The public terminal color DTO keeps its existing
  format.

**Every program**
- Build and version helpers include `build_id()`, `version()`, `VERSION`, `build_version(build)`,
  `version_of(build)`, `compare_builds(left, right)`, `takes_over(newer, running)` and
  `needs_own_home(build, installed)`. `needs_own_home` returns true if a development build is newer
  than the installed release.
  Builds from the Framework version line carry `+framework.<time>.<hash>` or
  `+framework.dev`. They sort after every pre-split build. Within each line, compare
  the stable version and then the source commit time. Equal ranks keep the selected set.
  Call `take_test_build()` first in `main`.
  Tests can make a program play another build through a script or a file beside the program.
  `this_program()` locates the program. `install` and `point_launchers_at` carry the file named with
  `TEST_BUILD_SUFFIX` beside it.
- `paths::{facade_home, framework_dir, home_key, daemon_socket, keeper_socket, daemon_socket_for,
  keeper_socket_for}`, `socket_dir` on Unix; `paths::ClientSocket`, a blocking client's end
  (Unix's `UnixStream`; on Windows a named pipe's, which checks the server's user), and
  `paths::is_connection_lost(error)`.
- `system::{SYSTEM, System, env_var, set_env_var, remove_env_var, home_folder_in}` — the current operating
  system for decisions at run time, functions that read, set and remove environment variables according to
  the system's naming rules and the home folder that programs use.
- `log::write(program, level, message)` writes one line on standard error. The keeper and daemon
  call `log::prune(path: &Path, now: SystemTime) -> io::Result<()>` on their own log. The shared
  stderr lock covers replacement and reopening, and continuation lines follow their dated entry.
- `time::{iso_time, iso_now, parse_iso_time}`: UTC, to the millisecond.
- `process::{ProcessIdentity, ProcessExit, ProcessState, EndReason}`.
- `random_u64()`.

**The keeper and the daemon** (services)

- `programs::start_keeper()` selects the programs and commits one keeper candidate for a sleeping
  home. `programs::start_daemon(framework, attempt)` starts the selected daemon build and records
  each attempted image path in the supplied startup attempt. `programs::keeper_program(home)` gives
  the program that the daemon of `home` starts a keeper from.
- A pre-split daemon can only rank the build names it already understands. To use its
  normal takeover and drain, Shell offers the Framework pair under a name ranked after that
  daemon's build. The replacement publishes its actual marked build after starting with the
  keeper. A migrated Core launcher uses a name the archived extension can still order, and
  executes the selected Framework pair.
- `programs::mark_clean_takeover(framework)` records the departing daemon's build ID.
  `programs::take_clean_end(framework)` consumes the note and reports whether it removed it.
  On Windows, the keeper uses `programs::clean_takeover_published(framework)` to check for a
  published build newer than the one in the note. The check leaves the note available for recovery.
- `service`: `create_private_home`, `lock_home(framework, Service)`, `lock_record`, `live_holder`,
  `launch(service, home, program, words) -> Candidate`, whose service gets `home` as its
  `FACADE_HOME` and its log there, and `Candidate::into_process() ->
  ServiceProcess`, `StartupChannel`, `RestartBackoff`, `close_inherited(keep)`,
  `authenticate_server(socket, framework, service)`, `termination_requested()`, `redirect_stderr(file)`,
  `blocking_in_place`, and test gates (`gate_for_test`, `mark_for_test`, `pause_for_test`,
  `failing_for_test`). Unix only: `authenticate`, `peer`, `close_inherited_fds`,
  `lock_keeper_if_unowned`; Windows only: `authenticate_client`.
- `unix_process` (named before Windows): identities and births, `presence`, `ProcessObservation`
  with `until_ended` and `wait_for_end`, `environment(identity)`, `calling_program_of(pid)`,
  `boot_time`, `signal_number(name)`, `fork_lock()`. Unix only: process groups
  (`group_members`, `signal_group`), `reap_child`, `peer_pid(socket)`; Windows only: `WaitPacket`,
  and `AsHandle` and `exit` on `ProcessObservation`.
  `signal_group` sends no signal if the only remaining group member is the leader and it has exited,
  even though Linux would accept it. On macOS, `EPERM` can mean the group exited between verification
  and the signal.
  `signal_group` confirms the leader's identity and exit state, requires it in the kernel's group
  listing and checks the exit of each remaining member. Inconclusive evidence preserves the
  original signal error.
- `terminal`: `PtyMaster`, the side of a terminal Facade Framework holds (a PTY master on Unix; on Windows a
  pseudo console's input, output and signal pipe ends and the CLI's job); `PtyIo`, how the daemon
  reads and writes one, with `stop_reading` and `let_go_before_stop`. A caller can ask `write` for the
  readable output prefix at the start of its native write. An overlapped write records this position
  once, when it is issued. `queued_output_bytes()` counts, without waiting, the output that reached
  Facade's end and has not been read; no read holds output that this count misses. On Windows the
  `PtyIo` is the output pipe's only reader. It keeps just a zero-byte read under way, which completes
  once output waits and takes none; a sized read then takes waiting bytes and completes at once, so
  `PeekNamedPipe` gives the count. On Unix it uses a zero-timeout poll for hangup. Linux counts with
  `FIONREAD`. macOS uses `TIOCOUTQ` and requires read readiness because the queue can contain flow-stopped
  bytes. A closed peer can still leave bytes to read.
  `stop_reading` leaves no read under way, and output not read stays for the next reader.
  The daemon uses the [terminal input rules](terminal-input.md#reference) for paste timing.
  `KeyRecord` and `key_down_records` encode console keys. `KeyRecord::press_len` and
  `key_down_records_len` count the encoded bytes. `test_terminal` gives tests both sides of a terminal.
- `terminal_lines::{LineSender, LineReceiver}` carry keeper lines and their optional terminal.
  Unix uses `descriptors::{send_line, DescriptorLines}` to associate a descriptor with its frame.
  On Windows the authenticated link carries the resource in the `terminal` member.
  `take_terminal` extracts one owned resource and passes the stripped bytes to the protocol
  decoder. `InvalidTerminalEnvelope::request_id()` exposes a proved request ID if available.
  `add_terminal` prepares target-process copies. Its guard transfers ownership after delivery of
  the full line and reclaims the copies when dropped before commit.
- `sockets::{DaemonListener, ServerSocket, ServerReader, ServerWriter, ServerPeer, pair}`: the
  daemon's side of its socket; `server_pipe` on Windows, for the keeper.
- `limits::raise_open_files()`, which does nothing on Windows.
- `api_v1::keeper` supplies hello, the typed operation decoder, launch DTOs and exit notifications.
  [Keeper reference](../spec/interfaces/keeper-api.md)

**The daemon**
- `address::selector` parses public CLI and MCP selectors and formats machine-qualified references.
  Agent and message numbers accept the legacy `#` prefix. An explicit `id:` machine
  selector matches a hexadecimal ID prefix independently of machine names.
  `parse_command_reply_address` recognizes `cN` and the legacy `#cN`, with an optional machine selector for Send.
  `format_command_reply_address` uses the assigned message ID and its machine selector to print `cN@machine`.
  `address::mcp` retains the earlier address spelling for existing references.
  `ssh` extracts the destination from the supplied OpenSSH login arguments and keeps the original
  arguments in their order. A supplied home gives the platform directly. A saved route can remember
  its reader. When both are absent, native OpenSSH reads the server identification before the login.
  The probe leaves host trust read-only and ends before destination authentication. A native ProxyJump hop uses
  existing host trust and noninteractive credentials. OpenSSH runs the user's `ProxyCommand`
  and `Match exec` as configured, including their own effects. Windows
  uses a shell request and detects CMD or PowerShell on the authenticated stream. The Unix exec
  request loads the login environment. C shells use their native `-l` startup. The first Unix
  probe then switches to `/bin/sh` before any multiline bootstrap commands. A saved Unix login can carry its
  bootstrap in an escaped exec argument of at most 8 KiB for the complete command. This lets the remote login
  profile and launcher version probe run while OpenSSH delivers stdin. The expected machine ID and v1 hello
  and table travel in stdin. An exact stamped build consumes the expected ID and passes the frames to
  `machine serve`. A different build drains all three lines before reading the install or serve decision.
  C shells drain the three lines before their native login. Long exec commands use the ordinary sequential
  bootstrap. (NET-53, NET-54)
  A permitted installation of a missing or lower-ranked build pins the complete local BUILD
  and verifies the selected launcher.
  A higher remote build requires a local upgrade. The bootstrap writes `ready` before running
  machine serve on the same streams. The authenticated machine hello checks API compatibility
  and identity. A passive attempt uses `--no-start` and recognizes exit 3 as sleeping.
  After the version report, the Windows bootstrap checks an OpenSSH pipe every 20 ms while it is empty.
  Waiting for available input avoids a stall in the native pipe. It reads the decision line, up to eight
  bytes before the newline, and leaves the following frames to the program that owns them. CMD's line limit
  is 8,191 characters including the exit suffix. CMD receives a longer bootstrap in 4,000-byte Base64
  parts, which PowerShell joins and clears from its environment.
  [Windows bootstrap reader](../../../framework/crates/base/src/platform/ssh/windows-bootstrap-input.ps1) · [CMD bootstrap assembly](../../../framework/crates/base/src/platform/ssh.rs) · [CMD line limit](https://learn.microsoft.com/en-us/troubleshoot/windows-client/shell-experience/command-line-string-limitation)
  On Windows, the foreground command keeps its output capture pipes private before starting the
  process that holds the saved SSH link.
  `system::hostname` and `system::login_environment` supply the host name and login environment.
  `system::login_shell` names the shell that reads it, and `system::login_path_hint` says which
  file zsh or bash reads for its PATH as a login shell without a terminal and which it skips.
- `model` groups shared runtime and stored data for agents, machines, messages, terminals and
  errors. `model::agent` provides shared agent identity and session validation.
  `model::message` validates message text and formats delivery receipts. A command-line reply
  marker follows the original message through the daemon's store and display projections.
  `DeliveredVia::ReturnedToRequest` records a confirmed handoff to the waiting command.
- `api_v1::daemon` supplies typed operation and topic markers, request and response DTOs, and
  audience-aware decoders. A `daemon.log` request above 200 lines is refused with its requested count.
  The registry records forwarding eligibility. Forwarded calls carry
  exact targets where required. A forwarded Attach watch carries the holder's viewer and daemon
  start ID, scoped to that watch. Saved-connection removal accepts an expected full machine ID.
  Daemon v1 carries explicit Send waits, an optional reply result, ordered input, and native
  session names alongside existing requests. `attach.shell` uses the ordinary Attach payloads
  and is advertised to Terminal clients when the daemon can serve a dedicated watch.
  [Daemon reference](../spec/interfaces/daemon-api.md)
- `api_v1` supplies shared bounded line framing, `Size`, and the JSON-RPC error envelope.
  A stable reason and optional object details carry information for callers, such as the settings
  entry behind a refusal or an endpoint's supported API versions.
- `operations::{Operation, Topic, EmptyResult}` and `api_v1::NoArgs`.
- `programs`: `install`, `install_running`, `point_launchers_at(build, running)`, `launcher`,
  `Held` (`open`, `restore`, `facade_mcp`, `facade_launcher`), and path lookup:
  `program_of(command, env, cwd)`, `on_path(program, path, folder)`, `runnable(file)`,
  `direct_command(program, env, cwd)`, `program_name(path)`; `command(program)`, which opens no
  window on Windows; `output_within(command, limit, max)`;
  `CONPTY_FOLDER`; on Windows, `quoted_command` for the keeper.
  On timeout, `output_within(command, limit, max)` kills the command's entire process group on macOS
  and Linux and only the command on Windows.
- `files`: `create_private_file`, `create_private_folder(_all)`, `private_options`,
  `make_private`, `is_private` (Unix modes; nothing on Windows, where files inherit their folder's
  access), `sync_to_disk`, `sync_folder`, `real_path`, `folder_key`, `valid_folder_name` for one path component on
  the running machine.
- `settings::{read, settings_file, shown, is_space, location_in, Settings, SourceLocation}`. The settings path
  is available before the file exists.
- `instructions::{for_connection, for_managed, ManagedRun, Creator}` and
  `tools::DEFINITIONS` describe Facade API v1's MCP entry point and its eight tools.

**The `facade` program**
- `api_v1::daemon_client::DaemonClient` is the blocking terminal client for authenticated local
  hello, typed calls and watches, and reconnect after takeover. It preserves the reader buffer
  when handing the stream over after machine authorization. The terminal can manage its own
  reconnection through `disable_auto_reconnect`. `connect` bounds the local open and hello by
  the given deadline. `reconnect_until` uses the same path and the saved Terminal socket.
  `call_until` uses the caller's absolute deadline for request writes and response reads on the
  negotiated connection. Existing calls can use `call_with_request_id` to recover an interrupted
  start or send. Shell captures its launch environment.
- `programs::{install_running, current_build, point_launchers_at, launcher, start_keeper}` manages
  the installed services. `service::{create_private_home, live_holder}` prepares the home and
  observes services. `service::alternate_daemon_socket` gives Shell the endpoint and lock identity of
  a running daemon that uses a different path to the same home, for example through a symbolic link
  (LIFE-44).
  `unix_process::calling_program()` identifies a hook's CLI.
- `ssh` prepares the selected-home administration bootstrap and SSH arguments for Shell. It resolves the SSH account
  and the source IP observed by the remote sshd. Dedicated keys live in the Facade home's `framework/ssh/` folder,
  with owner-only access to the private file. `SshKeyProof` checks the dedicated key used by an independent
  OpenSSH login. Authorization changes and host trust changes carry the exact entries to roll back.
  A failure to start `ssh-keygen` says whether it was creating or validating the Framework key,
  with the underlying cause; a process that starts but fails keeps its separate diagnostic.
  Authorization removal uses the Facade Framework machine ID. Windows administrators use the shared OpenSSH authorization
  file with its required access list. For an unknown return host, the authenticated server key goes in a safe
  configured native user known_hosts file. The strict proof and saved reconnect apply OpenSSH's configured
  trust and revocation policy. A changed or revoked key, or no safe user file for first-time trust, fails the
  return and preserves the forward connection. Host trust appends honor HashKnownHosts. Rollback blanks
  only this attempt's confirmed records in place and preserves unrelated native appends.
  The two user-known_hosts failure contexts keep their underlying error chain. The Shell composes
  their final trust guidance after that chain and any independent cleanup facts (SEC-34).
- `install` reads the release BUILD marker and builds installer commands for the current home.
  The numeric version selects the download location. The full BUILD pins the exact package when
  known. Upgrade and SSH leave PATH management to the standalone installer. Shell can request a
  receipt carrying the exact failed file and HTTP status.
- `console::{VtModes, ConsoleReader, ConsoleSignals}`: what Attach needs of the person's
  console beside crossterm's size and raw mode. `ConsoleReader::read_until` also supports the
  bounded color query before a launch. On Windows, Attach can consume an exact
  queued release from its detach chord. A native wheel record gives one-based viewport
  coordinates, a signed delta and terminal modifier bits. Native pointer records carry left press,
  drag and release, and right press at those coordinates. A release can finish a drag that leaves
  the viewport. Attach enables capture when the CLI tracks the mouse or the Shell owns scrolling
  and selection. `VtModes` restores the console's input and output modes on handback. Shell enters
  it before enabling any additional raw mode, so that it saves the original Windows modes. On Unix,
  `ConsoleSignals` reports `SIGPIPE` as an end signal so Shell can restore the terminal before
  exiting. `console::owns_input()` says whether the program may read the console now, which a Unix
  shell's background job may not. `console::return_input(bytes)` gives input taken from the console
  back to the next reader. It does nothing on Windows and on a Unix system that forbids it.
- `clipboard::copy`: puts text on the clipboard of the computer the person sits at, through pbcopy or
  the Wayland and X11 clipboard programs, for terminals that ignore OSC 52. It does nothing over SSH,
  where that is another computer's, and on Windows.
- `desktop::{sees_keys, arrows}`: whether Up and Down are down on the keyboard the person types on,
  for a terminal that sends the same bytes for them and for the wheel. It uses the session's key state
  on macOS and the desktop's on Windows, without a permission, and loads their libraries only when
  asked. It sees no keys on Linux, over SSH, outside a desktop session, or in a terminal that
  another computer can show: tmux, Screen, Zellij and VS Code's remote terminals.

**The kernel**
- `settings::{Settings, Member, Json, is_space}`: the kernel reads the CLI entries of `clis`.
- The shared input types in `model::terminal` and `model::agent::is_session_id` for session
  identifiers.

**The relay** uses nothing of base; see [relay.md](relay.md).

**Files and variables it reads**: `FACADE_HOME`, `HOME`, `USERPROFILE`; `FACADE_BUILD` at compile
time; in debug builds, `FACADE_TEST_BUILD` and `FACADE_TEST_PROGRAM`.

### Invariants

- Dependencies inside the crate run one way: texts uses protocol; protocol, platform and settings
  use only the crate root; platform never uses protocol, and protocol uses of platform only
  `paths::{ClientSocket, connect_client_until, is_connection_lost}`, which the root re-exports.
- Every branch by operating system in the crate is in `platform/`, and outside it only `rules`
  reads `system::SYSTEM`. Each public module of platform has the same items with the same
  signatures on every system, unless its documentation says an item is Unix's or Windows' alone.
- One limit for a protocol line, `MAX_LINE_BYTES` (64 MiB, newline included), for both protocols
  and for lines that carry descriptors.
- A build takes over from a running one only when both versions are three numbers and its own are
  higher. The command and the daemon both use `takes_over` to check that the proposed build ranks
  higher and that a development build replaces only another development build. Both use
  `programs::refuse_over_release` to report the error.
- An authenticated connection selects the highest common version offered in hello. The daemon
  and keeper support sets each begin at `[1]`. Daemon hello lists operations and topics available
  to that caller. The external MCP relay keeps its own `relay:1` boundary. Its authenticated
  in-process actor uses daemon API v1.
- Waking callers, the startup Keeper link and the Keeper's initial supervision use the same local monotonic
  budget. Base publishes one window per generation. Verified progress survives changes of service identity.
  Only a completed stage renews the 75-second progress window, within the original 180-second limit.
  Base seals an accepted candidate and its generation when both reporting services and the creation
  reference are gone. A caller following a candidate reads that candidate's outcome. A new caller
  seeking readiness takes queued accepted failures in order, then general startup failures, before
  another claim. A busy startup-order lock leaves the waiter's deadline and cancellation checks active.
  Each outcome remains readable. Reporting it acknowledges only that dispatch.
- Each endpoint follows its own formal compatibility window. See [Daemon takeover](../spec/interfaces/daemon-api.md).
- The files in `framework/protocol/` are exactly what the types generate; the `protocol_files` test
  fails on any difference.
- Each public path has one place: a module moved inside the crate is re-exported at the root, never
  reachable by a second public path.

### Parts

#### protocol

The daemon and keeper types and framing, and a blocking daemon client.
`framework/crates/base/src/protocol/` and the tests in `framework/crates/base/tests/`.
- **Owns** the current wire DTOs, endpoint support sets, registered operations and topics, framing
  and blocking client in `api_v1/`. It also owns shared operation traits in `operations.rs`,
  terminal byte encoding in `base64.rs`, and the source for the generated guides.
- **Keeps:** each convention is defined once; one message per line, never longer than
  `MAX_LINE_BYTES`; `framework/protocol/` matches the types byte for byte. A client keeps its socket
  and identity, so it can reach the daemon that takes over; a call whose request ID makes it safe
  to repeat, such as a send or a start, goes again to the daemon that responds next.
- **Never does:** touches processes, locks, the socket folder or file permissions; uses platform
  but `paths::{ClientSocket, connect_client_until, is_connection_lost}`, settings or texts.
- **Interface** `api_v1` exports the current wire boundary. The generator verifies both endpoint
  schemas and guide examples. Run `FACADE_REGENERATE=1 cargo test -p facade-base --test protocol_files`
  to refresh the checked-in output.

#### platform

What Facade Framework asks of the operating system. `framework/crates/base/src/platform/`.
- **Owns:** which system this is, its login shell and the files that shell reads (`system.rs`); the socket paths and the client's socket
  (`socket_paths.rs`); the daemon's listener (`sockets.rs`); the services' locks, logs and start
  (`service.rs`); on macOS, starting the keeper as its own responsible process and checking that
  it is (`responsibility.rs`); `framework/bin/` (`programs.rs`); process observation, groups, environments and
  `FORK_LOCK` (`unix_process.rs`); terminals (`terminal.rs`); on Windows, the terminal I/O
  thread, its completion port and wait completion packets (`io_thread.rs`); keeper lines that
  carry a terminal (`terminal_lines.rs`) and, on Unix, descriptors over sockets (`descriptors.rs`);
  the person's console (`console.rs`); private files
  and folder keys (`files.rs`); SSH arguments and subprocess I/O (`ssh.rs`); the published
  installer commands (`install.rs`); the open-file limit and Linux inotify capacity (`limits.rs`);
  random bytes (`random.rs`).
- **Keeps:** every branch by system in the crate is here: Linux, macOS and Windows. Each module's
  file is its face, the same on every system; each system's code is beside it, in
  `<module>/unix.rs` and `<module>/windows.rs`, or in the face itself for the Unix code that was
  there before Windows. On Windows the terminal I/O thread, one thread shared by every terminal, around one
  completion port, takes terminal reads and writes and `until_ended`'s wait completion packets.
  Both `terminal` and `unix_process` use the private `io_thread` module, which uses neither;
  `unix_process` re-exports its `WaitPacket` for the keeper. Received descriptors are close-on-exec
  before any child can start: atomically on Linux, under
  `FORK_LOCK` elsewhere. A process is known by its ID and birth, never its ID alone, and a group
  is signalled only while a member shows it is the same group. The socket folder is this user's
  alone (0700). On Windows the pipe's owner and sole access entry are the server's account SID, and a client
  checks the server's account SID (SEC-15). If Windows denies process query access, the client compares
  its account SID with the connected pipe's owner SID. On Unix the home, `framework/` and
  `framework/logs/` must be this user's, or a service refuses to
  start in them; `framework/` and `framework/logs/` are made this user's alone, and the home keeps the mode
  the person gave it; on Windows they inherit their folders' access. A run is only ever given a
  launcher's path, never a build's program, so its next hook or MCP server is the current build's.
  Selection publishes complete higher-ranked program sets in the resolved home. Equal or lower
  arrivals leave the selected files and launchers in place.
  `Held` puts back what the person deleted in the `framework/bin/` it opened the build from, never in
  another home's.
- **Never does:** uses protocol, settings or texts. The lock record is written with `serde_json`
  directly, not through the protocol's framing.
- **Interface:** the `system`, `service`, `unix_process`, `terminal`, `terminal_lines`,
  `sockets`, `descriptors`, `programs`, `files`, `ssh`, `install`, `console` and `limits` modules
  above, and the socket paths and client's socket through `paths`.

#### settings

`facade.json`, read strictly. `framework/crates/base/src/settings.rs`.
- **Owns:** reading `<home>/facade.json`, JSON with comments and trailing commas. It keeps `yolo`
  (true unless the file says false), `names`, and the members of `clis` in the file's order.
  The first read of a missing file attempts to publish the complete template atomically (SET-2).
- **Keeps:** defaults apply when the file is missing or holds only spaces and comments.
  Anything else Facade Framework cannot read stops every start, each problem said with the file's path, line
  and column; nothing is guessed and no default stands in.
- **CLI entries:** The kernel interprets the entries in `clis`.
- **Interface:** `read() -> Result<Settings, String>`, `read_file`, `parse(text, shown)`,
  `settings_file()`, `shown(file)`, `is_space(char)`, `Settings`, and the parsed JSON (`Json`,
  `Node`, `Member`) that the kernel reads entries from. `Settings::source_location(at)` gives the kernel
  the file and 1-based line and UTF-16 column of a CLI entry's key or value, using offsets from
  the parsed JSON.

#### texts

What a model reads at Facade API v1's MCP entry point in `framework/crates/base/src/texts/`.
- **Owns** the Guest and managed instructions (`instructions.rs`) and the
  definitions of the eight tools (`tools.json`).
- **Keeps** one table for `tools/list` and `tools/call`. `for_connection` tells a Guest how to read
  incoming replies and notices after sending. `for_managed` explains how to answer a `📨 Message`
  using `send_message` with the sender's address and the message number. It also explains the
  unnumbered `🔔` notices. The managed first line holds the whole reply rule in at most 250
  characters including client tool-name prefixes, because Codex shows only that line: reply to an address
  in parentheses only with `send_message` using that address and message number; no address means the terminal.
  After sending, end the turn.
  A Guest repeats 30-second reads while awaiting replies and answers a new
  message using the inbox row. A managed agent copies the sender's address and the delivered
  message number. It answers a message without an address in its terminal. It omits `reply_to`
  for a new message and ends its turn when it needs a reply, which arrives as input. It does not wait inside
  a turn. Required replies remain pending until they arrive.
  The managed instructions end with the run's reach under its saved YOLO setting, address,
  creator, folder and machine.
- **Never keeps** a text used only by tests.
- **Input:** the daemon supplies `ManagedRun` from the agent's run. The CLI's rule selects MCP
  `initialize`, a run hook, an extension or a CLI-specific file to deliver the managed instructions.
- **Interface:** `instructions::{for_connection, for_managed, Creator, ManagedRun}` and
  `tools::DEFINITIONS`.
  The [Facade Framework MCP contract](../spec/interfaces/mcp.md)
  describes the tools and their results.

### Change guide

- **Files.** `framework/crates/base/src/`: the crate root, `protocol/`, `platform/` (with `<module>/unix.rs` and
  `<module>/windows.rs`), `settings.rs` and `texts/`.
- **Protocol changes.** Change the Rust definitions in `protocol/api_v1/`, then regenerate `framework/protocol/` with
  `FACADE_REGENERATE=1 cargo test -p facade-base --test protocol_files` and rerun without it. Published wire changes
  follow the [compatibility review](engineering.md#compatibility-contracts) and update the
  [Daemon API](../spec/interfaces/daemon-api.md) or [Keeper API](../spec/interfaces/keeper-api.md).
- **Settings and texts.** A `facade.json` change updates the [settings interface](../spec/interfaces/settings.md); a
  change to the instructions or tool definitions updates the [MCP interface](../spec/interfaces/mcp.md) and its
  snapshots.
- **Tests.** `cargo test --locked -p facade-base` from `framework/`, including
  `--test protocol_files --test guide_examples`; platform changes run on macOS, Linux and Windows in CI. See
  [testing](../quality/testing.md).

Read the code in this order:

1. `framework/crates/base/src/lib.rs`: the parts and the public modules.
2. `src/protocol/api_v1/daemon/registry.rs` and `src/protocol/api_v1/keeper.rs` show each
   endpoint's typed registration and the operations it visits.
3. A local client resolves [its Facade home](../../../framework/crates/base/src/paths.rs) (`facade_home`) and
   [daemon endpoint](../../../framework/crates/base/src/platform/socket_paths.rs) (`daemon_socket`).
   [The v1 client](../../../framework/crates/base/src/protocol/api_v1/daemon_client.rs) (`DaemonClient::connect`) sends the hello and
   checks the selected version before admitting the connection. The
   [out-of-offer test](../../../framework/crates/base/tests/daemon_client.rs) (`api_v1_client_refuses_a_selected_version_outside_its_offer`) verifies the refusal.
   `src/protocol/api_v1/frame.rs` defines the shared error envelope and bounded framing.
4. `src/platform/service.rs`: `lock_home`, `launch`, `StartupChannel`; then `programs.rs`:
   `point_launchers_at`, `Held`.
5. `src/platform/unix_process.rs`: `ProcessObservation`, `signal_group`.
6. `src/texts/instructions.rs`: `for_connection`; `tests/protocol_files.rs` for how `framework/protocol/`
   is made.

### Pitfalls

- **macOS group signals.** An `EPERM` from a group whose members had exited was reported as a failed stop;
  `signal_group` now checks the leader and members first (#122 `c27abb6e0`).
- **SSH login shells.** A delayed decision on Windows OpenSSH stdin could be missed (#122 `8b4a26b72`); a fish login
  buffered the bootstrap until EOF (#122 `1847d5561`); PowerShell under noninteractive OpenSSH could leave bootstrap
  lines unread (#122 `96145ff33`); a local `LC_ALL=C` reached the remote shell (#124 `a46dacee8`). Records:
  [FW-23](../changes/0.0.1.md#fw-23--finish-the-first-ssh-install-that-uses-a-password),
  [FW-29](../changes/0.0.1.md#fw-29--connect-to-machines-whose-login-shell-is-fish),
  [FW-36](../changes/0.0.1.md#fw-36--reach-new-windows-machines-through-their-native-shell),
  [FW-84](../changes/0.0.2.md#fw-84--keep-the-remote-accounts-locale-in-remote-agents).
- **Windows services and SSH jobs.** Services woken over SSH ended with the session's job until they started with
  `CREATE_BREAKAWAY_FROM_JOB` (#124 `aa9cd5ad0`).
- **Build order across the product split.** A legacy daemon compared numeric versions only and refused the first
  independent Framework build; base now offers a name the older daemon can order (#123 `77bb607c2`).
