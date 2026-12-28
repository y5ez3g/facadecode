# facade

## Guide

The shell client, managed CLI hooks, and service entry points in `framework/crates/facade`. The `facade` program connects
to Facade Framework and presents its results. It owns the local terminal during an attachment and the foreground SSH
session during a machine connection.

```mermaid
flowchart LR
    P["person or script"] --> F["facade program<br/>Shell commands"]
    C["CLI"] -->|runs facade hook| H["hooks"]
    F -->|Daemon API v1, Terminal client| D["daemon"]
    F -->|starts when asleep| K["keeper"]
    F -->|runs ssh in the console| S["remote facade machine serve"]
    H -->|the run's session file| D
```

### What it owns

- The public Shell: command syntax, argument validation, help pages, tables, receipts and exit codes.
- The person's console while an attachment lasts, and the foreground SSH session while `machine add` or
  `machine connect` runs.
- What a CLI's managed hooks run: the only run file `facade hook …` can change is the run's own session file.
- The entry points of the services and the remote endpoint: `facade daemon`, `facade keeper` and the hidden
  `facade machine serve`.
- Bounded Shell startup and upgrade waits (`daemon_client.rs`) and the installer's takeover entry.

### Boundaries

- Persistent agent, machine and message records belong to Facade Framework's daemon; the Shell keeps none.
- A `facade` invocation from an agent's terminal has the same identity as any other invocation.
- Hooks always exit 0 and read only local run artifacts. The only run file a hook can change is the run's own session
  file.
- CLI-specific input and output belong to [drivers](drivers.md); platform commands belong to [base](base.md).

### Who it talks to

- [base](base.md) supplies the shared protocol, socket and console operations, shell process arguments and installers.
- [screen](screen.md) redraws the canonical agent grid within a larger Shell console.
- [drivers](drivers.md) supplies managed hook formats and session reporting.
- [keeper](keeper.md) and [daemon](daemon.md) supply their service entry points.

See [Daemon API](../spec/interfaces/daemon-api.md) for the wire types and [Shell interface](../spec/interfaces/shell.md) for the
product commands.

### How it works

#### Shell commands

| Group | Commands |
| --- | --- |
| Agents | `start`, `stop`, `list`, `resume`, `rename` |
| Interact | `attach`, `send`, `screen`, `type` |
| System | `status`, `machine`, `upgrade` |

Help and `--version` run without starting services. `-h`, `--help` and `facade help <command>` show the same
command page. The root and `machine` show their help on stdout when called on their own. Bare `start`, `attach`,
`stop`, `screen`, `rename`, `send`, `type`, `machine add`, `machine connect`, `machine remove` and `machine rename`
are usage errors: they show their help on stderr and return 2. Calls with options or operands use the command's
normal argument validation. Bare `list`, `status`, `resume`, `upgrade` and `machine list` run their default
actions.

Put Facade Framework startup options before the CLI name. Arguments after it go to the selected CLI. Facade Framework validates
the CLI, target machine, working directory and worktree.

Ordinary commands use a Terminal connection. A `facade` invocation from an agent's terminal has the same identity as
any other invocation. The Facade Framework records the command line as the sender of `send`.

Results and receipts go to stdout. Empty results, guidance, diagnostics, progress and attachment messages go to
stderr. Command success is 0, an operation failure is 1, and invalid usage is 2. After a foreground `start`, `resume`
or `attach` opens the agent's terminal, Ctrl+] detaches and returns 0. When the agent exits first, the command returns
the agent's exit code or 128 plus its signal number. A closed stdout pipe ends the command quietly. The layer uses the
platform's SIGPIPE behavior or handles a failed write.

