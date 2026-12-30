# facade

The `facade` crate implements the Shell commands, Attach and the hooks that CLIs call. It also provides the entry points
for the keeper, the daemon and the remote end of a machine connection.

Read this page before you change `framework/crates/facade/`. See [Shell](../spec/interfaces/shell.md) for the command
interface, [terminals](../spec/terminals.md) for Attach and [network](../spec/network.md) for machine commands.

## What it owns

- **The Shell**: the command syntax, the help, the tables and receipts, the tips added to errors, and the exit codes.
- **Console and SSH.** `facade` controls the person's console during Attach. It manages SSH sessions for `machine add`
  and `machine connect`. The `machine link` process can keep a session open after `add` returns.
- **Daemon connections.** The Shell decides how long to wait for the services, when to start them and when to ask the
  daemon to switch to the Shell's build.
- **Hooks.** Hooks read files in the run folder. The only file they change there is the session file.

## Boundaries

- Commands read and update agent, message and machine records through the
  [daemon API](../spec/interfaces/daemon-api.md). Two paths read the store directly through `facade_daemon::saved`. Help
  looks up the local machine's name while the services sleep. A hook can look up the CLI or process for its run.
- The daemon treats a Shell command as a command from the terminal even when an agent types it. Among Shell commands,
  only `facade hook` reads `FACADE_AGENT`.
- Each [driver](drivers.md) handles the behavior specific to its CLI. [Base](base.md) handles platform differences.

## Interface

| Entry | Who runs it | What it does |
| --- | --- | --- |
| `facade <command>` | A person, a script or an agent | One command of the [Shell](../spec/interfaces/shell.md) |
| `facade hook <event>` | A CLI | Records the run's session, prints an earlier run's instructions or approves a call to Facade Framework's tools. `src/hooks.rs` describes each event |
| `facade keeper` | Whoever starts the services | Serves as the [keeper](keeper.md) |
| `facade daemon` | The keeper | Serves as the [daemon](daemon.md) |
| `facade daemon --detach` | The editor, the relay and the Windows task in NET-56 | Starts the services if they sleep. Returns when a live daemon holds its lock. The caller checks readiness with its own `hello` |
| `facade daemon --await-startup` | The editor | Follows a daemon that is starting, without starting or replacing one |
| `facade daemon --takeover` | The installer and the editor | Selects this build. If the services run, it asks the daemon to hand over and waits for the new one |
| `facade daemon --install-only` | The installer | Selects this build, or fails if the services run |
| `facade machine serve` | Another machine, over SSH | Connects the SSH session to this machine's daemon |
| `facade machine ssh-admin` | Another machine over SSH | Installs or removes SSH keys and the saved return connection for the other machine's `machine add` or `machine remove` command |
| `facade machine link` | `facade machine add` | Holds the SSH session after `add` has returned |
| `facade machine authorized-keys` | `facade` with administrator privileges | Edits the Administrators' key file once on Windows (SEC-47) |

Some commands write a line to standard output for the calling program.

| Line | Printed by | Required environment setting | Read by |
| --- | --- | --- | --- |
| `facade-startup-locked <JSON>`: the start to follow | `--detach` | `FACADE_STARTUP_REPORT=1` | The relay, and the editor, which passes it to `--await-startup` |
| `facade-startup-home-key <key>`: the key of the socket to use | `--detach` | `FACADE_STARTUP_SELECT_HOME=1` | The relay |
| `facade-startup-ready <JSON>`: the daemon's process ID and the start's deadline | `--await-startup` | None | The editor |
| `facade-editor-daemon-error <JSON>`: the daemon's refusal | `--detach`, `--await-startup`, `--takeover` | `FACADE_EDITOR_STARTUP_REPORT=1` | The editor |
| `facade-upgrade-blockers <JSON>`: the agents that prevent the handover | `--takeover` | `FACADE_UPGRADE_REPORT=1` | `facade upgrade` |

## How it works

### Connections and installation

`main.rs` parses the command. For most commands that need the daemon, it opens a connection and passes it to the
handler. Commands in `machine/` manage their own connections. The connection functions are in `daemon_client.rs`.

- **`connect_or_start`**, for almost every command, starts sleeping services and asks an older daemon to hand over
  (NET-37).
- **`probe`** connects only to a running daemon. Help uses it, as does `facade status` without an agent. If the services
  sleep, that form of `status` calls `connect_or_start`.
- **`reconnect`** lets Attach cancel a connection attempt while the socket is opening.
- **`machine_socket`** serves another machine's session and wakes the services only if the caller allows it.

While a command monitors service startup, it prints the current startup stage to standard error every 10 seconds.

A command waiting for a failed startup reports the cause. The next command retries immediately, with one exception. For
ten seconds, `--detach` from the installed relay reports the last failure without retrying. The relay retries whenever
the daemon lock changes hands. A failed start also changes the lock holder, so immediate retries could loop
indefinitely.

`facade upgrade` chooses the release and then runs the published installer, which calls `--takeover`.

### Attach

The main thread draws the screen. Separate threads read the console and send input. On macOS and Linux, another thread
handles signals. A single lock (`TERMINAL`) protects the console modes and last frame in `Display`. Whichever thread
ends the attachment restores the console exactly once.

- **Drawing.** For each connection, Attach creates a `Screen` from the watch snapshot and applies the CLI's output to
  it. When the console matches the shared grid size, Attach passes through the CLI's bytes except for the terminal modes
  Attach controls. Otherwise it draws from `Screen`. It redraws the full frame on connection, on resize and when output
  switches or resets the screen.
- **Input.** The reader queues keystrokes and size changes. The writer sends them in order. It never retries keystrokes
  handed to a connection because they may have arrived even if the write failed.
- **Mouse.** The terminal app, the CLI or Attach handles mouse input (TERM-28). Only `Display::set_mouse` sets the
  console's mouse and cursor key modes. A terminal app that handles the mouse may report wheel movement as Up or Down.
  `attach/mouse.rs` uses `console::arrows` to distinguish these events from physical keypresses.
- **Terminal replies.** Before the first draw, `attach/palette.rs` queries the terminal's colors and modes. It filters
  replies out of the input stream even if they arrive after drawing begins.

### Machine connections

- `machine serve` checks the initial `hello` and its API versions before opening the daemon socket. An incompatible peer
  cannot wake the daemon.
- The daemon runs the remote part of `machine remove` using this crate's SSH code. `main.rs` passes `remove_over_ssh` to
  `facade_daemon::serve` for this purpose (SEC-48).

## Not done

- If a terminal reply pauses after its first byte or two, Attach can interpret those bytes as Escape or Alt+]. The rest
  of the reply reaches the CLI.

## Change guide

- **Output for other programs.** Keep these lines readable by older versions of the editor and `facade upgrade`.
- **Tests.** From `framework/`, run `scripts/test-all.sh target/facade.log -- --locked -p facade`. Then run the script
  with `--locked -p facade-scenarios --test cli --test commands`. For Attach changes, add `--test 'attach*'`. For hooks,
  add `--test hooks`. For machine commands, add `--test 'machines_*'`.
- **Acceptance.** Test changes to what people see or type in real terminals. See [acceptance](../quality/acceptance.md).
