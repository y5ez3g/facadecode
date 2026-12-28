# Base

## Guide

Base provides the code that Facade Framework's programs share. It implements both protocols, installs the
programs, starts the services, handles operating system differences, reads settings and supplies the texts a
model reads. This library keeps almost no state of its own. Every other Facade Framework crate can depend on
it, and it depends on none of them. The `facade-base` crate is in `framework/crates/base/`.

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
- Names a CLI or branches by CLI in production code, except in the texts a model reads and the template for a new
  `facade.json`.
- Starts a thread, opens the store, or keeps runtime state beyond `FORK_LOCK`, the build a test
  plays, on Linux whether process descriptors work, found once, and on Windows the terminal I/O
  thread with its completion port, started on first use.
- Edits the person's existing `facade.json`.

### Depends on

The base crate depends only on external crates. It uses `serde`, `serde_json` and `schemars` for the protocol types;
`tokio` for the daemon's terminals, socket and process ends; on Unix `nix`, `libc` and `signal-hook`, on Windows
`windows-sys`, for the platform; `sha2` for the home key; `base64` for terminal bytes and encoded PowerShell scripts,
`memchr` for scanning session files, `rusqlite` for reading SQLite databases and `unicode-segmentation` for display
text.

### How it works

The base crate has six main modules. Each arrow points from a module to one it uses, as declared in
`framework/islands.json`.

```mermaid
graph TD
  protocol --> platform
  protocol --> model
  bootstrap --> platform
  bootstrap --> model
  settings --> platform
  settings --> model
  texts --> model
  platform --> model
```

`protocol`, `bootstrap`, `settings` and `texts` do not use one another. `model` uses none of the other five modules.

The crate keeps `protocol`, `bootstrap` and `platform` private and re-exports their public interfaces at the
crate root. The public `install` and `service` modules each combine functions from two parts of `bootstrap`.
Other crates use `facade_base::<module>`. Each item has one public path. Code inside the crate refers to
items through
the modules that define them.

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
  and the pipe has no bytes to read. [Unix terminal](../../../framework/crates/base/src/platform/terminal/unix.rs) · [Windows terminal](../../../framework/crates/base/src/platform/terminal/windows/mod.rs)
