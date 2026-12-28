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

What the daemon uses of the running agents, `facade_kernel::runtime`: `runtime/mod.rs`, `runtime/recovery.rs`,
`runtime/events.rs` and `runtime/ledger.rs`. Its modules `agent` and `runs` are private.

| Type | What the daemon does with it |
| --- | --- |
| `Connected`, `Recovery`, `KeeperReports` | The steps of a daemon's start. Each gives the next, so none can be left out or come too early |
| `Runtime` | Manages runs in one Facade home. Starts runs (`resolve`, `reserve_start`), identifies the run a relay credential belongs to (`verify_credential`), waits for runs already starting (`starts_settled`), hands over to a newer build (`pause_pastes`, `quiesce`) and shuts down (`busy`, `close`) |
| `ProgramRequest`, `ResolvedProgram` | `ProgramRequest` describes what a start or resume asks to run. `ProgramRequest::command()` finds the program and returns the command to start it. It returns an error if the working folder is unavailable or the program is missing or cannot run. `Runtime::resolve()` takes that command and returns a `ResolvedProgram` containing the command, arguments, environment and working folder. It rejects arguments that managed runs cannot use and CLI versions that the driver does not support |
| `Started`, `Recovered` | A run or an agent that nobody can find yet. `facts()` says what to save, and `install` gives the `Installed`. A `Started` that is dropped is undone: the keeper stops the run |
| `Installed` | An installed run that nobody can find yet. Gives its `Agent`, holds the place of its start prompt and, once it is listed, gives its `Events` |
| `Agent` | One installed agent. Gives its `status()`; stops it; delivers messages, types and reads its screen; admits viewers and tools connections |
| `DrainedRun` | An agent whose ended run has nothing left. Only this resumes or removes an agent |
| `Status` | A copy of what runs of the agent at one moment: its run, process, exit, size, session, state, title and `Incident` |
| `Events` | What one run reports, in order |
| `Ledger` | The account of the messages being delivered. The daemon implements it and the typist calls it ([typist](kernel-agent.md#typist)) |
| `RunId` | Tells whether two runs of an agent are the same one, and nothing else |

A run reports five events:

| Event | Meaning | Receipt |
| --- | --- | --- |
| `StatusChanged` | The status changed: read it again. Changes nobody has read yet come as one | None |
| `SessionChanged { session, receipt }` | The CLI reported another session than the record holds, or that it has none any more | Yes |
| `SessionConfirmed` | The CLI reported the session that the record holds already, as after a resume | None |
| `Exited { end, receipt }` | The run ended, and every delivery it was given has settled. `RunEnd` has the exit and its `EndCause`: no stop, a stop and who asked for it, or a stop by the agent's creator | Yes |
| `Drained` | The last output was read, the last session reported, the run let go and its files deleted. Only `StatusChanged` can follow | None |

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
  - Every run starts the same way, an agent's first and a resume alike, in `Runtime::launch`: it composes the run, waits
    for a ready keeper, writes the run's files and has the keeper start it. A resume first decides which session the run
    continues. Nothing is written before the keeper is ready. What a launch wrote that did not start is taken back in
    one place: a new agent's folder goes, and a resumed agent's keeps its session and launch notes, so that the agent
    can be resumed again.
  - Whoever starts or resumes a run saves its facts, installs it, lists it and then calls `Installed::mark_listed`. The
    run's relays wait for that call, and only it gives the run's events.
  - A startup calls `connect`, opens the store, gives the messages' ledger to `Connected::open` and then calls
    `Recovery::recover`. It saves, installs and lists each `Recovered`, and then calls `KeeperReports::serve`, which
    first puts back the project files whose runs ended while no daemon ran.
  - A call that names a run takes its `RunId` and changes nothing where that run is over. `refuse_input` keeps one run
    from taking input until its `Refusal` is dropped (LIFE-10).
  - The list of installed agents is a leaf lock. No lock is held while an agent, the keeper or the ledger is called.
- **Never does:** touch the database; know who may reach an agent, or its name, creator or accepted stops; list agents
  for clients.
- **Interface:**
  - `Runtime::connect(home, programs, startup) -> Connected`. `keeper()` gives the keeper's build and the agents whose
    runs it holds, and `open(ledger) -> (Runtime, Recovery)`. `Recovery::recover(KnownAgents, DaemonEnd, step) ->
    (Vec<Recovered>, KeeperReports)` takes a `KnownAgent` for each readable record. It stops a held run without a
    record, holds one whose record is unreadable as it is, and deletes the screen and run folders of agents without a
    record.
  - `reserve_start() -> StartReservation` counts a start from then on.
    `StartReservation::start(id, LaunchRequest) -> Started` waits up to 10 seconds for a ready keeper. `LaunchRequest`
    contains a `RunRequest` with the checked program, the optional session to resume, the YOLO setting and the
    instructions for the CLI. The outer `LaunchRequest` holds the terminal size and colors along with a `StartSlot`.
  - `Started::install()` and `Recovered::install(SavedRun)` give an `Installed`. `SavedRun` adds the session, the launch
    command, the relay credential and the startup slot that the daemon's records hold. `RecoveredFacts` tells the daemon
    whether the run is active, has final output left to read or has ended. It also gives the session ID, if any, to
    store in the agent's record.
  - `Installed::agent()` and `status()` read it. `hold_for_prompt(text) -> PromptHold` keeps the first place for a start
    prompt: `wait_ready()` waits for the CLI's tools, and `enqueue(number, said, due)` gives the held text to the
    typist. Dropping the hold gives the place up.
  - `Agent::stop(run, StopBy) -> Stopped` waits up to 30 seconds for the exit, and `wait_for_exit(run)` for as long as
    the run takes. `wait_drained() -> DrainedRun` waits up to 30 seconds until nothing is left of the ended run and the
    status shows the session it saved last. `DrainedRun::resume(LaunchRequest, last_command) -> Started` then has the
    keeper start the next run, and the ended screen stays until that is installed. `DrainedRun::remove()` tells the
    viewers and deletes the screen and run folders.
  - `Agent::enqueue(PendingMessage)` returns once the current run took the message, or says that it was due or the run
    ended. The typist settles a message it took. `start_prompt` marks a recovered agent's pending start prompt. The
    typist enters it before any other queued message.
  - `Agent::type_in(Typing, InputWait)` returns once the typing reached the terminal, and `write_raw(keys, InputWait)`
    once the run took the keys. `InputWait` says whether input without room is refused, waits, or waits until it is
    cancelled. `read_screen(lines)`, `inspect()` and `attach(View) -> Viewer` read the screen. A `Viewer` has a
    snapshot, the changes and a `Seat`, which resizes and, when dropped, leaves.
  - `Agent::status()` is a copy. `mark_status_shown()` also notes what clients see (MSG-48). `input_run()` is the run
    that input goes to. `is_unavailable()` says that the agent's actor stopped by itself. `hold_tools_connection(run)`
    counts one verified relay connection toward the run's tool readiness. Dropping the returned `ToolsConnection`
    removes that connection from the count.
  - `Agent::environment()`, `environment_for_child()`, `saved_session(..)` and `launch_notes()` read the run's process
    and files. `environment_for_child()` gives a launch by the agent its CLI's environment without what the agent's own
    launch added. `Runtime::restore_environment(env)` takes that out of an environment that comes from a shell inside a
    run.
  - `Runtime::resolve(ProgramRequest, command, left)` returns a `ResolvedProgram` containing the command, arguments,
    environment and working folder, or an error. The driver rejects unsupported CLI versions (START-68). `RunRequest`
    requires a `ResolvedProgram`, so every start and resume goes through this check.
  - `busy()` reports whether the runtime prevents an idle exit. `unreadable_record()` returns the ID of an agent
    whose run has ended but whose record this build cannot read. `writing_screens()` reports whether a screen write
    is in progress. `close()` waits for all screen writes to finish and all ended runs to be released.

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
  - Created once: `Runs::new(home, Arc<HeldPrograms>) -> (Runs, UnboundedReceiver<RunEvent>)`.
  - What the keeper reports: `RunEvent::StopAccepted(StopAccepted)`, for `confirm_stop`, and
    `RunEvent::Exited { id, exit }`, for `record_exit`.
  - Where a run reports its exit: `ExitSink = Arc<dyn Fn(RunExit) + Send + Sync>`, given per run, takes its first
    exit, `RunExit { run, exit, stopped, stopped_by }`.
  - Startup: `find_keeper_at_startup(startup) -> FoundKeeper` (`Absent` or `Connected { build, held }`),
    then `serve_keeper()`.
  - Before a start: `restore_environment(env)`, `environment_for_child(id)`, `resolve(..)`.
  - A launch, in this order: `reserve_start() -> Reservation`; for a resume,
    `session_to_resume(id, &RunRequest, last_command)`, once `ended_run_released(id, deadline)` says that the ended
    run is let go; `prepare(id, &RunRequest) -> PreparedRun`; `reservation.wait_for_keeper()`;
    `write_files(id, &mut prepared)`; and `start(reservation, id, number, &prepared, size, ExitSink)`. `StartedRun`
    returns the process identity, the terminal and the optional digest of the relay credential.
    `take_back_files(id, first)` undoes `write_files` for a run that did not start.
  - Once the run is saved and listed, `installed(id, number)` lets its credential count, and
    `verify_credential(credential) -> Option<RunIdentity>` waits for that. `starts_settled()` waits up to 10 seconds in
    total for runs already starting. It stops waiting for a run once it is listed, fails to start or ends.
  - Stop and end: `stop(id, run, caller, by_creator) -> Result<bool, ErrorBody>` (true: it was running and the keeper
    was asked); `stop_in_progress(id, run)`; `creator_stopped(id, process)`, from the keeper's receipt; `holds_ended()`;
    `release(id)`; `retire_files(id)`, once the last session is read or a daemon starts and finds the agent ended;
    `abandon(id)`; `remove(id)`; `remove_folders(id)`.
  - Sessions: `session_report_path(id)`, `captures(id)` and `current_session(id, recorded) -> Option<String>`.
    `current_session` returns the reported session ID or `None` if the report indicates that there is no saved session.
    If the report is missing or unreadable, it returns `recorded`. `runtime` starts a `Follower` for each installed run
    whose CLI reports its session.
  - Recovery: `take_back(&HeldAgent) -> PtyMaster`, `register_recovered(..)`, `restore_credential(..)`,
    `take_keeper_only(HeldAgent, KeeperOnly::{Unreadable, NoRecord})`, `delete_folders_without_records(&kept)`,
    `release_unused_project_files()`.
  - Other: `environment_of(id)` (the running CLI's environment, blocking), `launch_notes(id)`,
    `project_restore_warnings()`, `busy()`, `unreadable_record()`, `keeper_info()`, `keeper_api_version()`.

`runs/mod.rs` joins its two child islands and calls them one after the other, never holding a lock of one while calling
the other. `start` has keeper_link register the run. A recovered Antigravity run that uses a plugin Facade Framework
0.0.1 placed counts as that plugin's user. `record_exit` records the exit in keeper_link, which hands it to the run's
`ExitSink`. `runtime` then has the run's `Follower` read its session once more. A run let go of by `release`, `remove`
or its exit as a cleanup run is let go of as a plugin user too. `Agent::wait_drained` waits, under one deadline, for the
exit's receipt, the last output, the last session read, keeper_link letting go of the run and the deletion of its files.

### keeper_link

The keeper connection, the run registry, and starts not yet registered.
`runs/keeper_link/` (`mod.rs`, `client.rs`, `registry.rs`).

- **Owns:** the keeper connection and its state (absent, connecting, ready); the client socket (base's `ClientSocket`)
  with its requests, pings and the terminals its lines carry (`LineSender`, `LineReceiver`); the registry: per run its
  process identity, a copy of its terminal (`PtyMaster`), its first exit, its role (agent, unreadable record, cleanup),
  whether Facade Framework is stopping it, its run number, `ExitSink` and credential digest, and whether it is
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
  `starts_settled`, `release`, `abandon`, `remove`, `ended_run_released(id, deadline)`, `running_process`, the
  recovery calls (`take_back -> PtyMaster`, `register_recovered(&HeldAgent, &PtyMaster, ..)`, `restore_credential`,
  `take_keeper_only`), `busy`, `unreadable_record`, `keeper_info`, `keeper_api_version`. `busy` returns `true`
  during a handover to the keeper, while any run is registered, while the keeper starts or while a start is pending.
  A run stays registered until the daemon saves its exit and drains its output.

### preparation

A run's command line, environment, folder, plugin, workspace configuration and session following.
`runs/preparation/` (`mod.rs`, `entry.rs`, `environment.rs`, `folder.rs`, `placed.rs`, `program.rs`, `session.rs`).

- **Owns:** composing a run's command line from its profile (`facade_kernel::interface::launch::plan`) with a fresh
  credential for the private relay and the managed instructions. `program.rs` resolves the command for the CLI entry
  once per launch. At the driver's request, `program.rs` can run a separate command to check the CLI's version. The
  launch uses the command already chosen for the CLI. `session.rs` decides which session a resume continues, from the
  agent's record, the last run's session file and the CLI's history (LIFE-24). Preparation builds the run's environment
  from the client's by the rule of `env` in [`StartArgs`](../spec/interfaces/daemon-api.md) and `FACADE_HOME`. It owns
  private run folders `framework/runs/<agent>/<random>/`, with the session file and tool files; the Antigravity project
  plugins Facade Framework 0.0.1 placed, their ownership records under `framework/plugin-claims/`, which its driver
  reads, and the recovered runs using those plugins; the project entries shared by Devin, Grok Build and Kiro runs, and
  the runs using each. It gives `runtime` the `Follower` that reads a run's session file.
- **Keeps:** composing a run writes nothing. An agent has at most one run folder, and a folder name is never used again;
  a resume removes the earlier folders before it creates its own. Preparation places each Antigravity run's plugin in
  the run's private folder and passes its dedicated root to Antigravity, never writing the workspace; where the
  workspace has a `facade` plugin, the run's plugin takes another name and a discovery manifest in that root skips the
  workspace's. `retire_run_files` leaves the session file and the launch notes of a run that has ended, or of a resume
  that did not start, and deletes the folder's other files. The drivers first remove what an earlier version placed in
  the project for that run alone, as these files say what that is (START-55, START-56).
  A Devin, Grok Build or Kiro run holds its shared project entries as it starts, after a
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
- **Interface** (runs only): `ProgramRequest::command`, `Preparation::new(home, Arc<HeldPrograms>)`,
  `restore_environment`, `creator_environment`, `resolve`, `session_to_resume`,
  `prepare(id, &RunRequest) -> Result<PreparedRun, ErrorBody>`,
  `replace_folders`, `recover_project_files`, `hold_entry`, `release_project_files`, `retire_run_files`,
  `remove_folders`, `delete_folders_without_records`, `release_unused_project_files`, `project_restore_warnings`,
  `session_report_path`, `current_session`, `launch_notes`, `captures`; the type `RunFiles`. For
  `runtime`: `Follower::start(id, file, saved, output, FirstRead::{Now, AfterOutput}, report)`, `run_ended()` and
  `finished()`, where `report` takes a `SessionReport::{New, Confirmed}` and says whether it is saved. The test gate
  `before-placed-retire` is passed only when a run that used a 0.0.1 plugin lets go of it.

### Change guide

- **Files.** `framework/crates/kernel/src/runtime/`: `mod.rs`, `recovery.rs`, `events.rs` and `ledger.rs` (the
  interface the daemon uses). `runs/`: `mod.rs` (the interface `runtime` uses), `keeper_link/` and `preparation/`.
- **Tests.** `cargo test --locked -p facade-kernel --test runtime`, then the scenarios `--test keeper`, `--test
  takeover`, `--test hooks` and `--test configuration` from `framework/`. See [testing](../quality/testing.md).
- **Docs.** This page; the [Keeper API](../spec/interfaces/keeper-api.md) for wire changes; the
  [startup spec](../spec/startup.md) for what a start gives its CLI.
