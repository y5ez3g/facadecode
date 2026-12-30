# Base

Base is the shared library for the kernel, drivers, keeper, daemon and `facade`. It defines the daemon and keeper
protocols, installs programs, starts services and handles operating system differences. It also reads `facade.json` and
supplies the text that models read.

Read this page before you change `facade-base` (`framework/crates/base/`) or add shared code to it.

## What it owns

- **Protocols.** Base defines the types, operations, topics, framing and errors for the
  [daemon API](../spec/interfaces/daemon-api.md) and [Keeper API](../spec/interfaces/keeper-api.md). It also provides a
  blocking daemon client. These types determine the generated files in `framework/protocol/` and
  `extension/vscode/src/base/frameworkProtocol.ts`.
- **Program Resume Protocol (START-16).** `ProgramResume` verifies OSC 7577 reports. Its private state
  includes the token, the first valid sender's PID and the latest valid report time, even for a withdrawal.
  The kernel stores this state for takeover. It must never appear in logs.
- **Home and sockets (LIFE-44).** Socket names include a key derived from the Facade home's path. On macOS and Linux,
  the sockets are in `/tmp/facade-framework-<uid>/`. Its `ssh-<key>/` subfolder holds control sockets for shared SSH
  connections (NET-58).
- **Service files.** The home's `framework/` folder contains `keeper.lock`, `daemon.lock`, `startup/` and `clean-end`.
  Its `bin/` subfolder holds installed builds and launchers. See [Storage](../spec/interfaces/storage.md#home-layout)
  for the full layout.
- **The settings file**: Base reads `facade.json` and creates it from the template (SET-2). The kernel interprets the
  entries in `clis`.
- **The texts a model reads**: the server's instructions, the tool definitions, and the messages that the daemon and the
  Shell share.
- **Process-wide state.** Base owns the fork lock. On Windows, it starts the terminal I/O thread and creates its
  completion port on first use.

## Boundaries

- It makes no policy decisions. The caller decides what to do with a result or an error.
- In production code, Base names individual CLIs only in examples. Callers supply the lists of CLIs for the settings
  template and the tool definitions.
- It does not open Facade Framework's store.
- Besides the Windows terminal I/O thread, Base starts threads only to reap a service it started on macOS or Linux, run
  a clipboard program or write measurements in a build that records them.

## Interface

[`src/lib.rs`](../../../framework/crates/base/src/lib.rs) groups public modules by subject.
[`framework/islands.json`](../../../framework/islands.json) lists the items each crate may use and the guarantees for
each interface. Doc comments describe the individual items.

- Each public item has one path. If a module moves inside the crate, `lib.rs` still exports it under its old path.
- A module has the same public items on every system, unless its documentation says that an item is for Unix or Windows
  only. System-specific code is in `unix.rs`, `macos.rs`, `linux.rs` or `windows.rs` beside the module's main file.

## How it works

### Starting the services

Only one caller at a time starts services for a given Facade home. Other callers wait for the same attempt.

1. The caller claims an attempt under the startup lock (`Attempt::reserve`). It cannot claim one while a service is
   running or another attempt is in progress. If both services from the previous attempt ended without reporting an
   outcome, the caller first records that attempt as failed.
2. Under the installation lock, the caller selects its own build if `Bin::should_select` ranks it above the current
   selection. Otherwise it keeps the selected build.
3. It starts the keeper and hands it an open file that holds the claim. The claim therefore lasts until the keeper has
   taken its lock, even if the caller ends first.
4. The keeper starts the daemon. Each stage that a service completes is recorded in the attempt's folder under
   `framework/startup/`.

All callers waiting for an attempt share a deadline. It expires 75 seconds after the last completed stage or 180 seconds
after the claim, whichever comes first. Replacing the keeper or daemon does not erase completed stages. If startup
fails, every waiting caller receives the error. A later command can try again.

On Windows, the keeper starts the daemon through `framework/bin/facade.exe` if that launcher matches the selected build
byte for byte. If the bytes differ or the launch fails, the keeper uses the program in the build folder.

### The SSH bootstrap

The daemon (`crates/daemon/src/network/ssh.rs`) and Shell (`crates/facade/src/machine/login.rs`) use the same SSH
bootstrap in `bootstrap/ssh/`. The sequential path works as follows.

1. Before logging in, the caller identifies the remote operating system from the home path, the saved reader (NET-54) or
   the SSH server's identification string (`probe_login_system`).
2. A probe identifies the program reading the stream. It can be a Unix shell, CMD or PowerShell. A Unix login shell
   hands control to `/bin/sh`.
3. The bootstrap reports the remote home and installed build. The caller uses `bootstrap_action` to decide whether to
   send `serve` or `install`.
4. The bootstrap writes `ready` and runs `facade machine serve` over the same streams. The peers check the API versions
   and machine ID in the `hello` exchange.

For a saved Unix login, the caller can include the bootstrap in the SSH command and send the first frames immediately
(NET-53).

On Windows, a read from an empty OpenSSH pipe can stall the input, so the bootstrap checks for input every 20 ms before
it reads. CMD limits a line to 8,191 characters, so longer scripts arrive in 4,000-byte chunks.

### Native I/O parameters

[Architecture](architecture.md#native-process-and-io-parameters) lists the native parameters for all programs. Base
measures startup deadlines with `CLOCK_MONOTONIC_RAW` on macOS, `CLOCK_MONOTONIC` on Linux and `QueryPerformanceCounter`
on Windows. The relay and editor use the same clocks because they receive deadlines from another process. On macOS,
performance measurements use `CLOCK_UPTIME_RAW`, the clock Rust uses for `Instant`.

## Invariants

- A process ID and its birth value together identify a process. The ID alone does not.
- Child processes inherit only the descriptors intended for them. Every fork holds the fork lock. Before a child can
  start, Base marks received descriptors close-on-exec. It does so atomically on Linux and under the fork lock on macOS.
- On Windows, the daemon and keeper use `process::without_error_dialog` whenever they start a program. If Windows cannot
  run the file, the call fails immediately without waiting for someone to close a dialog.

## Change guide

- **Protocol.** Update the types in `src/protocol/api_v1/` and `src/model/`. From `framework/`, run
  `FACADE_REGENERATE=1 cargo test --locked -p facade-base --test protocol_files`. Repeat the test without
  `FACADE_REGENERATE`. The generated descriptions come from doc comments, so changes to those comments affect the
  generated files. For published types, follow the [compatibility review](engineering.md#compatibility-contracts) and
  update the relevant API page.
- **Settings, instructions and tool definitions.** Update [settings](../spec/interfaces/settings.md) or
  [MCP](../spec/interfaces/mcp.md) with them.
- **Tests.** From `framework/`, run `scripts/test-all.sh target/base.log -- --locked -p facade-base`. Changes to
  `platform/` or `bootstrap/` must pass on macOS, Linux and Windows.