Facade Framework supplies copyable agent references such as `a5@laptop` and message IDs such as `m42@laptop`.
An unqualified `list` queries reachable machines on demand and leaves sleeping machines idle. `list --machine`
waits for the named machine and can wake it with the build it has; only `machine add`, `start --machine` and a
resume onto a machine install or upgrade Facade Framework there, over the direct connection, and `machine connect`
only wakes. `resume` wakes the machines it can reach, shows ended agents with
resumable sessions and lists independent CLI sessions from the current folder. An awake machine has 10 seconds to send its
sessions, and one that does not is named. A named `resume --machine` lists managed agents on that
machine and provides references that include its selector. `list --local` and `resume --local` stay on this
machine and open zero SSH connections even if they start the local daemon.
Both tables show the native session name or preview in `Session`. An agent's name comes from its record, which the
daemon refreshes at session capture, turn end and agent exit. It also tries to fill a missing name after the first
recorded submission and when the agent enters Error (DAPI-17). A saved session's name comes from the CLI's files.
A missing session name or preview displays as `-`. `facade status <AGENT>` shows the same recorded name or preview in
`Session` and the full native session ID in `Session ID`. Each field shows `-` when its value is absent. A saved session's `Reference`
shows the daemon's selector for resuming it from the current folder, or the full session ID if the reply has no selector.

`stop <AGENT>...` accepts one or more references. `stop --local`, `stop --machine <MACHINE>` and `stop --all`
are exclusive alternatives. Scope stops skip connected Guests. A remote scope stop leaves sleeping machines
idle. Shell prints confirmed stops before reporting failed items and machines. A partial failure returns 1.

`send` confirms that Facade Framework saved the message in the recipient's inbox. With `-w` or `--wait-delivery`, it
confirms delivery to the managed terminal or a Guest's inbox read. With `-r` or `--wait-reply`, it writes
the first linked reply from the original recipient, preserving the reply's text and line endings. A reply
without a final line break gets one, as does `screen`'s text, so the shell's prompt starts on its own line.
`-t` or `--timeout` sets the total wait from 1 to 300 seconds, with a default of 30. The budget starts
after argument validation and applies to connection startup, target resolution, delivery, reply, and receipt
as applicable to the selected wait. When the local transport reaches that deadline with no receipt for `-w` or
`-r`, `send_failed` reports unknown delivery and suggests `facade screen` for a managed recipient (SHELL-17).

During a planned takeover, `send` retries a pre-admission refusal with the same request ID and the remaining
time. After the retiring daemon announces closing, an unanswered inbox or delivery call can replay once by
request ID. An admitted reply wait belongs to its original connection.

`type` validates the full input before it connects. Text operands are pasted as separate segments and
`-k` or `--key` inserts a key press at its position in the command. Shell sends the ordered input in one
call and prints a receipt after the terminal receives it. The single-text `--enter` form still submits
that paste with Enter.

#### Connections and installation

`main.rs` parses arguments. When a command needs a connection, `main.rs` opens one and passes it to the command
handler. The commands in `machine/` are an exception. They open their own connections.
`daemon_client.rs` prints project restore warnings from the local Terminal hello to standard error (SHELL-7, DAPI-8).
When `start` or `resume` returns an agent for a foreground command, the layer passes the connection and the agent's
stable reference to Attach. `arguments.rs` owns command parsing, `help.rs` owns the examples and groups, `output.rs` prints
results and formats tables, and `errors.rs` adds Shell guidance to Facade Framework's diagnostics. It takes a start's
missing program from the error's `program_not_on_path` and the advice for a machine it could not reach from
`unreached`.
An explicit configured path that cannot run is described as unable to run, preserving the distinction
from a program missing on PATH.

The layers share the terminal formatters, the selected client's connection and the display name and address returned
by Facade Framework. Persistent Agent, machine and message records belong to Facade Framework.

`daemon_client.rs` opens the socket for the selected `FACADE_HOME`. If the command and the running daemon use
different paths to the same home, Shell uses the daemon's original socket after verifying that the process there
holds the home's daemon lock (LIFE-44). The paths can differ because of redundant separators or symbolic links. For
an ordinary command, it starts a keeper when neither service is running. The keeper starts the daemon. `status` starts sleeping services but connects to a running daemon of any build without taking it over, and asks the
daemon to wake each saved machine; it lists CLIs for each machine that answered and the reason for each that did
not. An awake machine has 10 seconds to list its CLIs, so one that went silent with its session still open shows
that the request timed out, and the others are listed. When the services are asleep,
`facade start --help` reads the committed machine name with `facade_daemon::saved::machine_name`.
When a name or number alone matches nothing, the error adds `unsearched_machines`'s sentence for the sleeping
and unreachable machines in its `machines` detail. Agent status uses the normal connection and Facade Framework routes that query. The caller can cancel an
Attach reconnect while the socket opens or while Facade Framework answers hello.

