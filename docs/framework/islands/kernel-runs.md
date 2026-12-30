# Kernel: runs

The kernel starts CLI runs and recovers running CLIs after a daemon restart. It retains each installed run until the
daemon saves its exit. The daemon uses `runtime` for all three tasks.

Read this page before you change `framework/crates/kernel/src/runtime/`. For `agent/`, read
[kernel: agent](kernel-agent.md). [Startup](../spec/startup.md) describes what each run receives.
[Lifecycle](../spec/lifecycle.md) covers exits and resumes.

## What it owns

- **The connection to the [keeper](keeper.md)** (`runs/keeper_link/`).
- **The run registry** (`runs/registry.rs`) keeps each run's number, process identity, first exit report and a copy of
  its terminal. It also tracks starts the keeper has yet to confirm.
- **The run folders**, `framework/runs/<agent>/<random>/`, with the session file, the launch notes, the token
  and sender state for the CLI's OSC 7577 reports (START-16) and the files that the CLI's driver asked for.
  A fresh run writes a private `resume-token` file with no sender yet. The actor keeps the file open until
  it drains the terminal. It locks and truncates the file before verifying a report. It then saves the
  resulting sender state before recording any session ID. This order prevents a new daemon from restoring
  an older sender or timestamp after a failed write. The separate `session.lock` file is empty. It serializes
  session writes by hooks and the terminal reader even if the token file moves. Cleanup removes both files.
  A missing `resume-token` file disables OSC 7577 processing for that run. If the file is unreadable or
  incomplete, the daemon logs one warning and tries to read it again when another report arrives. If the
  daemon cannot lock or update the open file, it stops processing these reports for the run. The session
  follower continues to work in all three cases. The daemon never queues failed reports for replay.
- **Shared project files.** The kernel keeps each run's shared file paths in memory, including paths from the
  first launch plan if it retries without tools. At takeover, the new daemon asks the driver to identify those
  files again without modifying them. A recovered run can prevent cleanup of a file it might read. When the run
  ends, the kernel limits cleanup to confirmed paths that no other run of the same CLI might use (START-39,
  STORE-16).

## Boundaries

- The kernel never opens the store. It sends the daemon an event with a receipt for each change the daemon must save.
- It does not decide who may reach an agent, and it lists no agents for clients.
- Only the keeper starts a run's CLI and signals it. Nothing here ends the keeper.
- The kernel learns what the CLI needs from its rule file and driver through `kernel/interface`. The driver updates
  project files. `runs/preparation/` writes the files in the run folder.

## Interface

### runtime

The types below determine what the daemon can do at each stage.

| Step | Value | What the daemon does with it |
| --- | --- | --- |
| Daemon startup | `Connected`, then `Recovery`, then `KeeperReports` | Finds the keeper, supplies the daemon's `Ledger`, recovers runs and listens for keeper reports |
| Start or resume | `StartReservation` or `DrainedRun`, with a `ResolvedProgram` | Starts an agent's first run or resumes the agent |
| Running CLI | `Started` or `Recovered` | Saves the run's `facts()`, then installs the run. If the daemon drops `Started` before installation, the keeper stops the CLI |
| Installed run | `Installed` | Reserves the first place in the typist's queue for any first prompt, lists the agent and calls `mark_listed` to admit the run's relays |
| Listed agent | `Agent` and the run's `Events` | Stops it, types into it, shows its screen, and saves what the events report |
| Drained run | `DrainedRun` | Resumes or removes the agent |

A call that targets a run takes its `RunId`, so a late call cannot affect a later run of the same agent. See the type
and event comments in `mod.rs`, `recovery.rs`, `events.rs` and `ledger.rs`.

## How it works

### A launch

Both first starts and resumes go through `Runtime::launch`.

1. `Preparation::prepare` composes the command line, the environment and the run's files. It writes nothing.
2. The launch waits up to 10 seconds for a ready keeper.
3. `Runs::write_files` asks the driver to add any shared project entries. If the driver cannot add the entry that
   provides the tools, the kernel rebuilds the launch plan without those tools and explains why in the launch notes. It
   then replaces the agent's old run folders with the new one.
4. The keeper starts the CLI. The registry has the run before the daemon learns of it, so an early exit is not lost.

If the launch fails in step 1 or 2, no run or project files have changed. On a later failure, `Runs::take_back_files`
releases the run's project entries. It removes the folder for a failed first run. After a failed resume, it keeps the
session file and launch notes so the agent can resume again.

### The end of a run

`follow_run` and its caller in `mod.rs` handle the end of an installed run in this order.

1. The registry keeps the first exit that the keeper reports. The run's actor and `follow_run` learn of it at once.
2. The actor settles any typing in progress and reports the end of the run. If the actor has already stopped, the exit
   still counts.
