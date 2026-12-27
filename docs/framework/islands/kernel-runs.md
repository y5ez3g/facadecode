# Kernel: runs

## Guide

Every run Facade Framework starts, from its start or resume until its exit is saved: the keeper behind the
runs, each run's terminal and exit, its files and plugin, and the session its CLI reports. The daemon calls this part
of the [kernel](kernel.md) in the order that its layer keeps; [kernel: agent](kernel-agent.md) is the part that talks to
the CLI once it runs. Folder `framework/crates/kernel/src/runtime/runs/`.

```mermaid
flowchart LR
    D["daemon layer"] --> RU["runs"]
    RU --> KL["keeper_link"]
    RU --> P["preparation"]
    KL <-->|Keeper API v1| K["keeper"]
    P --> F["run folders, project files, session files"]
    RU -->|RunEvent, ExitSink| D
```

| Child | Owns |
| --- | --- |
| [keeper_link](#keeper_link) | The keeper connection, the run registry, and starts not yet registered |
| [preparation](#preparation) | A run's command line, environment, folder, plugin, project files and session following |

## Reference

### runs

- **Owns:** the connection to the keeper; the registry of runs whose terminal the daemon holds;
  starts not yet registered; each run's exit-saving task; run folders in `framework/runs/`; the
  Antigravity plugins Facade Framework 0.0.1 placed in project folders; session following.
- **Keeps:** a run keeps only its first exit, and an exit carries its run number, so an old run's
  exit never reaches a new one. A run is registered before `start` returns, before the daemon
  commits it. No lock is held while a handle, an `ExitSink` or the event sender is called.
- **Never does:** touch the database; know an agent's actor; interpret a CLI (asks the kernel's other modules);
  end the keeper.
- **Interface** (the daemon layer, `lib.rs`, `operations.rs`, `recovery.rs`):
  - Created once: `Runs::new(framework, Arc<Held>, UnboundedSender<RunEvent>)`.
  - Events up: `RunEvent::Exited { id, exit }`; `RunEvent::Session { id, run, session, committed }`,
    where the daemon commits the session first and replies on `committed: oneshot::Sender<bool>`.
  - Exits to the actor: `ExitSink = Arc<dyn Fn(RunExit) + Send + Sync>`, given per run;
    `RunExit { run, exit, stopped }`.
  - Startup: `find_keeper_at_startup(startup) -> FoundKeeper` (`Absent` or `Connected { build, held }`),
    then `serve_keeper()`.
  - Before a start: `check_version(entry, program, folder, env, args, budget)` refuses a CLI too old for its
    rule, and `creator_environment(read, cli)` and `restore_launch_environment(env, source)` give a launch from
    inside a run the environment without what that run added.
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
    `delete_folders_without_records(&kept)`, `release_unused_project_files()`.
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

### keeper_link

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
  each. It keeps one session follower per running run.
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
  owns only a write whose JSON value still matches. The Kiro driver, in
  `kiro-cli/mod.rs` of the drivers crate, retires per-run Kiro files
  written by earlier builds. The kernel defines each format in `ProjectEntry`. Runs are counted by the folder's real
  path, so two spellings of one folder share one entry. An entry that cannot be added then leaves the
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
- **Interface** (runs only): `Preparation::new(folders, Arc<Held>, events)`, `prepare(RunRequest, managed_instructions:
  String) -> Result<PreparedRun, ErrorBody>`, `replace_folders`, `recover_project_files`, `hold_entry`,
  `release_project_files`, `remove_folders`, `delete_folders_without_records`, `release_unused_project_files`,
  `follow_session`, `run_ended`, `session_followed(id, deadline)`, `end_session_following`, `read_session`,
  `has_unsaved_session`, `captures`; the types `RunFiles`, `FirstRead`. The test gate `before-placed-retire` is passed
  only when a run that used a 0.0.1 plugin lets go of it.

### Change guide

- **Files.** `framework/crates/kernel/src/runtime/runs/`: `mod.rs` (the interface), `keeper_link/` and `preparation/`.
- **Tests.** `cargo test --locked -p facade-kernel --test runtime`, then the scenarios `--test keeper`, `--test
  takeover`, `--test hooks` and `--test configuration` from `framework/`. See [testing](../quality/testing.md).
- **Docs.** This page; the [Keeper API](../spec/interfaces/keeper-api.md) for wire changes; the
  [startup spec](../spec/startup.md) for what a start gives its CLI.