The Terminal client offers its supported daemon API versions in `hello` and uses the selected version for
that connection. A warm replacement sends `daemon.upgrade` with the new program's absolute path, build ID,
and the independent daemon and keeper API version sets. The running Facade Framework checks the target daemon
set and the live keeper's negotiated version before replacement. A refusal can identify running agents that
block replacement. After acceptance, Facade Framework waits for the requested build to answer a fresh hello.

`facade daemon --detach` returns success once it verifies that a living daemon holds its service lock.
The editor or relay confirms readiness with its own hello. An ordinary waking command follows the same
startup attempt until hello, and `facade start -d` returns the agent ID after starting the agent.
The startup deadline is the earlier of 75 seconds without progress and 180 seconds from the first claim.
For a proved startup attempt, that deadline already applies when the caller opens its first hello.
An explicit caller deadline still applies. Slow starts report the current startup stage on standard error.

During cold-start observation, macOS and Linux recheck progress at 100 ms intervals. Windows can wait for a
directory change for up to one second at a time. A notification can arrive when the publisher creates its
temporary file, so the observer gives the rename up to 50 ms to arrive with it. Windows uses the same 100 ms
poll interval if the notification fails. The startup deadline bounds both paths, and the final transport
probes use the shared 25 ms retry interval. [Shell observation](../../../framework/crates/facade/src/daemon_client.rs) · [Windows notification](../../../framework/crates/base/src/bootstrap/service/startup/wait/windows.rs) · [Win32 notification API](https://learn.microsoft.com/en-us/windows/desktop/api/fileapi/nf-fileapi-findfirstchangenotificationw)

If the services exit before they are ready, commands waiting for that attempt report the last startup stage, the
reason for the failure and the service log. A later command can retry immediately. If the installed relay runs
`facade daemon --detach` within 10 seconds of a failure, the command reports that failure without starting the
services again.
The installer's `facade daemon --takeover` entry selects an eligible program set in a sleeping home and leaves
services asleep. For a running service, it applies the build order and the existing daemon and Keeper admission,
then waits for a compatible hello from the installed build. `--install-only` can select while the services sleep.
`facade upgrade` checks stable build metadata against the current home's selection. `facade upgrade --version X.Y.Z`
uses that release's BUILD marker and the same replacement order. Both pass the complete BUILD to the installer
and report the selected build and launcher folder when available. An SSH installation pins the complete local BUILD.

## Reference

### Interface

| Entry | What it is | Defined in |
| --- | --- | --- |
| `facade <command>` | The Shell commands and their exit codes | [Shell interface](../spec/interfaces/shell.md), `framework/crates/facade/src/arguments.rs`, `help.rs` |
| `facade hook <event> …` | What a CLI's hooks run | [hooks](#hooks) |
| `facade daemon`, `facade keeper` | The service entry points | [daemon](daemon.md), [keeper](keeper.md) |
| `facade daemon --detach`, `--takeover`, `--install-only` | Startup for the editor and relay; the installer's takeover | [Connections and installation](#connections-and-installation) |
| `facade machine serve` | The hidden remote endpoint over SSH | [machine](#machine) |

### Children

#### commands

`commands.rs` runs the agent commands and status. It submits the configured CLI, working directory and native
arguments to Facade Framework. Each operation uses the common protocol for target resolution, permission checks
and delivery. The module uses the resolved references and operation results for the Shell's tables, details and
receipts. `status <AGENT>` uses `agent.inspect` for launch details and authenticated attachment facts.

Start passes the current folder and environment as local defaults. The remote Facade Framework uses the
target machine's login environment and uses its login home when the command omits a folder. A resumed stored
agent keeps its original folder. The start command keeps its business request ID and arguments across an
eligible reconnect. The command-line reply uses the lifetime of the original bounded call. Shell reports
the facts the daemon supplies when the result cannot be confirmed.

#### attach

`attach/mod.rs` manages the console until the attachment ends. The console identifies itself as a Shell client on
its machine and sends `watch attach.shell` on each connection. A foreground start or resume opens a new Terminal
connection for the watch. The console sends its size with the watch request and sends `attach.resize` on the same
connection. Facade Framework authorizes the managed agent and supplies its name, public reference and stable identity.
A foreground start, a foreground resume or a reconnect can retrieve the final snapshot of that specific run. Each
reconnect uses the same stable identity and starts with a redraw. Each watch requests the visible screen and up to
1,000 rows of scrollback, the limit set by `Screen::for_viewer`.

After connecting to the local daemon for a start or resume, Shell enters raw mode and asks the terminal app for its
default foreground, background and cursor colors with OSC 10, 11 and 12, and for the ANSI palette with one OSC 4 query
per color. It ends with the Device Attributes query DA1, which terminal apps answer in order, so its reply says that
every color reply arrived. Shell waits up to one second for that reply. The launch passes the colors that arrived as
display context, and the agent's screen answers the CLI's color queries with them. A color without a readable reply
stays absent. A background launch asks as well when Shell reads the terminal as its foreground job and the terminal
supports queries. Keys typed while a background launch asks go back to the terminal's input for the next program.
Ordinary Attach asks for only the three named colors before drawing, when Shell owns a console that supports
queries. It uses those replies for the host and keeps the agent's launch colors.

Every reply to those queries belongs to Shell, including one with a value it cannot use. `attach/palette.rs` takes
complete replies out of the input and hands Attach the same console reader, the remaining input in order, the queries
still unanswered and any unfinished reply. Attach takes late replies out the same way and forwards the rest in order,
including a held prefix that turns out to be other input. A read in Attach that ends in ESC or ESC ] counts as Escape
or Alt+], so a late reply split there goes through to the CLI. Late replies leave the launch's colors as they were.
One console mode lease keeps echo off from the first query through the launch and first watch snapshot. Shell pauses
console reads while the daemon calls are in flight, then Attach resumes with the same reader after displaying the
snapshot. Shell restores the original console modes before reporting a failure or an ended run without a view.
Replies arriving after that handback belong to the host shell.