- An established Unix socket reports peer closure as a readiness event. When waiting for peer closure on a
  Windows server pipe, Base checks its state every 100 ms and leaves the input bytes for the reader. Windows
  requests 64 KiB per direction for these pipes, while the kernel supplies the Unix socket queues.
  [Windows sockets](../../../framework/crates/base/src/platform/sockets/windows.rs) · [Win32 pipe buffer sizes](https://learn.microsoft.com/en-us/windows/win32/api/namedpipeapi/nf-namedpipeapi-createnamedpipew)
- A macOS client creating a Unix socket retries a busy fork lock at intervals of up to 1 ms, within the
  connection deadline. The lock protects the new descriptor from inheritance during a concurrent fork.
  For a startup report, Unix waits for readiness on the report pipe. Windows checks its inherited anonymous
  pipe for data or EOF at 10 ms intervals, capped by the caller's deadline. A background reaper waits for a
  Unix service child to exit. Windows releases the process handle.
  [Client sockets](../../../framework/crates/base/src/platform/sockets/client/mod.rs) · [Startup report and child reaping](../../../framework/crates/base/src/bootstrap/service/mod.rs) · [Windows report pipe](../../../framework/crates/base/src/bootstrap/service/windows.rs)
- Keeper link lines use 64 KiB read chunks on all three platforms. The Unix ancillary receive buffer holds
  up to 253 descriptors on Linux and 512 on macOS, sized by the respective kernel's rights limits. This
  gives Base room to close excess descriptors. Windows transfers duplicates of the terminal's native handles.
  The Unix open-file limit attempts are 65,536, 10,240 and 4,096, bounded by the hard limit.
  [Descriptor receiver](../../../framework/crates/base/src/platform/terminal_lines/descriptors.rs) · [Linux rights limit](https://github.com/torvalds/linux/blob/master/include/net/scm.h) · [XNU rights limit](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/uipc_usrreq.c) · [Open-file limit](../../../framework/crates/base/src/platform/system/limits/mod.rs)
- Base's process observation helpers share a 250 ms check interval. A Unix helper checks process state
  between descriptor waits or checks the process record when Linux has no pidfd. Keeper uses its own native
  exit notifications and watchdog. [Base process observation](../../../framework/crates/base/src/platform/process/mod.rs) · [Windows process observation](../../../framework/crates/base/src/platform/process/windows.rs) · [Keeper loop](keeper.md#the-loop)
- Local startup deadlines use `CLOCK_MONOTONIC_RAW` on macOS, `CLOCK_MONOTONIC` on Linux and
  `QueryPerformanceCounter` on Windows. The relay reads the same clock as Base on each system. The raw
  Darwin clock gives startup records the editor's time base. Performance records use `CLOCK_UPTIME_RAW`
  on macOS to match Rust's `Instant` and keep the same Linux and Windows clocks.
  [Startup clock](../../../framework/crates/base/src/bootstrap/service/startup/mod.rs) · [Performance clock](../../../framework/crates/base/src/platform/perf.rs)

## Reference

### Interface

The public paths are `facade_base::<module>`. Grouped by who calls them:

**The Shell and Facade Framework MCP**

- `key_input` defines the public key names and batch limit. `key_problems` checks a batch and gives the current
  spelling for a recognized alias. The shared key encoder and paste delimiters give Shell's preflight and
  the daemon's typist the same one MiB input limit. `TerminalInput::typing_bytes` counts typed input with
  the bytes for each paste and key.

**The Shell and the daemon**

- `model::terminal::TerminalColors` holds the reported foreground, background, cursor and ANSI colors 0–15 as
  optional 8-bit sRGB triples. `carry_terminal_colors` writes a nonempty sample into a private launch
  context in the existing v1 `env` field. `take_terminal_colors` removes the reserved entry before
  decoding it and returns only a valid, nonempty sample. The daemon also uses `launch::LAUNCH_CONTEXT`
  to strip that entry from inherited CLI environments. The public terminal color DTO keeps its existing
  format.

**Every program**
- `build`: `id()`, `version()`, `VERSION`, `version_text(build)`, `version_numbers(build)`,
  `commit_time(build)`, `is_framework(build)`, `compare(left, right)` and `takes_over(newer, running)`.
  `needs_own_home(build, installed)` returns true if a development build is newer than the installed
  release.
  Builds from the Framework version line carry `+framework.<time>.<hash>` or
  `+framework.dev`. They sort after every pre-split build. Within each line, compare
  the stable version and then the source commit time. Equal ranks keep the selected set.
  Call `take_test_build()` first in `main`.
  Tests can make a program play another build through a script or a file beside the program.
  `this_program()` locates the program. An installation carries the file named with
  `TEST_BUILD_SUFFIX` beside it.
- `paths::{facade_home, framework_folder, home_key, daemon_socket, keeper_socket, daemon_socket_for,
  keeper_socket_for}`; `sockets::ClientSocket`, a blocking client's end (Unix's `UnixStream`; on
  Windows a named pipe's, which checks the server's user), and `sockets::is_connection_lost(error)`.
- `system::{SYSTEM, System, env_var, set_env_var, remove_env_var, home_folder_in}` — the current operating
  system for decisions at run time, functions that read, set and remove environment variables according to
  the system's naming rules and the home folder that programs use.
- `log::write(program, level, message)` writes one line on standard error. The keeper and daemon
  call `log::prune(path: &Path, now: SystemTime) -> io::Result<()>` on their own log. The shared
  stderr lock covers replacement and reopening, and continuation lines follow their dated entry.
- `time::{iso_time, iso_now, parse_iso_time}`: UTC, to the millisecond.
- `process::{ProcessIdentity, ProcessExit, ProcessState, EndReason}`.
- `system::{random_u64, random_uuid}`.

**The keeper and the daemon** (services)

- `service::start_keeper()` selects the programs and commits one keeper candidate for a sleeping
  home. `service::start_daemon(framework, attempt)` starts the selected daemon build and records
  each attempted image path in the supplied startup attempt.
  `service::start_keeper_for_daemon(home)` starts a keeper for the daemon already running in
  `home`.
- A pre-split daemon can only rank the build names it already understands. To use its
  normal takeover and drain, Shell offers the Framework pair under a name ranked after that
  daemon's build. The replacement publishes its actual marked build after starting with the
  keeper. A migrated Core launcher uses a name the archived extension can still order, and
  executes the selected Framework pair.
- `service::mark_clean_end(framework)` records the departing daemon's build ID.
  `service::take_clean_end(framework)` consumes the note and reports whether it removed it.
  On Windows, the keeper uses `service::clean_end_left_newer_build(framework)` to check for a
  published build newer than the one in the note. The check leaves the note available for recovery.
- `service`: `create_private_home`, `lock_home(framework, Service)`, `live_holder`,
  `Candidate`, a service just started, which gets `home` as its `FACADE_HOME` and its log there,
  `Candidate::into_process() -> ServiceProcess`, `StartupChannel`, `close_inherited(keep)`,
  `authenticate_client(socket, framework, service)`, `authenticate_server(socket, framework, service)`
  and `termination_requested()`.
- `task::blocking_in_place` runs blocking work inside a task.
- `test_points::{gate_for_test, mark_for_test, pause_for_test, failing_for_test}` hold, mark or fail a
  step of a debug build for a scenario test. `test_points::time_for_test(name)` reads a test time limit in milliseconds
  from the environment variable specified by `name` and returns it as a `Duration`. With debug assertions disabled, it
  returns `None` without reading the variable.
- `process`: identities and births, `presence`, `ProcessObservation`,
  `environment(identity)`, `boot_time`, `signal_number(name)`, `fork_lock()`. Unix only: process groups
  (`signal_group`), `reap_child`; Windows only: `WaitPacket`,
  and `AsHandle` on `ProcessObservation`.
  `signal_group` sends no signal if the only remaining group member is the leader and it has exited,
  even though Linux would accept it. On macOS, `EPERM` can mean the group exited between verification
  and the signal.
  `signal_group` confirms the leader's identity and exit state, requires it in the kernel's group
  listing and checks the exit of each remaining member. Inconclusive evidence preserves the
  original signal error.
  On timeout, `output_within(command, limit, max)` kills the command's entire process group on macOS
  and Linux and only the command on Windows.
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
  On Unix `send_line` and `DescriptorLines` associate a descriptor with its frame.
  On Windows the authenticated link carries the resource in the `terminal` member.
  `take_terminal` extracts one owned resource and passes the stripped bytes to the protocol
  decoder. If `terminal` is malformed, `take_terminal` closes any handles it acquired and returns an error.
  `add_terminal` prepares target-process copies. Its guard transfers ownership after delivery of
  the full line and reclaims the copies when dropped before commit.
- `sockets::{DaemonListener, ServerSocket, ServerReader, ServerWriter, ServerPeer, pair}`: the
  daemon's side of its socket; `server_pipe` on Windows, for the keeper.
- `system::raise_open_files()`, which does nothing on Windows.
- `api_v1::keeper` supplies hello, the typed operation decoder, launch DTOs and exit notifications.
  [Keeper reference](../spec/interfaces/keeper-api.md)

**The daemon**
- `address` parses public CLI and MCP selectors and formats machine-qualified references.
  Agent and message numbers accept the legacy `#` prefix. An explicit `id:` machine
  selector matches a hexadecimal ID prefix independently of machine names.
  `parse_command_reply_address` recognizes `cN` and the legacy `#cN`, with an optional machine selector for Send.
  `format_command_reply_address` uses the assigned message ID and its machine selector to print `cN@machine`.
  `machine_id_selector` selects a machine by its full ID.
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
  and identity. A `ConnectOnly` attempt uses `--no-start` and recognizes exit 3 as sleeping.
  After the version report, the Windows bootstrap checks an OpenSSH pipe every 20 ms while it is empty.
  Waiting for available input avoids a stall in the native pipe. It reads the decision line, up to eight
  bytes before the newline, and leaves the following frames to the program that owns them. CMD's line limit
  is 8,191 characters including the exit suffix. CMD receives a longer bootstrap in 4,000-byte Base64
  parts, which PowerShell joins and clears from its environment.
  [Windows bootstrap reader](../../../framework/crates/base/src/bootstrap/ssh/windows-bootstrap-input.ps1) · [CMD bootstrap assembly](../../../framework/crates/base/src/bootstrap/ssh/mod.rs) · [CMD line limit](https://learn.microsoft.com/en-us/troubleshoot/windows-client/shell-experience/command-line-string-limitation)
  On Windows, the foreground command keeps its output capture pipes private before starting the
  process that holds the saved SSH link.
  `system::hostname` and `system::login_environment` supply the host name and login environment.
  `system::login_shell` identifies the shell that supplies the login environment. When zsh or bash
  runs as a login shell without a terminal, `system::login_path` identifies which file it reads for
  `PATH`, which it skips and where to add a program's folder.
- `model` groups shared runtime and stored data for agents, machines, messages, terminals and
  errors. `model::agent` provides shared agent identity and session validation.
  `model::machine::is_full_id(id)` checks whether `id` is a full machine ID.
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
- `api_v1::{Operation, Topic, EmptyResult, NoArgs}`.
- `install`: `install_this_build() -> HeldPrograms` (`facade_mcp`, `facade_launcher`),
  `point_launchers_at(build, running)`, `launcher` and, on Windows, `conpty_folder`.
- `programs`, the lookup of a command's program: `program_of(command, env, cwd)`, `on_path(program, path, folder)`,
  `runnable(file)`, `direct_command(program, env, cwd)`, `program_name(path)`; `command(program)`, which opens no window
  on Windows; on Windows, `quoted_command` for the keeper. `shell_word(text)` quotes one argument for a POSIX shell, and
  `powershell_word(text)` quotes one for PowerShell. `encoded_powershell(script)` encodes a PowerShell script in a
  command that needs no quoting.
- `files`: `create_private_file`, `create_private_folder(_all)`, `private_options`, `make_private` (Unix modes; nothing
  on Windows, where files inherit their folder's access), `sync_to_disk`, `sync_folder`, `real_path`, `folder_key`,
  `valid_folder_name` for one path component on the running machine. `check_folder(folder)` checks that `folder` exists
  and is a directory. It distinguishes a missing path, a path that is not a directory and a failure to read the path's
  metadata. `replace_private_file(path, write)` calls `write` to fill a private temporary file in the destination
  folder, then renames it to `path`. If the contents need to be synced to disk, `write` must do so before it returns.
  `read_small(path, limit)`, `metadata`, `if_present`, `directory_entries` and `open_database` include the path in any
  `ReadError` they return. `open_database` opens SQLite databases in read-only mode. `file_url` converts a `file:` URL
  to an absolute path.
- `jsonc::{read, parse}` read JSON with comments, and `jsonc::merge` merges JSON values.
  `jsonl::read(path, tail)` reads records from a file with one JSON object per line.
- `settings::{read, settings_file, shown, location_in, Settings, SourceLocation}`. The settings path
  is available before the file exists.
- `texts::instructions::{for_connection, for_managed, ManagedRun, Creator}` and
  `texts::tools::DEFINITIONS` describe Facade API v1's MCP entry point and its eight tools.

**The `facade` program**
- `api_v1::daemon_client::DaemonClient` is the blocking terminal client for authenticated local
  hello, typed calls and watches, and reconnect after takeover. It preserves the reader buffer
  when handing the stream over after machine authorization. The terminal can manage its own
  reconnection through `disable_auto_reconnect`. `connect` bounds the local open and hello by
  the given deadline. `reconnect_until` uses the same path and the saved Terminal socket.
  `call_until` uses the caller's absolute deadline for request writes and response reads on the
  negotiated connection. Shell captures its launch environment.
- `install::{select_if_idle, selected_build, launcher}` and `service::start_keeper` manage the
  installed services.
  `service::{create_private_home, live_holder}` prepares the home and
  observes services. `service::alternate_daemon_socket` gives Shell the endpoint and lock identity of
  a running daemon that uses a different path to the same home, for example through a symbolic link
  (LIFE-44).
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
- `console::{sees_keys, arrows}`: whether Up and Down are down on the keyboard the person types on,
  for a terminal that sends the same bytes for them and for the wheel. It uses the session's key state
  on macOS and the desktop's on Windows, without a permission, and loads their libraries only when
  asked. It sees no keys on Linux, over SSH, outside a desktop session, or in a terminal that
  another computer can show: tmux, Screen, Zellij and VS Code's remote terminals.

**The kernel**
- `settings::{Settings, Member, Json}`: the kernel reads the CLI entries of `clis`.
- `model::space::is_space` identifies whitespace that separates words in names and text.
- The shared input types in `model::terminal` and `model::agent::is_session_id` for session
  identifiers.

**The relay** uses nothing of base; see [relay.md](relay.md).

**Files and variables it reads**: `FACADE_HOME`, `HOME`, `USERPROFILE`; `FACADE_BUILD` at compile
time; in debug builds, `FACADE_TEST_BUILD` and `FACADE_TEST_PROGRAM`.

### Invariants

- The six main modules have no circular dependencies. `ci/check_islands.py` checks explicit Rust paths
  between these modules against the dependencies and contracts in `framework/islands.json`.
- The base crate keeps platform-specific code in `platform/` and `bootstrap/`. Other crates can use
  `system::SYSTEM` to distinguish Unix from Windows. The public interfaces of both modules expose the same
  items with the same signatures on every system, except where documented as Unix-only or Windows-only.
- One limit for a protocol line, `MAX_LINE_BYTES` (64 MiB, newline included), for both protocols
  and for lines that carry descriptors.
- A build takes over from a running one only when both versions are three numbers and its own are
  higher. The command and the daemon both use `takes_over` to check that the proposed build ranks
  higher and that a development build replaces only another development build. Both use
  `install::refuse_over_release` to report the error.
- An authenticated connection selects the highest common version offered in hello. The daemon
  and keeper support sets each begin at `[1]`. Daemon hello lists operations and topics available
  to that caller. The external MCP relay keeps its own `relay:1` boundary. Its authenticated
  in-process actor uses daemon API v1.
- Waking callers, the startup Keeper link and the Keeper's initial supervision use the same local monotonic
  budget. Base publishes one window per generation. Verified progress survives changes of service identity.
  Only a completed stage renews the 75-second progress window, within the original 180-second limit.
  When both services exit without reporting an outcome, the next caller to claim startup records the failed
  attempt. Callers waiting for that attempt receive its error. Later callers can retry immediately, with one
  exception. The installed relay retries when a different daemon process acquires the lock. A failed start can
  itself trigger a retry. To prevent a loop, a request from that relay within 10 seconds of a failure returns
  the previous error without starting the services again.
- Each endpoint follows its own formal compatibility window. See [Daemon takeover](../spec/interfaces/daemon-api.md).
- The files in `framework/protocol/` are exactly what the types generate; the `protocol_files` test
  fails on any difference.
- Each public path has one place: a module moved inside the crate is re-exported at the root, never
  reachable by a second public path.

### Children

#### protocol

The daemon and keeper types and framing, and a blocking daemon client.
`framework/crates/base/src/protocol/` and the tests in `framework/crates/base/tests/`.
- **Owns** the wire types, supported API versions for each endpoint, operation traits, registered operations
  and topics, message framing and blocking daemon client in `api_v1/`. It also owns the encoding of terminal
  bytes in `base64.rs`, public addresses in `address/`, key names and their input bytes in `key_input.rs`,
  the launch context (including terminal colors) in `launch.rs`, the keeper's stop receipts in
  `stop_receipt.rs` and the source for the generated guides.
- **Keeps:** each convention is defined once; one message per line, never longer than
  `MAX_LINE_BYTES`; `framework/protocol/` matches the types byte for byte. A client keeps its socket
  and identity, so it can reach the daemon that takes over; a call whose request ID makes it safe
  to repeat, such as a send or a start, goes again to the daemon that responds next.
- **Never** manages processes, locks, the socket folder or file permissions.
- **Interface** `api_v1` exports the current wire boundary. The generator verifies both endpoint
  schemas and guide examples. Run `FACADE_REGENERATE=1 cargo test -p facade-base --test protocol_files`
  to refresh the checked-in output.

#### bootstrap

Installs Facade Framework's programs, starts the keeper and the daemon, and connects to other machines over SSH.
`framework/crates/base/src/bootstrap/`.
- **Owns** `framework/bin/` (`install/`) and the commands that run the published installer (`installer/`). It
  manages service locks, service processes and startup attempts (`service/`, `service/startup/`). It starts
  the keeper and the daemon from the installed programs (`start/`). On macOS, it uses a private call to make the
  keeper responsible for itself when that call is available. It checks the result only if macOS also provides
  the call that identifies the responsible process (`service/responsibility.rs`). On Windows, it can start both
  services in the person's desktop session (`start/desktop.rs`). It also manages SSH arguments, keys and
  subprocess I/O (`ssh/`).
- **Order:** `start` uses `install` and `service`. `install` uses `service`. `ssh` uses `installer`. These
  are the only dependencies among the five parts of `bootstrap`.
- **Keeps:** on Unix the home, `framework/` and `framework/logs/` must be this user's, or a service refuses to
  start in them; `framework/` and `framework/logs/` are made this user's alone, and the home keeps the mode
  the person gave it; on Windows they inherit their folders' access. A run is only ever given a
  launcher's path, never a build's program, so its next hook or MCP server is the current build's.
  Selection publishes complete higher-ranked program sets in the resolved home. Equal or lower
  arrivals leave the selected files and launchers in place.
  `HeldPrograms` puts back what the person deleted in the `framework/bin/` it opened the build from, never in
  another home's.
- **Never** uses protocol framing for lock records. It writes them directly with `serde_json`.
- **Interface:** the public `install`, `service`, `startup` and `ssh` modules.

#### platform

What Facade Framework asks of the operating system. `framework/crates/base/src/platform/`.
- **Owns** operating system detection, the login shell and the files it reads (`system/`), the limit on open
  files and Linux inotify capacity (`system/limits/`), and random bytes (`system/random.rs`). It locates the
  Facade home, derives its key, determines the socket paths and encodes the home path for use on the command
  line (`paths/`). It provides client sockets (`sockets/client/`) and the daemon's listener (`sockets/`). It
  writes service logs (`log.rs`), records performance measurements (`perf.rs`) and identifies this build
  (`build.rs`). It locates executables and quotes command arguments (`programs/`). It handles process
  monitoring, process groups, environments and `FORK_LOCK` (`process/`). It manages terminals (`terminal/`),
  the person's console (`console/`) and the clipboard (`clipboard.rs`). On Windows, it manages the terminal
  I/O thread, its completion port and wait completion packets (`io_thread.rs`). It sets the maximum protocol
  line length and handles keeper protocol lines that carry a terminal (`terminal_lines/`). It passes file
  descriptors over Unix sockets (`terminal_lines/descriptors.rs`). It manages private files and folder keys
  and reads small files and SQLite databases (`files/`). It reads JSON with comments (`jsonc.rs`) and files
  with one JSON object per line (`jsonl.rs`).
- **Keeps:** each module's main file is its face on every system. System-specific code lives alongside it in
  `<module>/unix.rs` and `<module>/windows.rs`, or in the face itself for the Unix code that was
  there before Windows. `bootstrap` follows the same layout. On Windows, a single I/O thread handles reads
  and writes for all terminals through one completion port.
  Both `terminal` and `process` use the private `io_thread` module, which uses neither;
  `process` re-exports its `WaitPacket` for the keeper. Received descriptors are close-on-exec
  before any child can start: atomically on Linux, under
  `FORK_LOCK` elsewhere. A process is known by its ID and birth, never its ID alone, and a group
  is signalled only while a member shows it is the same group. The socket folder is this user's
  alone (0700). On Windows the pipe's owner and sole access entry are the server's account SID, and a client
  checks the server's account SID (SEC-15). If Windows denies process query access, the client compares
  its account SID with the SID of the connected pipe's owner.
- **Interface:** the `build`, `clipboard`, `console`, `files`, `jsonc`, `jsonl`, `log`, `paths`, `perf`,
  `process`, `programs`, `sockets`, `system`, `task`, `terminal`, `terminal_lines` and `test_points` modules.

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
  `settings_file()`, `shown(file)`, `Settings`, and the parsed JSON (`Json`,
  `Node`, `Member`) that the kernel reads entries from. `Settings::source_location(at)` gives the kernel
  the file and 1-based line and UTF-16 column of a CLI entry's key or value, using offsets from
  the parsed JSON.

#### texts

The `framework/crates/base/src/texts/` folder holds the text a model reads at Facade API v1's MCP entry point and the
messages the daemon and the Shell share.
- **Owns** the Guest and managed instructions (`instructions.rs`) and the
  definitions of the eight tools (`tools.json`).
- **Keeps** one table for `tools/list` and `tools/call`. `for_connection` tells a Guest how to read incoming replies and
  notices after sending. `for_managed` explains how to answer a `📨 Message` using `send_message` with the sender's
  address and the message number. It also explains the unnumbered `🔔` notices. A CLI may show only the first line before
  it loads the tools, so the first line of the managed instructions gives the full reply rule. If the sender's address
  appears in parentheses, reply only through `send_message` with that address and the message number. If there is no
  address, reply in the terminal. After sending, end the turn. A Guest repeats 30-second reads while awaiting replies
  and answers a new message using the inbox row. A managed agent copies the sender's address and the delivered message
  number. It answers a message without an address in its terminal. It omits `reply_to` for a new message and ends its
  turn when it needs a reply, which arrives as input. It does not wait inside a turn. Required replies remain pending
  until they arrive. The managed instructions end with the run's reach under its saved YOLO setting, address, creator,
  folder and machine. `no_machine(given)` formats the daemon's error message when no machine matches `given`. The Shell
  compares the daemon's reply with that text to choose a tip. The daemon and the Shell both use
  `save_unconfirmed(recipient)` when they cannot confirm whether a message was saved.
- **Never keeps** a text used only by tests.
- **Input:** the daemon supplies `ManagedRun` from the agent's run. The CLI's rule selects MCP
  `initialize`, a run hook, an extension or a CLI-specific file to deliver the managed instructions.
- **Interface:** `instructions::{for_connection, for_managed, Creator, ManagedRun}` and
  `tools::DEFINITIONS`.
  The [Facade Framework MCP contract](../spec/interfaces/mcp.md)
  describes the tools and their results.

#### model

Shared data types for agents, machines, messages, processes, terminals and errors in
`framework/crates/base/src/model/`. The module also formats and parses timestamps (`time.rs`) and uses the
same definition of whitespace as the editor (`space.rs`).
- **Appears in** the generated protocol files. The schema generator uses documentation comments on these types as
  descriptions in `framework/protocol/`. Editing those comments can change the generated files.

### Change guide

- **Files.** `framework/crates/base/src/` contains the crate root, `model/`, `protocol/`, `bootstrap/`,
  `platform/`, `settings.rs`, the `facade.json` template (`settings.jsonc`) and `texts/`. Both `bootstrap/`
  and `platform/` use `<module>/unix.rs` and `<module>/windows.rs` for system-specific code.
- **Protocol changes.** Change the Rust definitions in `protocol/api_v1/`, then regenerate `framework/protocol/` with
  `FACADE_REGENERATE=1 cargo test -p facade-base --test protocol_files` and rerun without it. Published wire changes
  follow the [compatibility review](engineering.md#compatibility-contracts) and update the
  [Daemon API](../spec/interfaces/daemon-api.md) or [Keeper API](../spec/interfaces/keeper-api.md).
- **Settings and texts.** A `facade.json` change updates the [settings interface](../spec/interfaces/settings.md); a
  change to the instructions or tool definitions updates the [MCP interface](../spec/interfaces/mcp.md) and its
  snapshots.
- **Tests.** `cargo test --locked -p facade-base` from `framework/`, including
  `--test protocol_files --test guide_examples`. CI tests changes to `platform/` and `bootstrap/` on macOS,
  Linux and Windows. See [testing](../quality/testing.md).

Read the code in this order:

1. `framework/crates/base/src/lib.rs`: the parts and the public modules.
2. `src/protocol/api_v1/daemon/registry.rs` and `src/protocol/api_v1/keeper.rs` show each
   endpoint's typed registration and the operations it visits.
3. A local client resolves [its Facade home](../../../framework/crates/base/src/platform/paths/mod.rs) (`facade_home`) and
   [daemon endpoint](../../../framework/crates/base/src/platform/paths/mod.rs) (`daemon_socket`).
   [The v1 client](../../../framework/crates/base/src/protocol/api_v1/daemon_client.rs) (`DaemonClient::connect`) sends the hello and
   checks the selected version before admitting the connection. The
   [out-of-offer test](../../../framework/crates/base/tests/daemon_client.rs) (`api_v1_client_refuses_a_selected_version_outside_its_offer`) verifies the refusal.
   `src/protocol/api_v1/frame.rs` defines the shared error envelope and bounded framing.
4. In `src/bootstrap/`, read `service/mod.rs` (`lock_home`, `launch`, `StartupChannel`), then `install/mod.rs`:
   `point_launchers_at`, `HeldPrograms`; then `start/mod.rs`: `start_keeper`.
5. `src/platform/process/mod.rs`: `ProcessObservation`, `signal_group`.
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
