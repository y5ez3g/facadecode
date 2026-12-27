# Kernel: runs

## Guide

Every run Facade Framework starts, from its start or resume until its exit is saved: the keeper behind the runs, each
run's terminal and exit, its files and plugin, and the session its CLI reports. This page also describes
[`runtime`](#runtime), the interface through which the daemon uses the running agents. `runtime` calls this part of the
[kernel](kernel.md) and [kernel: agent](kernel-agent.md), the part that talks to the CLI once it runs, and the daemon
sees neither. Folder `framework/crates/kernel/src/runtime/`, with this part in `runs/`.

```mermaid
flowchart LR
    D["daemon"] -->|Runtime, Agent| RT["runtime"]
    RT -->|Events| D
    RT -->|Ledger| D
    RT --> AG["agent"]
    RT --> RU["runs"]
    RU --> KL["keeper_link"]
    RU --> P["preparation"]
    KL <-->|Keeper API v1| K["keeper"]
    P --> F["run folders, project files, session files"]
    RU -->|RunEvent, ExitSink| RT
```

| Child | Owns |
| --- | --- |
| [runtime](#runtime) | The interface the daemon uses, and following each installed run until nothing is left of it |
| [keeper_link](#keeper_link) | The keeper connection, the run registry, and starts not yet registered |
| [preparation](#preparation) | A run's command line, environment, folder, plugin, project files and session following |

A run is let go only once its exit is saved. The kernel has no database, so it reports the exit with a receipt and holds
the run until the daemon signs it. A daemon that ends before it signs leaves the run with the keeper, and the next
daemon recovers it.

## Reference

### runtime

What the daemon uses of the running agents, `facade_kernel::runtime`: `runtime/mod.rs`, `runtime/events.rs` and
`runtime/ledger.rs`. Its modules `agent` and `runs` are private.

| Type | What the daemon does with it |
| --- | --- |
| `Runtime` | All that runs in one Facade home. Finds the keeper (`connect`), brings agents back (`recover`), follows the keeper (`serve`), readies a launch (`restore_launch_environment`, `creator_environment`, `check_version`), starts a run (`reserve`, `start`), learns whose run a relay's credential is of (`verify`), hands over to a newer build (`hold_pastes`, `quiet`) and ends (`close`) |
| `Started`, `Recovered` | A run or an agent that nobody can find yet. `facts()` says what to save. `install` then gives the `Agent` and its `Events`. A `Started` that is dropped is undone: the keeper stops the run |
| `Agent` | One installed agent. Gives its `status()`; resumes, stops and removes it; delivers messages, types and reads its screen; admits viewers and tools connections |
| `Status` | A copy of what runs of the agent at one moment: its run, process, exit, size, session, state, title and `Incident` |
| `Events` | What one run reports, in order |
| `Ledger` | The account of the messages being delivered. The daemon implements it and the typist calls it ([typist](kernel-agent.md#typist)) |
| `RunId` | Tells whether two runs of an agent are the same one, and nothing else |

A run reports five events:

| Event | Meaning | Receipt |
| --- | --- | --- |
| `Changed` | The status changed: read it again. Changes nobody has read yet come as one | None |
| `Session { session, saved }` | The CLI reported its session, or that it has none any more | Yes, unless the record holds that session already |
| `StoppedByCreator(process)` | The agent's creator stopped the run, and an older keeper keeps no receipt of it. Comes before the exit | None |
| `Exited { end, saved }` | The run ended, and every delivery it was given has settled | Yes |
| `Drained` | The last output was read, the last session reported and the run let go. Only `Changed` can follow | None |

- **Keeps:**
  - Everything of a run belongs to the Facade home that `connect` was given, whatever the process's `FACADE_HOME` is:
    the keeper and the program that starts one, the run's files, its environment and tools, and the version check. The
    home is used as written, because its sockets are named after that spelling. `connect` copies the process's
    environment once, and the daemon's own values come from that copy (START-57, NET-57).
  - A `Receipt` counts as saved only once `sign` is called, and as not saved where it is dropped. A session that was not
    saved is reported again with the next read. The agent's status shows a session only once it is saved (ARCH-11).
  - An exit goes to the actor at once. `Exited` follows when the actor has settled what it was typing and shows the end,
    or has stopped by itself. The run is let go once that receipt is signed and the last output read, and `Drained`
    follows the last session read. Without the signature the run stays held, and a resume or a removal fails after 30
    seconds.
  - Whoever starts or resumes a run saves its facts, installs it, lists it and then calls `Agent::listed`. The run's
    relays wait for that call.
  - A startup calls `connect`, opens the store, then calls `recover`. It saves, installs and lists each `Recovered`, and
    then calls `serve`. `serve` first puts back the project files whose runs ended while no daemon ran.
  - A call that names a run takes its `RunId` and changes nothing where that run is over. `refuse_input` keeps one run
    from taking input until its `Refusal` is dropped (LIFE-10).
  - The list of installed agents is a leaf lock. No lock is held while an agent, the keeper or the ledger is called.
- **Never does:** touch the database; know who may reach an agent, or its name, creator or accepted stops; list agents
  for clients.
- **Interface:**
  - `Runtime::connect(home, programs, startup) -> (Runtime, Option<Keeper>)`; `Keeper` has the keeper's build and
    the agents whose runs it holds. `recover(records, unreadable, ledger, clean, steps) -> Vec<Recovered>` takes a
    `Recorded` for each agent. It stops a held run without a record, holds one whose record is unreadable as it is, and
    deletes the screen and run folders of agents without a record.
  - `reserve() -> StartReservation` counts a start from then on. `start(reservation, Launch) -> Started` waits up to 10
    seconds for a ready keeper. `Launch` says what the run is to be: the CLI's rule and settings, the folder, the
    session, YOLO, the instructions, the size and colors, and its `StartSlot`.
  - `Started::install() -> (Agent, Events, Status)` and `Recovered::install(Saved) -> (Agent, Events)`. `Saved` adds the
    session, the launch command, the relay credential and the startup slot that the daemon's records hold.
  - `Agent::resume(Launch) -> Started` waits until the ended run is over. The ended screen stays until the new run is
    installed. `stop(run, by, by_creator) -> Stopped` waits up to 30 seconds for the exit, and `run_ended(run)` for as
    long as the run takes. `run_over()` waits up to 30 seconds until nothing is left of the ended run. `remove()` then
    tells the viewers and deletes the screen and run folders.
  - `Agent::deliver(run, Letter)` returns once the run took the message, or says that it was due or the run ended. The
    typist settles a message it took. `hold_for_prompt(text) -> PromptHold` keeps the first place for a start prompt:
    `ready()` waits for the CLI's tools, and `deliver` gives the prompt. Dropping the hold gives the place up.
  - `Agent::input(Input, InputWait)` returns once the run took the keys. `read_screen(lines)`, `inspect()` and
    `attach(View) -> Viewer` read the screen. A `Viewer` has a snapshot, the changes and a `Seat`, which resizes and,
    when dropped, leaves.
  - `Agent::status()` is a copy. `show_status()` also notes what clients see (MSG-48). `tools_connected(run, stage)`
    counts a verified relay until its `ToolsConnection` is dropped. `environment()`, `saved_session(..)`,
    `has_unsaved_session()` and `launch_notes()` read the run's process and files.
  - `Runtime::check_version(entry, program, folder, env, args, budget)` refuses a CLI too old for its rule.
    `Runtime::creator_environment(read, cli)` and `Runtime::restore_launch_environment(env, source)` give a launch from
    inside a run the environment without what that run added.
  - `busy()` says why the daemon may not exit. `close()` waits until no screen is being written and every ended run is
    let go.

### runs

- **Owns:** the connection to the keeper; the registry of runs whose terminal the daemon holds; starts not yet
  registered; run folders in `framework/runs/`; the Antigravity plugins Facade Framework 0.0.1 placed in project
  folders; reading the session a CLI reports.
- **Keeps:** a run keeps only its first exit, and an exit carries its run number, so an old run's exit never reaches a
  new one. A run is registered before `start` returns, before the daemon commits it. No lock is held while an `ExitSink`
  is called.
- **Never does:** touch the database; know an agent's actor; interpret a CLI (asks the kernel's other modules);
  end the keeper.
- **Interface** (`runtime` only):
  - Created once: `Runs::new(home, Arc<Held>) -> (Runs, UnboundedReceiver<RunEvent>)`.
  - What the keeper reports: `RunEvent::StopAccepted(StopAccepted)`, for `confirm_stop`, and
    `RunEvent::Exited { id, exit }`, for `record_exit`.
  - Where a run reports: `RunLinks { exit, events }`, given per run. `ExitSink = Arc<dyn Fn(RunExit) + Send + Sync>`
    takes its first exit, `RunExit { run, exit, stopped, stopped_by }`; `events` is the run's stream.
  - Startup: `find_keeper_at_startup(startup) -> FoundKeeper` (`Absent` or `Connected { build, held }`),
    then `serve_keeper()`.
  - Before a start: `restore_launch_environment(env, source)`, `creator_environment(read, cli)`, `check_version(..)`.
  - Start: `reserve_start() -> StartReservation`, `reservation.wait_for_keeper()`, `prepare(&Launch, RunKind)`, then
    `start(reservation, id, number, &mut prepared, cols, rows, RunLinks)`. `StartedRun` returns the process identity,
    the terminal and the optional digest of the relay credential.
  - Resume: `prepare`, `ended_run_released(id, deadline)`, `reserve_start` and `wait_for_keeper`,
    `replace_folders(id, &prepared)`, then `start`.
  - Once the run is saved and listed, `installed(id, number)` lets its credential count, and
    `verify_credential(credential) -> Option<RunIdentity>` waits for that.
  - Stop and end: `stop(id, run, caller, by_creator) -> Result<bool, ErrorBody>` (true: it was running and the keeper
    was asked); `stop_in_progress(id, run)`; `creator_stopped(id, process)`, from the keeper's receipt; `holds_ended()`;
    `release(id)`; `abandon(id)`; `remove(id)`; `remove_folders(id)`.
  - Sessions: `session_report_path(id)`, `read_session(id)`, `has_unsaved_session(id)`, `captures(id)`. `runtime` starts
    a `Follower` for each installed run whose CLI reports its session.
  - Recovery: `take_back(&HeldAgent) -> PtyMaster`, `register_recovered(..)`, `restore_credential(..)`,
    `take_keeper_only(HeldAgent, KeeperOnly::{Unreadable, NoRecord})`, `delete_folders_without_records(&kept)`,
    `release_unused_project_files()`.
  - Other: `environment_of(id)` (the running CLI's environment, blocking), `launch_notes(id)`,
    `project_restore_warnings()`, `busy()` (why the daemon may not exit), `keeper_info()`, `keeper_api_version()`.

`runs/mod.rs` joins its two child islands and calls them one after the other, never holding a lock of one while calling
the other. `start` has keeper_link register the run. A recovered Antigravity run that uses a plugin Facade Framework
0.0.1 placed counts as that plugin's user. `record_exit` records the exit in keeper_link, which hands it to the run's
`ExitSink`. `runtime` then has the run's `Follower` read its session once more. A run let go of by `release`, `remove`
or its exit as a cleanup run is let go of as a plugin user too. `Agent::run_over` waits, under one deadline, for the
exit's receipt, the last output, the last session read and keeper_link letting go of the run.

### keeper_link

The keeper connection, the run registry, and starts not yet registered.
`runs/keeper_link/` (`mod.rs`, `client.rs`, `registry.rs`).

- **Owns:** the keeper connection and its state (absent, connecting, ready); the client socket (base's `ClientSocket`)
  with its requests, pings and the terminals its lines carry (`LineSender`, `LineReceiver`); the registry: per run its
  process identity, a copy of its terminal (`PtyMaster`), its first exit, its role (agent, unreadable record, cleanup),
  whether Facade Framework is stopping it, its run number, `RunLinks` and credential digest, and whether it is
  installed; the pending starts, which hold an exit that comes before registration.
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
- **Interface** (runs only): `KeeperLink::new(home, events)`, `find_at_startup`, `serve`, `reserve_start`,
  `send_start(..)`, `stop`, `stop_in_progress`, `confirm_stop`, `creator_stopped`,
  `record_exit -> RecordedExit::{Unknown, Repeated, Kept, Dropped}`, `installed`, `holds_ended`, `verify_credential`,
  `release`, `abandon`, `remove`, `ended_run_released(id, deadline)`, `running_process`, the recovery calls
  (`take_back -> PtyMaster`, `register_recovered(&HeldAgent, &PtyMaster, ..)`, `restore_credential`,
  `take_keeper_only`), `busy`, `keeper_info`, `keeper_api_version`. `busy` says, in this order: runs are being handed to
  the keeper; an unreadable record's exit cannot be saved; an agent is running; an exit is being saved or its output
  drained; the keeper is being started or a start is waiting.

### preparation

A run's command line, environment, folder, plugin, workspace configuration and session following.
`runs/preparation/` (`mod.rs`, `entry.rs`, `environment.rs`, `folder.rs`, `placed.rs`, `session.rs`).

- **Owns:** composing a run's command line from its profile (`facade_kernel::launch::plan`) with a fresh credential for
  the private relay and the managed instructions. It starts the program directly where the program found on the run's
  `PATH` is a wrapper (`facade_kernel::catalog::direct_command`). It builds the run's environment from the client's by
  the rule of `env` in [`StartArgs`](../spec/interfaces/daemon-api.md) and `FACADE_HOME`. It owns private run folders
  `framework/runs/<agent>/<random>/`, with the session file and tool files; the Antigravity project plugins Facade
  Framework 0.0.1 placed, their ownership records under `framework/plugin-claims/`, which its driver reads, and the
  recovered runs using those plugins; the project entries shared by Devin, Grok Build and Kiro runs, and the runs using
  each. It gives `runtime` the `Follower` that reads a run's session file.
- **Keeps:** an agent has at most one run folder, and a folder name is never used again; a resume removes the earlier
  folders before it creates its own. Preparation places each Antigravity run's plugin in the run's private folder and
  passes its dedicated root to Antigravity, never writing the workspace; where the workspace has a `facade` plugin, the
  run's plugin takes another name and a discovery manifest in that root skips the workspace's. Preparation removes that
  private plugin on run exit. A Devin, Grok Build or Kiro run holds its shared project entries as it starts, after a
  resume has let go of the previous run. A run holds each file separately; Grok Build also holds its whole
  `.grok/hooks/facade.json` native session hook. The existing per-file version 1 write records and last-user restoration
  apply to both entries. Devin merges a server into `.devin/mcp_config.local.json`. Grok Build appends a TOML table to
  `.grok/config.toml`, known by its values however the file lays it out and taken out alone, so the person's other
  settings stay, also where Grok Build saved its settings to that file meanwhile (`~/.grok/config.toml`, the project
  file of a run in the home folder). Kiro uses the whole `.kiro/agents/facade.json` file and owns only a write whose
  JSON value still matches. The Kiro driver, in `kiro-cli/mod.rs` of the drivers crate, retires per-run Kiro files
  written by earlier builds. The kernel defines each format in `ProjectEntry`. Runs are counted by the folder's real
  path, so two spellings of one folder share one entry. An entry that cannot be added then leaves the run without
  Facade's tools, as its launch notes say. Each insertion takes the file's bytes just before it as what the file gets
  back, so after the last run there that uses it, a file unchanged since Facade's latest write gets back what it held
  just before that write, including what a person saved without the entry while a run used it; a changed one loses only
  Facade's entry, and an entry someone changed stays. Only a file that did not exist just before Facade's latest write
  goes, and any empty parent folders Facade made. The daemon logs an unreadable file at release. Recovery reads the
  write records (STORE-16). After recovering active runs, the daemon cleans up recorded project files that
  no active run uses, including files left after a failed cleanup. Startup and normal cleanup both call
  `take_back` in `entry.rs`. The drivers identify Facade's entry in a changed file. If cleanup fails, the
  daemon keeps the record. A new run can reuse an entry still in the file. If the daemon cannot read the
  file or restore an unchanged file, `Entries::warn_failed_restore` tries to save a private copy of any
  original bytes in the record. If it succeeds, the local Terminal hello includes a warning with the path
  to the copy (DAPI-8). Active runs keep all their entries until they end. Recovery recognizes old
  single-entry records unchanged; it never inserts a hook into an already running CLI that did not start with it. A
  workspace plugin Facade Framework 0.0.1 placed goes only after the last recovered run using it ends, and only when its
  ownership record and current files still match. A run-owned workspace file has a private ownership record with its
  canonical workspace, relative path and content digest. Preparation publishes a complete file without replacing
  existing content. It removes the owned file, and the folders that leaves empty, on exit, failed launch, replacement
  and orphan cleanup. Edits or substitutions leave the file alone. The session follower checks the file's modification
  time and size one second after the CLI produces output. It checks at most once a second while output continues and
  once more after a second of silence. At each check, the follower reads the file if either value has changed, the
  previous read failed or the CLI has not yet saved the reported session. It also reads the file once more when the run
  ends. After the first failed read, the follower retries one second later even if the CLI produces no output. If that
  retry fails, further checks during the run require CLI output. The follower does not keep polling an idle agent. A
  session that was not saved is reported again one second later. The reason a run has no tools goes into its launch
  notes and the daemon log on one line, with the run's credential taken out.
- **Never does:** touch the registry or the keeper; save a session itself.
- **Interface** (runs only): `Preparation::new(home, Arc<Held>)`, `restore_launch_environment`, `creator_environment`,
  `check_version`, `prepare(&Launch, RunKind) -> Result<PreparedRun, ErrorBody>`, `replace_folders`,
  `recover_project_files`, `hold_entry`, `release_project_files`, `retire_run_files`, `remove_folders`,
  `delete_folders_without_records`, `release_unused_project_files`, `project_restore_warnings`, `session_report_path`,
  `read_session`, `has_unsaved_session`, `launch_notes`, `captures`; the type `RunFiles`. For `runtime`:
  `Follower::start(id, file, saved, output, FirstRead::{Now, AfterOutput}, report)`, `run_ended()` and `finished()`,
  where `report` takes a `SessionReport::{New, Confirmed}` and says whether it is saved. The test gate
  `before-placed-retire` is passed only when a run that used a 0.0.1 plugin lets go of it.

### Change guide

- **Files.** `framework/crates/kernel/src/runtime/`: `mod.rs`, `events.rs` and `ledger.rs` (the interface the daemon
  uses). `runs/`: `mod.rs` (the interface `runtime` uses), `keeper_link/` and `preparation/`.
- **Tests.** `cargo test --locked -p facade-kernel --test runtime`, then the scenarios `--test keeper`, `--test
  takeover`, `--test hooks` and `--test configuration` from `framework/`. See [testing](../quality/testing.md).
- **Docs.** This page; the [Keeper API](../spec/interfaces/keeper-api.md) for wire changes; the
  [startup spec](../spec/startup.md) for what a start gives its CLI.
