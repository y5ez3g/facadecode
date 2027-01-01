# Base

Use base for shared protocols, settings, installation, services, OS helpers and text for models.
Keep CLI-specific behavior in [drivers](drivers.md). Check [published contracts](../engineering.md#compatibility-contracts) before changing formats.

## What it owns

- **Protocols.** Base defines the types, operations, topics, framing and errors for the
  [daemon API](../spec/interfaces/daemon-api.md) and [Keeper API](../spec/interfaces/keeper-api.md). It also provides a
  blocking daemon client. These types determine the generated files in `framework/protocol/` and
  `extension/vscode/src/base/frameworkProtocol.ts`.
- **Program Resume Protocol (START-16).** `ProgramResume` verifies OSC 7577 reports. Its private state
  includes the token, the first valid sender's PID and the latest valid report time, even for a withdrawal.
  The kernel stores this state for takeover. It must never appear in logs.
- Key service and shared SSH sockets by Facade home (LIFE-44, NET-58). See the
  [home layout](../spec/interfaces/storage.md#home-layout) for service files.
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

Keep one public path per item even when moving a module. Expose the same interface on each system
unless an item explicitly supports only Unix or Windows. Check caller permissions in
`framework/islands.json` (ARCH-21).

## Shared startup deadlines

All callers waiting for the same attempt share one deadline. It expires 75 seconds after
the last completed stage or 180 seconds after the claim, whichever comes first. Replacing
a service preserves completed stages. Every waiter gets the same failure. A later command
may try again.

Use the same clock as the relay and editor so deadlines survive a process boundary.
Base measures startup deadlines with `CLOCK_MONOTONIC_RAW` on macOS,
`CLOCK_MONOTONIC` on Linux and `QueryPerformanceCounter` on Windows.
macOS performance measurements use `CLOCK_UPTIME_RAW`, the clock Rust uses for `Instant`.

## Windows SSH bootstrap

A read from an empty OpenSSH pipe can stall input. Check for input every 20 ms before
reading. CMD limits a line to 8,191 characters including the login suffix, so split
longer scripts into chunks.

## Invariants

- A process ID and its birth value together identify a process. The ID alone does not.
- Child processes inherit only the descriptors intended for them. Every fork holds the fork lock. Before a child can
  start, Base marks received descriptors close-on-exec. It does so atomically on Linux and under the fork lock on macOS.
- On Windows, the daemon and keeper suppress system error dialogs when starting a program. If Windows cannot
  run the file, the call fails immediately without waiting for someone to close a dialog.

## Change guide

- **Protocol.** Update the types in `src/protocol/api_v1/` and `src/model/`. From `framework/`, run
  `FACADE_REGENERATE=1 cargo test --locked -p facade-base --test protocol_files`. Repeat the test without
  `FACADE_REGENERATE`. The generated descriptions come from doc comments, so changes to those comments affect the
  generated files. For published types, review compatibility under ENG-8 and ENG-9 and update
  the relevant API page.
- **Settings, instructions and tool definitions.** Update [settings](../spec/interfaces/settings.md) or
  [MCP](../spec/interfaces/mcp.md) with them.
- **Tests.** From `framework/`, run `scripts/test-all.sh target/base.log -- --locked -p facade-base`. Changes to
  `platform/` or `bootstrap/` must pass on macOS, Linux and Windows.