The console sends key and resize notifications through the current connection. It drops queued input when a
connection ends and counts keys typed while disconnected. It leaves keys already handed to that connection there.
During a planned takeover, any write already in progress completes before Attach acknowledges `closing`. The
reconnect shows the current screen before it resumes sending input. It shows a bottom-line notice on stderr when
any bytes could not be sent. The same policy applies to a local or remote terminal. Facade Framework chooses the
smallest active viewer size in each dimension. Shell seeds a local `Screen` and its scrollback from each watch's
snapshot. It feeds new output into that Screen and reflows its history at the confirmed shared size on redraws.
An empty initial main viewport leaves the shell page visible, even if the snapshot contained history. Attach
forwards title changes and native activity while waiting for visible content.
The first frame with main-screen content or the first alternate frame enters the host's alternate screen. In VS Code,
the first alternate buffer keeps the size from before the terminal was resized and holds the rows beyond the screen
as scrollback, so Attach enters the alternate screen twice. Attach keeps that view through screen switches, resizes and
reconnects. Full frames use `Screen::redraw_for_attach` and carry the known native title. During ordinary output,
an equally sized console accepts native bytes and a larger console rewrites the shared rows in place with
`Screen::redraw_visible_rows`. A new connection, geometry change or output containing a screen switch or
terminal reset takes the full draw path. A full frame includes what an open synchronized update holds back, because
the console then receives only the rest of that update. An undersized console reports the current layout size in the
alternate screen. Screen carries the CLI's native activity bytes through derived draws.

Attach keeps the host terminal's title until the CLI sets its own. When the attachment ends, Attach clears
the title only if it showed a CLI title. It always uses the terminal's title stack, where supported, to
restore the host's previous title.

Attach leaves the CLI's mouse modes, its cursor key mode and its erase-saved-lines command out of what the host
receives, and sets the host's mouse and cursor key modes itself when they change. The active mode of each group goes
last, since a terminal can take a reset as turning the whole group off. Repeating the modes could end a drag in
progress, so Attach writes them once. When the shared grid fits the console, a CLI that tracks the mouse keeps the
modes it asked for and receives the terminal app's mouse reports unchanged. The terminal app has the mouse while the
connection is lost and when the attachment ends.

