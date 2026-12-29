# Architecture

## Guide

Facade Framework manages agents in one Facade home and provides Shell and Facade API v1's MCP entry point. This page
is the map of its processes, their threads on each platform, the interfaces between them, the islands of the Rust
workspace and the rules between islands. Each island has its own page in this folder; the
[glossary](../glossary.md) defines the terms, and [overview](../spec/overview.md) says what the product is.

### Processes

```mermaid
flowchart LR
    P["facade commands"] -->|daemon protocol| D["daemon<br/>facade daemon"]
    E["VS Code extension host"] -->|daemon protocol| D
    K["keeper<br/>facade keeper"] -->|starts, watches| D
    D -->|keeper protocol, terminals| K
    K -->|parent of| C["CLIs, each in a PTY or pseudo console"]
    C -->|runs, MCP over stdio| R["relay<br/>facade-mcp"]
    R -->|relay hello, then MCP lines| D
    C -->|runs| H["facade hook …"]
    H -->|the run's session file| D
    D <-->|daemon API through SSH| S["peer machine serve"]
    S <-->|original peer frames| Q["peer daemon"]
```

Facade Framework runs at most one keeper and one daemon per Facade home. Each service holds a lock file in the home's `framework/` folder.
Shell, the VS Code extension host and the MCP relay connect to Facade Framework for their home. Its daemon forwards
requests over SSH when the target agent runs on another machine.

