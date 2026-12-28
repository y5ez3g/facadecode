# Daemon

## Guide

The daemon manages one Facade home's agents. It serves the shell, the editor, MCP relays and other
machines. The crate is `facade-daemon` in `framework/crates/daemon/`. The command `facade daemon` runs its
public `serve()` entry point.

This page covers the daemon, its store and its interfaces. The [daemon modules page](daemon-modules.md) describes the
parts of each [child island](#children). The [kernel](kernel.md) runs the agents: the daemon decides which start, stop
and resume and who may reach them, and asks the kernel's
[`runtime`](kernel-runs.md#runtime) for the rest.

```mermaid
flowchart LR
    SH["Shell"] -->|Daemon API v1| AC["access"]
    VS["VS Code"] -->|Daemon API v1| AC
    RL["relay"] -->|relay:1, MCP lines| AC
    AC --> CO["control"] --> BU["bus"] --> NW["network"] --> RC["records"]
    RC --> ST["framework/facade.db"]
    PD["peer daemons"] <-->|machine sessions over SSH| NW
    NW -->|requests for this machine| AC
    CO -->|Runtime, Agent| RT["kernel: runtime"]
    RT -->|Events| CO
    RT -->|Ledger| BU
    RT <-->|Keeper API v1| K["keeper"]
```

### What it owns

- The local agent list, indexed by the running machine's agent number, with each agent's [record and accepted
  stop](#the-listed-record). A client can follow records from the local daemon and reachable peers in one subscription.
- `framework/facade.db`, including the record and message counters, run identity, launch options, creation
  source, Guest snapshots, saved SSH arguments and remembered routes. Earlier window and membership
  records stay in the store. The extension owns current workspace membership and Pins.
- The transactions that commit a start with its prompt, record a run's exit with its local creator
  notice, settle a message, and remove an agent with its inbox. A record removal keeps the reason
  needed to distinguish expiry from explicit removal.
- The target and checked reply reference for a send with an internal request ID. The origin
  recovers both after a restart. The recipient looks for the original receipt before it checks
  whether a new message can be sent.

### Boundaries

- The extension owns current workspace membership and Pins; the store keeps only the earlier window and membership
  records.
- The keeper owns the CLI processes; the daemon holds a copy of each terminal and asks the keeper to start, stop and
  sync runs, all through the kernel's `runtime`. Runs, terminals, screens, typing, an agent's state and the run folders
  are the kernel's.
- [Drivers](drivers.md) interprets each CLI; the daemon never names a CLI outside the texts a model reads.
- The daemon reads settings through [Base](base.md), which atomically creates the template if `facade.json`
  is missing (SET-2).
- Only the daemon writes and prunes `framework/logs/daemon.log` and writes and migrates `framework/facade.db`.
- Each island receives its dependencies at construction and reports back through return values, events, traits or
  closures, as required by the [rules between islands](architecture.md#rules-between-islands).

### Who it talks to

| Who | How | Where it is defined |
| --- | --- | --- |
| Shell, VS Code and other API clients | Daemon API v1 on the daemon socket | [Daemon API](../spec/interfaces/daemon-api.md), [server](daemon-modules.md#server) |
| MCP relays | The `relay:1` hello, then MCP lines | [mcp](daemon-modules.md#mcp), [relay](relay.md) |
| Peer daemons | Machine sessions over SSH, forwarding along routes | [network](daemon-modules.md#network) |
| The kernel | `facade_kernel::runtime`: it calls `Runtime` and `Agent`, takes each run's `Events`, and answers the typist's `Ledger` calls | [runtime](kernel-runs.md#runtime) |
| The keeper | Keeper API v1 on the keeper socket, with terminal copies, through the kernel | [kernel: runs](kernel-runs.md), [Keeper API](../spec/interfaces/keeper-api.md) |
| The `facade` program | `serve()`, `saved::machine_name()` and `saved::run_process()` | [Interface](#interface) |

#### Depends on

- [Base](base.md) for protocol types and framing, addresses, paths, settings, process identity,
  file permissions, service locks, the login shell and the files it reads, and the instructions
  given to models.
- The [kernel](kernel.md) for the running agents and their runs, launches and the CLI's saved sessions. The kernel
  returns the last lines of an agent's screen in the [screen](screen.md) crate's `LastLines` type. The daemon reads the
  fields of that type without depending directly on the crate. The `facade` program installs the catalog of
  [Drivers](drivers.md), and the daemon reaches it through the kernel. Only the daemon's tests depend directly on the
  drivers crate.

### Children

The daemon has five child islands. Each is a private module with its own folder under `framework/crates/daemon/src/`.
The [island index](architecture.md#islands) describes each child's responsibilities. `lib.rs` initializes them in
dependency order, starting with `records` and ending with `access`.

| Child | Related sections |
| --- | --- |
| `access` | [server](daemon-modules.md#server), [mcp](daemon-modules.md#mcp), [native relay bindings](daemon-modules.md#native-relay-bindings) |
| `control` | [locations](daemon-modules.md#locations), [guests](daemon-modules.md#guests) |
| `bus` | [messages](daemon-modules.md#messages) |
| `network` | [network](daemon-modules.md#network), [agent lookup](daemon-modules.md#agents-and-lookup) |
| `records` | [the list of agents](daemon-modules.md#agents-and-lookup), [lifecycle](daemon-modules.md#lifecycle), [storage format and migrations](#storage-format-and-migrations) |

### How it works

| File | Responsibility |
|---|---|
| `records/api.rs` | Projects typed API v1 values around the daemon's existing records and errors. |
| `lib.rs` | Starts the daemon for this Facade home, schedules hourly cleanup and serves clients. |
| `access/mod.rs` | Implements the server's `Service` trait. Handles `hello` requests, counts connections as work and dispatches calls, watches and relay requests. |
| `records/agents.rs` | Maintains the list of local agents and their numbers and names. Combines each agent's record and any accepted stop request with the status of its run and publishes the result. See [the listed record](#the-listed-record). |
| `records/store/` | Owns SQLite schema, migrations, table handles and transactions. `saved.rs` lets programs read the store without starting the daemon. The daemon publishes saved connections after the store commits. |
| `control/mod.rs` | Renames agents and reports agent and run activity to the daemon's lifecycle manager. |
| `control/start.rs` | Starts agents and supplies each run's environment and instructions. Takes the launch context off the caller's environment and uses launch colors from Shell and managed MCP starts. |
| `control/stop.rs` | Accepts stops, for one agent or a batch across machines, carries them out in admission order and answers everyone who waits for one. Removes agents on request and removes ended agents when their records expire. |
| `control/resume.rs` | Finds ended agents and saved sessions, routes resume requests and resumes the selected agent or session. A local listing reads this machine and the supplied folder. A saved candidate carries an eight-character selector if it uniquely matches across the folder's saved sessions, including hidden ones, or the full ID. The listing indexes those prefixes once and treats CLI aliases of the same rule and ID as one session (START-49). A session an agent's record holds is that agent's in the listing and in a resume by session selector. A named Shell listing reads managed Agents on the selected machine. An ended agent's row takes its native name or preview from the agent's record, which the holder writes using the recorded session ID and launch choices when the session is captured, at each turn end and when the agent ends (DAPI-17, DAPI-22). A resume finds a saved session even when its CLI's program does not start on this machine, so its start says why; the listing offers only sessions whose program starts. A resume from another machine, or one with no environment of its own, takes this machine's login environment and says so to the start, as a start does. |
| `bus/mod.rs`, `bus/delivery/mod.rs`, `bus/command_replies.rs` | Deliver messages, initial prompts and command-line replies, and take up the messages that the daemon before this one left pending. A send keeps its typed target and reply reference through routing and replays receipts by request ID. The daemon serving a command-line request owns its in-memory reply waiter. |
| `control/guests/presence.rs` | Lists new and returning Guests and removes their records and inboxes when they leave. |
| `access/topics.rs`, `network/remote_agents.rs` | Maintain subscriptions, terminal viewers and each reachable peer's roster contribution. `access/topics.rs` validates an editor's terminal colors. |
| `network/machines.rs`, `network/directory.rs` | Authorize and register machine streams, track routes and resolve requests to stable targets. |
| `access/relays/mod.rs`, `access/calls.rs` | Establish relay actors and serve both local and forwarded operations. |
| `control/runs.rs` | Gives the kernel the agent records to bring back, saves what the kernel finds that they do not say, and lists the agents. Tracks each run, saves its session and exit, and looks up the session name. |
| `control/launch/mod.rs`, `control/launch/login_inventory.rs` | Resolve launch environment and settings, and pick the CLI entry of a start or resume. `cli.list` checks current settings and files with the same resolver as start and shares Unix login defaults across lookups. Start and resume resolve their launch context separately. Both call `ProgramRequest::command` to find the program and choose the command to start it. If the program is missing from a login shell's `PATH`, the error includes a hint naming the file that shell reads. `Runtime::resolve` checks the CLI's version using the chosen command. When a start waits for a startup slot, the daemon keeps the command it chose before waiting. If it creates a worktree for the start, it looks up the command again in that worktree. |
| `bus/notices.rs` | Writes and delivers what Facade Framework itself tells an agent or a Guest, including across machines: a managed run's lasting trouble or its end to its live agent creator, a failed send to its sender, and a start's result. |

#### The listed record

A client sees one record for each agent, and two owners supply it. `records/agents.rs` joins them each time it is asked, so
neither keeps a copy of the other's part.

| Kept by the daemon | Kept by the kernel |
| --- | --- |
| The agent's name, CLI, folder, creator, root and YOLO, and whether it is a Guest | Its installed run, process, exit and size |
| The accepted stop of its run | Its session, state, last submission, tools and title |
| Its messages, as the `Ledger` their typist calls | Its terminal, screen, typing and viewers |
| `framework/facade.db` | `framework/screens/` and `framework/runs/` |

- The daemon reads the status and publishes the joined record while it holds that record's lock. An older status
  therefore never follows a newer one on the `agents` topic, and a run whose stop was accepted shows as ended until the
  stop settles (DAPI-13, DAPI-19). Nothing is published of an agent after its removal.
- A Guest has a record and nothing in the kernel. What is asked of its terminal is refused.
- One task takes the events of each installed run in order. `StatusChanged` publishes the record. A session and an exit
  are each saved in a task of their own, so that changes go out meanwhile.
- The daemon signs an event's receipt once the store has committed it. The kernel holds an ended run until its exit is
  signed. If the store refuses the exit, the daemon tries again after 0.5 seconds, doubling up to 30 seconds, and does
  not exit meanwhile (LIFE-14).

#### Recovery and notices

The daemon holds the service lock while it recovers. It reconnects to the keeper, opens and migrates SQLite, has the
kernel rebuild the agents and screens, restores Guests and pending deliveries, and serves the socket once recovery is
complete. The hourly sweep removes expired ended records and their inboxes, expires old messages and receipts, and
prunes the daemon log.

A managed agent with an agent creator earns one notice after the serving daemon observes a continuous
30-second wait for permission, an answer or login, or a continuous 30-second error. A replacement daemon
starts a fresh observation interval. A natural exit, a crash or a stop from another caller earns a notice
for the live creator. The exit and the local inbox notice commit together. A failed first prompt that
reports the exit writes the same exit with its reserved result. When recovery first discovers an exit,
it settles any first prompt and uses the same exit transaction. Recovery uses the Keeper's receipt
for that process or an older Keeper's saved acknowledgement to attribute a stop to the creator. An
exit without that evidence earns the usual notice. A Guest receives its notices through `read_messages`.

## Reference

### Interface

- [Daemon operations and topics](../spec/interfaces/daemon-api.md) use JSON-RPC API v1. Each
  connection negotiates its supported version and gets the operation and topic directory for its
  client kind. MCP calls use a typed asynchronous dispatch with the same operation registry and
  the actor proved by the relay connection. The caller's permissions come from the installed run
  record verified for that call. For a native relay without a run credential, every managed request
  checks the process chain and the session evidence again. Another session on the same
  connection cannot borrow or replace that connection's managed actor. Initialization, the catalog
  and valid tool calls share that binding. A matching native host with incomplete session evidence
  can load the catalog and cannot register as a Guest. When a relay first connects without a credential and its process
  ancestry matches no listed run, the daemon checks whether the keeper is an ancestor of the relay. If so, or if the
  daemon cannot tell, it waits up to 10 seconds in total for the runs already starting, then checks the list exactly
  once more. It waits at most once per connection (START-4). A native relay reconnecting to the same
  daemon needs its in-memory binding and renewed proof. A new daemon refuses a reconnect without
  the original binding. Each open request reserves its ID until its response task ends.
- The MCP envelope formats recognized missing-program login-shell advice on its cloned error only
  (MCP-6). The existing reason, structured hint and full message suffix must agree before the message
  and `login_shell` detail both use direct advice. It preserves the configuration and availability
  facts and reads no shell or files; unmatched text and the daemon API remain unchanged.
- The daemon uses two Tokio workers for asynchronous work on all platforms. Its blocking pool
  has up to 64 threads and returns idle threads after one second.
- The daemon's SQLite connection uses WAL, full synchronization and a shared 2,000 KiB page-cache
  target on every platform. SQLite allocates the cache as the connection uses pages.
- A terminal can request takeover by a newer build. The daemon checks the target daemon's
  supported API separately from the version negotiated with the keeper holding its CLIs.
  A compatible takeover hands each PTY back to the new daemon through `agent.sync`.
  Recovery reads the original SQLite counters and screen records before it accepts business calls.
  A keeper protocol refusal of a local terminal's takeover names the live managed agents holding
  that keeper, with their stable references and labels.
- A machine hello or a foreground `machine.connect` transfers its flushed connection to the network
  session. Authentication, probe, installation when needed and serve use that same SSH session.
  Shell installs only for an Add; a temporary Connect serves the build the other machine has.
  A saved connect verifies any explicit or inferred expected machine ID during the handshake.
  An ordinary v1 Terminal save can update settings for the ID learned on that authenticated
  session. The daemon commits the saved arguments, destination, remote home and machine name
  before publishing the route. The `connected` notification carries the peer's SSH cleanup
  observation when its admitted hello reported one.
- A guarded `machine.remove` uses the supplied full machine ID as the store key under the machine
  mutation lock. It returns the full normalized transport from the deleted row. An absent saved
  route gives not-found for that ID. Requests without a guard use the published machine selector.
- For a `machine.remove` request with a `scope`, the daemon first checks for a saved SSH connection. If one exists, it
  requests removal on the other machine by calling the function passed to `serve()` without holding the mutation lock.
  It then performs the local removal as described above. Once removal begins, it continues even if the caller
  disconnects (SEC-36, SEC-37). With `bidirectional`, a full ID that no machine here has still gets its key lines
  revoked.
- The daemon reads the persisted Facade home and follows the [daemon API compatibility policy](../spec/interfaces/daemon-api.md).
- The person's diagnostics read up to 200 lines of `framework/logs/daemon.log`, with the home written
  as `~`. Only the daemon writes and prunes this log.
- The `saved` module reads the store without starting the daemon. If a passive probe finds the daemon asleep, the Shell
  can call `saved::machine_name()` to read the committed name of the local machine. Grok Build's shared session hook
  calls `saved::run_process(agent, rule_name)` to get the process identity for the agent's current run (LIFE-48). A
  read-only connection uses a retained WAL and SQLite's shared memory. A checkpointed database is opened as immutable.

### Invariants

- The daemon acquires nested locks in the following order (ARCH-5). The same order applies to locks
  acquired by callbacks.
  1. Locks the daemon may hold while waiting for other work to finish. The daemon uses these locks
     when changing an agent's run, updating saved machine records or the local machine's name,
     saving an outgoing message, admitting a relay, adding its Guest, handing over to a new daemon
     or handling a relay call. An operation holds at most one of these locks at a time, with two
     exceptions. During relay admission, the connection lock comes before the authentication lock,
     which comes before the lock for adding a Guest. During handover, the daemon acquires the
     handover lock before waiting for relay calls to release their permits.
  2. The lock on the table of starts in progress.
  3. The delivery lock, which protects open deliveries. An inbox read holds this lock while it
     rechecks the reader's identity. That check can acquire the locks on the agent list and the
     Guest list.
  4. The lock on the agent list.
  5. At most one other daemon lock, such as the lock on an agent's record, the Guest list, the
     reserved names or the store's connection. The network is the only exception at this level. It
     can nest the locks on the machine table, a session, the session's activity and the count of
     work in progress, in that order.
- The kernel's locks come last. While holding the lock on an agent's record, the daemon may acquire
  a kernel lock only to read the status of that agent's run. The kernel holds no locks when it calls
  `Ledger`.
- An addressed Agent is a stable machine ID and agent ID. The daemon projects a copyable `aN@machine`
  from the same rules it uses to match an address. Bare numbers and names search machines that are
  already connected. A named operation that needs to start or use an Agent can follow a saved route and
  wake the target. Reachable `list` and scoped `stop` wait for parallel no-start probes and collect each
  machine's result. A person's reachable resume and `status`, and a model's `list_agents`, wake each
  machine in parallel instead; the editor's queries still probe. `Query::wakes` states which queries
  wake, in one place. A query that names a machine, `list --machine` or `resume --machine`, wakes it the
  same way. Callers of `Network::open_route` specify what the daemon may do on the target machine.
  Starts, resumes and the query before a resume use `WakeOrInstall`. Over a direct connection, this
  lets the daemon install Facade Framework or upgrade an older build, even if the machine is already
  connected. Other queries, operations on the machine's agents and requests to rename the machine use
  `WakeOnly`, which can start the installed build. A start whose deadline has passed only reads its
  receipt there and only wakes the machine (`forward_start_receipt`). An omitted resume scope selects
  the local machine. Remote stops in those scopes use exact references on live routes. The machine
  table, local scopes and local removal send no SSH.
- The source establishes the caller. The running machine checks the caller's creation-tree root,
  YOLO and the operation's requirements. A stop, input or Attach uses a running managed agent.
  The screen reader can also read the last screen of an ended agent.
- A start on a peer loads that peer's login environment and resolves its CLI and directory there.
  A worktree starts from the selected checkout's HEAD. The start checks its requirements
  before creating the branch or CLI process. An existing Agent resumes from its stored directory, CLI arguments,
  model and effort. During upgrade, a record without launch options takes the selected CLI's
  configured model and effort once and keeps an empty list of CLI arguments.
- When a CLI rule requires a saved conversation, the holder checks the recorded session ID in the
  CLI's native history using the effective launch environment and working folder. The daemon checks
  ended managed Resume candidates, even without labels, and the kernel an exact or named resume
  before it composes the run. A saved conversation may have no title.
- A resume waits until the agent's last run is over and only then reads the agent's record. It
  passes the kernel the recorded session and the command line of the last run, and the kernel decides
  which session the new run continues (LIFE-24, LIFE-25).
- A launch holds a startup slot from admission until its agent's actor settles startup (START-63). The daemon passes the
  slot in with the `LaunchRequest`, and the actor drops it. People queue on the machine where the CLI will run. A model
  gets a full-capacity refusal before worktree or launch preparation. Recovery counts the launches it takes back.
- Each holder queues stop requests in memory and dispatches them in admission order. Stops use their
  own pool of 32 slots (LIFE-12). Starts and resumes share a separate pool (START-63). A stop owns
  its run generation and its slot through exit or failure. The Shell and MCP can act on the complete
  admission result while the holder continues the stop. The `agents` watch shows the run ended by the stop at once, so the editor closes its card
  and tab; the editor's list and inspection keep the actual run state for Pins (DAPI-13). Its explicit
  Stop Agent command waits for the final response. On window close it waits within the host's shared
  shutdown allowance for the complete admission result, final result or refusal for the same request
  ([WIN-21](../../extension/spec/window.md#rules)).
- A start writes the record and any initial prompt before the run becomes available. It reserves
  the prompt result's number on its creator's machine. That machine accepts a result while the
  creator is present. Shell and editor launches have no Agent to receive such a result.
- The launch transaction and a resumed run's commit save the displayed executable and arguments
  formatted by the running machine. Runs redacts the injected credential before the display
  text goes to the store or actor. Inspection reads this value from the same run as its screen
  facts. Inspection gives every caller the native session name or preview the agent's record holds (DAPI-17).
  A recovered keeper run with no committed launch has no displayed command.
- Session-name reads reuse the session capture, agent updates and exit events. The first recorded submission and
  each transition to Error can fill a missing name. A changed session clears its previous name in the same write,
  and a read can only update the session it read (DAPI-17).
- A start or resume takes the private launch context off its caller's environment. Shell supplies
  the terminal colors it sampled. A managed MCP start samples the caller's terminal colors through
  actor inspection. Launch colors reach the agent's screen before it reads the run's first output.
  A forwarded launch's environment carries the launch context and the Shell's explicit detached
  launch choice. The daemon uses that choice and the caller kind to select the unattended startup
  policy. The daemon keeps terminal
  colors in memory. A new agent without launch colors, including one started by a Guest, uses its
  CLI's default theme. A resume with launch colors replaces all terminal colors. A resume without
  them keeps the agent's terminal colors, including any colors supplied by an editor.
- On Windows a stop releases the actor's copy of the pseudo console's signal pipe, then the
  keeper link's copy, before it asks the keeper to stop. Batch stop uses that same path and reports
  each selected Agent's outcome. Scope stops report connected Guests as skipped.
- The service opens after recovery has listed the readable agents. Thirty consecutive idle seconds
  allow it to exit. A running Agent, a connected Guest, an ordinary client, an open machine session
  or current work keeps it active. Foreground SSH, in-flight calls, live terminal watches and
  machine table sync count as machine work.

### Storage format and migrations

#### Current design

During recovery, the daemon holds the home's service lock and opens `$FACADE_HOME/framework/facade.db`.
It owns one mutex-protected SQLite write connection in WAL mode with `synchronous=FULL`. Table
handles share that connection. The functions in `saved` open a separate read-only
connection. [Store::open](../../../framework/crates/daemon/src/records/store/mod.rs) ·
[Reads without the daemon](../../../framework/crates/daemon/src/records/store/saved.rs) (`machine_name`, `run_process`)

| Tables and keys | What they keep |
|---|---|
| `machine` singleton, `numbers` and `message_numbers` counters | The local machine UUID and name, and the next Agent and message numbers. Counters only advance. A machine UUID and local `aN` or `mN` identify the record across homes. A new store seeds the Agent counter above IDs held by the keeper. [Identity SQL](../../../framework/crates/daemon/src/records/store/mod.rs) (`SCHEMA`) · [Initialization](../../../framework/crates/daemon/src/records/store/mod.rs) (`initialize`) |
| `agents`, `guests` and `agent_removals` by `agent_id` | Managed run and launch facts, session, the session's native name (nullable, DAPI-17) and creation-tree scope. A start receipt within its retention hour matches the request ID, starter machine and creator. Guest rows keep the relay process, when the Guest joined and its YOLO. Removal rows distinguish expiry from explicit removal. [Agent SQL](../../../framework/crates/daemon/src/records/store/mod.rs) (`SCHEMA`) · [Start receipt](../../../framework/crates/daemon/src/records/store/mod.rs) (`Store::find_start`) · [Guest SQL and saved YOLO](../../../framework/crates/daemon/src/records/store/guests.rs) (`GuestTable::keep_guest`) · [Removal SQL](../../../framework/crates/daemon/src/records/store/mod.rs) (`Store::delete`) |
| `saved_connections`, `known_machines` and `remembered_routes` by `machine_id` | SSH destination, optional remote Facade home, normalized argument vector and learned SSH reader, last advertised name and contact time, and remembered hop IDs. Old SSH rows without arguments read as a one-element vector containing the destination. Reachability comes from the live network and query results. [Machine SQL and readers](../../../framework/crates/daemon/src/records/store/machines.rs) (`add_tables`, `remember_ssh_reader`) |
| `messages` by number, `send_routes` by `(sender, request_id, target)` | Messages keep inbox, delivery, paste and result facts, including the reply marker on an original command-line request. A repeat send matches the sender and its machine, recipient and request ID within an hour. The origin keeps its resolved recipient and checked reply for that window plus the maximum send budget. Withdrawals, eligible removed-inbox receipts and confirmed command-line reply receipts are private. [Message and route SQL](../../../framework/crates/daemon/src/records/store/messages.rs) · [Cutoffs](../../../framework/crates/daemon/src/records/time_limits.rs) |

The persisted launch choices are encoded in `agents.launch_options`. Run authentication keeps the process birth and
the credential digest, and relay authentication checks them. Every run also records `run_auth_version` 3, which 0.1.0
and 0.1.1 check.
[Launch and authentication fields](../../../framework/crates/daemon/src/records/store/mod.rs) (`SCHEMA`) ·
[Relay authentication](../../../framework/crates/daemon/src/access/relays/mod.rs) (`Access::relay_run`)

The extension keeps current members, hidden members and Pins in
`$FACADE_HOME/extension/workspaces/<key>/orchestrator-workspace.json`. SQLite preserves the earlier
window descriptions in `windows` by logical window ID, and the `legacy_machines` import snapshot.
`agent_windows` stays empty, because 0.1.0 and 0.1.1 read it with every agent record. SQLite also retains
the older `integration_files` table keyed by `(cli, file)`. The prior workspace import used
`legacy_machines`. The current code still creates and populates that table during old-format
migration, including fresh initialization, and has no production reader for it.
[Workspace file](../../../extension/vscode/src/host/framework/workspace.ts) (`openFrameworkWorkspace`) ·
[Workspace path](../../../extension/vscode/src/record/workspace.ts) (`workspaceRecord`) ·
[Roster v1 reader and invalid format refusal](../../../extension/vscode/src/host/framework/workspace.ts) (`readRoster`) ·
[Window SQL](../../../framework/crates/daemon/src/records/store/windows.rs) (`add_table`) ·
[Legacy machine snapshot](../../../framework/crates/daemon/src/records/store/machines.rs) (`add_tables`) ·
[Integration file SQL](../../../framework/crates/daemon/src/records/store/integrations.rs) (`add_table`)

The [agent screen](kernel-agent.md#screen) and [state](kernel-agent.md#state) own their durable files. The [screen log
reader](../../../framework/crates/kernel/src/runtime/agent/screen/codec.rs) (`LogReader`) accepts the plain header and
the header requiring the same generation's checkpoint. Recovery can [fall back to the preceding
generation](../../../framework/crates/kernel/src/runtime/agent/screen/mod.rs)
(`a_crash_at_any_step_of_publishing_a_checkpoint_loses_nothing`). The [Keeper](../spec/interfaces/keeper-api.md) and
daemon hold live native resources during execution and recovery. They exchange native copies on authenticated links.

An Agent takes its number before launch. Its record and initial prompt commit before publication.
An ordinary message takes its number in its insert transaction. A cross-machine start can reserve
a result number at the origin before sending the start. Prompt settlement can write its owed result
in the same transaction. Agent and Guest deletion pair the record and inbox writes. A managed
Agent's removal commits before its roster change. Saved SSH changes commit before the daemon updates
the live route. [Start transaction](../../../framework/crates/daemon/src/records/store/mod.rs) (`Store::insert_launch_with_prompt`) ·
[Message insertion](../../../framework/crates/daemon/src/records/store/messages.rs) (`MessageTable::insert_message`) and
[result reservation](../../../framework/crates/daemon/src/records/store/messages.rs) (`MessageTable::reserve_result_number`) ·
[Message settlement](../../../framework/crates/daemon/src/records/store/messages.rs) (`MessageTable::settle_messages`) ·
[Managed removal](../../../framework/crates/daemon/src/control/stop.rs) (`Control::remove`) ·
[Saved SSH admission](../../../framework/crates/daemon/src/network/machines.rs) (`Network::serve_machine_stream`)

#### Opening and upgrading a store

The current database schema is `user_version = 10`. SQLite reserves this number for the application.
The daemon and Keeper negotiate their API versions independently.

Fresh stores initialize in their own transaction. The open path first refuses a nonempty development
schema missing `saved_connections` before normal WAL setup. It disables checkpoint-on-close for that
connection to preserve the existing database and WAL.

The daemon migrates stores with a schema version below 10 in a single transaction. For a version below 3, the daemon
first snapshots known machine names, adds normalized SSH arguments and last-seen timestamps, and creates the
remembered-route and send-route tables and private receipt field. It adds Guest YOLO at version 0. Below 2 it adds the
message withdrawal field and replaces the request index. Then it adds the agent start, launch, authentication and
removal fields. For agents missing launch choices it snapshots configured model and effort where available, with empty
original arguments.

Below 4 it adds nullable `agents.launch_command`. Below 5 it adds `messages.command_line_reply` with
default false. Below 6 it adds `messages.notify_failure` with default false. Below 7 it adds nullable
`agents.creator_stop`, `messages.paste_header` and `messages.paste_draft`. `creator_stop` stays empty,
because the Keeper records a creator's stop in the run folder (KAPI-9). When recovery adopts an
uncommitted resume, it saves the Keeper's process ID and birth together so a later recovery can
match that run's stop receipt. Relay credentials continue to require their own evidence.
Version 6 reads and writes its known columns and can reopen a stopped version 7 home. It uses
version 6 notice behavior.

Below 8 the migration adds nullable `saved_connections.remote_reader`. The daemon writes the reader
of an admitted saved SSH session and consults it as a hint on the next dial. A null value leaves reader
discovery to that dial. Facade Framework 0.0.1 and 0.0.2 skip migration when `user_version` is at or
above their own version and use named route columns, so they can reopen a stopped version 8 home.
(NET-54, STORE-3, STORE-4, STORE-15)

Below 9 the migration creates `native_relay_bindings`. A schema 8 home with a CLI still held by the
keeper also records the process birth of the migrating daemon. This cutoff is kept with its process scope
so a relay can still prove its original run if the first new daemon dies before that relay reconnects.
The current daemon checks that the prior run record and the keeper agree before indexing it for that proof.
(SEC-25, STORE-4)

For schema versions below 10, the migration adds the nullable `messages.seen` column. The daemon leaves this column
`NULL` for new delivery failures and still displays values saved by earlier versions. Facade Framework 0.0.4 can reopen
a home with schema version 10 after the daemon stops. It skips migration for that version and neither reads nor writes
this column. (MSG-54, STORE-5)

The migration writes `user_version` in the same transaction. A failed migration rolls back and open fails.
For schema version 10 or later, the daemon skips migration and reads the store as usual. A newer layout may reach the
ordinary writers if those reads succeed. Recovery keeps unreadable agent rows and reserves their IDs. Keep a consistent
backup of the whole stopped home and its workspace state before a format change. Opening a migrated store with older
code has no general rollback guarantee. Use the backup if the change's approved rollback procedure requires it.
[Open guard](../../../framework/crates/daemon/src/records/store/mod.rs) (`Store::open`) ·
[Migration SQL](../../../framework/crates/daemon/src/records/store/mod.rs) (`migrate`) ·
[Agent row reads](../../../framework/crates/daemon/src/records/store/mod.rs) (`a_row_this_build_cannot_read_stays_as_it_is_and_still_names_its_agent`)

Existing fixtures cover [development DB and WAL preservation](../../../framework/crates/daemon/src/records/store/mod.rs) (`an_old_development_store_is_rejected_without_updating_it`),
[pre-snapshot launch choices](../../../framework/tests/tests/resume.rs) (`store_4_a_pre_snapshot_store_captures_the_launch_choices_once_and_uses_them_to_resume`),
[v4 saved routes, sessions and receipts](../../../framework/tests/tests/takeover.rs) (`store_4_a_v4_store_keeps_its_routes_sessions_and_receipts_when_reopened`),
[send replay after restart](../../../framework/tests/tests/reliability.rs) (`a_send_cut_off_by_a_restart_is_repeated_by_its_request_id_and_typed_once`) and
[repeated starts](../../../framework/tests/tests/reliability.rs) (`a_start_whose_reply_is_lost_is_replayed_after_a_daemon_restart`). The pre-snapshot and v4
scenarios open their fixture in the Facade Framework directory with the current executable.

Changes to the stored contract follow the [compatibility review](engineering.md#compatibility-contracts).

### Change guide

- **Files.** `framework/crates/daemon/src/`: `lib.rs` coordinates startup and recovery. Each [child island](#children)
  has its own folder. For [operations that span islands](architecture.md#operations-that-span-islands), the coordinating
  child determines the order of effects.
- **Stored data.** A change to the schema or a stored encoding follows the
  [compatibility review](engineering.md#compatibility-contracts) and updates the
  [storage interface](../spec/interfaces/storage.md) and this page's storage section.
- **Wire.** A change to an operation, topic or the relay contract updates base's registries, regenerates
  `framework/protocol/` and updates the [Daemon API](../spec/interfaces/daemon-api.md).
- **Tests.** `cargo test --locked -p facade-daemon` and the scenarios in `framework/tests/tests/` (for example
  `--test protocol`, `--test reliability`, `--test 'machines_*'`, `--test 'takeover*'`) from `framework/`, through
  `scripts/test-all.sh`. See [testing](../quality/testing.md).
- **Docs.** This page and [daemon: modules](daemon-modules.md); the behavior specs under [spec](../spec/overview.md)
  when behavior a person or model sees changes.

Read the code in this order:

1. `lib.rs`: `serve` calls `start_and_serve`, which initializes the five child modules, recovers the Facade home and
   serves clients.
2. `access/calls.rs` dispatches protocol operations and projects public records.
3. `records/agents.rs`: `AgentHandle` represents one listed agent. The methods on `Records` manage the list.
4. `control/start.rs` starts a run in `start_in`. `control/resume.rs` handles `resume`, and `control/stop.rs` handles
   `stop` and `remove`.
5. `bus/delivery/mod.rs` routes sends in `Bus::send`, and `bus/mod.rs` takes up pending messages in `take_up_messages`.
6. `records/store/mod.rs`: `Store::open` and the cross-table transactions.
7. `control/runs.rs`: `recover` lists agents before the daemon serves clients. `follow_run` handles the events each run
   reports.

### Pitfalls

From the records of [0.0.1](../changes/0.0.1.md) and [0.0.2](../changes/0.0.2.md) and the 0.0.2 acceptance rounds:

- **Messages that need a live session.** Notices, start results and `send -r` replies used only a live session and
  were lost once an idle session closed; they now open the saved route first, and a waiting direct session stays
  open (#124 `ae7b3522d`, `9c71a76b6`). A saved session now stays open for 10 idle minutes (`228273a5a`).
- **Stale sessions after a cut.** After a network cut and a new `machine connect`, replies from that machine timed
  out for about nine minutes, because route selection kept the oldest of two equal direct sessions (`08ed1ec22`).
- **Recovery that waits for a redraw.** After a restart or takeover, idle Muse Code took no messages until someone
  attached: recovery waited for a whole composer redraw that its nudge never produced (`be1f47d1c`).
- **Queries that skipped or installed.** Queries skipped sleeping machines (#124 `da1c64815`); later a query could
  install through a forwarding hop, until only a start or resume onto a machine installs, over the direct connection
  (`82b042f2f`, `6f5b121e8`).
- **Words instead of fields.** A missing program and an unreachable machine were carried as sentences; they are now
  fields (`program_not_on_path`, `unreached`) the Shell reads (`e1a1eff1b`).
- **A relay that held the idle clock.** A finished run's credential-bound relay postponed idle shutdown; idle time
  now counts from the run's end (#122 `bca16c818`).
- **A resume by session ID** of an ended agent started a second agent (#125 `bf02d9342`).
