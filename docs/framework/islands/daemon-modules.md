# Daemon: modules

## Guide

The [daemon](daemon.md)'s child islands other than the agent actor: how messages are numbered and settled, how runs
reach the keeper, how agents are numbered and found, where agents start, how machines connect, how Guests join, how
the daemon ends or hands over to a newer build, how clients connect and how the MCP tools are served. The daemon's
layer calls them in a fixed order; none of them calls a sibling. This page was split from the daemon page because of
its size.

```mermaid
flowchart LR
    SV["server<br/>(Service trait)"] --> L["daemon layer"]
    L --> MS["messages"]
    L --> RU["runs<br/>keeper_link, preparation"]
    L --> RC["records"]
    L --> WL["windows and locations"]
    L --> NW["network"]
    L --> GU["guests"]
    L --> LC["lifecycle"]
    L --> MC["mcp"]
    RU <--> K["keeper"]
    NW <--> P["peer daemons"]
```

| Child | Owns | Reports to the layer through |
| --- | --- | --- |
| [messages](#messages) | Message numbers in the inbox transaction, delivery state, inbox reads and settlement | `MessageTable`, `DeliveryHandle`, `Messages::read_inbox` |
| [runs](#runs) | The keeper connection, the run registry, run folders, plugins and session following | `RunEvent`, `ExitSink` |
| [records](#records) | Agent numbers, default names and target lookup within the caller's reach | return values |
| [windows and locations](#windows-and-locations) | Location reading, start preflight and worktree creation | return values |
| [network](#network) | Machine handshakes, routes, forwarded calls and saved SSH transport | return values and route events |
| [guests](#guests) | External MCP connections and Guest records | `GuestEvent` |
| [lifecycle](#lifecycle) | Work counts, idle exit, takeover, the daemon log | `LifecycleActivity` |
| [server](#server) | The daemon protocol on its socket | the `Service` trait |
| [mcp](#mcp) | The MCP tools behind each relay | `ActorServices` closures |

Each child's boundaries are under its "Never does" where it has one; the shared rules are the
[rules between islands](architecture.md#rules-between-islands).

## Reference

### messages

Post assigns a message number in the SQLite transaction that keeps it. The receiving machine owns
delivery state. A managed terminal confirms delivery when the CLI takes the message out of the
input after submission. A Guest confirms delivery by taking the message from its inbox.
Both use the same deadline.

A managed terminal sees `📨 Message mN from <sender>` above the body. Replies add
` · in reply to mN`, with a machine selector when the original message is remote. A command-line
request sent with a reply wait carries a `cN@machine` address. A plain command-line message uses
`command line` as its sender. A notice starts with `🔔 Facade (cannot reply) ·` on its first line.
Its record number is available in the inbox (MSG-11).

The daemon writes the fixed 0.0.2 heading and records the existing value 2 alongside the paste number.
Recovery uses that value to match a draft or count the keys to erase it. It also recognizes pastes
recorded by 0.0.3 under value 3, and the two older spellings for unmarked pastes. Older or revoked
observations provide no authority to press a key. A Claude draft
from an older run can show a typed header prefix before its
paste placeholder. The recovery reader recognizes the prefix and matching placeholder as one
draft for comparison with the saved proof.

Recovery requires a matching digest of the full draft the original typist saw after writing it.
The digest includes the logical text in Unicode NFC, the placeholder number where shown, and
the caret's byte offset in that text. Reads also recognize existing v7 raw-byte proofs. Moving or
rewrapping the box preserves the proof. Final horizontal padding maps to a single caret position
at the end of the text. The typist counts cleanup keys from the original paste using the editor's
deletion unit from Rules. A matching draft may be submitted within its original deadline or
cleared afterward if the cleanup count is known. The actor revokes the observation before
allowing other input to write.

The local `paste_draft` blob keeps its 32-byte digest and appends five bytes when cleanup begins,
including when the confirmed Backspace count is zero. Before a PTY write that could contain
cleanup keys, the actor commits a marker for the outstanding write. A checked offer releases its
marker if the final check defers the write or the offer is canceled before system issue. The
terminal's returned byte count advances the confirmed count. After a confirmed partial write,
the remaining Backspaces require a complete repaint of the current draft after the write
boundary. The typist checks the saved digest and the exact literal prefix and caret left by the
confirmed keys.
Canonical spellings of a combining character match at the same logical caret. Without a
recorded deletion unit, the typist issues at most one Backspace per grapheme before reading
again. Each additional batch needs the confirmed write progress and a complete repaint
showing the exact remaining prefix at its end. Reading the cleared box ends cleanup.
A recovered plan with zero confirmed writes also needs a current complete input frame. The actor
drains available terminal output within its existing bounds before checking the box. An outstanding
write or an unreadable box leaves the cleanup intent waiting for more evidence.
At takeover, a live drain that shows a freshly painted empty input can also finish cleanup.
When a saved cleanup needs a redraw, the actor temporarily changes the row count. This lets a
bottom-aligned input move so a terminal that emits only changed cells can send the current box.
First the actor reads the output already available. A read stopped by its bound or by a full
log leaves the resize and paint tracking to a later step, so a frame drawn earlier cannot
authorize cleanup. The actor then saves the size it requests for that paste, sends the resize,
and tracks fresh paint. Another daemon recovering the same paste chooses a different size.
The changed size stays in effect until the first cleanup write goes out, recovery of the draft
ends, or the requested terminal size changes. An edit that revokes cleanup restores the requested
size before the actor releases the person's keys. A complete painted frame and the saved draft
proof authorize cleanup in either case.

The delivery receipt settles on its original deadline and graces. An unresolved cleanup stays
in the v7 field across receipt settlement, inbox history expiry, and daemon takeover. A complete
reading that shows the paste has left the input, an edit from another writer, or the end of the
run retires its cleanup. Recovery resumes the cleanup of a settled message without reopening its
receipt or repasting the message.

An explicit inbox-only send returns after storage commits, and delivery continues on its background deadline.
For a send from an authenticated agent, the original admission stores `notify_failure` with the sender and
delivery deadline. Pending rows carry that ownership through daemon recovery. Schema version 6 gives existing
rows a false value. Receipt replay uses the original decision. Delivery and result waits share the caller's
remaining budget. A v1 send with no wait field uses a delivery wait.

A local Terminal send with a supplied budget spends it from the decoded call's arrival, before it waits
for a call slot. MCP sends already have an absolute deadline based on the relay's first receipt. For a
forwarded Shell delivery or result wait, the origin gives the holder a shorter delivery budget in the
send arguments. The holder starts it at the forwarding frame's arrival, and the peer exchange deadline
caps it. The origin keeps the rest of that same exchange budget for settlement and the receipt (DAPI-26).

A command-line result wait belongs to the source daemon and closes with its request. The holder stores the
reply marker with the original message. Only its verified recipient can answer the associated `cN@machine`
address. The holder assigns a reply number and the source accepts only the first reply that matches the live
request. If the source is a peer, confirmation goes back along an authenticated route before the sender gets
the private reply receipt. The persisted original remains identifiable after the waiter ends.

- Post serializes the first terminal paste, inbox settlement and withdrawal under its delivery
  lock. A read takes pending messages whose paste has yet to begin and Facade notices proved
  unsubmitted. That proof can be a known unissued submission key or a confirmed erase of the
  original draft. The daemon records a completed erase and makes the notice readable in the same
  transaction, including when the automatic delivery receipt already settled. An explicit history
  page can also include delivered messages and unconfirmed notices. The selector and optional
  reply filter run before applying the limit. The client projects complete messages and returns the prefix Post
  must settle. Post commits that prefix and the results it owes together.
- A send without a reply reference can overlap a Guest waiting for a specific reply. When the
  deadline withdraws that send, its receipt can carry the reference. The sending machine checks
  that the original message is in the sender's inbox and came from that Guest.
- A start's prompt reserves a result number and settles by the same delivery rules. Start results
  and wait notices follow a creator's stable reference. A reply identifies the original message
  by its machine and number and must name the original sender.
- Notices, start results and command-line replies to another machine open the route first, as a
  send does, within the same 30-second budget. Without a usable route they fail once and are
  logged. A command-line send waiting for its reply and a remote start waiting for its result
  keep their direct sessions from closing for being idle, until the result is handed over or the
  wait ends. This applies to every connection kind. A machine in between keeps no session for the
  wait; a route through it needs `machine connect` for late results.
- A retry uses the stable caller, the originally resolved recipient and the internal request ID.
  The recipient retains the original receipt, including withdrawals and settlements from removed
  inboxes, for one hour. The origin retains the stable target for that hour plus the delivery
  budget, so the earlier binding covers a receipt dated at the destination.
  A local Shell or MCP send commits its route and message number in the same transaction
  (MSG-2, MSG-4, MSG-10). Cross-machine sends keep their route before forwarding (MSG-45).
  A private receipt is available to retry lookup. Inbox and history queries only see visible mail.
- `MessageTable` gives Post the stored records and the settlement transaction. The actor submits
  paste and delivery facts through `DeliveryHandle`, and relays read through `Messages::read_inbox`.

### runs

Every run Facade Framework starts, from its start or resume until its exit is saved: the keeper behind the
runs, each run's terminal and exit, its files and plugin, and the session its CLI reports.
`framework/crates/daemon/src/runs/`.

- **Owns:** the connection to the keeper; the registry of runs whose terminal the daemon holds;
  starts not yet registered; each run's exit-saving task; run folders in `framework/runs/`; the
  Antigravity plugins Facade Framework 0.0.1 placed in project folders; session following.
- **Keeps:** a run keeps only its first exit, and an exit carries its run number, so an old run's
  exit never reaches a new one. A run is registered before `start` returns, before the daemon
  commits it. No lock is held while a handle, an `ExitSink` or the event sender is called.
- **Never does:** touch the database; know an agent's actor; interpret a CLI (asks `facade_rules`);
  end the keeper.
- **Interface** (the daemon layer, `lib.rs`, `operations.rs`, `recovery.rs`):
  - Created once: `Runs::new(framework, Arc<Held>, UnboundedSender<RunEvent>)`.
  - Events up: `RunEvent::Exited { id, exit }`; `RunEvent::Session { id, run, session, committed }`,
    where the daemon commits the session first and replies on `committed: oneshot::Sender<bool>`.
  - Exits to the actor: `ExitSink = Arc<dyn Fn(RunExit) + Send + Sync>`, given per run;
    `RunExit { run, exit, stopped }`.
  - Startup: `find_keeper_at_startup(startup) -> FoundKeeper` (`Absent` or `Connected { build, held }`),
    then `serve_keeper()`.
  - Start and resume, in this order: `reserve_start() -> StartReservation`,
    `reservation.wait_for_keeper()` and `prepare_managed(RunRequest, address, context)`.
    `RunRequest` carries the launch options and any CLI session. The address and context supply the
    managed instructions for both start and resume. A resume uses
    `previous_run_ended(id, timeout)` and `replace_folders(id, &prepared)`, then
    `start(reservation, id, number, &prepared, cols, rows, ExitSink)`. `StartedRun` returns the
    process identity, terminal and optional relay verifier for the daemon to commit.
    Once listed or resumed, `installed_run(id, number)` returns any early exit.
  - Stop and end: `stop(id) -> Result<bool, ErrorBody>` (true: it was running and the keeper was
    asked); `record_exit(id, exit) -> ExitRecorded { known, committed }`, called with the agent list
    locked; `keep_exit_task(id, task, listed)`; `release(id)`; `abandon(id)`; `remove(id)`;
    `remove_folders(id)`.
  - Sessions: `follow_session(id, run, committed, output, FirstRead::{Now, AfterOutput})`,
    `end_session_following(id)`, `read_session(id)`, `has_unsaved_session(id)`, `captures(id)`.
  - Recovery: `take_back(&HeldAgent) -> PtyMaster`, `register_recovered(..)`,
    `take_keeper_only(HeldAgent, KeeperOnly::{Unreadable, NoRecord})`,
    `delete_folders_without_records(&kept)`, `let_go_of_unused_plugins(agents)`.
  - Other: `environment_of(id)` (the running CLI's environment, blocking), `busy()` (why the
    daemon may not exit), `keeper_info()`, `keeper_api_version()`.

`runs/mod.rs` joins its two child islands and calls them one after the other, never holding a lock
of one while calling the other. `start` has keeper_link register the run. A recovered
Antigravity run that uses a plugin Facade Framework 0.0.1 placed counts as that plugin's user.
`record_exit` records the exit in keeper_link, then tells
preparation the run ended, so its session is read once more. A run let go of by `release`,
`remove` or its exit as a cleanup run is let go of as a plugin user too. `previous_run_ended` waits,
under one deadline, for the exit-saving task, the last session read, and keeper_link letting go of
the run. The daemon holds the agent list lock while `keep_exit_task` checks the list and keeps
the exit-saving task. Removal first takes the agent off the list, then `remove` releases any
task already kept for it. The task can still finish saving the exit.

#### keeper_link

The keeper connection, the run registry, and starts not yet registered.
`runs/keeper_link/` (`mod.rs`, `client.rs`, `registry.rs`).

- **Owns:** the keeper connection and its state (absent, connecting, ready); the client socket
  (base's `ClientSocket`) with its requests, pings and the terminals its lines carry (`LineSender`,
  `LineReceiver`); the registry: per run its process identity, a copy of
  its terminal (`PtyMaster`), its first exit, its role (agent, unreadable record, cleanup), whether Facade Framework is
  stopping it, its run number and `ExitSink`, and whether the daemon has committed it; the pending
  starts, which hold an exit that comes before registration.
- **Keeps:** a keeper becomes ready only after `agent.sync` has given it every terminal the daemon
  holds, runs only the keeper holds are stopped or held, and pending stops are sent again. Only a
  ready keeper gets `agent.start` and `agent.stop`. A closed connection is fenced before the daemon
  reconnects, at once while runs need a keeper; a failed restart backs off from 0.5 to 30 seconds.
  A start or stop waits up to 10 seconds for a ready keeper, and each request up to 10 seconds for
  its response. The keeper is pinged every second. Lock order: the registry, then pending starts;
  the connection lock is a leaf. Runs proves the keeper's process and birth against its lock before
  offering its supported API versions. For the first connection, reaching the Keeper socket,
  proving it and completing hello on that connection share the daemon's startup deadline.
  The first session is admitted, and starts pinging, after the daemon rechecks the deadline and the
  Keeper's lock identity. Running calls use their ordinary response timers.
  It rejects the whole frame if a required terminal is absent or
  a terminal arrives on a reply or notification that cannot carry one. The registry's copy
  of a run's terminal lets go before any `agent.stop` for that run (a stop, an abandoned start, a stop
  sent again); `agent.sync` passes each copy as it is.
- **Never does:** end a keeper; touch folders, plugins or sessions.
- **Interface** (runs only): `KeeperLink::new(framework, events)`, `find_at_startup`, `serve`,
  `reserve_start`, `send_start(.., RunKind)`, `stop`, `record_exit -> RecordedExit::{Unknown,
  Repeated, Kept(ExitRecorded), Dropped}`, `installed`, `release`, `abandon`, `remove`,
  `ended_run_released(id, deadline)`, `running_process`, the recovery calls (`take_back ->
  PtyMaster`, `register_recovered(&HeldAgent, &PtyMaster, ..)`), `busy`,
  `keeper_info`, `keeper_api_version`. `busy` says, in this order: runs are being handed to the
  keeper; an unreadable record's exit cannot be saved; an agent is running; an exit is being saved
  or its output drained; the keeper is being started or a start is waiting.

#### preparation

A run's command line, environment, folder, plugin, workspace configuration and session following.
`runs/preparation/` (`mod.rs`, `entry.rs`, `environment.rs`, `folder.rs`, `plugin.rs`, `projection.rs`,
`session.rs`).

- **Owns:** composing a run's command line from its rule (`facade_rules::start_managed_launch_command`,
  `resume_managed_launch_command`) with a fresh credential for the private relay and the managed
  instructions. It starts the program directly where the program found on the run's `PATH` is a
  wrapper (`facade_rules::direct_command`). It builds the run's environment from the client's by the
  rule of `env` in
  [`StartArgs`](../spec/interfaces/daemon-api.md) and `FACADE_HOME`. It owns private
  run folders `framework/runs/<agent>/<random>/`, with the session file and tool files; the Antigravity
  project plugins Facade Framework 0.0.1 placed, their ownership
  records under `framework/plugin-claims/`, and the recovered runs using those plugins; the project
  entries shared by Devin, Grok Build and Kiro runs, and the runs using each. It keeps one session
  follower per running run.
- **Keeps:** an agent has at most one run folder, and a folder name is never used again; a resume
  removes the earlier folders before it creates its own. Preparation places each Antigravity run's
  plugin in the run's private folder and passes its dedicated root to Antigravity, never writing the
  workspace; where the workspace has a `facade` plugin, the run's plugin takes another name and a
  discovery manifest in that root skips the workspace's.
  Preparation removes that private plugin on run exit. A Devin, Grok Build or Kiro run holds its
  shared project entries as it starts, after a resume has let go of the previous run. A run holds
  each file separately; Grok Build also holds its whole `.grok/hooks/facade.json` native session hook.
  The existing per-file version 1 write records and last-user restoration apply to both entries. Devin merges a
  server into `.devin/mcp_config.local.json`. Grok Build appends a TOML table to `.grok/config.toml`,
  known by its values however the file lays it out and taken out alone, so the person's other settings
  stay, also where Grok Build saved its settings to that file meanwhile (`~/.grok/config.toml`, the
  project file of a run in the home folder). Kiro uses the whole `.kiro/agents/facade.json` file and
  owns only a write whose JSON value still matches. `projection.rs` retires per-run Kiro files
  written by earlier builds. Rules defines each format in `ProjectEntry`. Runs are counted by the folder's real path,
  so two spellings of one folder share one entry. An entry that cannot be added then leaves the
  run without Facade's tools, as its launch notes say. Each insertion takes the file's bytes just
  before it as what the file gets back, so after the last run there that uses it, a file unchanged
  since Facade's latest write gets back what it held just before that write, including what a person
  saved without the entry while a run used it; a changed one loses only Facade's entry, and an entry
  someone changed stays. Only a file that did not exist just before Facade's latest write goes, and
  any empty parent folders Facade made. The daemon logs an unreadable file at release.
  Recovery reads the write records (STORE-16). After recovering the active runs, startup restores the
  project files whose last participating run ended during downtime and retries restores that failed.
  A failed restore keeps its record. If the retry fails, `Entries::warn_failed_restore` saves a private copy
  of the original bytes and makes the warning available to the local Terminal hello (DAPI-8). Active runs
  keep all their entries until they end. Recovery recognizes old single-entry records unchanged;
  it never inserts a hook into an already running CLI that did not start with it.
  A workspace plugin Facade Framework 0.0.1
  placed goes only after the last recovered run using it ends, and only when its ownership record
  and current files still match.
  A run-owned workspace file has
  a private ownership record with its canonical workspace, relative path and content digest. Preparation
  publishes a complete file without replacing existing content. It removes the owned file, and the folders
  that leaves empty, on exit, failed launch, replacement and orphan cleanup. Edits or substitutions leave the
  file alone.
  The session file is checked by its modified time and size a second after the run's terminal gives
  output, as a CLI saves its
  session while it works: at most once a second while output goes on, once more a quiet second
  after it, and nothing while the run is idle. It is read when they change, when it names a session
  its CLI has not saved yet, and once more after the run ends; a session that failed to commit is
  sent again a second later.
  The reason a run has no tools goes into its launch notes and the daemon log on one line, with the
  run's credential taken out.
- **Never does:** touch the registry or the keeper; commit a session itself.
- **Interface** (runs only): `Preparation::new(folders, Arc<Held>, events)`,
  `prepare(RunRequest, managed_instructions: String) -> Result<PreparedRun, ErrorBody>`,
  `replace_folders`, `recover_plugin`, `hold_entry`, `plugin_released`, `remove_folders`,
  `delete_folders_without_records`, `let_go_of_unused_plugins`, `follow_session`, `run_ended`,
  `session_followed(id, deadline)`, `end_session_following`, `read_session`, `has_unsaved_session`, `captures`; the types
  `RunFiles`, `FirstRead`. The test gate `before-plugin-let-go` is passed only when a
  run that used a 0.0.1 plugin lets go of it.

### records

Records owns agent numbers, default names and target lookup within the caller's reach.

- The SQLite number is committed before a start can use it. Removing a record never lowers the
  counter. The running machine chooses a default from its configured pool using the same roster
  as `list`, plus its own pending reservations. It can reuse a name when the pool is full. A
  person's explicit name may repeat. `check_given_name` refuses one that reads as a number or an
  address, such as `a42`, `42`, `c42` or `a42@gpu`, as Base's `refused_name` says; the start and the
  rename call it before they look for a machine or an agent, and stored names are never checked (LIFE-9).
- `lookup` consumes Base's parsed number or name and applies the operation's capability and the
  caller's reach. A name selects a live match in preference to an ended one among eligible records.
  Identical eligible names and numbers across machines can be ambiguous. Diagnostic labels
  describe only reachable records. `human`, `@Pixel` and a bare digit are names. A stable
  reference retains its machine ID and still passes the same operation checks.
- An unqualified number or name and the literal reading of a name containing `@` use the same
  reachable machines as a probing `list`. The lookup probes saved routes without waking them and
  includes ended records. When it finds nothing, the not-found error lists the sleeping and
  unreachable machines it did not search in its `machines` detail and message. A numbered address with a machine goes directly to that machine.
- The daemon reads the selected local agents' launch details together for a roster, a lookup,
  an initial agent watch or a resume list. One statement and one acquisition of the Store
  connection lock cover the projection, and an empty selection skips that read. Every row in
  the projection uses its own committed details from that statement, including the session name.
  All rows of a holder use the same machine selector. (DAPI-11, DAPI-13, DAPI-17, DAPI-22)
- `list_row_with_session` projects the shared `AgentListEntry`. Its public row contains the canonical
  address, name, kind, state, CLI, title, session name, folder and latest start time. Shell, MCP
  and the editor use that row.

### windows and locations

The location reader checks the requested directory on the selected machine and returns its repository,
checkouts or ordinary folder. A query without explicit folders can show the login home and recent
Agent directories. The editor can get a hand-entered remote directory's Git kind from `location.list`.
The same start preflight checks the folder and optional worktree branch for every entry point.
Worktree creation serializes writers to the repository's `.worktrees` directory. It uses the current
checkout's HEAD and preserves the branch's path segments.

Workspace membership and Pins persist across restarts.

### network

The network owns machine handshakes, routes, forwarded calls and saved SSH transport. It advertises
the local machine and observes the table from each authenticated session. At startup it restores
saved connections and remembered routes. An operation dials on demand and concurrent requests for
the same saved connection share its attempt slot. A passive probe uses `--no-start` at each hop.

Each route publication includes the online peer rows, remembered paths and any retirements from the same
topology. A peer's validated, complete table can disprove an exact edge from that peer when it is directly
authenticated and has neither a live direct session nor a saved connection to the next machine ID. Missing
or incomplete tables leave the cached path available. The daemon refreshes remembered paths, names and
contact times and applies retirements in one Store transaction (NET-4, STORE-2).

A saved Unix command login can carry the bootstrap and the first v1 frames together. Both peers still
reserve the identities and confirm their initial tables before activating the link. After a verified
dial, the network reports the selected reader to the daemon, which saves it for that route generation.
(NET-53, NET-54)

A start or resume can start a remote service along a saved route and install or upgrade the
machine it runs on when that machine is the first hop. Where that machine is already connected
over its saved connection but runs a build that ranks lower (`Topology::runs_older`), the start or
resume reopens the saved connection through the install path: the installer takes over the
machine's services, so its agents keep running, and the old session closes as its daemon hands
over. Calls it admitted finish first; an Attach on it ends and can reattach; a request that arrives
while it hands over is refused before admission. If the upgrade fails, or leaves a build that still
ranks lower, the start or resume fails with the install's error, while the open session keeps
serving queries, sends and Attach; a later start tries again. A start or resume waiting behind a
weaker attempt under way (a query's or a passive probe's), or answered by a connection the other
side opened, is not served by the older build: `Saved::seen` keeps it waiting, and the
install-capable attempt starts (`framework/crates/daemon/src/network/saved.rs`). Every other wake starts the installed build
without installing; a missing or newer installation fails with the reason, a missing one as
`not_found` with `unreached` set to `not_installed`. A machine on the way only wakes the next one,
whatever wake the forwarded request asks for: `RouteAttempt::passing_through` keeps installation to
the direct connection. A machine that cannot be reached because this one has no saved connection to it,
or because the first hop on its saved route failed, gets a sentence naming it, and `unreached`
says which, for the command line's advice. A machine that is not in the live table is named as it
was last seen; `Network::kept_name` is the one place that gives that name for a machine ID, in
errors, offline rows and restored saved connections. Only matching a machine selector against every
machine seen before reads all the kept names at once. A waiter that asked
for more than a failed attempt retries with the strongest attempt still waiting.

A saved connection without a live session or an observed failure is `Disconnected`. Exit 3 from a
no-start probe or an authenticated idle-exit notice records `Sleeping` in memory. SSH login and
transport failures have distinct states. The SSH reader classifies native diagnostics into fixed causes. Saved
attempts give each waiter the cause. `Network::saved_failed` prepares the local person's diagnostic for the waiter
and machine list. It uses the saved machine name and SSH address and adds the cause, deadline and repair guidance
that apply to the failed login or missing Facade Framework reply. A forwarded failure also identifies the saved hop
(NET-4, NET-15, SEC-13).
An idle session can close while its saved connection remains available for a later call.

Explicit temporary SSH connect keeps work on both daemons. Calls and live terminal watches hold each
participating session, including the forwarding hops. Machine table sync over an open session
counts as work on each end. The sender holds the session while queuing the sync, and the receiver
holds it while processing the table. At each end, the session restarts its 10-minute idle timer
when its last work ends. The open session itself counts as its daemon's work on both ends, the one
that dialed and the one serving it, so a daemon with no agents stays while the session is open and a
reply over a one-way connection can still come back for 10 minutes. The daemon's own 30-second
idle timer starts when the session closes. SSH keepalives, roster sync and local `daemon.ping`
let the timers keep running.

The session releases its background agents watch after reading or queuing its first foreground reply,
with a 500 ms grace from activation (NET-55). The watch uses the same selected peer for the wait and
the request. The editor's remote view is pending until the complete holder snapshot arrives (DAPI-19).

Each remote subscription keeps the holder's current address selector alongside its cached records. A
topology publication updates the selector and the cached addresses together. An existing subscription
can publish the refreshed records with `machine_state` over the same route. The local `agents` watch
checks its own selector when the machine view changes and publishes the affected local records with
`updated` (LIFE-2, DAPI-19).

On a foreground SSH reconnect, publish the newly authenticated route immediately. Remove older
links to the same peer boot with the same local SSH destination, arguments and home from route
selection while a passive request verifies each earlier stream. Each link can supply routes again
after its own authenticated response. An independently configured connection to the peer stays
available throughout.

### guests

The relay boundary uses its socket peer PID and process birth. A relay on its first connection joins
as a Guest on its first tool call when it cannot establish a current managed run. The daemon commits its ID and this machine's
YOLO snapshot before publishing it. It keeps the relay's environment for a Guest's starts and uses the
running machine's login home when that Guest supplies no folder.
When Oh My Pi's project relay joins as a Guest, and when it cannot find the original message for a
linked reply, the daemon can log the project configuration path and the managed reply command. The
Guest relay must descend from a verified live Oh My Pi run in the same project.

A surviving relay keeps its Guest ID and inbox across takeover. A sufficiently old record that lacks
the YOLO snapshot takes the machine's migration-time setting once. A Guest's exit closes its online
record and retires its inbox. Its sends use the same creation-tree and delivery rules as managed Agents.

### native relay bindings

`relays.rs` checks the live ancestry and session on a native relay's calls. `store/native_relays.rs`
commits its first verified actor by the relay's scoped process identity. The saved row holds the
agent ID and CLI process identity across daemon replacements. Reconnect reads one indexed binding and
verifies the original run. On an established connection the relay verifies the live run directly
without looking up its binding again (SEC-25, MCP-4).

During schema 8 recovery, `recovery.rs` indexes committed native runs whose process identity agrees
with the keeper and predates the saved migration cutoff. An unknown reconnect from before that cutoff
checks the index by its live ancestor identities. Its rule still determines the exact parent, host
executables and session evidence. After proof the daemon commits the same durable binding used for
new native relays. The sweep releases rows for ended relay processes without retiring a live relay's
binding when its managed run ends (STORE-13).

### lifecycle

`lifecycle/` owns work counts and guards, idle exit, a newer build's takeover, the decision that
terminal output has drained cleanly, and `framework/logs/daemon.log`. The keeper points the
daemon's standard error at the log. `log_file.rs` prunes lines after 30 days and returns up to 200
lines to the person's clients. Base owns the shared `framework/clean-end` note.
[Base ownership](base.md#what-it-owns)

- `begin(Work)` counts the work until its guard drops. The idle decision uses the same lock to
  exclude new work. After 30 idle seconds it asks the server to pause acceptance, informs compatible
  machines of the idle exit, and waits for screen writers and exit commits before removing the socket.
  A relay verified by a private run credential stops counting as activity when that run ends.
  The daemon still waits for its connection to close before it exits. This lets the idle interval
  run while Oh My Pi's shared MCP host closes an ended session's relay.
  An open machine session counts until it closes, on both ends
  (`framework/crates/daemon/src/network/session.rs` `Peer::open`, work `MachineSession`). Takeover settlement
  waits for the existing calls and run changes it can complete.
- `take_over(UpgradeArgs, activity)` checks and stages the build. It freezes MCP effects and waits
  for the relay connections to confirm `closing` and settle earlier cancellations. Each `closing`
  follows committed read and input responses in the same outbox. The daemon allows three seconds
  for this preparation. If it expires, the original launcher stays selected and the daemon resumes
  admitting effects. Once a connection queues `closing`, it stays sealed until it reconnects.
  After confirmation, takeover selects the launcher, settles pastes and work, asks the actors to go
  quiet, records the clean end through Base's `programs::mark_clean_takeover` when all actors
  quiesce, and sends `closing` to ordinary API clients. The keeper holds the terminals throughout.
- The parent implements `LifecycleActivity` to report activity, screen writes and keeper details,
  and to send paste and quiet commands to actors. The new daemon consumes the clean-end note
  through Base's `programs::take_clean_end` after taking `daemon.lock` and before connecting to the
  keeper. The result selects how it recovers screens.
- The Windows MSVC executable requests the segment heap in its embedded manifest so the heap can
  return idle pages after message bursts and groups of terminal exits.

### server

The daemon protocol on its socket: it reads requests, hands them to the daemon through the `Service`
trait and writes responses and watch changes back, without knowing what any operation means.

- **Owns:** the listening socket (base's `DaemonListener`); each connection with its outbox, its call slots, the calls a
  `cancel` can name, its lanes and its watches; the watch and viewer numbers.
- **Keeps:**
  - Every request with an ID gets exactly one response; a relay's MCP request too.
  - A connection that has not said `hello` within 10 seconds is closed; before `hello` it gets
    nothing but responses.
  - At most 8 MiB of responses and changes wait per connection; senders wait for room.
  - At most 16 calls run at once per connection.
  - `agent.type` and `attach.resize` for one agent from one connection run in the order sent.
    Typing waiting in a lane is at most 1 MiB of requests. A resize takes no
    room. Without room, a call with a request ID is refused with `capacity_exceeded`; a
    notification waits, and so does the connection's reading, until there is room or the client
    closes.
  - Once the client closes while its input waits, nothing more from it runs.
  - A watch's response, with its snapshot, is sent before any of its changes.
  - `attach.shell` is the first operation after a Terminal hello on a fresh connection. Its watch owns the
    connection. It accepts the exact target's raw input, the watch's resize and unwatch, and connection controls.
    The run's independent exit signal starts a one-second grace for final screen changes and `Exit`. At its
    deadline the server cuts both halves, stops a blocked writer and releases the watch and connection work.
    The origin observes a forwarded `Exit` on the ordinary peer `attach` before it enters the incoming queue.
  - An `attach.resize` uses the watch ID from the requesting connection and runs in received order.
    The source binds a remote viewer to the authenticated caller, viewer number and holder daemon
    start ID. Each shared resize checks that binding at the holder. Unwatch, disconnect and
    terminal end release that viewer.
  - A machine hello or connect hands the same buffered reader and writer to the machine session
    after its response is flushed. The old connection releases its watches before the handoff.
  - During takeover, ordinary API clients get `closing` and have up to 0.2 seconds to answer. An
    MCP relay shares one outbox for its responses and `closing`. Reads reserve room for the full
    response before recording delivery. Text and keys reserve room before typing and retain it
    through the full or partial input receipt. The relay connection continues reading through the
    acknowledgement so the daemon can settle cancellations that arrived before it.
  - While the daemon decides to exit, arriving connections are closed before `hello`.
  - Once base reports `termination_requested`, it removes the daemon socket and exits.
- **Never does:** decide what a hello, operation, topic or relay means; call the agent list,
  messages, guests, windows or mcp; count calls as the daemon's work (each call counts its own).
- **Interface:**
  - `bind() -> Result<DaemonListener>`; `serve(listener: DaemonListener, service: Arc<S>, closing:
    watch::Receiver<bool>, paused: watch::Sender<bool>)`: accepts clients, pausing while
    `closing` is true and saying so in `paused`; `serve_connection(service, socket: ServerSocket)`: one
    connection.
  - `trait Service`, implemented by the daemon:
    - `hello(HelloParams, api_version, peer_pid) -> (HelloResult, Client, Hold)` runs after the
      server selects a supported API version and checks the client kind.
    - `call(&Client, DaemonCall, WhenFull, Cancel) -> Result<Value>`
    - `watch(&Client, DaemonWatch, viewer) -> Result<Watch>` and `unwatch(&Client, topic, viewer)`
    - `watch_shell(&Client, AttachArgs, viewer) -> Result<ShellWatch>` returns the snapshot and changes with
      the independent terminal-exit receiver.
    - `resize_viewer(&Client, viewer, Size, Option<TerminalColors>) -> Result<()>` receives
      only the viewer number resolved by the server from the connection's watch.
    - `relay(params, peer_pid) -> Result<RelayHandshake>` provides the hello response, the MCP line
      handler and the connection's takeover state.
    - `machine_hello` and `machine_connect` authorize a session and return its response and
      handoff state. `serve_machine` takes that state with the stream's existing halves.
    - `closing() -> watch::Receiver<Option<String>>`: the build taking over.
    - `draining() -> Option<ErrorBody>`: the error a new hello, call or watch gets during a
      takeover; an attached terminal's keys and size, and `daemon.upgrade`, still run.
    - `work() -> Option<Work>`: counts a connection; None closes it.
  - `RelayLines::take(line, arrived, outbox)` decodes a line, applies cancellations in receive order,
    and supplies async response work. A relay's local sends reach save, a previous receipt or refusal
    in receive order. Local delivery continues if the relay connection closes, and delivery and
    reply waits can proceed independently. A forwarded send keeps its relay's turn until the peer's
    final answer. That wait leaves the local save and handover permits free. A cancelled send can
    check its existing receipt and settle the withdrawal while an earlier send still owns the turn.
  - The original relay arrival bounds new effects. A start or send can still answer an existing
    receipt. A forwarded start with a request ID and zero `time_left_ms` checks that ID's receipt
    at the destination, within a separate transport budget, and only wakes that machine
    (`forward_start_receipt`). An older peer may reject the expired
    forward, in which case the original start's outcome remains unknown. An inbox uses its granted
    reply room after reselecting the page and checks its deadline just before marking it read. A
    terminal call checks its deadline before the typist queues its first bytes.
  - `Client` carries the kind and selected API version of an ordinary daemon API connection.
  - `Watch { snapshot, changes }`. `WatchChange::Ended(ErrorBody)` reports a remote watch failure.
    `WatchChange::Disconnect` cuts off a client that fell too far behind.
  - `WhenFull::{Refuse, Wait}`: input without room fails at once (a request ID) or waits until its
    `Cancel`, which the server triggers when the client closes (a notification).

### mcp

The relay and the daemon's MCP server form Facade API v1's MCP entry point. The local relay opens
its daemon connection with the `relay:1` handshake. MCP negotiates its own date-format
`protocolVersion` during `initialize`. Initialization and tool discovery are available before a
Guest is listed. The first tool call locks the identity of its connection.
Runs generate a private, unpredictable credential for each new run and Rules put it in that launch's
MCP arguments. Authentication, initialization and tool discovery await that run's installation on
the daemon runtime and verify its keeper PID, birth and run generation. A relay without a run
credential must have the exact live parent chain declared by the installed CLI rule. Rules that
declare a native session source also require the current run's reported session to match that
source. The daemon reads a declared environment key from the relay process and a declared
metadata key from the MCP request. Before Muse reports its session, its native session log must
name the same session, managed process and folder in an event recorded during that verified
process's lifetime. A recovered protocol 2 run also requires its legacy marker.
Resume has a new credential scope even when it uses the same Agent ID.

At initialization the parent can verify a managed run and consult its installed CLI rule. A run
whose rule supplies the managed instructions through a hook receives the general connection text,
as does a connection whose run is still unknown. For other verified runs the parent renders the
managed instructions from the installed record and checks the run again before returning the text.
It uses the same address, creation source and run context as launch preparation.

The daemon dispatches tools for the verified actor through its typed operation registry. The
validated process brings a run's tools online. The daemon rechecks the run for each new request.
A waiting inbox read ends with its bound run, and Post checks the bound actor while it settles
the available page. When a run ends, the daemon releases its tools readiness guard.

One table defines the eight tools served by `tools/list` and dispatched by `tools/call`. The
catalog is sent as shipped, and a verified connection reports tools ready when it serves the list.
If the catalog was already served when a tool call verifies the managed run, the same connection
keeps that run's tools ready until the connection ends.
When a CLI defers its tool catalog, the holder tracks a live, verified initializer independently of
the verified catalog response. Both refer to the current installed run and end with their relay connection.
A reconnect or a tool-call routing connection supplies no catalog evidence for that CLI. A verified
reconnect counts as a live initializer. The run's saved state records whether the CLI listed its
tools, and such a CLI lists them once per session. After Daemon replacement the reconnect therefore
reports tools available when the run had listed them, and otherwise waits for `tools/list`.
The tools use the same targets, machine routing and operation requirements as other daemon clients. `list_agents`
wakes the reachable machines without installing and adds available CLI names on answered ones within the roster
deadline. The roster answers two seconds before the tool's time with the machines that answered. Waking stops one
second before that, leaving awake machines time to send their records; a machine still waking is reported as not
answering in time.
Local managed discovery uses the verified run environment and working directory. Guest discovery and remote
discovery use the target login context. On Unix, `command_line/login_inventory.rs` shares one in-memory
login environment and home per executing daemon. The first lookup waits for a shared login read. Later lookups
use the snapshot and start at most one background refresh, on the first lookup at least one second after a
read completes. A failed read retains the last good snapshot and supplies the existing lookup error until a read
succeeds. Each CLI lookup checks current settings and executable files. Windows uses the daemon's environment.
Launch and resume resolve their own context. Local Guest start validates its authenticated relay environment.

`start_agent` returns the agent's address, name, folder and machine ID. If the first prompt fails
while the caller's inbox is available, the notice uses the message number reserved by the daemon's
start receipt.

`read_messages` filters its page before delivery and commits only complete returned messages. `reply_to`
includes retained, delivered replies. Guests and agents without terminal message delivery can wait for matches
under the call's deadline. A positive `timeout_seconds` for a managed agent with terminal message delivery is
refused before its inbox is read.
`send_message` returns the inbox receipt. An unsuccessful background delivery produces a notice for the sender.
`read_messages` can filter replies by the original send ID. An unconfirmed managed submission names the recipient's
full address and points to its screen for any text left in its input. A withdrawn send says it can be sent again.
An answer to a command-line reply address returns `returned_to_request` after the active command accepts it.

### Change guide

- **Files.** One folder or file per child under `framework/crates/daemon/src/`: `messages/`, `runs/` (`keeper_link/`,
  `preparation/`), `records.rs`, `windows/`, `network/` with `network_operations.rs` and `machine_service.rs`,
  `guests/`, `lifecycle/`, `server/`, `mcp/` with `relays.rs`.
- **Tests.** `cargo test --locked -p facade-daemon`, then the scenarios for the child: `--test reliability` (messages),
  `--test keeper` and `--test upgrade` (runs, lifecycle), `--test machines` (network), `--test guests` and
  `--test mcp` (guests, mcp), `--test protocol` (server), from `framework/`. See [testing](../quality/testing.md).
- **Docs.** This page; the [Daemon API](../spec/interfaces/daemon-api.md) for wire changes; the
  [network spec](../spec/network.md), [messaging spec](../spec/messaging.md),
  [lifecycle spec](../spec/lifecycle.md) and [MCP interface](../spec/interfaces/mcp.md) for behavior a person or
  model sees.

### Pitfalls

See the daemon's [pitfalls](daemon.md#pitfalls): most of them are in these children (network, messages, mcp and
lifecycle).