| Process | Program | Lives | Threads |
| --- | --- | --- | --- |
| Command | `facade <command>` | One command. It connects to the daemon and starts services when the command permits | Blocking client. A cold start can add a child reaper on macOS and Linux. Attach and the foreground SSH bridge add workers for terminal I/O and forwarding. [Startup](../../../framework/crates/facade/src/daemon_client.rs) (`reach_daemon`) · [Attach](../../../framework/crates/facade/src/attach/mod.rs) (`run`) · [SSH client bridge](../../../framework/crates/facade/src/machine/mod.rs) (`foreground`) |
| Hook | `facade hook …`, run by a CLI | One hook call. It uses the run's files and exits 0 | The command and a worker for the [bounded stdin read](../../../framework/crates/facade/src/hooks.rs) (`read_json`) |
| Keeper | `facade keeper` | While it holds a CLI or a daemon runs | One, around one `poll`, or on Windows one I/O completion port: no tokio, no locks |
| Daemon | `facade daemon` | Until 30 seconds pass with no running agent, local client, open machine session or unfinished work | A tokio runtime (below) |
| Relay | `facade-mcp`, run by a CLI or an MCP client | As long as its MCP client runs | A `poll` loop on Unix. On Windows, an I/O completion loop and a standard-input reader. Startup uses a temporary worker. |
| Editor | VS Code workspace extension host | A workspace's connection and its terminal views | The host's Node event loop and asynchronous daemon connection. [Editor entry and Attach](../../extension/spec/window.md#the-connection) |
| Remote Shell | `facade machine serve`, run by SSH | The peer stream to the remote daemon | Blocking relay with a worker for the other direction. [Remote stdio bridge](../../../framework/crates/facade/src/machine/connection.rs) (`serve_stdio`) |
| CLI | `claude`, `codex`, … | Until it ends or is stopped | The CLI's own |

**Starting.** A command connects to the daemon's socket. When nothing responds, no daemon holds the daemon lock and no
keeper runs, it selects the programs: it installs its own build into `framework/bin/` only when that build ranks
above the selected one or none is selected, and otherwise leaves the selected build in place
(`framework/crates/base/src/bootstrap/start/mod.rs` `start_keeper`). It then starts the keeper from the selected build through the launcher. The
keeper starts the daemon, and the command says `hello` until the daemon responds, within the startup budget: 75
seconds without progress and 180 seconds in all from the first claim
(`framework/crates/base/src/bootstrap/service/startup/mod.rs` `NO_PROGRESS` and `TOTAL`). A start still waiting after 10 seconds reports its current stage on standard error. A service reports
`started`, `contention` or `failed` to whoever started it, on a startup channel. The daemon accepts clients only after
it has recovered every agent it can read. Nothing runs at login.

**Programs.** `framework/bin/<build>/` holds each build's `facade` and `facade-mcp`; on Windows, `facade.exe`,
`facade-mcp.exe` and `conpty\`, the ConPTY package every Windows build ships. Two launchers, `framework/bin/facade` and
`framework/bin/facade-mcp` (with `.exe` on Windows), name the current build: symbolic links into it on macOS and Linux; on
Windows, copies of its programs, pointed at another build by renaming the one in use aside and copying the new one in,
with `framework/bin/current-build` naming the build. Runs are given launcher paths only, so a run's next hook or MCP server
is always the current build's. On macOS every keeper starts from `framework/bin/.keeper/facade`, which takes the selected
build's `facade` before a keeper starts, so that macOS remembers agents' folder access by one path (START-66).

**The keeper keeps the CLIs.** The keeper starts and supervises managed CLIs. On macOS and Linux each leads a session
and process group of its own in a PTY. On Windows each runs in a pseudo console made through ConPTY, in a job of its
own. The keeper and daemon retain native terminal copies, and the agent actor uses a copy for I/O. A replacement keeper
can adopt a live CLI and watch it exit. The [Keeper API](../spec/interfaces/keeper-api.md)
defines native custody and the platform details. A terminal outlives either service:

- When the daemon ends, the keeper starts another. The restart backoff starts at 0.5 seconds and doubles after
  repeated failures up to 30 seconds. Windows starts a verified clean takeover immediately. The new daemon takes
  the terminals back and recovers each screen from its log. [Keeper supervision](keeper.md#when-the-daemon-changes)
- When the keeper ends, the daemon keeps every terminal and starts another keeper, which takes the CLIs over.
- The daemon pings the keeper every second. A daemon silent for 15 seconds is killed and started again; a daemon
  still starting has the shared startup budget until its first ping.

**A newer build takes over.** The newer program negotiates the daemon API and offers independent daemon and keeper
version sets to `daemon.upgrade`. The running daemon requires overlap with its daemon set before install and drain.
When managed CLIs are still running, the current Keeper API version must be confirmed and present in the target
Keeper set. The old daemon installs the compatible build, points the launchers at it, drains, sends clients `closing`
and exits. With live runs, the same Keeper starts the replacement daemon and retains its CLIs and terminals. The
replacement recovers records and screens. A version refusal leaves the running build, keeper and CLIs in place.

The [daemon takeover](../spec/interfaces/daemon-api.md) and
[keeper replacement](../spec/interfaces/keeper-api.md) references define version checks and the
formal API support window for each endpoint.

**A machine connects on demand.** A reachable list, a scoped stop or a lookup by bare agent name or number can
probe saved SSH routes without waking a sleeping daemon. Only `machine add`, starting an agent on a machine and
resuming a session onto it install Facade Framework there where it is missing or upgrade it where it is older, and
only over the direct connection (`framework/crates/base/src/bootstrap/ssh/mod.rs` `bootstrap_action`;
`framework/crates/daemon/src/network/connections/wake.rs` `passing_through`). A start or resume upgrades such a
machine even when it is already connected with an older build (`framework/crates/daemon/src/network/connections/topology.rs`
`Topology::runs_older`): the installer takes over that machine's services, so its agents keep running. If the upgrade
fails, the start or resume fails with the install's error, while the open session keeps serving queries, sends and
Attach, and a later start tries again (`framework/crates/daemon/src/network/connections/saved.rs` `Saved::seen`). Every other
operation, queries, operations on a running agent, `machine rename` and the foreground `machine connect` included,
only wakes a machine with the build it has: an older build answers as it is, and a home without Facade Framework
fails and names `machine add`. A machine in between only wakes the next one.
A remote home whose build ranks above the local one is refused whatever the operation: SSH reports that the local
installation needs an upgrade (`BootstrapAction::UpgradeLocal` in `framework/crates/base/src/bootstrap/ssh/mod.rs`).
In-flight calls, foreground connects and remote Attach watches keep their routes active, including on forwarding hops.
A `send -r` that waits for its reply and a remote start that waits for its start result keep their direct sessions
active until the result arrives or the wait ends, whether the connection is one-way, saved both ways or held by
`machine connect`. A machine in between does not keep its own sessions for that wait; through it, use `machine connect`.
Notices, start results and command-line replies open their route first, as a send does, waking the machine where needed.
Without a usable route they fail once and are logged; nothing keeps or resends them.
An idle saved session closes after 10 minutes (`IDLE_DELAY` in `framework/crates/daemon/src/network/activity.rs`),
so within that time a reply from the other machine comes back even over a one-way connection; after that it needs
`machine add --bidirectional` or `machine connect`. An open session counts as work for the daemons on both ends, so
neither exits before it closes, even with no agents; their 30 idle seconds start when it closes
(`framework/crates/daemon/src/network/session.rs` `Peer::open`, work `MachineSession`). The machine table keeps the
saved settings for the next request.

### The daemon's threads

- **Runtime**: the daemon uses two Tokio workers on macOS, Linux and Windows
  (`framework/crates/daemon/src/lib.rs` `serve`). Its blocking pool has up to 64 threads, which retire after
  one second of inactivity. See [the sizing measurements](../quality/performance.md#daemon-sizing-in-004).
- **Tasks** include one actor for each managed agent with its terminal, screen, state and typist, one task that takes
  the events of each installed run, and one task for each connection, call and watch. Other tasks track Guests, results
  and long waits, remove expired data and shut down the daemon when it is idle.
- **Blocking work**: store writes, screen logs and checkpoints, state files and file preparation run on tokio's
  blocking workers, or in place on a worker that first moves its other tasks away.
- **Dedicated threads** read and write the keeper link. On Windows, the terminal I/O thread uses a completion port to
  read and write the managed agents' terminals.

The keeper's loop and its [Windows completion port](keeper.md#on-windows) are described in
[keeper](keeper.md#the-loop), and the relay's loop in [relay](relay.md#how-it-works).

### Native process and I/O parameters

Daemon runtime and SQLite sizing are shared across all three platforms. So are the keeper's crash
backoff and the relay's 100 ms to 2 s reconnect backoff. Native wait intervals below apply to the
events available on each operating system (ARCH-6).

| Area | macOS and Linux | Windows |
| --- | --- | --- |
| Keeper and process exits | A poll loop handles child signals and observes adopted exits with kqueue on macOS and pidfds on Linux. If no exit notification is available for a daemon, the keeper relies on its pings. | One IOCP loop uses process wait packets and reads up to 64 completions per turn. If it cannot arm the daemon's exit wait, the keeper relies on its pings. [Keeper supervision](keeper.md#the-daemon) |
| Terminal I/O | A nonblocking PTY uses file-descriptor readiness. Full writes retry after 5 ms. macOS retries PTY allocation once after `ENXIO` and uses `TIOCOUTQ` for unread output. Linux uses `FIONREAD`. | ConPTY requests 128 KiB for each direction and uses up to 64 KiB per I/O operation. One shared daemon IOCP thread reads up to 64 completions per wait. After a read wakes without bytes, it waits 1 ms before retrying. [Base I/O](base.md#native-io-parameters) |
| Terminal custody | The keeper passes descriptors using `SCM_RIGHTS`. Receive buffers allow 253 descriptors on Linux and 512 on macOS, according to the native limits. | The keeper duplicates native handles and puts each CLI in its own job. |
| Local transport and identity | Unix sockets report closure through readiness. macOS uses `getpeereid` and `LOCAL_PEERPID` for the peer and waits up to 1 ms per retry for its fork lock before opening a client socket. Linux uses `SO_PEERCRED`. | Named pipes use 64 KiB buffers, an account SID ACL and process and token verification. A 100 ms non-consuming probe checks closure. |
| Relay | One poll loop reads stdin and the daemon socket. Its startup worker signals through a wake pipe. | The relay waits on an IOCP. An extra thread reads inherited blocking stdin in chunks of up to 64 KiB and posts bytes or EOF. Its startup worker wakes the same IOCP. [Relay loop](relay.md#how-it-works) |
| Startup records | Shell checks the service and startup record every 100 ms during the cold-start observation phase. | Shell waits up to one second for a directory notification and up to 50 ms after a change to observe the file creation and rename together. If the notification fails, Shell uses the 100 ms interval. [Shell startup](facade.md#connections-and-installation) |
| Open-file limit | For each service the requested soft limit is 65,536, then 10,240 or 4,096 if the larger values are unavailable. | The services use native handles. |

The underlying parameters are in
[Base's platform code](../../../framework/crates/base/src/platform/) and
[service startup code](../../../framework/crates/base/src/bootstrap/service/),
[Keeper's Windows loop](../../../framework/crates/keeper/src/windows/), and
[Relay's Windows I/O](../../../framework/crates/relay/src/windows.rs).

### Interfaces between processes

| Between | Interface | Defined in |
| --- | --- | --- |
| A client and the daemon | Daemon API v1 uses one JSON-RPC 2.0 object per line on `/tmp/facade-framework-<uid>/daemon-<key>.sock` or Windows `\\.\pipe\facade-framework-daemon-<key>`. Clients negotiate `api_versions` in `hello`, then use `call`, `watch`, `unwatch` and `cancel`. The daemon sends `changed` and `closing`. | [Daemon API](../spec/interfaces/daemon-api.md) |
| The daemon and the keeper | Keeper API v1 negotiates its own version on the keeper socket. The daemon calls `agent.start`, `agent.stop`, `agent.sync` and `daemon.ping`, and the keeper reports exits with `changed`. The associated terminal is a PTY master or, on Windows, handles duplicated into the receiving process and carried in the same line. | [KEEPER](../spec/interfaces/keeper-api.md) |
| A relay and the daemon | The connection starts with `hello` using `relay:1` and then exchanges MCP lines. The daemon verifies the actor and awaits typed operations in the same process. A planned `closing` confirms receipt of completed inbox reads and terminal inputs before the daemon switches builds. | [The relay](../spec/interfaces/daemon-api.md) |
| A CLI and its relay | MCP over standard input and output, negotiated by its date-format `protocolVersion`. Facade API v1's MCP entry point supplies the instructions and catalog of eight tools. | [MCP](../spec/interfaces/mcp.md) |
| A CLI and its hooks | The CLI runs `facade hook <event> …` with its hook input. The hook saves the session the input reports in the run's session file, which the daemon follows, and prints, in the CLI's own format, the instructions the run's start wrote | [facade](facade.md), [drivers](drivers.md) |
| Two daemons | Daemon API v1 with an authenticated `machine` hello, followed by calls, watches and changes in both directions. A machine session runs over SSH to the installed `facade machine serve` and can forward traffic along a route. The API version determines compatibility. | [Machine sessions](../spec/interfaces/daemon-api.md) |
| A CLI and the daemon | What the CLI draws in its terminal, and its own reports of what it does, the Program Status Protocol (OSC 7501) | [States](../spec/interfaces/daemon-api.md) |

The protocols' types, framing and client live in [base](base.md); `framework/protocol/` is generated from them. The
relay depends on no other Facade Framework crate, so it reckons the daemon's socket path itself, by the same rule as base;
scenario tests that go through the relay keep the two the same.

From `framework/` in an isolated checkout, build the programs and run the [relay scenario](../../../framework/tests/tests/mcp_relay.rs)
with a fresh `TMPDIR`. The scenario creates its Facade home there and starts the fake CLI.

```sh
cargo build &&
  relay_test_tmp=$(mktemp -d) &&
  TMPDIR="$relay_test_tmp" cargo test -p facade-scenarios --test mcp_relay \
    a_line_of_a_mebibyte_goes_through_the_relay_each_way -- --exact
```

The scenario sends a request with a method name 1 MiB long through the relay. The daemon replies with JSON-RPC error
`-32601` and an error message longer than 1 MiB. The next `ping` on the same connection returns an empty object.

The daemon owns the store, `framework/facade.db`. The daemon process writes and migrates it. The offline machine-name
helper reads the committed local name from the existing store when the service sleeps. The home's files each have
one owner island. See the [storage format and migrations](daemon.md#storage-format-and-migrations).

### Islands

An island owns its data and offers a few clear interfaces. Each crate is an island. Its modules are child islands,
down to one file. The code outside an island's children is its layer.

[`framework/islands.json`](../../../framework/islands.json) defines the islands (ARCH-21). Each crate may depend only
on crates at lower levels, except for dependencies used only in tests.

Each entry in an island's `gives` list is a contract. It states what other islands may use the listed items for (`for`),
what the providing island guarantees (`promises`) and what happens if an operation fails (`on_error`).

The `names` object maps each receiving island to the exact list of items it uses. Each entry is a Rust path relative to
the providing crate, such as `interface::Cli`. The path must name a type, trait, function, constant or macro. A contract
cannot list a whole module.

For each type or trait listed in the island's contracts, `members` lists the functions and constants it exposes to other
islands. This includes methods. Omit public fields and enum variants.

The `shares` list identifies source files that other crates compile directly. The `words` object pairs key terms
with their exact [glossary](../glossary.md) definitions. The `rule_sections` list names the sections common to all CLI
rule files.

An island lists its child islands under `islands`. Each child must have a `does` field and may also have `never`,
`uses`, `gives`, `members` and `islands` fields. Only a crate can declare `tests_use` or `shares`.

- A child island has a boundary if it declares `uses` (even an empty list), `gives` or `islands`. To use another
  crate or an island with a boundary in another branch of the same crate, the child must declare the dependency in
  `uses`, and a contract must allow access to the names it uses. A child inherits its parent's list of names from a
  providing island unless that island lists names for the child itself. In that case, only the child's list applies. A
  child with a boundary cannot use items defined in its parent's layer or in the layer of any other ancestor.
- A child with only `does` has no boundary. Adding `never` alone does not create one. The child's code counts as part
  of its parent. Other code in the parent needs no contract to use this child. If the child depends directly or
  indirectly on the parent's layer, no sibling with a boundary can use it.
- Dependencies between siblings must not form a cycle. This rule applies whether or not the siblings have boundaries.
- If a child depends on an island outside its parent, the parent's `uses` must cover that dependency too. Listing
  an island in `uses` also covers its descendants. In a contract between crates, `names` must list items for the
  receiving crate as a whole. It cannot name individual child islands of that crate.
- Each child island has its own source file or folder. Code in an inline `mod` block counts as part of the file that
  contains it. If an island lists children, every source file in that island except its root file must belong to one
  of those children.

`ci/check_islands.py` generates the table and the lists of child islands from `framework/islands.json`.

<!-- generated: islands -->
| Level | Island | Does | Never | Uses |
| --- | --- | --- | --- | --- |
| 3 | [facade](facade.md) | Handles Shell commands and calls from CLI hooks in the `facade` program. Starts the keeper and the daemon. Acts like `kubectl` in Kubernetes. | Makes exceptions for individual CLIs or decides which agents a caller may reach. | daemon, drivers, kernel, keeper, screen, base |
| 2 | [daemon](daemon.md) | Decides who may send messages to whom, what to save, whom to notify, when messages are due and which machine runs each agent. Acts like a scheduler's brain. Its child islands follow the layered design of a Java web application. | Hard-codes CLI names or manages a CLI's process or terminal directly. | kernel, base; in tests also drivers |
| 2 | [drivers](drivers.md) | Keeps each built-in CLI's driver in its own folder. The driver consists of the CLI's rule file and any code needed to implement behavior the file cannot describe. The kernel calls that code as needed. Each driver acts like a container runtime plugin for Kubernetes. | Starts a process, touches a terminal, opens the store, or uses another CLI's driver. | kernel, base; in tests also screen |
| 1 | [kernel](kernel.md) | Starts, resumes and stops agents. Types text into their terminals, checks that messages were submitted, reads each agent's state and cleans up after each run. Acts like a scheduler's hands, carrying out its decisions. In Kubernetes terms, it combines the roles of the kubelet and the Container Runtime Interface (CRI). | Hard-codes CLI names or screen layouts, opens the daemon's store or decides who may send messages to whom. | screen, base; in tests also drivers |
| 1 | [keeper](keeper.md) | Holds CLI processes and their terminals so agents can keep running while one daemon replaces another. Acts like a containerd shim. | Interprets CLI behavior, screen contents or messages. | base |
| 0 | [base](base.md) | Provides shared data types, protocols, settings, paths, text for models and access to operating system services. Acts like `libc` plus a set of protocol definitions. | Makes policy decisions for other islands. | none |
| 0 | [screen](screen.md) | Emulates a terminal without a window. It converts CLI output into screen cells, tracks the cursor and extracts the CLI's status reports. Acts like a terminal emulation library. | Uses CLI-specific logic or performs I/O itself. | none |
| 0 | [relay](relay.md) | Forwards MCP lines between a CLI and the daemon through `facade-mcp`, even while one daemon replaces another. The relay rejects a request on its own only if another request with the same ID is still pending. Acts like a pipe. | Changes an MCP line, invents a tool result or depends on another Facade Framework crate. | none |

The [facade](facade.md) crate has these child islands:

- `facade/arguments`: Defines Shell commands and their arguments. Reports usage errors before the Shell connects to the daemon.
- `facade/help`: Provides help pages and examples for public commands.
- `facade/output`: Prints results to standard output and formats tables, agent addresses and exit information.
- `facade/errors`: Turns failures into error messages, tips and exit codes.
- `facade/daemon_client`: Connects to the daemon. Starts Facade Framework if needed and handles takeovers from older builds. Reports startup and takeover progress to the editor and installers.
- `facade/commands`: Runs agent commands and `facade status` over an existing connection and prints the results.
- `facade/attach`: Displays an agent's screen in the person's terminal. Forwards keystrokes, mouse input and terminal size changes to the agent.
- `facade/hooks`: Handles `facade hook`. Records the session a CLI reports and prints any text the CLI's driver returns. Exits with code 0 even on error (SHELL-22).
- `facade/machine`: Runs `facade machine` commands and connects machines over SSH.
- `facade/upgrade`: Runs the installer for a newer release and reports the result.

The [daemon](daemon.md) crate has these child islands:

- `daemon/access`: Handles requests from local clients, MCP relays and other machines. Checks the caller's identity, routes each request to the responsible island and returns the response. Acts like a controller in a Java web application.
  - `daemon/access/server`: Accepts connections on the daemon's socket, reads requests in order and sends responses and change notifications.
  - `daemon/access/calls`: Routes each Daemon API request from a local client or another machine to the island that handles it.
  - `daemon/access/topics`: Notifies clients of changes to the agents, machines, messages and terminals they watch.
  - `daemon/access/relays`: Identifies the run or Guest behind each MCP relay and recognizes the relay again after a new daemon takes over.
  - `daemon/access/mcp`: Defines the schemas for Facade Framework's MCP tools, checks requests and returns tool results.
- `daemon/control`: Starts, resumes, stops, renames and removes agents on this machine and on other machines. Adds Guests to the agent list and tracks each run until the daemon saves its exit. Acts like a service in a Java web application.
  - `daemon/control/start`: Assigns the new agent a number, session and name. Saves the agent record together with the first prompt, if any. Installs the run before adding the agent to the list.
  - `daemon/control/resume`: Lists sessions available to resume and resumes the selected session on the machine where it is saved.
  - `daemon/control/stop`: Accepts stop requests in order and handles up to 32 at a time, independently of the limit on starts and resumes. Removes stopped or expired agents.
  - `daemon/control/runs`: Handles events from each run, records the session and exit, and recovers runs from the previous daemon.
  - `daemon/control/guests`: Adds Guests to the agent list and removes each Guest when its connection ends.
  - `daemon/control/launch`: Prepares the CLI entry, environment, terminal size and colors for a start or resume.
  - `daemon/control/startup_slots`: Limits concurrent CLI starts and resumes. When all startup slots are in use, Shell and editor requests wait and model requests fail immediately.
  - `daemon/control/locations`: Lists available folders and worktrees, checks the folder for a new agent and creates worktrees.
- `daemon/bus`: Saves messages and delivers them in order. Writes notices for agents and tells an agent's creator if delivery of the first prompt fails. Acts like a service in a Java web application.
  - `daemon/bus/messages`: Tracks each message from the time the daemon assigns it a number until the outcome is final. Handles inbox reads.
  - `daemon/bus/delivery`: Routes messages in order to the recipient's typist, inbox or machine. Resumes pending deliveries after a restart.
  - `daemon/bus/notices`: Notifies managed agents and Guests when an agent they started is waiting, is in Error or has exited. Also reports failed deliveries and start results.
  - `daemon/bus/command_replies`: Passes the first reply back to `facade send -r` if the command is still waiting.
  - `daemon/bus/result_waits`: Prevents the local daemon from closing a connection for inactivity while either machine waits for a reply or a start result over that connection.
- `daemon/network`: Connects this machine to others. Finds local and remote agents within the caller's reach and routes each request to the machine that handles it. Acts like a service in a Java web application.
  - `daemon/network/wire`: Reads and writes requests and responses in a machine session, starting with the `hello` exchange.
  - `daemon/network/activity`: Tracks work in a machine session and sets the deadline for closing an idle connection.
  - `daemon/network/session`: Handles requests, responses and watches for the lifetime of one connection between two machines.
  - `daemon/network/ssh`: Opens SSH connections to other machines and explains any connection failures.
  - `daemon/network/connections`: Manages live connections, chooses a route to each machine, forwards requests and watches, and reopens saved connections.
  - `daemon/network/machines`: Admits other machines, assigns each an address and handles requests to list, rename or remove machines.
  - `daemon/network/directory`: Finds the local or remote agent named in a request. Asks other machines for their agent lists.
  - `daemon/network/lookup`: Matches a name, number or address only against agents within the caller's reach.
  - `daemon/network/remote_agents`: Keeps the agent list from each connected machine so clients can watch agents across all machines.
- `daemon/records`: Manages the store and the list of local agents, including their numbers and names. Tracks the work that keeps the daemon running. Acts like a repository in a Java web application.
  - `daemon/records/store`: Keeps agents, messages, machines and Guests in one SQLite database.
  - `daemon/records/lifecycle`: Tracks work in progress, determines when the daemon exits, coordinates handover to a newer daemon and maintains the daemon's log.
  - `daemon/records/agents`: Maintains the local agent list, combines each agent's record with the status of its run and assigns agent numbers and names.
  - `daemon/records/catalog`: Provides the installed CLI catalog and looks up CLIs by rule name. Installs the catalog on first use in tests.
  - `daemon/records/time_limits`: Defines request and delivery deadlines and how long the store keeps records.
- `daemon/request`: Validates request IDs, calculates the time left before a request's deadline and tracks cancellation requests.
- `daemon/errors`: Selects which error details the daemon sends to clients and other machines. Converts errors from other machines to the daemon's internal format.

The [kernel](kernel.md) crate has these child islands:

- `kernel/runtime`: Starts, resumes and stops agents. Sends input to their CLIs, displays their screens and reports events for each run. Acts like the kubelet in Kubernetes.
  - `kernel/runtime/agent`: Runs one task per agent. Each task manages the agent's terminal and screen, sends input to the CLI and determines the agent's state.
    - `kernel/runtime/agent/actor`: Processes one agent's events in order and passes information between the components that handle them.
    - `kernel/runtime/agent/enter`: Checks later screen frames to see whether the CLI accepted the text the person submitted with Enter.
    - `kernel/runtime/agent/person`: Recognizes keystrokes from an attached terminal. Can briefly delay Enter to give the CLI time to display the preceding input.
    - `kernel/runtime/agent/card`: Tracks the text the person enters in the input box so the agent's card can show the submitted line.
    - `kernel/runtime/agent/typist`: Processes typing requests and messages one at a time and records the outcome of each delivery.
    - `kernel/runtime/agent/terminal`: Reads from and writes to the terminal. Distinguishes output that was already available before a write from output that arrived later.
    - `kernel/runtime/agent/screen`: Logs screen changes to disk and replays the log to restore the agent's screen. Captures one frame for all readers and reuses it until the screen changes.
    - `kernel/runtime/agent/reading`: Reports the state of the input box to clients based on the last complete frame and subsequent edits.
    - `kernel/runtime/agent/state`: Determines the agent's state from run details, CLI reports and screen frames. Saves information that the screen alone cannot provide after recovery.
    - `kernel/runtime/agent/viewers`: Sends screen changes to viewers and a full frame to any viewer that missed output.
    - `kernel/runtime/agent/readiness`: Plans the keystrokes to set up the CLI's tools and, when allowed, to answer its startup question.
    - `kernel/runtime/agent/startup`: Limits how long a CLI or its relay may take to become ready. Checks whether the account has reached its `inotify` instance limit when a CLI misses its startup deadline on Linux.
  - `kernel/runtime/runs`: Prepares each CLI run, asks the keeper to start and stop the CLI, and cleans up after the run.
    - `kernel/runtime/runs/keeper_link`: Manages the connection to the keeper.
    - `kernel/runtime/runs/registry`: Retains a copy of each run's terminal for reconnection and keeps the first exit report until the run is released.
    - `kernel/runtime/runs/preparation`: Chooses which session to resume, builds the launch command, writes the run's files and tracks the session the CLI reports. Tracks each CLI's runs by project folder. Notifies the driver when a run starts or ends. When a run ends, it also tells the driver how many other runs of that CLI remain in the folder.
  - `kernel/runtime/events`: Sends each run's events to the daemon in order.
  - `kernel/runtime/ledger`: Defines how the typist checks for pending messages, records or undoes the start of a paste and reports each delivery's outcome to the daemon.
  - `kernel/runtime/recovery`: Restores agents from the previous daemon's records and reconnects to the runs the keeper still holds.
  - `kernel/runtime/catalog`: Provides the installed CLI catalog and looks up CLIs by rule name. Installs the catalog on first use in tests.
- `kernel/interface`: Maintains the CLI catalog, defines the rule file format and driver interface, and provides algorithms shared across CLIs. Acts like the Container Runtime Interface (CRI) in Kubernetes. `kernel/runtime` calls the interface, and each driver implements it.
  - `kernel/interface/entries`: Reads the `clis` table in `facade.json` and resolves the program, arguments and environment for a launch.
  - `kernel/interface/arguments`: Parses CLI arguments.
  - `kernel/interface/environment`: Filters inherited variables, sets up the run's environment and restores values for child runs.
  - `kernel/interface/launch`: Handles model and effort options, builds the launch command and prepares the file contents and launch notes for a start or resume. Defines the hooks a driver can use when a run starts or ends, for example to add or remove shared project entries.
  - `kernel/interface/mcp`: Provides the values a driver uses to write the MCP server entry for Facade Framework on each run.
  - `kernel/interface/tools`: Defines how a driver handles the CLI's hooks and determines whether a relay belongs to a run.
  - `kernel/interface/history`: Defines `SavedSession` and provides shared functions to match saved sessions by folder and ID, choose session titles and report errors reading session history.
  - `kernel/interface/hooks`: Reads the session reported by a standard `SessionStart` hook and saves it in the run's folder.
  - `kernel/interface/session`: Interprets session reports, maintains the run's session file and looks up saved sessions. Determines whether to continue the previous session, start a new one or refuse the resume request.
  - `kernel/interface/typing`: Encodes keys, pastes and parts of messages as terminal input.
  - `kernel/interface/input_box`: Locates the input box where text appeared and reads its contents in later frames.
  - `kernel/interface/reading`: Captures screen frames and interprets the CLI's screen and reports to determine its state and detect waits.
  - `kernel/interface/rule_text`: Locates keys in CLI rule files for error messages, reads optional fields and checks literal strings.

The [base](base.md) crate has these child islands:

- `base/protocol`: Defines the daemon and keeper APIs, the versions they support and how to read and write their messages. Provides a blocking client for the daemon. Acts like a set of interface definitions.
  - `base/protocol/api_v1`: Defines the operations, topics and frames of the daemon and keeper APIs. Negotiates the protocol version and provides a blocking client for the daemon.
  - `base/protocol/address`: Reads and writes the addresses of agents, machines and messages.
  - `base/protocol/launch`: Uses environment variables to tell the daemon which terminal colors the Shell reports and whether the run is unattended.
  - `base/protocol/key_input`: Checks key names and encodes keys as terminal input.
  - `base/protocol/stop_receipt`: Records the keeper's acceptance of a request from an agent's creator to stop that agent.
  - `base/protocol/base64`: Encodes terminal bytes as Base64 strings for JSON and decodes those strings back into bytes.
- `base/bootstrap`: Installs Facade Framework's programs, starts the keeper and the daemon, and connects to other machines over SSH. Acts like `installd` and `init` combined.
  - `base/bootstrap/start`: Starts the keeper and the daemon using the installed programs. Can switch the launchers to this build before startup if neither service is running. On Windows, it can start these services in the user's desktop session.
  - `base/bootstrap/ssh`: Builds commands to connect to another machine over SSH and install Facade Framework there. Manages the keys for these connections.
  - `base/bootstrap/installer`: Looks up releases and builds commands to run the published installer.
  - `base/bootstrap/install`: Installs each build of Facade Framework in its own folder and selects the build the launchers run.
  - `base/bootstrap/service`: Manages the keeper and daemon locks for each Facade home, starts the service processes and records each startup attempt.
- `base/settings`: Reads `facade.json` and reports any problems it finds. Creates the file from a template if it is missing.
- `base/texts`: Provides instructions and MCP tool definitions for models. Also defines messages that the daemon and the Shell share.
- `base/platform`: Provides access to files, processes, sockets, terminals and other operating system services. Identifies this build. Acts like `libc`.
  - `base/platform/terminal_lines`: Sends and receives keeper protocol lines that can carry a terminal. Sets the maximum length of a protocol line.
  - `base/platform/console`: Reads keystrokes, mouse events and window size changes from the person's terminal while it displays an agent.
  - `base/platform/clipboard`: Copies text to the clipboard on the person's computer.
  - `base/platform/terminal`: Reads from and writes to an agent's terminal.
  - `base/platform/sockets`: Provides the client and server ends of connections to the keeper and the daemon.
  - `base/platform/programs`: Locates programs, builds commands to run them and formats commands for display. Quotes arguments for POSIX shells and PowerShell and encodes PowerShell scripts.
  - `base/platform/process`: Identifies processes, reads their details, reports when they end and signals process groups.
  - `base/platform/system`: Identifies the operating system and provides access to the login environment, environment variables, resource limits and random numbers.
  - `base/platform/paths`: Locates the Facade home, its folders and the sockets for the keeper and the daemon. Encodes the path to the Facade home so it can appear on a command line without quotes.
  - `base/platform/files`: Creates private files and folders, reads small files, lists folder contents, compares paths and saves changes to disk. Opens SQLite databases in read-only mode.
  - `base/platform/jsonc`: Parses JSON with comments and optionally allows trailing commas. Reads JSON from files and merges JSON values.
  - `base/platform/jsonl`: Reads complete records from the start of a file with one JSON object per line. Can also read the final records and scan the middle of the file for the last string value of a field in records of a specified type.
  - `base/platform/log`: Writes log entries and removes entries older than 30 days from service logs.
  - `base/platform/build`: Identifies this build and determines whether one build takes over from another.
  - `base/platform/perf`: Records performance measurements in builds that enable them.
  - `base/platform/task`: Runs blocking work on the current thread.
  - `base/platform/test_points`: Lets scenario tests pause the program, record when it reaches a given point, simulate a failure or change a time limit. These controls require debug assertions.
  - `base/platform/io_thread`: Handles terminal reads and writes on Windows and reports when a process exits.
  - `base/platform/windows_token`: Identifies the Windows accounts at both ends of a connection.
- `base/model`: Defines the shared data types for agents, machines, messages, processes and terminals. Formats and parses timestamps.
  - `base/model/agent`: Defines an agent's identity, state, tools, session and launch command. Provides short descriptions of the agent's state and how its run ended.
  - `base/model/machine`: Defines a machine's identity, state and working locations. Recognizes full machine IDs. For queries across machines, it also defines how to represent each machine's result or the reason it did not respond.
  - `base/model/message`: Defines messages, delivery status and agent start results. Checks message text against the limits and describes delivery failures.
  - `base/model/error`: Defines the errors that the APIs return and the reason codes they contain.
  - `base/model/process`: Defines the identity, state and exit details of a process.
  - `base/model/terminal`: Defines terminal sizes, colors and the state of the input box. Removes control characters from text for display.
  - `base/model/time`: Formats and parses UTC timestamps.
  - `base/model/space`: Recognizes the same whitespace characters as JavaScript's `trim` so Facade Framework and the editor trim text the same way.

The [screen](screen.md) crate has these child islands:

- `screen/terminal`: Manages alacritty's grid, terminal modes and parser. Collects the replies alacritty generates for the CLI.
- `screen/units`: Splits CLI output into complete characters, escape sequences and control strings.
- `screen/sequences`: Determines how each part of the CLI's output affects the screen and whether to send it to viewers.
- `screen/program_status`: Reads the status that a CLI reports with OSC 7501.
- `screen/kept_modes`: Tracks terminal modes that alacritty keeps private so a redraw can restore them.
- `screen/mouse`: Tracks the CLI's mouse modes and encodes wheel events in the format they require.
- `screen/view`: Gives readers access to the visible cells, their styles and the cursor.
- `screen/read`: Reads text from the screen and scrollback. Joins wrapped rows into a single line.
- `screen/redraw`: Generates terminal output that reproduces the agent's screen in a viewer's terminal.
- `screen/selection`: Retains the visible rows and their styles so the person can select and copy text with the mouse.
- `screen/resize`: Resizes the screen and reflows stored scrollback rows the same way alacritty reflows its own.
- `screen/restart`: Prepares the terminal for the CLI to restart.
- `screen/scrollback`: Keeps the newest scrollback rows in alacritty and moves older ones to the store.
- `screen/store`: Stores older scrollback rows within a fixed memory budget.
- `screen/compact`: Compresses blocks of rows to a few bytes per cell and reconstructs each row exactly.
<!-- end generated: islands -->

### Rules

#### Shared native session hooks

Grok Build's shared session hook keeps CLI-specific recognition in its driver and uses Base's existing
process identity and parent-chain readers. The Shell reads the active run's committed PID and birth
through the Daemon library, then writes only the existing private session file after attribution.
The Daemon remains the sole database writer and follows that file through its normal session path.
Project preparation holds MCP and hook files separately, with the same per-file recovery records.

#### Rules between islands

1. **ARCH-1** **The coordinating island determines the order of effects.** It gives each island it calls only the
   interface needed for the operation, such as a narrow handle, a channel sender or a closure. An island may call the
   siblings listed in its `uses` field (ARCH-21). For example, when an agent starts with a first prompt,
   `daemon/control` saves the agent's record and the prompt together through `daemon/records`. It then installs the run,
   adds the agent to the list and asks `daemon/bus` to deliver the prompt.
   [Start](../../../framework/crates/daemon/src/control/start.rs) (`Control::start_in`)
2. **ARCH-2** **An island reports to its parent or to another island that uses it.** It can return a value, as when the
   kernel's `runtime` returns a stream of `Event` values to the daemon. It can send events on a channel supplied by the
   recipient. It can call a method on a trait that the recipient implements. Examples include the server's `Service`,
   the MCP server's `ActorServices`, the runtime's `Ledger` and the lifecycle's `LifecycleActivity`. It can also call a
   closure that the recipient supplies, such as the handler for requests from other machines.
3. **ARCH-3** **Every piece of data has one owner.** Fields are private. Store owns SQL, migrations and transactions on
   one connection. Each island in the daemon uses its table handle. The coordinating island decides when to publish a
   committed result. Every file and folder in the home has one owner. [Storage](daemon.md#storage-format-and-migrations)
4. **ARCH-4** **Rust visibility defines the available interface.** A parent declares its children privately. It exposes
   only the items its siblings need and uses the narrowest visibility that allows access. The base and kernel crates may
   declare public child modules. In the kernel, the `interface` and `runtime` modules may do so as well. Other crates
   use these public modules directly. In the daemon, `time_limits` is the only child module of `records` visible
   throughout the crate. Callers use the module name to refer to its items, as in `time_limits::delivery_limit()`. In
   the base crate, `lib.rs` declares some modules public and re-exports selected modules and other items from private
   modules. Other crates can refer to either kind of public module as `facade_base::<module>`. In the kernel crate,
   `lib.rs` and `interface/mod.rs` use `pub mod` to expose the modules other crates need. Neither file re-exports any
   items. `runtime/mod.rs` exposes only the items the daemon needs. It declares `ledger` as a public module and
   re-exports selected items from private modules. Other crates use each item's module path, as in
   `facade_kernel::interface::reading::read_wait`. Reviewers check that each use of a crate-visible item follows the
   parent's approved dependencies.
5. **ARCH-5** **Locks.** Only the daemon nests locks. An island may hold its own lock while calling an island it uses,
   provided it follows [the daemon's lock order](daemon.md#invariants). A function running under a lock held by another
   island must not wait for a second lock if any code can hold the second lock while waiting for the first. The keeper
   and the relay take no locks. The keeper has one thread. The relay has one steady thread on macOS and Linux and two on
   Windows, its loop and standard-input reader. A temporary worker runs startup and wakes the loop when it completes.
6. **ARCH-6** **One place for each kind of knowledge.** Base's platform and bootstrap modules, Keeper and Relay own
   OS-specific process, terminal and transport behavior. Shell's
   [repair-command formatter](../../../framework/crates/facade/src/errors.rs) (`repair_command`)
   selects the quoting syntax displayed to the person. The kernel handles shared behavior without naming individual
   CLIs. The drivers crate keeps CLI-specific behavior in each CLI's driver. No driver may use another CLI's driver.
   Base holds the text models read. Records assigns agent numbers, and Messages assigns message numbers.
7. **ARCH-7** **Errors.** An island's interface returns the protocol's error, `ErrorBody` with a `Reason`, where a
   client will see it.
8. **ARCH-8** **Machine boundaries.** Agents and messages are known by their machine ID and number, never by a
   process ID or a local path. A relay's process ID and start time only show that its connection is still the same
   live relay. A machine session uses the same operations as a local caller, with its origin and target carried by
   the protocol. Socket paths follow [Daemon API](../spec/interfaces/daemon-api.md). Connected clients, including
   VS Code, get machine and agent data through the daemon protocol. Offline Shell help uses the daemon's read-only
   local name helper; service status starts the daemon.

#### Operations that span islands

The coordinating island calls the other islands in a fixed order so that the resulting state can be recovered or
explained after an interruption.

9. **ARCH-9** **Start.** Records assigns an agent number and runs asks the Keeper to start the CLI. The daemon commits
   the launch and any first prompt together, creates the actor and establishes any prompt hold, publishes the run,
   then starts prompt delivery.
10. **ARCH-10** **Delivery.** The destination commits the inbox message before acknowledging acceptance. For managed
    terminals, Messages persists paste start before the typist writes terminal bytes. A cancellation can withdraw a
    message before paste start. A started paste continues. Settlement normally writes the outcome before
    notification. An ordinary settlement write error still reports the observed outcome. A Guest read settles only
    the messages returned with their content. A command-line result wait belongs to the originating connection. The
    assigning machine checks the replying actor against the saved recipient before handing the first linked reply to
    that wait.
11. **ARCH-11** **Session.** The daemon commits a session report before it sends the session to the agent's actor. The
    machine that holds the agent reads the session's native name or preview when the session is captured, at each
    turn end and when the agent ends, and keeps it in the agent's record; list, inspect, subscription and resume
    queries give the recorded name (DAPI-17).
12. **ARCH-12** **Screen.** The actor records output and resize in its screen log before it applies them to the
    terminal engine.
13. **ARCH-13** **Removal.** The daemon confirms the running CLI exited before it deletes the record and inbox in one
    transaction. It then publishes the removal and disposes of the actor, run, screen and run folders.
14. **ARCH-14** **Guest connection.** The daemon assigns a number and saves a Guest's identity and YOLO setting before
    listing it. Ending the connection removes the record and inbox together and settles the messages it has not
    taken.
15. **ARCH-15** **Starting a helper across machines.** The starter's machine reserves a message number for the first
    prompt's result. The running machine commits the agent, prompt and reserved number in one transaction so a retry
    finds the same receipt. A failed prompt uses the reserved number. Successful delivery clears it. Shell and VS Code
    starts have no creator inbox.
16. **ARCH-16** **Finishing a dedicated Shell Attach.** The server learns that the watched run has exited
    independently of the dedicated Shell connection's outgoing buffer. It allows a short drain for the final screen
    bytes and exit status, then closes the connection and releases its watch. Shared connections keep their
    independent watches.

#### Processes and services

17. **ARCH-17** A Facade home runs at most one keeper and one daemon; each holds its lock in the home's `framework/`
    folder.
18. **ARCH-18** The daemon serves clients only after it has recovered every agent it can read.
19. **ARCH-19** A run is only given launcher paths, never a build's program, so its next hook or MCP server is the
    current build's.
20. **ARCH-20** A terminal outlives either service: the keeper keeps it while the daemon is replaced, and the daemon
    keeps it while the keeper is replaced.

#### The definition of the islands

21. **ARCH-21** `framework/islands.json` is the sole definition of Facade Framework's islands. It defines each
    island's responsibilities and boundaries, the islands it may use, the names it makes available to each caller
    and the key terms. To change any of these, update the JSON file first. Include the corresponding code and
    documentation changes in the same commit. See
    [what `ci/check_islands.py` checks](../quality/testing.md#scripts).

### Why it works this way

- **A keeper apart from the daemon.** The keeper is small and rarely changes, so the CLIs and their terminals survive
  a daemon crash, a watchdog kill and a takeover by a newer build. The daemon, which changes often, holds everything
  else.
- **A relay that knows almost nothing.** A CLI keeps the same `facade-mcp` process across Facade Framework upgrades, so
  the relay knows only a small fixed contract and passes MCP lines through unchanged.
- **A fixed order across islands.** Committing before publishing, and logging before applying, lets a replacement
  daemon recover or explain every interrupted start, delivery, session, screen change and removal.
- **Installation only over a direct connection.** Upgrading a machine reached through another one would change a
  machine the person did not name; a machine in between only wakes the next one.

### Not done

- Nothing runs at login; services start on demand and exit when idle.
- A keeper never replaces itself in place with another build; a new keeper build runs after the old keeper exited.
- No operation other than the ones named under [Processes](#processes) installs or upgrades another machine, and
  nothing downgrades one; a newer remote build is refused.
- Notices, start results and command-line replies are not kept or resent when no route is usable.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| ARCH-1 | WHEN an operation has effects in more than one island, THE coordinating island MUST determine the order of those effects and give each island it calls only the interface needed for that operation. | `framework/crates/daemon/src/control/start.rs` `Control::start_in` | none | implemented |
| ARCH-2 | WHEN an island reports to its parent or to another island that uses it, THE reporting island MUST use a return value, a channel supplied by the recipient, a trait implemented by the recipient or a closure supplied by the recipient. | `framework/crates/kernel/src/runtime/events.rs` `Event`; `framework/crates/kernel/src/runtime/ledger.rs` `Ledger`; `framework/crates/daemon/src/access/server/mod.rs` `Service`; `framework/crates/daemon/src/records/lifecycle/mod.rs` `LifecycleActivity` | none | implemented |
| ARCH-3 | THE store MUST own all SQL, migrations and transactions on one connection, AND every file and folder in the home MUST have one owner island. | `framework/crates/daemon/src/records/store/mod.rs` `Store::open` | none | implemented |
| ARCH-4 | WHERE the parent island is not one of the five exceptions (the base crate, the kernel crate, the kernel's `interface` and `runtime` modules, and the daemon's `records` module), THE parent island MUST declare its children privately and expose only the items its siblings need, with the narrowest visibility that allows access. THE base crate's `lib.rs` MUST expose its interface through public modules and re-exports from private modules. THE kernel's `lib.rs` and `interface/mod.rs` MUST use `pub mod` to expose the modules other crates need and MUST NOT re-export any items. THE kernel's `runtime/mod.rs` MUST expose only the items the daemon needs. WHEN another crate refers to a kernel item, THE crate MUST use the item's module path. THE daemon's `records/mod.rs` MUST use `pub(crate) mod` to declare `time_limits` and MUST declare every other child module privately. | each crate's `lib.rs` and `mod.rs`; `framework/crates/base/src/lib.rs`; `framework/crates/kernel/src/lib.rs`; `framework/crates/kernel/src/interface/mod.rs`; `framework/crates/kernel/src/runtime/mod.rs`; `framework/crates/daemon/src/records/mod.rs` | none | implemented |
| ARCH-5 | WHERE locks nest, THE daemon MUST acquire them in the order listed in `daemon.md`. WHEN an island calls another island it uses, THE calling island MAY hold its own lock during the call if it follows that order. WHEN a function runs under a lock held by another island, THE function MUST NOT wait for a second lock if any code can hold the second lock while waiting for the first. THE keeper and THE relay MUST NOT take locks. | [daemon](daemon.md#invariants); `framework/crates/keeper/src/keeper/mod.rs` `Keeper::turn`; `framework/crates/relay/src/relay.rs` `run` | none | implemented |
| ARCH-6 | THE platform and bootstrap modules of base, the keeper and the relay MUST own OS-specific behavior, AND drivers MUST own CLI-specific behavior, AND a driver MUST NOT use another CLI's driver, AND the kernel MUST hold what every CLI shares without naming a CLI. | `framework/crates/base/src/platform/`; `framework/crates/base/src/bootstrap/`; `framework/crates/drivers/src/lib.rs` `catalog`; `framework/crates/kernel/src/interface/mod.rs` `Catalog::get`; `framework/crates/facade/src/errors.rs` `repair_command` | `framework/crates/drivers/tests/boundary.rs` `arch_6_shared_code_leaves_cli_choices_to_the_drivers`, `arch_6_no_driver_uses_another_cli_s_module`, `arch_6_the_kernel_and_the_daemon_name_no_cli_and_no_option_of_one`, `arch_6_only_the_kernel_and_the_drivers_read_a_cli_s_json`; `framework/crates/drivers/tests/boundary.rs` `arch_6_the_schema_has_no_field_for_one_cli_alone` | implemented |
| ARCH-7 | WHEN an island's interface fails where a client will see it, THE island MUST return the protocol's `ErrorBody` with a `Reason`. | `framework/crates/base/src/protocol/api_v1/frame.rs` `ErrorBody` | none | implemented |
| ARCH-8 | THE daemon MUST identify agents and messages by machine ID and number, never by a process ID or a local path. | `framework/crates/base/src/protocol/address/selector.rs`; `framework/crates/base/src/model/` | none | implemented |
| ARCH-9 | WHEN an agent starts, THE daemon MUST commit the launch and any first prompt together before it creates the actor, publishes the run and starts prompt delivery. | `framework/crates/daemon/src/control/start.rs` `Control::start_in` | `framework/tests/tests/prompts.rs` `start_agent_s_prompt_goes_first_without_a_success_notice`; `framework/tests/tests/reliability.rs` `a_start_whose_reply_is_lost_is_replayed_after_a_daemon_restart` | implemented |
| ARCH-10 | WHEN a message is delivered to a managed terminal, THE daemon MUST commit the inbox message before acknowledging it AND persist paste start before the typist writes terminal bytes. | `framework/crates/daemon/src/bus/delivery/mod.rs` `Bus::send`; `framework/crates/daemon/src/bus/messages/handle.rs` `DeliveryHandle::begin_paste` | `framework/tests/tests/reliability.rs` `a_cancelled_send_whose_paste_has_not_begun_is_withdrawn_and_kept_nowhere`, `a_cancelled_send_whose_paste_began_goes_on` | implemented |
| ARCH-11 | WHEN a CLI reports its session, THE daemon MUST commit the report before it sends the session to the agent's actor. | `framework/crates/daemon/src/control/runs.rs` `Control::save_session`; `framework/crates/kernel/src/runtime/mod.rs` `follow_session` | `framework/tests/tests/hooks.rs` `arch_11_a_session_reported_while_no_daemon_ran_is_recorded_before_clients_are_served` | implemented |
| ARCH-12 | WHEN output or a resize reaches an agent's screen, THE actor MUST record it in the screen log before the terminal engine applies it. | `framework/crates/kernel/src/runtime/agent/screen/` `LoggedScreen::feed` | `framework/crates/kernel/src/runtime/agent/screen/mod.rs` `a_crash_at_any_step_of_publishing_a_checkpoint_loses_nothing` | implemented |
| ARCH-13 | WHEN an agent is removed, THE daemon MUST confirm its CLI exited before it deletes the record and inbox in one transaction. | `framework/crates/daemon/src/control/stop.rs` `Control::remove` | `framework/tests/tests/agents.rs` `remove_ends_a_running_agent_first_and_removes_an_ended_one` | implemented |
| ARCH-14 | WHEN a Guest joins, THE daemon MUST save its number, identity and YOLO setting before listing it; WHEN its connection ends, THE daemon MUST remove the record and inbox together. | `framework/crates/daemon/src/control/guests/`; `framework/crates/daemon/src/records/store/guests.rs` `GuestTable::keep_guest` | `framework/tests/tests/guests.rs` `an_mcp_client_joins_as_a_member_reads_its_messages_and_leaves_with_its_relay`; `framework/crates/daemon/src/records/store/guests.rs` `a_guest_s_record_is_kept_with_its_yolo_and_deleted_with_its_inbox` | implemented |
| ARCH-15 | WHEN an agent starts a helper on another machine, THE starter's machine MUST reserve the first prompt's result number AND the running machine MUST commit the agent, prompt and reserved number in one transaction. | `framework/crates/daemon/src/records/store/messages.rs` `MessageTable::reserve_result_number`; `framework/crates/daemon/src/records/store/mod.rs` `AgentTable::insert_launch_with_prompt` | `framework/tests/tests/machines_messages.rs` `arch_15_a_remote_childs_first_prompt_result_reaches_its_creator_once` | implemented |
| ARCH-16 | WHEN the run watched by a dedicated Shell Attach exits, THE server MUST allow a short drain for the final screen bytes and exit status, then close the connection and release its watch. | `framework/crates/daemon/src/access/server/` `Service::watch_shell` | `framework/tests/tests/lifecycle.rs` `unread_dedicated_shell_attach_closes_and_allows_natural_idle_exit` | implemented |
| ARCH-17 | THE keeper and THE daemon MUST each hold their home's service lock, so a home runs at most one of each. | `framework/crates/base/src/bootstrap/service/mod.rs` `lock_home` | `framework/tests/tests/lifecycle.rs` `commands_starting_facade_together_start_one_keeper_and_one_daemon`; `framework/tests/tests/keeper.rs` `a_second_daemon_loses_the_home_lock_and_changes_nothing` | implemented |
| ARCH-18 | WHEN the daemon starts, THE daemon MUST NOT serve clients before it has recovered every agent it can read. | `framework/crates/daemon/src/control/runs.rs` `recover` | `framework/tests/tests/recovery.rs` `a_hundred_agents_are_recovered_without_a_stall_kill_and_listed_all_at_once` | implemented |
| ARCH-19 | WHEN a run is prepared, THE daemon MUST give it launcher paths only, never a build's own program. | `framework/crates/base/src/bootstrap/install/mod.rs` `launcher` | `framework/tests/tests/commands.rs` `facade_runs_from_its_build_s_folder_and_runs_name_the_launchers` | implemented |
| ARCH-20 | WHEN either service ends, THE other service MUST keep every terminal copy and hand it to the replacement. | `framework/crates/kernel/src/runtime/runs/keeper_link/mod.rs` `KeeperLink::take_back`; `framework/crates/keeper/src/requests.rs` `admit` | `framework/tests/tests/keeper.rs` `a_dead_keeper_is_replaced_and_the_daemon_keeps_every_terminal`; `framework/tests/tests/takeover.rs` `arch_20_net_39_term_8_an_attached_terminal_reconnects_through_a_takeover_and_its_keys_arrive_once` | implemented |
| ARCH-21 | `framework/islands.json` MUST be the sole definition of the islands, their responsibilities and boundaries, their permitted dependencies, the names available to each caller and the key terms. WHEN any of these definitions change, THE same commit MUST update the JSON file, the code and the documentation. | `framework/islands.json`; `ci/check_islands.py` `problems` | `ci/test_islands.py` `test_this_repository` | implemented |

### Crate index

The [island table](#islands) lists each crate's responsibilities and dependencies. In an isolated checkout, run
`cargo test --locked` from `framework/` with the arguments in the last column. See
[test isolation](engineering.md#tests).

| Crate | Public interface | Acceptance test arguments |
| --- | --- | --- |
| [`facade-base`](base.md) | [`model`, `api_v1` and platform exports](../../../framework/crates/base/src/lib.rs) (`lib.rs`) | [`-p facade-base --test protocol_files`](../../../framework/crates/base/tests/protocol_files.rs) |
| [`facade-screen`](screen.md) | [`Screen` and `ScreenView`](../../../framework/crates/screen/src/lib.rs) | `-p facade-screen --lib` |
| [`facade-kernel`](kernel.md) | [`Catalog`, `Cli`, `Registration` and `Driver`](../../../framework/crates/kernel/src/interface/mod.rs); [`Runtime` and `Agent`](../../../framework/crates/kernel/src/runtime/mod.rs) for the running agents | `-p facade-kernel`, [`-p facade-kernel --lib the_schema`](../../../framework/crates/kernel/src/interface/mod.rs), [`-p facade-kernel --test runtime`](../../../framework/crates/kernel/tests/runtime.rs) |
| [`facade-drivers`](drivers.md) | [`catalog`](../../../framework/crates/drivers/src/lib.rs), which `facade` installs as the kernel's catalog | [`-p facade-drivers --test reading`](../../../framework/crates/drivers/tests/reading.rs), [`-p facade-drivers --test input_box`](../../../framework/crates/drivers/tests/input_box.rs) |
| [`facade-keeper`](keeper.md) | [`facade_keeper::serve`](../../../framework/crates/keeper/src/lib.rs) and the independent [Keeper API](../spec/interfaces/keeper-api.md) | [`-p facade-scenarios --test keeper`](../../../framework/tests/tests/keeper.rs) (`keeper_v1_handshake_and_native_terminal_ownership`) |
| [`facade-relay`](relay.md) | [`facade-mcp`](../../../framework/crates/relay/src/main.rs) and the [relay connection](../spec/interfaces/daemon-api.md) | [`-p facade-scenarios --test mcp_relay`](../../../framework/tests/tests/mcp_relay.rs) |
| [`facade-daemon`](daemon.md) | [`serve`](../../../framework/crates/daemon/src/lib.rs) and [`saved`](../../../framework/crates/daemon/src/records/store/saved.rs), client and peer operations through the [Daemon API](../spec/interfaces/daemon-api.md) | [`-p facade-scenarios --test protocol`](../../../framework/tests/tests/protocol.rs) |
| [`facade`](facade.md) | [`facade` command dispatch](../../../framework/crates/facade/src/main.rs), including `daemon`, `keeper` and `machine serve` | [`-p facade-scenarios --test cli --test commands`](../../../framework/tests/tests/cli.rs) |

### Interfaces inside the crates

- **CLI drivers.** The Drivers catalog selects a CLI's [driver](drivers.md#a-clis-driver).
  The kernel owns the shared sequence. Each driver owns its program's configuration and stored formats.
  [Boundary test](../../../framework/crates/drivers/tests/boundary.rs) (`-p facade-drivers --test boundary`).
  It also keeps CLI names, their options and `facade_drivers` out of the kernel's and the daemon's
  code.

- **Running agents.** The daemon runs CLIs only through `facade_kernel::runtime`, whose `agent` and `runs` are private.
  It calls `Runtime` and `Agent`. In return each run reports a stream of `Events`, and the typist calls the `Ledger`
  that the daemon implements. The kernel never touches the database: an event that has to be saved carries a `Receipt`,
  and an ended run is held until the daemon signs for its exit. [Interface](kernel-runs.md#runtime) · [Who keeps
  what](daemon.md#the-listed-record).
- **Base model and v1.** Shared runtime values live in `facade_base::model`. `api_v1` owns framing, the
  daemon client and separate daemon and Keeper registries and negotiation. [Model source](../../../framework/crates/base/src/model/mod.rs) ·
  [v1 source](../../../framework/crates/base/src/protocol/api_v1/mod.rs) ·
  [Generated daemon schema](../../../framework/protocol/protocol.schema.json) ·
  [Generated Keeper schema](../../../framework/protocol/keeper.schema.json).
- **Daemon working locations.** In `daemon/control`, `Control::list_locations` lists the folders and worktrees where an
  agent can start. Before a start, the private `locations` module checks the folder with `preflight` and, if requested,
  creates a Git worktree with `locations::create_worktree`.
  [Locations](../../../framework/crates/daemon/src/control/locations/mod.rs) ·
  [Location request](../../../framework/crates/daemon/src/access/calls.rs) (`Access::location_request`) ·
  [Start preflight](../../../framework/crates/daemon/src/control/start.rs) (`Control::check_local_start`).
- **The other machine's side of a removal.** The daemon decides the order of operations for `machine.remove` when the
  caller specifies a `scope`. If there is a saved connection, the daemon uses the `RemoveOverSsh` callback passed to
  `serve` to request removal on the other machine. The `facade` crate supplies `remove_over_ssh`, which uses the Shell's
  SSH login procedure with the saved connection settings (SEC-48).
  [Interface](../../../framework/crates/daemon/src/network/machines.rs) (`RemoveOverSsh`) ·
  [Implementation](../../../framework/crates/facade/src/machine/admin.rs) (`remove_over_ssh`) ·
  [Scenario](../../../framework/tests/tests/machines_add.rs)
  (`sec_48_a_removal_with_a_scope_takes_each_side_and_says_what_became_of_it`).
- **MCP catalog and relay.** The daemon binds each shipped tool definition to a typed action. The live catalog feeds
  listing, validation, dispatch and send/read cancellation. The client controls when it exposes definitions to its
  model. `initialize` supplies the managed instructions for verified runs that use server instructions. Other
  verified runs get their managed instructions from a hook or extension and receive the Guest instructions during
  `initialize`, as do unbound connections. The daemon supplies verified actor services and shares one deadline
  across a call that requests waiting. The relay carries MCP lines.
  [Catalog](../../../framework/crates/daemon/src/access/mcp/mod.rs) (`TOOLS`) ·
  [Relay ingress](../../../framework/crates/daemon/src/access/mcp/lines.rs) (`prepare`) ·
  [Instruction selection](../../../framework/crates/daemon/src/control/start.rs) (`Control::instructions_for_current_run`) ·
  [Relay golden case](../../../framework/tests/tests/mcp.rs) (`each_tool_responds_as_recorded`).

### Thread model and call chains

See the [daemon thread model](#the-daemons-threads), the [Keeper loop](keeper.md#the-loop) and its
[Windows completion port](keeper.md#on-windows), and the [Relay loop](relay.md#invariants).
The [cross-island operation order](#operations-that-span-islands) describes the daemon's commit and effect ordering.

JSON-RPC IDs match replies and cancellation to calls on the issuing connection. Start and Send use a separate
business `request_id` for a repeat after reconnect. Agent and message identities include the machine ID.
See the [wire envelope](../spec/interfaces/daemon-api.md) and
[send receipt rules](../spec/interfaces/daemon-api.md).

To run a linked scenario by name, use `cargo test --locked -p facade-scenarios --test <target> <case> -- --exact`
from `framework/`, using the test file stem and function name. The [two-build takeover case](../../../framework/tests/tests/takeover.rs) (`a_higher_v1_build_keeps_the_process_session_and_receipt_through_takeover`)
requires `--ignored` and a separately built higher executable in `FACADE_TEST_API_V1_NEXT`.

| Chain | Owner and effect boundary | Existing scenario |
| --- | --- | --- |
| Start | Shell, VS Code or MCP invokes `agent.start`. The daemon resolves the machine scope. Keeper starts the CLI and holds its native terminal. The daemon commits the launch and any first prompt together, creates the actor and establishes any prompt hold, publishes the run, then starts prompt delivery. A foreground Shell start attaches to the exact target in the reply. [Shell call](../../../framework/crates/facade/src/commands.rs) (`start`) · [VS Code call](../../../extension/vscode/src/host/framework/agents.ts) (`FrameworkAgents::start`) · [Daemon dispatch](../../../framework/crates/daemon/src/access/calls.rs) (`Access::dispatch_api_call`) · [Commit](../../../framework/crates/daemon/src/control/start.rs) (`Control::start_in`) · [Actor and publication](../../../framework/crates/daemon/src/control/start.rs) (`Control::start_in`) | [First prompt and one result](../../../framework/tests/tests/prompts.rs) (`start_agent_s_prompt_goes_first_without_a_success_notice`) · [Repeat start](../../../framework/tests/tests/reliability.rs) (`a_start_whose_reply_is_lost_is_replayed_after_a_daemon_restart`) |
| Typed send and receipt | Typed `agent.send` goes to daemon delivery. Store keeps send routes, request receipts and inbox rows. Messages persists paste start before terminal bytes, under the same lock as withdrawal. A same-connection cancel can withdraw an unstarted paste. Its acknowledgment is separate from the send outcome. A forwarded cancel can leave the outcome unknown. Retry with the original `request_id`, arguments and destination within the documented hour. [Delivery](../../../framework/crates/daemon/src/bus/delivery/mod.rs) (`Bus::send`) · [Paste admission](../../../framework/crates/daemon/src/bus/messages/handle.rs) (`DeliveryHandle::begin_paste`) · [Forwarded cancel](../../../framework/crates/daemon/src/bus/delivery/mod.rs) (`Bus::send`) · [Message contract](../spec/interfaces/daemon-api.md) | [Cancel at paste start](../../../framework/tests/tests/reliability.rs) (`a_cancelled_send_whose_paste_has_not_begun_is_withdrawn_and_kept_nowhere`) · [Committed paste](../../../framework/tests/tests/reliability.rs) (`a_cancelled_send_whose_paste_began_goes_on`) · [Relay cancellation](../../../framework/tests/tests/mcp_relay.rs) (`mcp_15_a_send_cancelled_over_a_relay_connection_leaves_no_message`) |
| Attach, watch, resize and release | Shell or VS Code opens a v1 Attach watch. The agent actor uses the row and column minima of live viewer capacities. Resize checks ownership on the same connection. Forwarded resize also checks the holder's daemon boot ID. Unwatch or disconnect releases the watch and its capacity. [Shell Attach](../../../framework/crates/facade/src/attach/mod.rs) (`run`) · [Editor resize](../../../extension/vscode/src/host/framework/connection.ts) (`Link::startWatch`) · [Watch ownership](../../../framework/crates/daemon/src/access/server/connection.rs) (`Connection::resize_viewer`) · [Forwarded resize](../../../framework/crates/daemon/src/access/topics.rs) (`Access::resize_active_viewer`) · [Viewers](../../../framework/crates/kernel/src/runtime/agent/viewers.rs) (`Viewers::update_capacity`) | [Shared grid and owned resize](../../../framework/tests/tests/attach.rs) (`term_20_24_25_attach_views_share_the_smallest_grid_and_resize_only_owned_watches`) |
| Machine SSH and wake | Shell Add opens an authenticated session. The daemon verifies the peer and commits a saved route before publication. Daemon network owns saved-route wake and idle release. Passive probes reach awake peers. Only Add, a start on a machine and a resume onto it install Facade Framework where it is missing or upgrade it where it is older, and only over the direct connection, even when the machine is already connected with an older build; a newer remote build is refused. Every other operation only wakes a machine with the build it has: queries, operations on an agent already running there, machine rename and a foreground connect. A machine in between only wakes the next one, whatever wake it is asked for, and a machine without Facade Framework is named with what installs it. A remote Attach keeps its saved route active while its watch is open. If SSH closes during the connect handshake, the local Shell bridge half-closes the Unix socket's write side and keeps the Windows pipe reader open for the result. [Shell Add](../../../framework/crates/facade/src/machine/mod.rs) (`add`) · [Saved route](../../../framework/crates/daemon/src/network/machines.rs) (`Network::serve_machine_stream`) · [Wake and probe](../../../framework/crates/daemon/src/network/connections/wake.rs) (`Connections::open_route`) · [Native pipes](../../../framework/crates/base/src/bootstrap/ssh/mod.rs) (`ssh_pipe`) · [Local bridge](../../../framework/crates/facade/src/machine/connection.rs) (`relay_machine`) | [Passive probe](../../../framework/tests/tests/machines_sessions.rs) (`dapi_13_38_cold_roster_and_local_lists_never_use_a_saved_ssh_route`) · [Saved watch lifetime](../../../framework/tests/tests/machines_sessions.rs) (`net_1_16_a_saved_watch_keeps_ssh_open_until_detach_and_idle_dials_nothing`) |
| Daemon takeover and Keeper replacement | A common daemon API is required before install and drain. With live managed CLIs, the newer build must also support the confirmed Keeper API. A replacement daemon obtains its own terminal copy from Keeper. A replacement Keeper adopts a copy retained by the daemon. Shared admission allows a terminal only on an `agent.sync` request. The authenticated link transfers a Unix PTY descriptor or duplicates native handles into the Windows receiver. [Takeover](../../../framework/crates/daemon/src/records/lifecycle/takeover.rs) (`Lifecycle::take_over`) · [Daemon recovery](../../../framework/crates/kernel/src/runtime/runs/keeper_link/mod.rs) (`KeeperLink::take_back`) · [Keeper admission](../../../framework/crates/keeper/src/requests.rs) (`admit`) · [Native transfer](../spec/interfaces/keeper-api.md) | [Protocol refusal](../../../framework/tests/tests/takeover.rs) (`dapi_42_v1_takeover_refuses_disjoint_daemon_and_keeper_sets_before_installing`) · [Live Attach takeover](../../../framework/tests/tests/takeover.rs) (`arch_20_net_39_term_8_an_attached_terminal_reconnects_through_a_takeover_and_its_keys_arrive_once`) · [Keeper replacement](../../../framework/tests/tests/keeper.rs) (`a_dead_keeper_is_replaced_and_the_daemon_keeps_every_terminal`) · [Native custody](../../../framework/tests/tests/keeper.rs) (`keeper_v1_handshake_and_native_terminal_ownership`) |

### Invariants

- A home has at most one keeper and one daemon (ARCH-17).
- Every piece of data and every file in the home has one owner island (ARCH-3).
- Committed before published, logged before applied: ARCH-9 to ARCH-16.
- Only the direct connection installs or upgrades a machine, and only for `machine add`, a start there or a resume
  onto it; a newer remote is refused.

### Change guide

- **Adding a dependency or exposing a name to another island.** Update `framework/islands.json` first, then the
  code. Run `python3 -B ci/check_islands.py`. Add `--write` to regenerate the
  [island table and lists of child islands](#islands) before the check (ARCH-21). Use the
  [reference checks](engineering.md#reference-checks) to verify that the change follows the rules between islands. The
  Architecture and quality Reviewer checks the change.
- **A new process, thread or lock.** Update [Processes](#processes), [The daemon's threads](#the-daemons-threads) and
  the island's page; keep the keeper and relay lock-free (ARCH-5).
- **A new cross-island operation.** Give it its place in the [operation order](#operations-that-span-islands) and a
  scenario test, and add an ARCH rule.
- **Docs.** This page, the island pages, and the [Daemon API](../spec/interfaces/daemon-api.md) or
  [Keeper API](../spec/interfaces/keeper-api.md) for wire changes.

### Pitfalls

- **Two copies of one rule.** The query wake rule, kept machine names and the "unsearched machines" words were each
  written in several places and drifted; they now have one owner each (`4e9acba8c`, `87dfd88cc`).
- **Installation through a hop.** A forwarded wake did not say what it served, so a machine reached through another
  one could be installed or upgraded on that hop; `passing_through` now keeps installation to the direct
  connection (`6f5b121e8`).
- **Sessions that closed too soon.** Saved SSH sessions closed after 30 idle seconds, so a late reply over a one-way
  connection was lost; they now stay for 10 minutes (`228273a5a`), and an open session keeps the daemons on both ends
  running until it closes (`0c954b4e7`).
- **A start that ran on an older build.** A start or resume onto a machine already connected with an older build ran
  on that build (`46bf81a6b`); later, one waiting behind a query's connection, or whose upgrade failed, still could.
  Both now upgrade or fail with the install's error (`0edc59821`).

### Inconsistencies and open questions

- **Rules without an automated check.** ARCH-1 to ARCH-8 are checked by review with the commands in
  [engineering](engineering.md#islands); no test or CI job runs them. Options: run those commands in CI, or keep them
  as review checks.