Where `host_tells_the_wheel` holds, the terminal app keeps its own selection, copying and right click for a CLI that
leaves the mouse alone. On its alternate screen the app sends the wheel as Up and Down. Attach enables alternate
scroll in Windows terminals and application cursor keys in macOS Terminal so they send those keys.
`attach/mouse.rs` uses Base's `console::arrows` to tell wheel steps from keys the person pressed. Wheel steps browse
the CLI's scrollback, and cursor keys reach it in the form it asked for. A Win32 record with the enhanced flag comes
from the keyboard whatever its state is by then. The reader asks the keyboard before it waits for anything, because
a key can be up again soon. A key's last repeat within 150 ms of a press is still that key. This needs the keyboard
the person types on, so it applies in macOS Terminal and VS Code on macOS, and in every terminal on Windows.

Elsewhere Attach requests SGR button, drag and wheel reports for a CLI that leaves the mouse alone. A drag selects
from the viewport Shell painted. Releasing the button copies the selection, and Ctrl+C and a right press copy it again.
Attach accepts legacy ETX, Kitty Ctrl+C presses and the ordinary Win32 Ctrl+C key record. When Attach copies on a
Kitty press, it consumes that key's repeats and release. A Control-only repeat copies again while the selection is
visible. A click clears the selection, and Shift still lets terminals with a native selection override handle the
gesture. A selection of blank cells copies nothing. Copying uses the computer's own clipboard through Base and OSC 52,
which some terminals ignore. Over SSH only OSC 52 applies. `attach/mouse.rs` holds a report that a read cut off until
the rest arrives, for up to 50 ms, so no part of a report reaches the CLI as text.

The wheel browses the main grid's scrollback: one row for each report or key in macOS Terminal, which sends one for each
row, and three rows elsewhere. On an alternate grid without mouse reporting, the wheel presses Up and Down as the
terminal app would: in macOS Terminal if the CLI turned on application cursor keys, elsewhere always. Shell holds the
exact viewport that it painted, so the text stays still and selectable even as history ages out.

The live Screen continues to receive output while browsing or selecting. The host keeps receiving the CLI's input
mode changes, title and activity. Wheel steps start from the browsed row while it remains in history, or from the
oldest retained row after it falls out. Scrolling clears the selection. Typing, scrolling to the bottom, clearing
history, a full redraw or a change in mouse ownership brings back the live view. Focus reports are not typing.

Base captures native Windows wheel events for local browsing and CLI mouse tracking, and reports native pointer
actions for local selection. One Windows console read takes up to 64 input records, including resize events.
On Unix, Attach reads up to 8 KiB of stdin bytes and a separate thread follows `SIGWINCH` and termination
signals. The corresponding Windows signal iterator ends immediately because resize comes through the console
reader. [Unix console](../../../framework/crates/base/src/platform/console/unix.rs) · [Windows console](../../../framework/crates/base/src/platform/console/windows.rs)

Windows supplies a native wheel delta of 120 units per full step. Attach uses that unit for local browsing.
When the CLI tracks the mouse, Attach forwards its raw reports and Screen encodes native wheel steps in the
CLI's mouse format. Windows uses deferred wrapping so cursor moves after a full row follow the agent's screen
geometry. [Wheel encoding](../../../framework/crates/screen/src/mouse.rs)

At the end of an attachment, Attach leaves the alternate screen if it entered it, returning to the shell page,
cursor and scrollback. Before the receipt, it restores the terminal modes and any measured foreground, background
or cursor colors that forwarded CLI output set or reset. It preserves the channel values reported by the host,
including values with more than eight bits. Attach also disables color scheme notifications (DEC mode 2031) when
its forwarded output left them enabled, including after a daemon reconnect. Before viewing, Attach asks the host for
its grapheme cluster mode (DEC mode 2027) only after the host reported its version (XTVERSION): macOS Terminal reports
none and would print the request's last character. It restores a reported set or reset mode when forwarded output
changed it.
The receipt and any unsent-input warning follow the opening line.
A normal exit returns the status in the daemon's final event or exact ended snapshot. The daemon
lets an active dedicated watcher receive the final output and exit in order, then closes that connection within its
post-exit grace period. A removal or lost connection uses the corresponding Shell diagnostic.

#### hooks