3. The kernel sends `Exited` to the daemon and retains the run until the daemon signs the receipt. If the daemon drops
   the receipt, the kernel retains the run for the rest of that daemon's lifetime.
4. `follow_run` waits for the actor to finish reading the last terminal output, including any session report
   (OSC 7577). Only then does it ask the session follower to read the file one last time (START-16, LIFE-25).
5. `Runs::release` passes the driver only the files that no other run of this CLI may read. If another run
   might still read a file, it takes over responsibility for cleanup. This preserves the confirmed path even
   when the other run was recovered. The driver removes only its unchanged entries. The registry then releases
   the run. The next run may add the same entry.
6. The kernel finishes reading the session file. If the session changed, the daemon tries to save it. The kernel shows
   the change once the daemon signs the receipt.
7. The kernel cleans up the run folder and sends `Drained`. Cleanup keeps the session file, the launch notes and any
   `entry-refused` file left by an earlier version (START-56). `Drained` does not guarantee that the daemon saved the
   last session report.

A request to resume or remove the agent waits up to 30 seconds for cleanup to finish.

### keeper_link

The connection can be absent, connecting or ready. Both `agent.start` and `agent.stop` wait up to 10 seconds for a ready
connection.

- **Before the connection becomes ready**, `KeeperLink::reconcile` compares the registry with the keeper's `hello` list.
  It stops CLIs known only to the keeper, gives the keeper copies of terminals held only by the daemon and resends
  accepted stops. A disagreement about an agent's process closes the connection.
- **After disconnection**, the link ignores further input from that connection. It reconnects immediately if a run still
  needs the keeper. Otherwise it waits for the next start. If no keeper holds the lock, the link starts one. After a
  failed attempt, the link waits 0.5 seconds. The delay doubles on each failure up to 30 seconds.
- **If a start reply is lost**, the CLI may already be running. The link closes the connection. The next `reconcile`
  stops any such CLI missing from the registry.
- **When the reply to a stop is lost**, `Agent::stop` goes on waiting for the exit, and the next `reconcile` sends the
  stop again.

### Recovery

`Recovery::recover` compares the daemon's records with the runs that the keeper holds:

| Agent's record | The keeper holds a run | Result |
| --- | --- | --- |
| Without an exit | Yes | The run goes on. Its terminal is taken back, and its screen is replayed from the log |
| Without an exit | No | It ended with reason `terminal_closed` (LIFE-17) |
| With an exit | Yes, the recorded process | The saved exit counts. The kernel still reads the last output and follows session reports until the terminal has drained (START-16, LIFE-25) |
| With an exit | Yes, another process | The previous daemon began a resume but exited before saving the new run. That run continues with an empty screen |
| With an exit | No | The run has ended. Cleanup keeps the session file, the launch notes and any older `entry-refused` file (START-56) |
| Unreadable by this build | Yes | The kernel retains the run without disturbing it. The daemon cannot save the exit and stays up while the kernel holds the run |
| None | Yes | The keeper is asked to stop the CLI |
| None | No | Its screen and run folders are deleted (LIFE-47) |

## Invariants

- No lock is held while an agent, the keeper, an `ExitSink` or the `Ledger` is called. Only a CLI's project file lock is
  held while its driver's `on_start` or `on_end` runs. The module comments of `runs/mod.rs` give the order of the locks.
- Every run uses the exact Facade home path passed to `Runtime::connect`, regardless of the process's `FACADE_HOME`.
- The runtime uses the copy of the daemon's environment that `connect` took at startup (START-57).

## Change guide

- When you change a **`runtime` type or event**, update the daemon's `control/` code and, for `Ledger`,
  `bus/messages/handle.rs`. See the `runtime` contract in [framework/islands.json](../../../framework/islands.json).
- When you change **a keeper call**, follow the [Keeper API](../spec/interfaces/keeper-api.md) and update the
  [keeper](keeper.md).
- When you change **a run file**, update the [home layout](../spec/interfaces/storage.md#home-layout). Update START-56
  if the file must outlast the run.

In `framework/`, run `scripts/test-all.sh target/runs.log -- --locked -p facade-kernel`. Then run the relevant scenarios
below with the same script. Use `--locked -p facade-scenarios` and a separate `--test` for each name.

| Changed | Scenarios |
| --- | --- |
| Launches and stops | `lifecycle`, `endings`, `resume`, `configuration` |
| `runs/keeper_link/`, `runs/registry.rs` | `keeper`, `takeover` |
| `recovery.rs` | `recovery`, `takeover` |
| `runs/preparation/session.rs` | `hooks`, `own_session`, `resume` |
| Run folders and shared entries | `mcp_runs`, `configuration` |
