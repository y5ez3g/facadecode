# Features

Facade Framework provides Shell and Facade API v1's MCP entry point.
Facade Extension connects VS Code to Facade Framework. The [product description](../PRODUCT.md) defines
the user experience. The
[daemon API](../../framework/protocol/DAEMON.md) and [MCP contract](../extension/engineering/MCP.md) define the
operations and their results.

Facade Framework supports macOS and Linux on x64 and arm64, Windows 11 and Windows Server 2022 or later on x64, and Windows 11 on
arm64. On Windows it uses native pseudo consoles.

## Install the standalone Shell

Use the archive for your operating system and architecture, its installer and `SHA256SUMS` from a
[release](https://github.com/y5ez3g/facadecode/releases) whose notes identify daemon and Keeper API v1.
Keep the checksum file beside the archive. While the matching release is unpublished, build the packages
from your checkout with the steps below. Use `facade --version` to see the numeric version and the release
build's source commit time and hash.

| Host | Package | Install from the download directory |
| --- | --- | --- |
| macOS or Linux | `facade-framework-darwin-<arch>.tar.gz` or `facade-framework-linux-<arch>.tar.gz` | `sh ./install.sh --package /absolute/path/to/archive.tar.gz` |
| Windows | `facade-framework-win32-<arch>.zip` | `.\install.ps1 -Package C:\path\to\archive.zip` |

The installers check the package hash and install `facade` and `facade-mcp` together. They use `FACADE_HOME`,
or `~/.facade` by default, and put that home's `framework/bin` on PATH. Open a new terminal if needed, then run
`facade --version` and `facade status` to confirm the executable and Facade home. If a program uses the same name,
invoke the home launcher by its full path.

Installed `facade` and `facade-mcp` use their own Facade home by default. Set `FACADE_HOME` to select another.

The installer, the extension and `facade upgrade` select a build by numeric version and then source commit time.
A build with a higher rank can replace the selected build. Equal or lower ranks keep the selected version.

The [VS Code extension](../../extension/GUIDE.md#install-for-your-workspace-host) ships Facade Framework for its workspace host. When using it with Shell,
use compatible builds and the same Facade home. See [compatible takeover and planned restarts](#restarts-and-diagnostics)
before replacing services in a home that already has agents.

### Build matching packages from source

Use Node 24, the pinned Rust toolchain and the target's native C toolchain. The
[packaging requirements](../extension/engineering/ARCHITECTURE.md#43-packaging-and-version-support)
describe the native targets. On Linux, install `musl-tools` and run these commands from `framework/` so
the target is added to the pinned toolchain. Keep the compiler setting in the shell you use for packaging.

```sh
rustup target add "$(uname -m)-unknown-linux-musl"
export "CC_$(uname -m)_unknown_linux_musl=musl-gcc"
```

Run the following from `extension/`, substituting the host target and the workspace VSIX filename
printed by packaging. This example uses Windows x64.

```sh
npm ci
npm run package -- --target win32-x64
node ../framework/scripts/package-framework.mjs --target win32-x64 --vsix build/vsix/facadecode-win32-x64-X.Y.Z.vsix --out-dir build/framework
```

Use the VSIX files in `build/vsix/` and the native archive and checksum file in `build/framework/`. For Shell,
run the installer from `../framework/` with the absolute path to that archive. The source packages are local test
artifacts. See the [editor setup](../../extension/GUIDE.md#install-for-your-workspace-host).

## Agents

A managed agent runs a CLI in a terminal Facade Framework holds. A Guest is an external MCP client's connection and
gets a name and inbox when it first calls a tool. From that point it can receive messages and appear in `list`.

Start the built-in adapters with their native command names, including `facade start devin`,
`facade start agent`, `facade start kiro-cli`, `facade start qoder`, `facade start omp` for Oh My Pi
and `facade start copilot` for GitHub Copilot CLI. Kiro uses its V3 terminal.
A Kiro session saved with a native profile retains that profile's tools when resumed. Facade Framework's
managed relay and session-start hook use a Facade Framework profile.

On Windows, a managed Devin run gets Facade Framework's tools from a `facade` server that Facade
Framework writes into the project's `.devin/mcp_config.local.json` while Devin runs there are
active, beside what the file already holds, and takes out after the last of them. A Devin session
you start in that folder yourself sees that `facade` server, which does not start. A file Facade
Framework could not write back whole, such as one with comments, or a `facade` server of your own
there, leaves the run without the tools, and `facade status <AGENT>` says why.

When a Cursor or Claude project import points `facade` at another installation, a managed Devin
run skips that source and uses its own relay. The **Facade added** section in `facade status <AGENT>`
and the daemon log name the conflicting file and explain that the source's other MCP servers and
rules are unavailable for the run. Update or remove the old `facade` entry to restore the import.

Muse Code reserves MCP names from native settings. If the user's `facade` server points to another
installation, a managed run adds its own server with an available name and directs Facade tool
calls to it. **Facade added** names both the source settings file and the server for the run.

In a Facade-managed OMP run, MCP servers run inside the OMP process and are managed through `/mcp`, outside the shared worker's `omp ps --all` view.

- `facade start [OPTIONS] <CLI> [CLI_ARGS]...` starts a built-in or configured CLI. Put `--name`, `--machine`,
  `--workdir`, `--worktree` and `-d` before the CLI name. Arguments after that name go to the CLI, including its own
  options for models and prompts. A foreground start opens the terminal. A background start prints the name and
  reference, and the new worktree's path when requested.
- `facade list` shows running managed agents and connected Guests, newest start or resume first. It probes saved
  connections on demand without starting a sleeping daemon. `--local` queries this machine with zero SSH, and
  `--machine <MACHINE>` queries the named machine and wakes it with the build it has if needed. The `SESSION` column
  shows the latest saved native session name, the session preview when unnamed, or `-` when neither is available. Use
  `facade status <AGENT>` for the full session ID, working directory and attached viewers. For built-in CLIs, **Facade
  added** lists the options, environment settings, servers, hooks, and files Facade added for the launch, along with
  skipped imports and prompts it answered. It describes when Cursor can save workspace trust for later sessions or
  Kiro can migrate V2 agent profiles and create backups. It also explains that Pi can still check extension packages
  for updates and that OMP marketplace plugin updates are disabled during an unattended launch.
- A bare agent name or number searches the machines in the reachable list. Use the full address shown in the list
  to select an agent on a particular machine.
- `facade stop <AGENT>...` ends one or more managed agents and keeps their records, screens and inboxes for 30 days.
  Their helpers keep running. Use `--local`, `--machine <MACHINE>` or `--all` to stop running managed agents in one
  scope. Scope stops skip Guests and probe remote machines without waking them. A partial failure returns 1 after
  stopping the other targets. It waits up to 30 seconds for an exit after requesting a stop.
- `facade resume` lists resumable agents on reachable machines and CLI sessions in the current directory. It wakes
  each machine it can reach and names the ones it could not. `--local` lists this machine's candidates with zero SSH.
  `--machine <MACHINE>` lists the named machine's resumable managed agents, waking it with the build it has. The
  `SESSION` column uses the same native name or preview as `list`. The state is `Ended` for a managed agent whose run
  ended, however it ended, or `Saved` for a session from the CLI's history. Copy a reference from the `REFERENCE`
  column to `facade resume <REFERENCE>` in the same directory. A `Saved` row's `REFERENCE`, its session selector, is
  the first eight characters of its ID when they match no other session in the CLI histories `facade resume` searches
  in that directory, including sessions that managed agents use, and its full ID otherwise.
- `facade status <AGENT>` shows the same Agent State as `list` while the agent runs. For `Waiting for you` and
  `Error` it adds the reason when Facade Framework knows it, such as a permission request, a question or the
  CLI's own message. A CLI that shows a choice of its own in place of its input box, such as a Codex
  update or a Cursor tool approval, is `Waiting for you` until it gets an answer. An answer that ends in a question
  is not. For an ended agent it shows `Ended (stopped by Facade Framework)`, `Ended (code N)`, `Ended (signal <SIGNAL>)`, or
  `Ended` when the way it ended is unknown. Its `Session` line shows the same native name or preview as `list`, and
  `Session ID` the CLI's full session ID.
- Resuming an `Ended` agent keeps its reference, directory and session and starts with an empty terminal.
  Resume waits up to 30 seconds for the previous run to finish releasing its resources.
  Resuming a `Saved` session creates an agent. A session already in use produces the reference of the agent using it.
  A managed agent's session ID, alone or as `<CLI>:<ID>`, resumes that agent, as its reference does.
  Use `-d` to resume in the background.
- `facade rename <AGENT> <NAME>` changes the name of a running or ended agent or connected Guest. The reference
  stays the same.

Agent numbers are local to a Facade home. Commands accept a reference such as `a3@devbox`, an ID such as `a3`, or a
name. For duplicate names, an eligible running agent takes priority over stopped records. Multiple eligible matches
show copyable references. Use the machine name or ID from `facade machine list` to target a specific machine and
wake it when needed. A name or ID alone searches awake machines only; when nothing matches, the error names the
sleeping machines it skipped, suggesting `<AGENT>@<MACHINE>` or `facade resume`, and each unreachable one with the reason.

## Terminals

- `facade attach a3@devbox` opens a running managed agent's terminal. Ctrl+] detaches with exit code 0 and leaves
  the agent running. A CLI exit returns its actual exit status. The attached view uses the terminal app's alternate
  screen, as any full-screen program does. Every end returns to the shell page and scrollback from before the attach
  and prints one receipt. It restores the terminal app's measured foreground, background and cursor colors when the
  attached CLI changed them.
- In every terminal app, a CLI that tracks the mouse gets the wheel, clicks and drags as when it runs alone, so its own
  selection and copying work where it has them. To select with the terminal app, hold its own selection key, such as Fn
  in macOS Terminal.
- For a CLI that leaves the mouse alone, macOS Terminal, VS Code and Facade Code IDE on macOS and Windows, and
  Windows terminals keep their own selection, copying and right click. The wheel browses the CLI's scrollback without
  leaving the agent's screen. Scrolling back down or typing returns to the live screen.
- A CLI's question taller than the window, such as Kiro's trust-all-tools warning, leaves its top in the
  scrollback. Once you answer it, Facade Framework drops that part, and scrolling back shows the CLI's start as it redrew it.
- In other terminal apps, on Linux, over SSH and inside tmux, Screen or Zellij, Attach handles the mouse for a CLI that
  leaves it alone. The wheel browses the CLI's scrollback there too. Drag to select text in the live view or its
  scrollback. Releasing the button copies it to the clipboard of the computer Attach runs on, and asks the terminal app
  to copy it as well. Over SSH only the terminal app can. Ctrl+C and a right click copy a selection again.
- Facade Code IDE labels the terminal with the CLI's title
  while it is attached, and the terminal's own title returns when the attachment ends. Until the CLI sets a title, and
  for a CLI that never sets one, the terminal keeps its own title, as when the CLI runs alone. Claude Code's title
  keeps the status glyph it shows when run alone, which it leaves out once Facade Framework takes its state reports: `◐` and `◑`
  in turn while it works, `✳` while it is idle, done, waiting for you or in error. A Claude Code agent whose turn
  ended while background work still runs is `Idle`, as a Codex agent is.
- `start` and `resume` ask the terminal app for its foreground, background and cursor colors and ANSI colors 0–15, in
  the foreground and with `-d`. The agent's screen answers the CLI's color queries with them from its first output, so
  a CLI picks the theme it picks when run alone. A terminal app answers within milliseconds. Facade Framework waits up to one
  second for one that does not say it has finished. The CLI chooses its own theme for a color without an answer.
- An agent started by a managed agent through MCP `start_agent` inherits the caller's terminal colors, including
  across machines and through every generation. An agent started by a Guest uses the CLI's default theme.
- `facade screen [-n <lines>] <agent>` reads the last lines of the screen and scrollback as text, ending with a line
  break. It also reads the last screen of an ended agent.
- `facade type <agent> "hello" -k Enter "again" -k Enter` pastes text and presses keys in the given order.
  Quote each text argument that contains spaces. Facade Framework queues the sequence as one input operation.
  `facade type --help` lists the key names.
- Attach viewers share the smallest open terminal width and height. A larger Shell displays the shared grid in its
  top-left corner and updates rows in place. The shared grid changes as viewers resize or leave. VS Code can provide
  terminal colors.
- After reconnecting, Attach redraws the current screen. It reports discarded input in bytes when any was lost.

## Messages and tools

`facade send <RECIPIENT> <TEXT>` sends as the command line and prints a receipt when Facade Framework saves the message in the
recipient's inbox. Add `-w` to wait for delivery or `-r` to print the first linked reply from the recipient, ending
with a line break. `-t` sets
the total command budget from 1 to 300 seconds, with a default of 30. Each invocation takes a recipient and text.
When a reply wait expires, the command reports the outcome and exits with status 1.

Managed agents and Guests use `send_message` with their own identity. The recipient's machine assigns each message
an address such as `m17@devbox`. A managed terminal shows `📨 Message m17 from Nova (a3@devbox)` above the body.
An answer appends ` · in reply to m17` to its own header and includes a machine selector for a remote original.
To answer a message, use the sender address in `to` and the message number in `reply_to`. A waiting Shell request
shows `from command line (c17@devbox)`. The original recipient can send one linked reply while the command waits.
Replies can also use `c17` on the recipient's machine or copy an older address with its `#` prefix.
If an agent has that name, send to the agent's reference, such as `a3@devbox`.
Both MCP tools accept a local `m17` or a full `m17@devbox` in `reply_to`. Send uses the
received message. Read filters replies to the message you sent, using your machine for a
local number. Agent, command and message numbers also accept their legacy `#` prefix.
Plain command line messages and Facade notices take no reply.

For a managed agent, Facade Framework waits for a usable, empty input box and checks the pasted draft before pressing Enter.
This applies during Working as well as when the agent is idle. A person's draft, a native question and a selection menu
hold automatic delivery until the composer is available. An active turn shows Working while any unseen completion is
retained. Just done can show again when work ends. A Guest takes messages with `read_messages`.
Background delivery has a 30-second deadline. When Shell explicitly waits, delivery uses the remaining command budget.
Facade Framework withdraws undelivered messages at their deadline and retains message history for 30 days.

| MCP tool | What it does |
| --- | --- |
| `list_agents` | Lists running agents, connected Guests and available CLI names for machines within reach, waking sleeping ones |
| `start_agent` | Starts a CLI with machine, folder, worktree, model, effort and first prompt options |
| `stop_agent` | Stops one managed agent while its helpers keep running |
| `send_message` | Saves one message and returns its full address |
| `read_messages` | Reads the caller's inbox. Guests and agents without terminal message delivery can wait for new messages or a linked reply |
| `read_screen` | Reads the text on a managed agent's terminal |
| `type_text` | Types text into a running managed agent's terminal |
| `press_keys` | Presses keys in a running managed agent's terminal |

An external app can register the `facade-mcp` program as a stdio server. `facade status` shows the fixed launcher
path under `Guest MCP`. In apps that use `mcpServers`, set `mcpServers.facade.command` to that path. For example,
this is the configuration when using `facade-mcp` on PATH.

```json
{"mcpServers": {"facade": {"command": "facade-mcp"}}}
```

The launcher selects its installation's home. Pass `FACADE_HOME` in the server's environment to override it.

For a standalone Copilot CLI Guest, keep the default instruction filtering and give Copilot only
the Facade guidance for the current conversation. Paste this prompt before asking Copilot to send a message.

```text
Use Facade as a Guest. Send all requests with send_message before waiting.
When you expect replies, call read_messages with {"timeout_seconds":30} and repeat until they arrive.
When replying to a Facade message, put the sender's address in to and the message number in reply_to.
```

To load server instructions at startup in Copilot CLI 1.0.117, you can run
`copilot --allow-all-mcp-server-instructions`. This opt-in includes instructions from every MCP server
connected to that run. [Copilot CLI command reference](https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-command-reference)
Guests send their messages and then call `read_messages` with `{"timeout_seconds":30}` until the replies arrive.
Use the original message number or full address in `reply_to` to read a particular reply. An unqualified number
uses your machine. A filtered read that times out can be repeated with the same address. Tool results carry complete
message text. The `after` and `last` arguments read inbox history. For a managed agent receiving replies in its terminal,
an inbox read can only take an immediate snapshot.
Managed agents receive replies and background failures in their terminals. A terminal notice begins with
`🔔 Facade (cannot reply)`.
Its record number is available in the inbox. `start_agent` returns the agent's address, name, folder and machine ID.
A first prompt's failure and its startup problem share one notice in the live caller's inbox.
The live agent creator also receives one notice per incident when its agent waits
for permission, an answer or login for 30 seconds, stays in Error for 30 seconds, or ends without its request.
See the [MCP contract](../extension/engineering/MCP.md#7-mcp-through-facade-framework).

Facade Framework supplies the same eight tool definitions to managed agents and Guests. The MCP client controls when it
exposes them to the model. Muse Code 1.4.25 includes all eight in its first request. Muse Code, Pi and Antigravity
runs get their managed instructions from their run hook or extension.

## Access and settings

`facade.json` in the Facade home holds YOLO, the name pool and CLI entries. Each managed agent reads its machine's
settings at start or resume. A Guest reads YOLO from its machine's settings and appears in `list` at its first MCP
tool call. With YOLO on, an agent can reach any agent Facade Framework can reach. With YOLO off, it can act within
its creation tree. Shell and VS Code have full reach for the actions they offer. Each CLI's rules describe how it
handles tool approval, trust and sandbox settings. MCP `start_agent` and Shell `start -d` and `resume -d` are
unattended. With YOLO on, Facade handles their supported startup trust questions. For unattended launches, it turns
off updates where the CLI offers a per-run control. The person handles native trust and updates in foreground
Shell and VS Code launches. See the [product description](../PRODUCT.md) and
[configuration](../extension/features/CONFIGURATION.md).

## Folders and machines

- A start on this machine uses the caller's folder and environment. If no caller folder applies, the running machine
  uses its login home. A start on another machine uses that machine's login environment, read from its login shell
  without a terminal. When the CLI is not on that PATH, the error names the file that shell reads, such as
  `~/.zprofile` for zsh or `~/.profile` for bash, since that shell does not read `~/.zshrc`, and what `~/.bashrc`
  sets after its check for a terminal does not apply.
- `--worktree <BRANCH>` creates a worktree beside the repository from its current `HEAD`. The branch and path must
  be available. `--workdir` may name the repository root or one of its subdirectories. It can also select an existing
  worktree. In VS Code, the local location picker shows workspace folders and worktrees. The picker for another
  machine offers its login home, recent folders and manual path entry.
- `facade machine add [--home <PATH>] [--bidirectional] <SSH_ARGS>...` connects and saves the verified SSH
  arguments. Facade Framework options come before SSH arguments. If a password login is required, the command installs
  and verifies a dedicated Facade Framework SSH key for reconnects. A jump host (`-J` or `ProxyJump`) must accept key
  login for Facade Framework to reconnect on its own. `--bidirectional` also authorizes, verifies and saves
  a return connection when the remote machine can reach the source address on SSH port 22. The first connection
  warns that, while connected, the other machine and any machine with a route from it can control agents here and
  start new ones, even with YOLO off. Without `--bidirectional`, Add says that the other machine's agents can reach
  this one only while a connection is open, and gives the `machine connect` command that keeps one open.
- `facade machine connect [--home <PATH>] <SSH_ARGS>...` opens a two-way connection while the foreground command
  runs. SSH prompts appear in the command's terminal. Connect only wakes the other machine with the build it has:
  where that home has no Facade Framework, it installs nothing and says that `machine add` installs it.
- Saved connections are opened on demand. A saved machine without running work can sleep. Explicit operations such as
  a named agent start can wake it through a saved route, including any needed intermediate machines. `facade status`,
  the `facade resume` list and MCP `list_agents` wake every machine they can reach at once and wait for the answers.
  Only `machine add`, `start --machine` and resuming a session onto a machine install Facade Framework there where it
  is missing or upgrade it where it is older, and only over the direct connection, even when that machine is already
  connected; its agents keep running through the upgrade. Every other operation only wakes a
  machine with the build it has: queries such as `list --machine` and `resume --machine`, operations on an agent
  already running there such as `send`, `attach`, `screen`, `type`, `stop` and `rename`, and `machine rename`. A
  machine in between only wakes the next one. An older build answers as it is, and a machine without Facade Framework
  is named with what installs it. Once a machine is awake, `facade status` waits up to 10 seconds for its CLIs and
  `facade resume` for its sessions, and both name a machine that did not answer in time. `list_agents` answers within
  its own 10 seconds with the machines that answered.
- SSH selects the program from the requested remote home. `machine add` to a missing or lower-ranked
  installation installs the exact local build for the remote platform; `machine connect` uses the build there. An equally ranked installation proceeds
  to the daemon API handshake. A higher remote build requires a local upgrade. Passive probes use
  `machine serve --no-start` for eligible installations and report installations that need attention.
- To prepare an SSH machine offline, keep its release archive and `SHA256SUMS` together. Run the installer with
  `--package <ARCHIVE>` on macOS or Linux or `-Package <ARCHIVE>` on Windows before connecting.
- `facade machine list` reads the local machine table with zero SSH. It distinguishes a disconnected saved
  connection, a confirmed sleeping machine, a connection failure and a machine that needs SSH login. Login
  guidance gives the `add` command with the person's own SSH arguments, without the dedicated key's options.
  `facade machine rename` gives a machine a new name.
- `facade machine remove [--bidirectional] <MACHINE>` removes the local saved connection and revokes local
  Facade Framework SSH authorization for the remote machine. The default is offline. `--bidirectional` also tries to
  remove the return connection and revoke Facade Framework authorization on the remote machine. A partial failure
  reports the completed removal and the side that still needs attention.
- A Remote SSH VS Code window uses Facade Framework on its extension host machine. Connect other machines through
  `facade machine add` on that host.
- WSL and Dev Containers each act as machines. Inside them, Facade Framework connects directly to the local Facade Framework. To
  connect from another machine, start SSH inside the environment and add it from that machine.

On Linux, systemd settings that end a login's processes can end the services with the SSH login. The connection warns
when `KillUserProcesses` or `KillOnlyUsers` applies. An administrator can configure `KillExcludeUsers` for that user.
See [Machine sessions](../../framework/protocol/DAEMON.md#machine-sessions).

## Restarts and diagnostics

- Facade Framework starts on demand and exits after 30 idle seconds. Saved SSH sessions close after 10 idle
  minutes, each on its own timer. An open session keeps the daemons on both ends running, even with no agents;
  their 30 idle seconds start when it closes. Within those 10 minutes a reply from the other machine comes back even over a
  one-way connection; after that it needs `machine add --bidirectional` or `facade machine connect`. A foreground machine connection, an active Attach or a call in progress keeps its
  session active. So does a `send -r` waiting for its reply, or a remote start waiting for its start result, until the
  result arrives or the wait ends; this keeps the direct sessions only. Through a machine in between, keep the route
  open with `facade machine connect`. Notices, start results and replies to `send -r` open a saved route first, as a send
  does; without a usable route they are dropped and logged. A query or a machine table sync that finishes over a session restarts that session's 30 seconds
  and Facade Framework's; keepalives do not.
- The keeper holds the CLI terminals during a daemon restart. The daemon keeps the terminals during a keeper restart.
  An API-compatible takeover replaces the daemon. The live keeper retains its CLIs and terminals while clients
  reconnect. See [Daemon takeover](../../framework/protocol/DAEMON.md#daemon-takeover) for the compatibility checks.
- If the installed and target Facade Framework builds cannot take over, close the clients, let agents finish
  and wait for both services to exit. Switch Shell, VS Code and the participating SSH hosts to
  compatible builds before reconnecting. Reuse the same Facade homes and editor profile and workspace
  storage. Check [storage compatibility](islands/daemon.md#storage-format-and-migrations).
- Facade Framework uses the existing home settings in `facade.json` and begins with a fresh runtime store in
  `framework/`. The former runtime store stays in its original directory.
- `facade upgrade` checks the stable build against the current home's selection before downloading the installer.
  `facade upgrade --version X.Y.Z` reads the BUILD marker of the `framework/X.Y.Z` release and falls back
  to the historical `extension/X.Y.Z` release. A version that neither route has on GitHub or facadecode.com fails
  with one message that names the HTTP 404 and asks to check the version. Both routes pin the exact build when installing. The installed
  build takes over a running Facade Framework when its compatibility
  checks pass, keeping agents running.
- `facade status` reports, in four parts, the state (versions and active agent count), the local home, settings
  file and daemon and keeper process IDs, the Guest MCP launcher, and last the CLIs each machine can start: this
  machine first, for the current directory, then each saved or connected machine. A CLI is listed where it is
  installed and its machine's `facade.json` does not turn it off. Status starts the local Facade Framework when it is
  sleeping and wakes each machine it can reach; a machine it cannot reach shows why. `facade start --help` points there.
- The logs are `framework/logs/daemon.log` and `framework/logs/keeper.log` inside the home. Each service keeps 30 days. VS Code
  can read recent daemon log lines for diagnostics.
- `facade` and `facade machine` show their help. A command that needs arguments, run without any, shows its help on
  stderr and returns 2.
  `facade <COMMAND> --help` shows examples, arguments and options.
  `facade --version` prints the invoked program's build.
- Query results and completion receipts go to stdout. Empty-result guidance, diagnostics, warnings and progress go
  to stderr. Command failures return 1 and usage errors return 2.