`hooks.rs` handles managed CLI hooks. It passes the event, input and environment to the CLI's driver through
`Cli::on_hook`, applies any session change and prints any text the driver returns. The driver interprets the CLI's input
and formats its reply. The commands `session-start [<file>] [--cli <cli>] [--instructions]`, `session-prompt
<file> <cli>` and `title <file> [command] [--cli <cli>]` write session reports only to the current run's private session
file. With `--instructions`, `session-start` also prints the managed instructions for Muse Code (START-5). When a shared
hook such as Kiro's or Grok Build's omits the file, the hook uses `FACADE_AGENT` to find the agent's current run folder.
The `session-start` and `session-prompt` hooks look for the folder before reading their input or any CLI rule file. They
exit if they cannot find it. If the command names a CLI, the hook uses only that CLI's rule file and driver. If a
command from 0.1.0 or 0.1.1 omits the CLI's name, the hook looks it up in the agent's record through
`facade_daemon::saved::agent_cli` (START-17). The `--home` option selects the run's Facade home. `main.rs` applies it
before anything reads `FACADE_HOME`. The hook leaves runs in other homes untouched and logs any mismatch in
`framework/logs/hook.log` (START-67). When the hook command names the CLI, Kiro's driver accepts a session only if
`FACADE_RUN` points to the run folder. It skips this check for hook commands from 0.1.0 or 0.1.1 that omit the CLI's
name (START-36). For Grok Build, the hook reads the active run's PID and birth identity through
`facade_daemon::saved::run_process`. The driver requires the hook's nearest Grok Build ancestor to match both before the
hook writes the session file (LIFE-48). A missing record, a gap in the ancestry, a nested CLI or a reused PID leaves the
session unchanged. `title` also passes its input to the person's configured title command. Antigravity and Muse Code
agents still running from earlier versions continue to use `instructions <cli> [<file>]`. If the command names an
`instructions.md` file, the Shell verifies the run folder before reading the file (START-27). Otherwise, the Shell uses
`FACADE_AGENT` to locate the folder. `approve <cli>` prints the driver's response to a tool approval request.

Hooks read up to 1 MiB of input and wait up to one second for it. Hooks always exit 0. They read local run artifacts.
The only run file a hook can change is the run's own session file. The inherited run hint is separate from Facade Framework's MCP identity.

#### machine

`machine/mod.rs` runs the machine commands. `add` and `connect` accept the person's login SSH arguments in order,
with Facade Framework options before the SSH arguments. SSH can ask for credentials or host keys in the person's console.
`machine list` reads the local machine table without opening SSH. A saved connection with no live session or
observed error displays `Disconnected`. Facade Framework reports a confirmed sleeping machine, a connection
error or a need for SSH login as distinct states. After a saved SSH setup failure, the local person's machine list
shows the same destination and cause as an operation that tried the connection. The login tip tells the person
to repeat `machine add` with the saved SSH options and remote Facade home (NET-14, NET-15, SEC-13).

`add` reuses working batch credentials. If password login is needed, it uses the authenticated login to confirm
the remote Facade Framework identity and install the local dedicated public key. It verifies that key on an independent,
noninteractive SSH connection, confirms the same machine ID and only then saves the verified connection. A
second add for the same machine ID can update its SSH destination and credentials (NET-33). Explicit
`add --bidirectional` also verifies and saves a return connection using the source address seen by the remote SSH
service. It rolls back authorization
and host trust added for a return that fails, keeping the confirmed forward connection. A temporary `connect`
carries traffic in both directions for as long as the foreground command stays open. It also works where only
one side can initiate SSH. The first `add` or `connect` warns that, while connected, the other machine and any
machine with a route from it can control agents here, even with YOLO off. An `add` without `--bidirectional`
adds that the other machine's agents can reach this one only while a connection is open, which a saved
session keeps for 10 idle minutes, with the
`machine connect` command for this target. A relative `--home` is refused before SSH runs.

For the two known_hosts return failures, `admin.rs` keeps the complete error chain and the existing
cleanup and key-rollback facts before one final trust-check Tip (SEC-34). It recognizes only the two
current or previous context templates. Other return diagnostics retain their original rendering;
an older caller still uses its original first-line display.

`remove` hands the person's words to `machine.remove` with the `plain` scope, so the daemon says which machine they
name, and prints what became of the key on the other
machine and of the saved connection; it leaves the local key files alone (SEC-36, DAPI-38). When `facade` runs as the
daemon, it passes `remove_over_ssh` to `serve`. The daemon calls this function for the remote part of the removal. The
function connects using the saved SSH login, verifies the remote machine's ID and requests removal.
`remove --bidirectional` uses the `bidirectional` scope, which requests reciprocal cleanup there and revokes the other
machine's lines here; without a saved login, or for a full ID that no machine here has, the daemon cleans up this
machine alone (SEC-37). The remote side checks authorization even when a saved return connection is
absent. Shell reports each side's outcome and returns 1 when it cannot confirm both sides. Removal matches
authorization to a machine ID so a machine rename does not interfere. Where a two-way add or removal has to edit the
Windows Administrators file without the rights, Shell runs its hidden `machine authorized-keys` edit through Windows'
permission prompt (SEC-33, SEC-47).

The hidden `machine serve` validates the first machine hello and its daemon API offer before opening the
daemon socket. Invalid and incompatible offers receive a structured reply on the original request ID.
A valid hello and its reply cross the relay byte for byte, and the session continues in both directions.
The exact-build saved bootstrap reads the expected machine ID from SSH stdin and passes it to `machine serve`.
The relay compares it with the daemon's hello before passing the prefetched table. (NET-6, NET-53)
A passive `machine serve --no-start` returns 3 when Facade Framework is sleeping. The relay carries the
authenticated peer's idle notification for Facade Framework to handle.

SSH probes the program in the selected remote home. For `add`, a missing or lower-ranked installation uses
the pinned installer. `connect` serves the build installed there and installs nothing; a home without one
fails with the `machine add` command that installs it. A higher-ranked installation asks the person to upgrade the local
home. The machine hello still verifies the daemon API and identity. The platform commands live in Base and
the installer contract is shared with the background connection path. A hidden SSH
administration entry handles enrollment and reciprocal removal over an already authenticated login. Add and
Connect take their logout warning from the verified peer flag in the confirmed `connected` notification.

### Invariants

- Results and receipts go to stdout; empty results, guidance, diagnostics, progress and attachment messages go to
  stderr. Success is 0, an operation failure 1, invalid usage 2; a detach with Ctrl+] returns 0, and an agent that
  exits first passes its exit code or 128 plus its signal number.
- Help and `--version` run without starting services.
- A start and a send keep their business request ID across an eligible reconnect.
- Attach restores the console's modes, title and measured colors before it reports a failure or an ended run.
- Hooks read up to 1 MiB within one second, and always exit 0. The only run file a hook can change
  is the run's own session file.
- `machine serve` validates the first machine hello before it opens the daemon socket.

### Change guide

- **Files.** `framework/crates/facade/src/`: `main.rs` (dispatch), `arguments.rs` (syntax), `help.rs` (pages and examples),
  `output.rs` (command output and table formatting), `errors.rs` (Shell guidance), `commands.rs`, `attach/`,
  `hooks.rs`, `machine/`, `daemon_client.rs` and `upgrade.rs`.
- **Tests.** `cargo test --locked -p facade` and the scenarios
  `cargo test --locked -p facade-scenarios --test cli --test commands` from `framework/`; Attach changes also run
  `--test 'attach*'`. A change to what a person sees or types needs real-terminal acceptance as
  [acceptance](../quality/acceptance.md) describes.
- **Docs.** The [Shell interface](../spec/interfaces/shell.md) for commands, options, output and exit codes; the
  [terminals spec](../spec/terminals.md) for Attach; this page for module ownership.

### Pitfalls

- **Wheel or arrow keys.** In macOS Terminal the wheel over a CLI that leaves the mouse alone sends Up and Down. An
  observer that counted whole wheel lines misread them (#122); an arrow is now a key when it is down on the keyboard, or
  was within the last 150 ms ([FW-31](../changes/0.0.1.md#fw-31--restore-wheel-scrolling-in-macos-terminal)).
- **What Attach leaves on the host.** Changed colors, color-scheme notifications and grapheme-cluster mode could
  outlast the viewer (#122 `fe1d886cd`, `6ecd91efb`, `9b8c473d3`). Attach now restores each before its receipt.
- **Reconnect on a hung-up socket.** Setting a write timeout on a Unix socket that had already hung up could fail
  before the write reached reconnect handling (`892d5182b`).
- **The last line of output.** `screen` and `send -r` output without a final line break left the shell prompt on the
  last line (#125 `2c49a8344`).
- **Login tips.** A suggested `facade machine add` repeated Facade's key-only arguments, so it could never ask for a
  password (#124 `b37417fb4`, `bf055a8ad`).
